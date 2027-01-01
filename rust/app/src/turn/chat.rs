//! `POST /api/chat`: one start at a time per tab, then the turn's stream.

use marvin_base::spawn::StartAsync as _;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{js, projects};
use marvin_files::reply::WENT_WRONG;
use marvin_files::session_cwd::{SessionCwd, validate_session_cwd};
use marvin_graph::Refresh;
use marvin_sessions::meta::{self, Meta, Seed};
use marvin_sessions::posture::{
    self, Actor, Patch, ack_revision, api_posture_hold, classify_posture_change, lookup_in,
};
use marvin_settings::{Ctx, models, slash};
use marvin_turns::answer::Hand;
use marvin_turns::engine::Engine;
use marvin_turns::orch::{TurnParams, started_record, user_record};
use marvin_turns::pending;
use marvin_turns::registry::{Kind, LiveTurn, NewTurn};
use marvin_turns::telemetry;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{TurnService, answer, around, sse, supervisor};
use crate::csrf;
use crate::user_key::hand;

fn error(status: u16, message: impl Into<String>) -> Response<Body> {
    answer(status, json!({"error": message.into()}))
}

struct Chat {
    body: Map<String, Value>,
    message: String,
    place: SessionCwd,
    session: String,
    project: String,
    /// From a program that is not the app, when the engine can tell.
    external: bool,
    /// What the engine tells the model beside the message, not in its words.
    note: Option<String>,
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
        return Err(refuse(400, "Open a project before you write.".into()));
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
                    "This folder holds MARVIN itself. Open another folder as the project.".into(),
                ))
            } else {
                Ok(place)
            }
        }
        Ok(Ok(Err(((status, why), raw)))) => {
            if Path::new(&raw).exists() {
                Err(refuse(if status == 409 { 409 } else { 400 }, why.into()))
            } else {
                Err(refuse(
                    400,
                    format!("This folder is not there any more: {raw}"),
                ))
            }
        }
        Ok(Err(why)) => Err(error(500, why.0)),
        Err(_) => Err(error(500, WENT_WRONG)),
    }
}

/// The folder was looked at before this message had the session. The tab may
/// have been taken back with its tree since: then the message opens it anew.
fn still_there(place: SessionCwd) -> SessionCwd {
    if place.worktree.is_none() || Path::new(&place.cwd).exists() {
        return place;
    }
    SessionCwd {
        cwd: place.work_dir.clone(),
        worktree: None,
        ..place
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
    // A tab can be left out as it opens. Raising it is not for a message to ask.
    if body
        .get("delegation")
        .is_some_and(|d| !d.is_null() && d != "off")
    {
        return error(
            400,
            "delegation may only be \"off\" here; it is raised through /api/supervisor",
        );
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
    refresh_graphs(&service, &place.work_dir);
    let session = trimmed(&body, "marvinSessionId").unwrap_or_else(|| Uuid::new_v4().to_string());
    let project =
        trimmed(&body, "projectId").unwrap_or_else(|| projects::slugify_work_dir(&place.work_dir));
    let data = DataDir(service.config.data_dir.clone());
    if !is_safe_project_dir(&project) || data.session_file(&project, &session).is_none() {
        return error(400, "invalid projectId or marvinSessionId");
    }
    // The session's history would go to another account: only the user says so.
    if body.get("allowAccountSwitch") == Some(&true.into())
        && let Err(why) = hand(&parts).own_if_keyed()
    {
        return error(403, why);
    }
    let chat = Chat {
        external: hand(&parts) == Hand::External,
        note: None,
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
        let mut chat = chat;
        chat.place = still_there(chat.place);
        start(&service, chat, waits).await
    })
    .await
    .unwrap_or_else(|_| error(500, "the turn could not be started"))
}

/// ADR-0041: both graphs of the open project, fire and forget.
fn refresh_graphs(service: &TurnService, work_dir: &str) {
    for graph in [
        Refresh::Code {
            work_dir: work_dir.into(),
        },
        Refresh::Knowledge {
            work_dir: work_dir.into(),
        },
    ] {
        service.graph.refresh(graph, "chat-turn");
    }
}

/// What the user's Continue says in a tab that stopped at the limit of
/// automatic turns. What the tab itself had written is not in it: this counts
/// as the user's own words.
const CONTINUE: &str = "Go on with the open work of this tab. If something was not started because of the limit of automatic turns, start it now if it is still needed. This is no answer to anything else that waits for me.";

/// `POST /api/sessions/continue`: the user's click on a tab that stopped at the
/// limit starts one turn there, as a message of the user's does (ADR-0130). The
/// tab keeps its tree and posture, and nothing that waits is approved.
pub async fn continue_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    // Never a tab, a model or a supervisor, which could undo the limit so.
    if let Err(why) = hand(&parts).own() {
        return answer(403, json!({"error": why, "code": "user-only"}));
    }
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&body) else {
        return error(400, "Invalid JSON body");
    };
    let (Some(project), Some(session), Some(since)) = (
        trimmed(&body, "projectId"),
        trimmed(&body, "marvinSessionId"),
        trimmed(&body, "since"),
    ) else {
        return error(400, "projectId, marvinSessionId and since are required");
    };
    let data = DataDir(service.config.data_dir.clone());
    if !is_safe_project_dir(&project) || data.session_file(&project, &session).is_none() {
        return error(400, "invalid projectId or marvinSessionId");
    }
    service.ensure_supervisor();
    if service.supervisor.is_supervisor_session(&session) {
        return refused_continue("not-paused", "The supervisor's session is not a tab.");
    }
    tokio::spawn(async move {
        let _one = service.engine.hold_session(&session).await;
        go_on(&service, project, session, &since).await
    })
    .await
    .unwrap_or_else(|_| error(500, "the turn could not be started"))
}

fn refused_continue(code: &str, why: &str) -> Response<Body> {
    answer(409, json!({"error": why, "code": code}))
}

/// Under the lock of the session, so that a second click finds the turn of the
/// first one, or its item gone.
async fn go_on(
    service: &TurnService,
    project: String,
    session: String,
    since: &str,
) -> Response<Body> {
    let engine = &service.engine;
    let meta = match meta::session_meta_to_start(&engine.data, &project, &session) {
        Ok(Some(meta)) => meta,
        Ok(None) => return error(404, projects::NO_CONVERSATION),
        Err(why) => return error(500, why.to_string()),
    };
    if meta.get("closedAt").is_some_and(|v| !v.is_null()) {
        return refused_continue(
            "tab-closed",
            "This tab is closed. Open it and write to it to go on.",
        );
    }
    if engine.turns.get(&session).is_some_and(|t| !t.ended()) {
        return refused_continue("already-running", "This tab is already running.");
    }
    let stopped = meta
        .get("attention")
        .filter(|a| a["kind"] == "chain-cap" && a["since"] == since);
    let Some(stopped) = stopped else {
        return refused_continue("not-paused", "This tab is not paused any more.");
    };
    let quoted = stopped.get("excerpt").and_then(Value::as_str).map(|what| {
        let what = Value::from(what);
        format!("The tab had stopped at the limit of automatic turns, and the user pressed Continue. The count starts again. What the engine noted then, with the tab's own words in it: {what}")
    });
    let work_dir = meta.get("workDir").and_then(Value::as_str);
    let place = match place(service, work_dir.map(Into::into)).await {
        Ok(place) => place,
        Err(refusal) => return refusal,
    };
    refresh_graphs(service, &place.work_dir);
    let mut body = Map::new();
    body.insert("marvinSessionId".into(), session.as_str().into());
    let chat = Chat {
        external: false,
        note: quoted,
        body,
        message: CONTINUE.into(),
        place,
        session: session.clone(),
        project,
    };
    let started = start(service, chat, Waits::begin()).await;
    if !started.status().is_success() {
        return started;
    }
    let turn = engine.turns.get(&session).map(|t| t.turn.clone());
    answer(202, json!({"ok": true, "turnId": turn}))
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
    let external = chat.external;
    // Written first, so that the model has nothing that the record lacks.
    let record = || {
        let record = user_record(message, external);
        engine.append(&chat.project, &chat.session, &record)?;
        // Before the turn has it: it may end at once and hand it back.
        if external {
            running.note_external(message);
        }
        Ok::<(), String>(())
    };
    let taken = match running.kind {
        Kind::Human => running.inject_after(message, record),
        Kind::Machine => Ok(false),
    };
    let turn = running.turn.clone();
    if let Err(why) = &taken {
        telemetry::log(json!({"kind": "turn.inject.unrecorded", "turnId": turn}));
        return Some(error(
            500,
            format!(
                "the message could not be written to the record of the session, so it was not sent: {why}"
            ),
        ));
    }
    if taken == Ok(true) {
        let mut data = json!({"message": message, "turnId": turn});
        if external {
            data["author"] = pending::EXTERNAL.into();
        }
        engine.turns.emit(running, "turn.user", Arc::new(data));
        return Some(answer(
            202,
            json!({"injected": true, "code": "injected-into-turn", "turnId": turn}),
        ));
    }
    // Kept first, so that the message survives whatever follows.
    let preempting = running.is_preemptible();
    let kept = engine.pending.enqueue_from(
        &chat.project,
        &chat.session,
        message,
        js::now_ms(),
        preempting,
        external,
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
    /// A closed tab goes on without the branch it had.
    fresh: bool,
}

/// What the model is told in the first turn of a closed tab that goes on in a
/// new worktree. Its conversation is about files that may not be there.
const FRESH_TREE: &str = "This tab was closed, and its branch is merged or gone. It goes on in a new worktree on a new branch, cut from the project's current state: what the tab changed before is here only where it was merged. Say so in the first line of your answer, and read a file again before you rely on what you know of it.";

fn worktree_failed(session: &str, reason: &str) -> Response<Body> {
    let hint = "Free some disk space and send again, or open a shared-checkout chat instead.";
    refused_tree(
        session,
        format!("worktree could not be created: {reason}"),
        reason,
        hint,
    )
}

/// A closed tab that could not be opened. Its record and branch are as they were.
fn not_reopened(session: &str, reason: &str) -> Response<Body> {
    let hint = "The tab stays closed and keeps its branch. Remove the cause and send again.";
    refused_tree(
        session,
        format!("the tab could not be reopened: {reason}"),
        reason,
        hint,
    )
}

fn refused_tree(session: &str, error: String, reason: &str, hint: &str) -> Response<Body> {
    telemetry::log(
        json!({"kind": "worktree.session.refused", "marvinSessionId": session,
                          "reason": js::slice_to(reason, 500)}),
    );
    answer(
        409,
        json!({
            "error": error,
            "code": "worktree-failed",
            "reason": reason,
            "hint": hint,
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
        fresh: false,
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
                        out.fresh = new.fresh;
                        (out.tree, out.cwd, out.setup) = (new.tree, new.cwd, new.setup);
                    }
                    Ok(None) if present => {}
                    Ok(None) => {
                        return Err(not_reopened(&chat.session, "its checkout is gone"));
                    }
                    Err(why) => return Err(not_reopened(&chat.session, &why)),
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

/// The model of a tab that chose none: the default, or the newest of the tier
/// that the advisor mode asks for.
pub fn default_model(ctx: &Ctx, list: &models::ModelList, tier: &str) -> String {
    let fallback = models::resolve_default_model(ctx);
    if tier == "opus" {
        return fallback;
    }
    let newest = models::latest_for_tier(ctx, list, tier).unwrap_or_else(|| fallback.clone());
    let provider = models::active_provider(ctx);
    let newest = models::ensure_provider_model_id(&newest, &list.models, provider);
    if newest.is_empty() { fallback } else { newest }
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
        let tier = if advisor_mode { "sonnet" } else { "opus" };
        let resolved_advisor = advisor_mode
            .then(|| models::latest_for_tier(ctx, &list, "opus"))
            .flatten()
            .map(|id| in_provider(&id));
        Models {
            executor: held
                .or(named)
                .unwrap_or_else(|| default_model(ctx, &list, tier)),
            advisor: advisor.or(resolved_advisor),
        }
    })
    .await
}

/// What a message makes its turn run with.
struct Posture {
    /// Set through the API and not yet seen by the client.
    held: Option<Value>,
    /// What the turn runs with: in Plan the advisor's, when there is one.
    model: String,
    /// The tab's own, which `model` is outside Plan.
    executor: String,
    advisor: Option<String>,
    personality: String,
    permission_strategy: String,
    playwright: bool,
    mode: String,
    thinking_mode: String,
    advisor_thinking: Option<String>,
}

/// `runtimeMode` names both models.
fn names_model(chat: &Chat, key: &str) -> bool {
    chat.body.contains_key(key) || chat.text("runtimeMode").is_some()
}

/// A field the message leaves out stays as the tab has it, and only a new
/// session takes the default. A model or the advisor's effort sent empty or as
/// null is unset: the default model, no advisor, the assistant's effort.
async fn posture_of(
    service: &TurnService,
    chat: &Chat,
    existing: Option<&Meta>,
) -> Option<Posture> {
    let revision = chat.body.get("postureRevision").and_then(Value::as_f64);
    let held = api_posture_hold(existing, revision);
    let stored = existing.and_then(|m| m.get("posture"));
    let held_text = |key: &str| {
        held.as_ref()
            .and_then(|h| h.get(key))
            .and_then(Value::as_str)
    };
    let stored_text = |key: &str| {
        let text = stored.and_then(|p| p.get(key)).and_then(Value::as_str);
        text.filter(|t| !t.is_empty())
    };
    let kept = |key: &str| stored_text(key).filter(|_| !chat.body.contains_key(key));
    let pick = |key: &str, default: &str| {
        held_text(key)
            .or_else(|| chat.text(key))
            .or_else(|| stored_text(key))
            .unwrap_or(default)
            .to_string()
    };
    let mode = pick("mode", "agent");
    let own = stored.and_then(posture::own_model);
    let held_model = held_text("model").or_else(|| own.filter(|_| !names_model(chat, "model")));
    let chosen = models(service, chat, held_model).await?;
    let advisor = chosen.advisor.or_else(|| {
        let stored = stored_text("advisorModel").filter(|_| !names_model(chat, "advisorModel"));
        stored.map(Into::into)
    });
    Some(Posture {
        model: match &advisor {
            Some(advisor) if mode == "plan" => advisor.clone(),
            _ => chosen.executor.clone(),
        },
        executor: chosen.executor,
        advisor,
        personality: pick("personality", "ultron"),
        permission_strategy: pick("permissionStrategy", "auto"),
        playwright: chat
            .body
            .get("playwrightEnabled")
            .and_then(Value::as_bool)
            .or_else(|| stored?.get("playwrightEnabled")?.as_bool())
            .unwrap_or(false),
        thinking_mode: pick("thinkingMode", "high"),
        advisor_thinking: chat
            .trimmed("advisorThinkingMode")
            .or_else(|| kept("advisorThinkingMode").map(Into::into)),
        mode,
        held,
    })
}

/// The answer to another program whose message would start a turn with a wider
/// posture than the tab has: the posture route's rule (ADR-0108).
async fn refuse_widening(service: &TurnService, chat: &Chat) -> Option<Response<Body>> {
    let data = &service.engine.data;
    let existing = match meta::session_meta_to_start(data, &chat.project, &chat.session) {
        Ok(existing) => existing,
        Err(why) => return Some(error(500, why.to_string())),
    };
    let existing = existing?;
    let stored = existing.get("posture").filter(|p| p.is_object())?;
    let Some(next) = posture_of(service, chat, Some(&existing)).await else {
        return Some(error(500, "the model could not be resolved"));
    };
    let changed = |key: &str, to: &str| {
        let same = stored.get(key).and_then(Value::as_str) == Some(to);
        (!same).then(|| to.to_string())
    };
    let playwright = stored["playwrightEnabled"] == true;
    let effort = next.advisor_thinking.as_deref();
    let same_effort = stored.get("advisorThinkingMode").and_then(Value::as_str) == effort;
    let other_model = match posture::own_model(stored) {
        Some(own) => own != next.executor,
        // Nobody knows it, so only one that is named is a change.
        None => names_model(chat, "model"),
    };
    let patch = Patch {
        model: other_model.then(|| next.executor.clone()),
        turn_model: next.advisor.clone().filter(|_| next.mode == "plan"),
        advisor_model: changed("advisorModel", next.advisor.as_deref().unwrap_or_default()),
        // One no longer set follows the assistant's.
        advisor_thinking_mode: (!same_effort)
            .then(|| effort.unwrap_or(&next.thinking_mode).to_string()),
        playwright_enabled: Some(next.playwright).filter(|on| *on != playwright),
        thinking_mode: changed("thinkingMode", &next.thinking_mode),
        permission_strategy: changed("permissionStrategy", &next.permission_strategy),
        mode: changed("mode", &next.mode),
    };
    let costs = service.engine.parts.around.model_costs().await;
    let lookup = lookup_in(costs.into_iter().collect());
    let changes = classify_posture_change(stored, &patch, &lookup);
    let what = posture::widening(&changes, Actor::External)?;
    Some(answer(
        403,
        json!({"error": posture::external_refusal(&what), "code": "posture-widening"}),
    ))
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
    let running = engine.turns.get(session).filter(|t| !t.ended());
    // Before a turn makes way. A turn that does not takes the message or makes
    // it wait, and either way its posture counts for nothing.
    if chat.external
        && running.as_ref().is_none_or(|t| t.is_preemptible())
        && let Some(refusal) = refuse_widening(service, &chat).await
    {
        return refusal;
    }
    if let Some(running) = running
        && let Some(response) = join_running(&engine, &chat, &running, &mut queued_id)
    {
        return response;
    }

    let revision = chat.body.get("postureRevision").and_then(Value::as_f64);
    let existing = match meta::session_meta_to_start(&engine.data, project, session) {
        Ok(existing) => existing,
        Err(why) => return error(500, why.to_string()),
    };
    let posture_ack = ack_revision(existing.as_ref(), revision);
    let runtime_mode = chat.text("runtimeMode").unwrap_or("opus").to_string();
    let Some(Posture {
        held,
        model,
        executor,
        advisor,
        personality,
        permission_strategy,
        playwright,
        mode,
        thinking_mode,
        advisor_thinking,
    }) = posture_of(service, &chat, existing.as_ref()).await
    else {
        return error(500, "the model could not be resolved");
    };
    waits.done("models");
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
    let mut session_context = engine.session_context_of(
        &placed.tree,
        &chat.place.work_dir,
        placed
            .setup
            .as_ref()
            .or_else(|| existing.as_ref().and_then(|m| m.get("setup"))),
    );
    if placed.fresh {
        let where_it_is = session_context.unwrap_or_default();
        session_context = Some(format!("{FRESH_TREE} {where_it_is}"));
    }
    if let Some(note) = &chat.note {
        let before = session_context
            .map(|c| format!("{c}\n\n"))
            .unwrap_or_default();
        session_context = Some(format!("{before}{note}"));
    }
    // The making of a tree takes long enough for a stop to arrive.
    if engine.stopping() {
        return stopping();
    }

    let mut posture = json!({
        "model": model,
        "executorModel": executor,
        "advisorModel": advisor,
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
    // The default for new tabs is there before the tab is. One with a transcript
    // and no record is older than the records, not new.
    let old = || {
        let file = engine.data.session_file(project, session);
        file.is_some_and(|f| f.exists())
    };
    if existing.is_none() && !old() {
        let left_out = chat.text("delegation") == Some("off");
        service.supervisor.note_new_tab(project, session, left_out);
    }
    if let Err(why) =
        meta::upsert_session_meta(&engine.data, project, session, seed, &patch, js::now_ms())
    {
        return error(500, why.to_string());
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

    if let Err(why) = engine.append(project, session, &user_record(&chat.message, chat.external)) {
        return error(500, format!("the message could not be recorded: {why}"));
    }
    // Only the user's own message ends the supervisor's touch.
    let touched = chat
        .external
        .then(|| engine.last_touch(project, session))
        .flatten();
    let turn = engine.turns.register(NewTurn {
        turn: turn_id.clone(),
        session: session.to_string(),
        project: project.to_string(),
        kind: Kind::Human,
        by_supervisor: false,
        external: chat.external,
    });
    if let Some(by) = touched {
        engine.mark_turn_touched(project, session, &turn_id, by);
    }
    if chat.body.get("allowAccountSwitch") == Some(&true.into()) {
        turn.allow_account_switch();
    }

    let mut started = json!({
        "marvinSessionId": session,
        "projectId": project,
        "model": model,
        "advisorModel": advisor,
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
        advisor_model: advisor,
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
