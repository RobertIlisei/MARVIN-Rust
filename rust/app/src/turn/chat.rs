//! `POST /api/chat`: one start at a time per tab, then the turn's stream.

use marvin_base::spawn::StartAsync as _;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{js, projects};
use marvin_files::session_cwd::{SessionCwd, validate_session_cwd};
use marvin_graph::Refresh;
use marvin_sessions::meta::{self, Meta, Seed};
use marvin_sessions::posture::{ack_revision, api_posture_hold};
use marvin_settings::{models, slash};
use marvin_turns::engine::Engine;
use marvin_turns::orch::{TurnParams, started_record, user_record};
use marvin_turns::registry::{Kind, LiveTurn, NewTurn};
use marvin_turns::telemetry;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{TurnService, answer, around, sse, supervisor};
use crate::csrf;

fn error(status: u16, message: impl Into<String>) -> Response<Body> {
    answer(status, json!({"error": message.into()}))
}

struct Chat {
    body: Map<String, Value>,
    message: String,
    place: SessionCwd,
    session: String,
    project: String,
}

impl Chat {
    fn text(&self, key: &str) -> Option<&str> {
        self.body.get(key).and_then(Value::as_str)
    }

    fn trimmed(&self, key: &str) -> Option<String> {
        trimmed(&self.body, key)
    }
}

fn trimmed(body: &Map<String, Value>, key: &str) -> Option<String> {
    let text = js::trim(body.get(key)?.as_str()?);
    (!text.is_empty()).then(|| text.to_string())
}

/// The checkout the caller named, or why it is refused.
async fn place(service: &TurnService, raw: Option<String>) -> Result<SessionCwd, Response<Body>> {
    let refuse =
        |status: u16, error: String| answer(status, json!({"error": error, "code": "invalid-cwd"}));
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Err(refuse(
            400,
            "cwd is required — pick a project before chatting".into(),
        ));
    };
    if !raw.starts_with('/') {
        return Err(refuse(400, "cwd must be an absolute path".into()));
    }
    let config = service.config.clone();
    let checked = tokio::task::spawn_blocking(move || {
        let ctx = crate::files::context(&config);
        validate_session_cwd(&ctx, Some(&raw)).map(|r| r.map_err(|e| (e, raw)))
    })
    .await;
    match checked {
        Ok(Ok(Ok(place))) => {
            let own = std::env::current_dir().unwrap_or_default();
            if own.as_os_str() == place.work_dir.as_str() || own.as_os_str() == place.cwd.as_str() {
                Err(refuse(
                    400,
                    "cwd cannot be MARVIN's own install root".into(),
                ))
            } else {
                Ok(place)
            }
        }
        Ok(Ok(Err(((status, why), raw)))) => {
            if std::path::Path::new(&raw).exists() {
                Err(refuse(if status == 409 { 409 } else { 400 }, why.into()))
            } else {
                Err(refuse(400, format!("cwd does not exist: {raw}")))
            }
        }
        _ => Err(error(500, "the project list could not be read")),
    }
}

/// A first event later than this is logged with what was waited for.
const SLOW_START: Duration = Duration::from_secs(1);

/// The time from a message to its `turn.started`, stage by stage.
struct Waits {
    began: Instant,
    last: Instant,
    stages: Vec<(&'static str, Duration)>,
}

impl Waits {
    fn begin() -> Self {
        let now = Instant::now();
        Self {
            began: now,
            last: now,
            stages: Vec::new(),
        }
    }

    fn done(&mut self, stage: &'static str) {
        let now = Instant::now();
        self.stages.push((stage, now - self.last));
        self.last = now;
    }

    fn slow(&self, turn: &str) -> Option<Value> {
        let total = self.last - self.began;
        (total >= SLOW_START).then(|| {
            let waited: serde_json::Map<String, Value> = self
                .stages
                .iter()
                .map(|(stage, took)| ((*stage).into(), json!(took.as_millis())))
                .collect();
            json!({"kind": "chat.slow_start", "turnId": turn, "ms": total.as_millis(), "waited": waited})
        })
    }
}

pub async fn post(service: Arc<TurnService>, parts: request::Parts, body: Bytes) -> Response<Body> {
    let mut waits = Waits::begin();
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
        return error(400, "Invalid JSON body");
    };
    let body = parsed.as_object().cloned().unwrap_or_default();
    service.ensure_supervisor();
    let supervisor = body.get("marvinSessionId").and_then(Value::as_str);
    if supervisor.is_some_and(|s| {
        service
            .supervisor
            .is_supervisor_session(marvin_base::js::trim(s))
    }) {
        return answer(
            409,
            json!({"error": "supervisor-session",
                   "detail": "the supervisor's session is not a tab; talk to it through /api/supervisor (ADR-0127)"}),
        );
    }
    match body.get("author").and_then(Value::as_str) {
        None if body.get("author").is_none() => {}
        Some("user") => {}
        Some("supervisor") => {
            let token = supervisor::token(&parts);
            if !service.followups.supervisor.verify_token(token.as_deref()) {
                return error(
                    403,
                    "a supervisor message needs the per-boot capability token (ADR-0127 §5)",
                );
            }
            let (status, sent) =
                tokio::spawn(async move { supervisor::send(&service.supervisor, &body).await })
                    .await
                    .unwrap_or_else(|_| (500, json!({"error": "the message could not be sent"})));
            return answer(status, sent);
        }
        _ => return error(400, "author must be \"user\" or \"supervisor\""),
    }
    let Some(message) = trimmed(&body, "message") else {
        return error(400, "message is required");
    };
    let cwd = trimmed(&body, "cwd");
    let place = match place(&service, cwd).await {
        Ok(place) => place,
        Err(refusal) => return refusal,
    };
    waits.done("request");
    // ADR-0041: both graphs of the open project, fire and forget.
    for graph in [
        Refresh::Code {
            work_dir: place.work_dir.clone(),
        },
        Refresh::Knowledge {
            work_dir: place.work_dir.clone(),
        },
    ] {
        service.graph.refresh(graph, "chat-turn");
    }
    let session = trimmed(&body, "marvinSessionId").unwrap_or_else(|| Uuid::new_v4().to_string());
    let project =
        trimmed(&body, "projectId").unwrap_or_else(|| projects::slugify_work_dir(&place.work_dir));
    let data = DataDir(service.config.data_dir.clone());
    if !is_safe_project_dir(&project) || data.session_file(&project, &session).is_none() {
        return error(400, "invalid projectId or marvinSessionId");
    }
    let chat = Chat {
        body,
        message,
        place,
        session,
        project,
    };
    // In its own task: a caller that goes away must not leave a turn that is
    // registered and never run.
    tokio::spawn(async move {
        let engine = service.engine.clone();
        let _one = engine.hold_session(&chat.session).await;
        waits.done("session lock");
        start(&service, chat, waits).await
    })
    .await
    .unwrap_or_else(|_| error(500, "the turn could not be started"))
}

fn stopping() -> Response<Body> {
    answer(
        503,
        json!({"error": "the engine is stopping", "code": "engine-stopping"}),
    )
}

/// What a message to a tab with a running turn becomes. Nothing: that turn made
/// way, and this one starts. `queued` is this message's copy in the queue.
fn join_running(
    engine: &Engine,
    chat: &Chat,
    running: &Arc<LiveTurn>,
    queued: &mut Option<String>,
) -> Option<Response<Body>> {
    let message = &chat.message;
    if running.kind == Kind::Human && running.inject(message) {
        let turn = running.turn.clone();
        if engine
            .append(&chat.project, &chat.session, &user_record(message))
            .is_err()
        {
            telemetry::log(json!({"kind": "turn.inject.unrecorded", "turnId": turn}));
        }
        let data = json!({"message": message, "turnId": turn});
        engine.turns.emit(running, "turn.user", Arc::new(data));
        return Some(answer(
            202,
            json!({"injected": true, "code": "injected-into-turn", "turnId": turn}),
        ));
    }
    // Kept first, so that the message survives whatever follows.
    let preempting = running.is_preemptible();
    let kept = engine.pending.enqueue(
        &chat.project,
        &chat.session,
        message,
        js::now_ms(),
        preempting,
    );
    if preempting && engine.turns.preempt(running) {
        running.preempted();
        *queued = kept.ok().map(|k| k.message.id);
        return None;
    }
    let depth = match kept {
        Ok(kept) => kept.depth,
        Err(why) => return Some(error(500, format!("the message could not be kept: {why}"))),
    };
    let reason = if running.kind == Kind::Machine {
        "a background turn is mid-write; your message runs next"
    } else {
        "a turn is already running; your message runs next"
    };
    Some(answer(
        202,
        json!({"queued": true, "code": "queued-behind-turn", "depth": depth,
               "turnId": running.turn, "reason": reason}),
    ))
}

/// Only git's own answer says there is no commit to cut a tree from (no
/// repository, or an empty one). A tab never falls back to the shared checkout,
/// so anything else tries the worktree, whose failure refuses the tab.
async fn has_commit(search_path: &str, work_dir: &str) -> bool {
    let mut git =
        tokio::process::Command::from(marvin_base::spawn::command("git", Some(search_path)));
    git.args(["-C", work_dir, "rev-parse", "--verify", "-q", "HEAD"])
        .env("PATH", search_path)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let limit = std::time::Duration::from_secs(3);
    let Ok(Ok(said)) = tokio::time::timeout(limit, git.start_output()).await else {
        return true;
    };
    let no = match said.status.code() {
        Some(1) => true,
        Some(128) => String::from_utf8_lossy(&said.stderr).contains("not a git repository"),
        _ => false,
    };
    !no
}

struct Tree {
    tree: Value,
    cwd: String,
    setup: Option<Value>,
}

fn worktree_failed(session: &str, reason: &str) -> Response<Body> {
    telemetry::log(
        json!({"kind": "worktree.session.refused", "marvinSessionId": session,
                          "reason": js::slice_to(reason, 500)}),
    );
    answer(
        409,
        json!({
            "error": format!("worktree could not be created: {reason}"),
            "code": "worktree-failed",
            "reason": reason,
            "hint": "Free some disk space and send again, or open a shared-checkout chat instead.",
        }),
    )
}

fn shared(lane: Option<Vec<String>>) -> Value {
    match lane.filter(|l| !l.is_empty()) {
        Some(lane) => json!({"mode": "shared", "lane": lane}),
        None => json!({"mode": "shared"}),
    }
}

/// The tree the turn runs in. A tab that wants a worktree gets one or is
/// refused (ADR-0122), never the shared checkout instead.
async fn tree(
    service: &TurnService,
    chat: &Chat,
    existing: Option<&Meta>,
) -> Result<Tree, Response<Body>> {
    let trees = service.engine.parts.trees.clone();
    let work_dir = chat.place.work_dir.as_str();
    let lane = chat.body.get("lane").and_then(meta::normalise_lane);
    let mut out = Tree {
        tree: Value::Null,
        cwd: chat.place.cwd.clone(),
        setup: None,
    };
    if let Some(record) = &chat.place.worktree {
        let mut tree = json!({"mode": "worktree", "slug": record["slug"], "path": record["path"],
                              "branch": record["branch"], "base": record["base"]});
        if let Some(base_ref) = record.get("baseRef").filter(|v| v.as_str() != Some("")) {
            tree["baseRef"] = base_ref.clone();
        }
        out.tree = tree;
    } else if let Some(existing) = existing {
        let (cwd, present) = meta::resolve_session_cwd(existing);
        let closed = existing.get("closedAt").is_some_and(|v| !v.is_null());
        let missing = || {
            answer(
                409,
                json!({"error": format!("this tab's worktree is missing: {cwd}"),
                       "code": "worktree-missing", "tree": existing.get("tree")}),
            )
        };
        if !present && !closed {
            return Err(missing());
        }
        out.tree = existing
            .get("tree")
            .cloned()
            .unwrap_or_else(|| shared(None));
        out.cwd = cwd.clone();
        if closed {
            // The tree first: a refused recut leaves the tab as closed as it was.
            if out.tree["mode"] == "worktree" {
                match trees
                    .reopen(
                        work_dir,
                        &chat.session,
                        &out.tree,
                        existing.get("title").and_then(|t| t.as_str()),
                    )
                    .await
                {
                    Ok(Some(new)) => {
                        (out.tree, out.cwd, out.setup) = (new.tree, new.cwd, new.setup);
                    }
                    Ok(None) if present => {}
                    Ok(None) => {
                        return Err(worktree_failed(&chat.session, "its checkout is gone"));
                    }
                    Err(why) => return Err(worktree_failed(&chat.session, &why)),
                }
            }
            let data = &service.engine.data;
            meta::update_session_meta(
                data,
                &chat.project,
                &chat.session,
                &[("closedAt", None)],
                js::now_ms(),
            )
            .map_err(|_| error(500, "the session's record could not be written"))?;
        }
        if out.tree["mode"] == "shared"
            && let Some(lane) = lane
        {
            out.tree = shared(Some(lane));
        }
    } else {
        let wanted = match chat.text("tree") {
            Some(wanted) => wanted.to_string(),
            None if has_commit(&service.config.search_path, work_dir).await => "worktree".into(),
            None => "shared".into(),
        };
        // Only the word "shared" asks for the shared checkout.
        if wanted == "shared" {
            out.tree = shared(lane);
        } else {
            let new = trees
                .create(work_dir, &chat.session, chat.text("sessionTitle"))
                .await
                .map_err(|why| worktree_failed(&chat.session, &why))?;
            (out.tree, out.cwd, out.setup) = (new.tree, new.cwd, new.setup);
        }
    }
    Ok(out)
}

struct Models {
    executor: String,
    advisor: Option<String>,
}

/// `resolveRuntimeMode`, under what the body names.
async fn models(service: &TurnService, chat: &Chat, held: Option<&str>) -> Option<Models> {
    let advisor_mode = chat.text("runtimeMode") == Some("advisor");
    let held = held.map(str::to_string);
    let named = chat.trimmed("model");
    let advisor = chat.trimmed("advisorModel");
    around::settings(&service.config, move |ctx| {
        let list = models::list_models_cached(ctx);
        let provider = models::active_provider(ctx);
        let in_provider = |id: &str| models::ensure_provider_model_id(id, &list.models, provider);
        let fallback = models::resolve_default_model(ctx);
        let tier = if advisor_mode { "sonnet" } else { "opus" };
        let resolved =
            models::latest_for_tier(ctx, &list, tier).unwrap_or_else(|| fallback.clone());
        let resolved = in_provider(&resolved);
        let resolved_advisor = advisor_mode
            .then(|| models::latest_for_tier(ctx, &list, "opus"))
            .flatten()
            .map(|id| in_provider(&id));
        Models {
            executor: held
                .or(named)
                .or_else(|| Some(resolved).filter(|r| !r.is_empty()))
                .unwrap_or(fallback),
            advisor: advisor.or(resolved_advisor),
        }
    })
    .await
}

async fn start(service: &TurnService, chat: Chat, mut waits: Waits) -> Response<Body> {
    let engine = service.engine.clone();
    if engine.stopping() {
        return stopping();
    }
    let (project, session) = (chat.project.as_str(), chat.session.as_str());
    let turn_id = Uuid::new_v4().to_string();
    // A human message is never refused (ADR-0069).
    let mut queued_id = None;
    if let Some(running) = engine.turns.get(session).filter(|t| !t.ended())
        && let Some(response) = join_running(&engine, &chat, &running, &mut queued_id)
    {
        return response;
    }

    let revision = chat.body.get("postureRevision").and_then(Value::as_f64);
    let existing = match meta::read_session_meta(&engine.data, project, session) {
        Ok(existing) => existing,
        Err(_) => return error(500, "the session's record cannot be read"),
    };
    let held = api_posture_hold(existing.as_ref(), revision);
    let posture_ack = ack_revision(existing.as_ref(), revision);
    let held_text = |key: &str| {
        held.as_ref()
            .and_then(|h| h.get(key))
            .and_then(Value::as_str)
    };
    let pick = |key: &str, default: &str| {
        held_text(key)
            .or_else(|| chat.text(key))
            .unwrap_or(default)
            .to_string()
    };
    let personality = chat.text("personality").unwrap_or("ultron").to_string();
    let runtime_mode = chat.text("runtimeMode").unwrap_or("opus").to_string();
    let permission_strategy = pick("permissionStrategy", "auto");
    let playwright = chat
        .body
        .get("playwrightEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mode = pick("mode", "agent");
    let thinking_mode = pick("thinkingMode", "high");
    let advisor_thinking = chat.trimmed("advisorThinkingMode");
    let Some(chosen) = models(service, &chat, held_text("model")).await else {
        return error(500, "the model could not be resolved");
    };
    waits.done("models");
    let model = match &chosen.advisor {
        Some(advisor) if mode == "plan" => advisor.clone(),
        _ => chosen.executor,
    };
    let system_prompt = engine
        .parts
        .prompts
        .system_prompt(
            &chat.place.work_dir,
            &personality,
            chat.body.get("skipProjectContext").and_then(Value::as_bool) == Some(true),
        )
        .await;

    waits.done("system prompt");
    let placed = match tree(service, &chat, existing.as_ref()).await {
        Ok(placed) => placed,
        Err(refusal) => return refusal,
    };
    waits.done("tree");
    let session_context = engine.session_context_of(
        &placed.tree,
        &chat.place.work_dir,
        placed
            .setup
            .as_ref()
            .or_else(|| existing.as_ref().and_then(|m| m.get("setup"))),
    );
    // The making of a tree takes long enough for a stop to arrive.
    if engine.stopping() {
        return stopping();
    }

    let mut posture = json!({
        "model": model,
        "advisorModel": chosen.advisor,
        "personality": personality,
        "permissionStrategy": permission_strategy,
        "playwrightEnabled": playwright,
        "thinkingMode": thinking_mode,
    });
    if let Some(effort) = &advisor_thinking {
        posture["advisorThinkingMode"] = effort.as_str().into();
    }
    posture["mode"] = mode.as_str().into();
    let mut patch = vec![
        ("posture", Some(posture.clone())),
        ("tree", Some(placed.tree.clone())),
    ];
    if let Some(title) = chat.text("sessionTitle").filter(|t| !t.is_empty()) {
        patch.push(("title", Some(title.into())));
    }
    if let Some(setup) = &placed.setup {
        patch.push(("setup", Some(setup.clone())));
    }
    if let Some(ack) = posture_ack {
        let ack = if ack.fract() == 0.0 {
            json!(ack as i64)
        } else {
            json!(ack)
        };
        patch.push(("postureAck", Some(ack)));
    }
    let seed = Seed {
        work_dir: chat.place.work_dir.clone(),
        tree: placed.tree.clone(),
        posture,
    };
    if meta::upsert_session_meta(&engine.data, project, session, seed, &patch, js::now_ms())
        .is_err()
    {
        return error(500, "the session's record could not be written");
    }
    if existing.is_none() {
        engine.turns.announce(marvin_turns::registry::Event {
            name: "session.tree",
            data: Arc::new(json!({"marvinSessionId": session, "projectId": project,
                                  "tree": placed.tree})),
        });
    }

    // Read before this turn's own lines are written.
    let reset = chat.body.get("resetSdkSession").and_then(Value::as_bool) == Some(true);
    let resume = chat.trimmed("sessionId").or_else(|| {
        let known = !reset && chat.trimmed("marvinSessionId").is_some();
        known
            .then(|| engine.sdk_session(project, session))
            .flatten()
    });

    if let Err(why) = engine.append(project, session, &user_record(&chat.message)) {
        return error(500, format!("the message could not be recorded: {why}"));
    }
    let turn = engine.turns.register(NewTurn {
        turn: turn_id.clone(),
        session: session.to_string(),
        project: project.to_string(),
        kind: Kind::Human,
        by_supervisor: false,
    });

    let mut started = json!({
        "marvinSessionId": session,
        "projectId": project,
        "model": model,
        "advisorModel": chosen.advisor,
        "runtimeMode": runtime_mode,
        "personality": personality,
        "permissionStrategy": permission_strategy,
        "playwrightEnabled": playwright,
        "mode": mode,
        "thinkingMode": thinking_mode,
        "advisorThinkingMode": advisor_thinking,
        "sdkSessionFresh": resume.is_none(),
        "turnId": turn_id,
        "cwd": placed.cwd,
        "tree": placed.tree,
    });
    if let Some(held) = &held {
        started["postureHeld"] = held.clone();
        if let Some(source) = existing.as_ref().and_then(|m| m.get("postureSource")) {
            started["postureSource"] = source.clone();
        }
    }
    let started = Arc::new(started);
    // The caller's stream starts before the turn runs, so it misses nothing.
    let events = turn.subscribe();
    engine.turns.emit(&turn, "turn.started", started.clone());
    waits.done("records");
    if let Some(slow) = waits.slow(&turn_id) {
        telemetry::log(slow);
    }
    if engine
        .append(project, session, &started_record(&started))
        .is_err()
    {
        telemetry::log(json!({"kind": "turn.started.unrecorded", "turnId": turn_id}));
    }
    // This turn owns the queued copy, so no drain runs it too.
    if let Some(id) = &queued_id {
        engine.pending.claim(id);
    }

    let params = TurnParams {
        message: slash::expand_native(&chat.message).unwrap_or_else(|| chat.message.clone()),
        cwd: placed.cwd,
        work_dir: Some(chat.place.work_dir.clone()),
        session_context,
        session_tree: Some(placed.tree),
        model,
        advisor_model: chosen.advisor,
        permission_strategy,
        playwright_enabled: Some(playwright),
        mode: Some(mode),
        thinking_mode,
        advisor_thinking_mode: advisor_thinking,
        session_id: resume,
        append_system_prompt: system_prompt,
        personality,
        plan_context: chat.text("planContext").map(Into::into),
        queued_id,
        wakeup_depth: None,
    };
    tokio::spawn(engine.run_detached(turn, params));
    sse::turn(events)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_late_first_event_names_what_it_waited_for() {
        let mut waits = super::Waits::begin();
        waits.done("models");
        assert!(waits.slow("t").is_none());
        waits.began -= super::SLOW_START;
        let said = waits.slow("t").expect("a slow start");
        assert!(said["waited"]["models"].is_number());
        assert!(said["ms"].as_u64() >= Some(1000));
    }

    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    async fn with_git(script: &str) -> bool {
        let root = tempfile::tempdir().expect("a temporary folder");
        let git = root.path().join("git");
        std::fs::write(&git, format!("#!/bin/sh\n{script}\n")).expect("a file");
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).expect("a mode");
        let path = root.path().display().to_string();
        has_commit(&path, &path).await
    }

    #[tokio::test]
    async fn only_git_saying_so_puts_a_new_tab_in_the_shared_checkout() {
        assert!(with_git("exit 0").await);
        assert!(!with_git("exit 1").await);
        assert!(!with_git("echo 'fatal: not a git repository' >&2; exit 128").await);
        assert!(with_git("echo 'fatal: unsafe repository' >&2; exit 128").await);
        assert!(with_git("kill -TERM $$").await);
        assert!(has_commit("/nothing-here", "/").await);
        let asked = std::time::Instant::now();
        assert!(with_git("exec /bin/sleep 10").await);
        // The wait a new tab's first message can hit before its turn starts.
        assert!(asked.elapsed() >= std::time::Duration::from_secs(3));
    }
}
