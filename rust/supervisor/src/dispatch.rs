//! `supervisor-dispatch.ts`: one wake of the supervisor. Its options give it
//! the verbs and the read-only graph, and no tool that writes, runs a command
//! or starts an agent.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine as _;
use marvin_base::{js, json};
use marvin_claude::{
    CanUseTool, HookMatcher, Options, PermissionRequest, PermissionResult, Prompt, Query,
    SystemPrompt, can_use_tool, hook,
};
use marvin_graph::Graph;
use marvin_policy::fs_constants::secret_read_deny;
use marvin_sessions::meta;
use marvin_settings::Ctx;
use marvin_settings::{models, roles};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::Supervisor;
use crate::gate::{self, ToolDecision};
use crate::util::{str_of, triggers};
use crate::verbs::Verbs;
use crate::{facts, mcp, wake};

pub const PROVENANCE_REFUSALS_BEFORE_PAUSE: u32 = 3;
pub const ROTATE_AT_WINDOW_FRACTION: f64 = 0.225;
/// The most a session holds before a fresh one takes over, in tokens. A fixed
/// number, decided in the owner's name: every wake pays for all
/// of its session, so a window five times as large must not make a session
/// five times as dear. A small window still counts by its fraction.
pub const ROTATE_AT_TOKENS: u64 = 100_000;
pub const ROTATED_CONVERSATION_MESSAGES: usize = 20;
const OPEN_CARDS_SHOWN: usize = 20;
/// Characters a token stands for, counted low.
const CHARS_PER_TOKEN: u64 = 3;
const MAX_IMAGES_PER_WAKE: usize = 4;
/// What the SDK says when its program is stopped.
const ABORTED: &str = "Claude Code process aborted by user";

/// The program a wake runs.
pub struct Launch {
    pub executable: PathBuf,
    /// `buildSubprocessEnv`: the child's whole environment.
    pub env: BTreeMap<String, String>,
    pub graph: Arc<Graph>,
}

/// What the machine tells a wake: the program and the settings.
pub trait Host: Send + Sync {
    fn launch(&self) -> Result<Launch, String>;
    fn with_ctx(&self, read: &mut dyn FnMut(&Ctx));
}

/// Stops a wake: the program is ended and nothing more is done with it.
#[derive(Clone)]
pub struct Abort(Arc<watch::Sender<bool>>);

impl Default for Abort {
    fn default() -> Self {
        Self(Arc::new(watch::channel(false).0))
    }
}

impl Abort {
    pub fn abort(&self) {
        self.0.send_replace(true);
    }

    pub fn aborted(&self) -> bool {
        *self.0.borrow()
    }

    /// For what waits on it outside this crate.
    pub fn listen(&self) -> watch::Receiver<bool> {
        self.0.subscribe()
    }

    pub async fn wait(&self) {
        let mut seen = self.0.subscribe();
        // The sender lives as long as `self`.
        let _ = seen.wait_for(|stopped| *stopped).await;
    }
}

pub struct WakeResult {
    pub ok: bool,
    pub cost_usd: f64,
    pub session: Option<String>,
    pub error: Option<String>,
}

pub(crate) struct Role {
    pub(crate) model: Option<String>,
    pub(crate) effort: Value,
    window: f64,
}

pub(crate) fn role(host: &dyn Host) -> Role {
    let mut out = Role {
        model: None,
        effort: Value::Null,
        window: 200_000.0,
    };
    host.with_ctx(&mut |ctx| {
        let stored = roles::read_models(ctx);
        let mut catalogue = None;
        out.model = roles::resolve(ctx, "supervisor", &stored, &mut catalogue)
            .filter(|m| !m.is_empty() && m != "inherit")
            .map(|m| models::ensure_provider_model_id(&m, &[], models::active_provider(ctx)));
        out.effort = roles::resolve_effort(ctx, "supervisor", out.model.as_deref());
        let list = catalogue.unwrap_or_else(|| models::list_models_cached(ctx));
        out.window = models::context_window_for(&list, out.model.as_deref().unwrap_or_default());
    });
    out
}

fn effort_note(effort: &Value) -> String {
    if let Some(resolved) = effort["resolved"].as_str() {
        return format!(" · effort {resolved}");
    }
    match effort["choice"].as_str() {
        Some(choice) if effort["fellBack"] == true => {
            format!(" · effort default ({choice} not available on this model)")
        }
        _ => String::new(),
    }
}

struct Images {
    blocks: Vec<Value>,
    notes: serde_json::Map<String, Value>,
    bytes: usize,
}

fn images(s: &Supervisor, project: &str, items: &[Value]) -> Images {
    let mut out = Images {
        blocks: Vec::new(),
        notes: serde_json::Map::new(),
        bytes: 0,
    };
    for item in items {
        if item["trigger"] != "message" || !item["message"].is_object() {
            continue;
        }
        let id = item["message"]["id"].as_str().unwrap_or_default();
        let attached = s
            .get_user_message(project, id)
            .and_then(|m| m["attachments"].as_array().cloned())
            .unwrap_or_default();
        if attached.is_empty() {
            continue;
        }
        let (mut taken, mut left) = (0, 0);
        for one in &attached {
            let data = (out.blocks.len() < MAX_IMAGES_PER_WAKE)
                .then(|| s.attachment_path(project, one))
                .flatten()
                .and_then(|path| std::fs::read(path).ok());
            let Some(data) = data else {
                left += 1;
                continue;
            };
            out.blocks.push(json!({"type": "image", "source": {
                "type": "base64",
                "media_type": one["mediaType"],
                "data": base64::engine::general_purpose::STANDARD.encode(&data),
            }}));
            out.bytes += data.len();
            taken += 1;
        }
        out.notes
            .insert(id.into(), json!({"attached": taken, "omitted": left}));
    }
    out
}

fn context_of(usage: &Value) -> u64 {
    [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .filter_map(|k| usage[*k].as_u64())
    .sum()
}

/// What the gate of one wake needs.
struct Guard {
    supervisor: Arc<Supervisor>,
    project: String,
    work_dir: String,
    wake: String,
    mode: Value,
    data: PathBuf,
    refusals: AtomicU32,
    abort: Abort,
}

impl Guard {
    fn decide(&self, tool: &str, input: &Value, server: Option<(&str, &str)>) -> ToolDecision {
        let hidden = self.supervisor.hidden_trees(&self.project);
        if gate::reads_hidden(tool, input, &self.work_dir, &hidden) {
            return ToolDecision::Deny {
                reason: "the user set that tab to \"off\": its files are not yours to read".into(),
                provenance: false,
            };
        }
        gate::tool_decision(tool, input, &self.work_dir, &self.data, server)
    }

    /// A server posing as one of MARVIN's own; the third time the supervisor
    /// is paused and the wake ends.
    fn refused_for_provenance(&self, tool: &str, reason: &str) {
        let count = self.refusals.fetch_add(1, Ordering::SeqCst) + 1;
        self.supervisor.followups.ledger.append(
            &self.project,
            &json!({"kind": "verb", "verb": tool, "tab": null, "wakeId": self.wake,
                "mode": self.mode, "decision": "refuse",
                "reason": format!("provenance: {reason}")}),
        );
        if count == PROVENANCE_REFUSALS_BEFORE_PAUSE {
            self.supervisor.pause_for_fault(
                &self.project,
                &format!("marvin-supervise was refused for provenance {count} times in one wake"),
                "refusals",
            );
            self.abort.abort();
        }
    }

    fn can_use_tool(self: &Arc<Self>) -> CanUseTool {
        let guard = self.clone();
        can_use_tool(move |request: PermissionRequest| {
            let guard = guard.clone();
            async move {
                let input = request.input();
                let server = request.request.get("mcp_server").map(|s| {
                    (
                        s["name"].as_str().unwrap_or_default().to_string(),
                        s["source"].as_str().unwrap_or_default().to_string(),
                    )
                });
                let server = server.as_ref().map(|(n, s)| (n.as_str(), s.as_str()));
                Ok(match guard.decide(request.tool_name(), &input, server) {
                    ToolDecision::Allow => PermissionResult::Allow {
                        updated_input: Some(input),
                        updated_permissions: None,
                    },
                    ToolDecision::Deny { reason, provenance } => {
                        if provenance {
                            guard.refused_for_provenance(request.tool_name(), &reason);
                        }
                        PermissionResult::Deny {
                            message: reason,
                            interrupt: false,
                        }
                    }
                })
            }
        })
    }

    /// The second lock, before the program's own rules are asked.
    fn pre_tool_use(self: &Arc<Self>) -> HookMatcher {
        let guard = self.clone();
        HookMatcher {
            matcher: None,
            hooks: vec![hook(move |input: Value, _| {
                let guard = guard.clone();
                async move {
                    let name = input["tool_name"].as_str().unwrap_or_default();
                    if name.starts_with("mcp__") {
                        return Ok(json!({}));
                    }
                    let tool_input = match &input["tool_input"] {
                        v if v.is_object() || v.is_array() => v.clone(),
                        _ => json!({}),
                    };
                    Ok(checked(|| guard.decide(name, &tool_input, None)))
                }
            })],
            timeout: None,
            block_on_failure: true,
        }
    }
}

impl Guard {
    /// Keeps what files, searches and the web gave it (`own_words`).
    fn post_tool_use(self: &Arc<Self>) -> HookMatcher {
        let guard = self.clone();
        HookMatcher {
            matcher: None,
            hooks: vec![hook(move |input: Value, _| {
                let guard = guard.clone();
                async move {
                    let name = input["tool_name"].as_str().unwrap_or_default();
                    let others = matches!(name, "Read" | "Grep" | "Glob")
                        || name.starts_with("mcp__marvin-graph__")
                        || name == "mcp__marvin-supervise__look_up";
                    if others {
                        let project = &guard.project;
                        guard.supervisor.note_read(project, &input["tool_response"]);
                    }
                    Ok(json!({}))
                }
            })],
            timeout: None,
            block_on_failure: false,
        }
    }
}

/// The answer of the `PreToolUse` check. The program ignores a hook that
/// fails, so a fault here refuses.
pub(crate) fn checked(decide: impl FnOnce() -> ToolDecision) -> Value {
    let reason = match catch_unwind(AssertUnwindSafe(decide)) {
        Ok(ToolDecision::Allow) => return json!({}),
        Ok(ToolDecision::Deny { reason, .. }) => reason,
        Err(_) => "MARVIN's supervisor tool check failed (it panicked), so this call was not \
            run. This is a fault in MARVIN, not a refusal of what you asked for: do not work \
            around it, tell the user."
            .to_string(),
    };
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
}

/// The options of one wake.
#[allow(clippy::too_many_arguments)]
fn options(
    launch: Launch,
    work_dir: &str,
    state: &Value,
    role: &Role,
    resume: Option<String>,
    verbs: Arc<Verbs>,
    guard: &Arc<Guard>,
) -> Options {
    let mut env = launch.env;
    env.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into());
    let root = Path::new(work_dir).to_path_buf();
    // ADR-0127: the guard sees what a call names, not what a folder search
    // returns. With these the program leaves the files out, whatever glob,
    // type or output mode the call asks for.
    let mut deny = secret_read_deny();
    let hidden = guard.supervisor.hidden_trees(&guard.project);
    deny.extend(gate::hidden_deny(&hidden));
    let mut settings = marvin_claude::isolation();
    settings.insert("permissions".into(), serde_json::json!({ "deny": deny }));
    Options {
        executable: launch.executable,
        cwd: Some(root.clone()),
        env: Some(env),
        setting_sources: Some(Vec::new()),
        settings: Some(settings),
        // The packet quotes tabs and files: an `@path` in it must attach nothing.
        verbatim_prompts: true,
        model: role.model.clone(),
        effort: role.effort["resolved"].as_str().map(str::to_string),
        resume,
        disallowed_tools: gate::DISALLOWED_TOOLS.map(str::to_string).to_vec(),
        sdk_mcp_servers: vec![
            mcp::server(verbs),
            marvin_graph::graph_server(launch.graph, root.clone(), root),
        ],
        can_use_tool: Some(guard.can_use_tool()),
        hooks: vec![
            ("PreToolUse".into(), vec![guard.pre_tool_use()]),
            ("PostToolUse".into(), vec![guard.post_tool_use()]),
        ],
        system_prompt: SystemPrompt::Text(
            wake::system_prompt(state["personality"].as_str().unwrap_or_default()).to_string(),
        ),
        max_turns: state["caps"]["maxTurnsPerWake"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        include_partial_messages: false,
        ..Options::default()
    }
}

pub(crate) struct Ran {
    session: Option<String>,
    pub(crate) cost_usd: f64,
    input_tokens: u64,
    /// What the first call read: the packet, with nothing of the wake's own.
    first_tokens: u64,
    /// The last words of a turn that ended well.
    pub(crate) text: String,
    pub(crate) error: Option<String>,
}

/// An emergency stop does not leave the program the usual time to end.
const HURRIED_END: std::time::Duration = std::time::Duration::from_secs(3);

/// `abort` ends this wake; `halt` is the project's emergency stop.
pub(crate) async fn run(
    options: Options,
    prompt: String,
    blocks: Vec<Value>,
    abort: &Abort,
    halt: &Abort,
) -> Ran {
    let mut ran = Ran {
        session: None,
        cost_usd: 0.0,
        input_tokens: 0,
        first_tokens: 0,
        text: String::new(),
        error: None,
    };
    if abort.aborted() || halt.aborted() {
        ran.error = Some(ABORTED.into());
        return ran;
    }
    let images = !blocks.is_empty();
    let start = if images {
        Prompt::Stream
    } else {
        Prompt::Text(prompt.clone())
    };
    let mut query = match Query::start(options, start) {
        Ok(query) => query,
        Err(why) => {
            ran.error = Some(why.to_string());
            return ran;
        }
    };
    let handle = query.handle();
    if images {
        let mut content = vec![json!({"type": "text", "text": prompt})];
        content.extend(blocks);
        let message = json!({"type": "user",
            "message": {"role": "user", "content": content},
            "parent_tool_use_id": null});
        if let Err(why) = handle.send(message).await {
            ran.error = Some(why.to_string());
            handle.abort();
            return ran;
        }
    }
    let mut last_call = 0;
    loop {
        let next = tokio::select! {
            biased;
            () = halt.wait() => {
                handle.abort_now();
                let gone = async { while query.next().await.is_some() {} };
                let _ = tokio::time::timeout(HURRIED_END, gone).await;
                ran.error = Some(ABORTED.into());
                break;
            }
            () = abort.wait() => {
                handle.abort();
                // A stop may still come while the program takes its time.
                let (halt, handle) = (halt.clone(), handle.clone());
                tokio::spawn(async move {
                    let usual = std::time::Duration::from_secs(10);
                    if tokio::time::timeout(usual, halt.wait()).await.is_ok() {
                        handle.abort_now();
                    }
                });
                ran.error = Some(ABORTED.into());
                break;
            }
            next = query.next() => next,
        };
        let Some(next) = next else { break };
        let message = match next {
            Ok(message) => message.into_json(),
            Err(why) => {
                ran.error = Some(why.to_string());
                break;
            }
        };
        if let Some(session) = message["session_id"].as_str() {
            ran.session = Some(session.to_string());
        }
        if message["type"] == "assistant" && message["message"]["usage"].is_object() {
            let now = context_of(&message["message"]["usage"]);
            if now > 0 {
                last_call = now;
                if ran.first_tokens == 0 {
                    ran.first_tokens = now;
                }
            }
        }
        if message["type"] == "result" {
            if images {
                handle.end_input().await;
            }
            if let Some(cost) = message["total_cost_usd"].as_f64() {
                ran.cost_usd = cost;
            }
            ran.input_tokens = if last_call > 0 {
                last_call
            } else {
                context_of(&message["usage"])
            };
            let subtype = message["subtype"].as_str().unwrap_or_default();
            if !subtype.is_empty() && subtype != "success" {
                ran.error = Some(format!("supervisor turn ended: {subtype}"));
                break;
            }
            ran.text = str_of(&message, "result").to_string();
        }
    }
    handle.close();
    ran
}

impl Supervisor {
    /// The worktrees of open tabs the user set to "off"; all of them when the
    /// tabs cannot be read.
    fn hidden_trees(&self, project: &str) -> Vec<String> {
        let state = self.state(project);
        let Ok(metas) = meta::list_session_metas(&self.data, project) else {
            let root = self.work_dir(project).unwrap_or_default();
            return vec![format!("{root}/.marvin/worktrees")];
        };
        metas
            .iter()
            .filter(|m| !json::truthy(m.get("closedAt")))
            .filter(|m| {
                let id = m.get("marvinSessionId").and_then(Value::as_str);
                id.is_some_and(|id| !json::truthy(state["delegation"].get(id)))
            })
            .filter_map(|m| m.get("tree").filter(|t| t["mode"] == "worktree"))
            .map(|t| str_of(t, "path").to_string())
            .filter(|p| p.starts_with('/'))
            .collect()
    }

    /// `runSupervisorWake`: the packet, the turn, the spend and the ledger.
    pub async fn run_wake(
        self: &Arc<Self>,
        host: &dyn Host,
        items: &[Value],
        verbs: Arc<Verbs>,
        abort: &Abort,
    ) -> WakeResult {
        let project = verbs.cx.project.clone();
        let work_dir = verbs.cx.work_dir.clone();
        let wake_id = verbs.cx.wake_id.clone().unwrap_or_default();
        let state = self.state(&project);
        let today = self.now_iso()[..10].to_string();
        let role = role(host);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rotate_at = (role.window * ROTATE_AT_WINDOW_FRACTION + 0.5)
            .floor()
            .max(0.0) as u64;
        let rotate_at = rotate_at.min(ROTATE_AT_TOKENS);
        // A session whose first packet was large already is replaced only when
        // it has grown since, or it would be at every wake.
        let limit = rotate_at.max(self.session_base(&project) + rotate_at / 2);
        let last = state["lastInputTokens"].as_u64().unwrap_or(0);
        let had = state["sdkSessionId"].as_str().filter(|s| !s.is_empty());
        let day = state["sdkSessionStartedAt"]
            .as_str()
            .map(|at| js::slice_to(at, 10));
        let stale = had.is_some() && (last > limit || day.as_deref() != Some(today.as_str()));
        let fresh = had.is_none() || stale;
        let mode = state["mode"].clone();
        let ledger = &self.followups.ledger;
        if stale {
            ledger.append(
                &project,
                &json!({"kind": "rotation", "verb": "rotate", "tab": null, "wakeId": wake_id,
                "mode": mode,
                "reason": if last > limit {
                    format!("context {last} tokens > {limit}")
                } else {
                    "a new day".into()
                }}),
            );
        }
        let images = images(self, &project, items);
        let summary = match images.blocks.len() {
            0 => String::new(),
            n => format!(
                ", {n} image{} ({} KB)",
                if n == 1 { "" } else { "s" },
                (images.bytes + 512) / 1024
            ),
        };
        let mut start = json!({"kind": "wake", "verb": "start", "tab": null, "wakeId": wake_id,
        "mode": mode,
        "reason": format!(
            "{} item(s){summary}{}{}",
            items.len(),
            role.model.as_ref().map(|m| format!(" · {m}")).unwrap_or_default(),
            effort_note(&role.effort)
        )});
        start["triggers"] = triggers(items.iter().filter_map(|i| i["trigger"].as_str())).into();
        if let Some(model) = &role.model {
            start["model"] = model.as_str().into();
        }
        if let Some(effort) = role.effort["resolved"].as_str() {
            start["effort"] = effort.into();
        }
        ledger.append(&project, &start);
        if fresh {
            self.forget_read(&project);
        }
        let conversation = items.iter().any(|i| i["trigger"] == "message");
        let mut packet = json!({"items": items, "charter": state["charter"],
            "freshSession": fresh, "autonomy": state["autonomy"]});
        if fresh {
            packet["ledgerTail"] = Value::from(ledger.read(&project, Some(50), None));
        }
        if fresh && conversation {
            packet["conversation"] =
                Value::from(self.list_messages(&project, Some(ROTATED_CONVERSATION_MESSAGES)));
        }
        // The items about a message list them all.
        if fresh && !conversation {
            let mut open = self.open_inbox(&project);
            open.sort_by(|a, b| str_of(b, "createdAt").cmp(str_of(a, "createdAt")));
            let now = self.now_ms();
            let lines: Vec<String> = open
                .iter()
                .take(OPEN_CARDS_SHOWN)
                .flat_map(|card| {
                    let act = js::slice_to(str_of(&card["rawAct"], "summary"), 200);
                    let line = facts::waiting_for_user_lines(std::slice::from_ref(card), now);
                    line.into_iter().map(move |line| format!("{line} — {act}"))
                })
                .collect();
            packet["openCards"] = json!({
                "older": open.len().saturating_sub(OPEN_CARDS_SHOWN), "lines": lines});
        }
        let notes = self.notes_view(&project);
        if notes["notes"].as_array().is_some_and(|n| !n.is_empty()) || !notes["error"].is_null() {
            packet["notes"] = notes;
        }
        let templates = self.template_names(&project);
        if !templates.is_empty() {
            packet["templates"] = templates.into();
        }
        if let Some(mandates) = self.mandate_packet(&project) {
            packet["mandates"] = mandates;
        }
        if let Some(commands) = self.command_packet(&project) {
            packet["commands"] = commands;
        }
        if let Some(web) = self.web_packet(&project) {
            packet["web"] = web;
        }
        if !images.notes.is_empty() {
            packet["imageNotes"] = Value::Object(images.notes);
        }
        let room = usize::try_from(rotate_at / 2 * CHARS_PER_TOKEN).unwrap_or(usize::MAX);
        let prompt = wake::render(&wake::fit(packet, room));
        let guard = Arc::new(Guard {
            supervisor: self.clone(),
            project: project.clone(),
            work_dir: work_dir.clone(),
            wake: wake_id.clone(),
            mode: mode.clone(),
            data: self.data.0.join("supervisor"),
            refusals: AtomicU32::new(0),
            abort: abort.clone(),
        });
        let ran = match host.launch() {
            Ok(launch) => {
                let resume = (!fresh).then(|| had.map(str::to_string)).flatten();
                let options = options(launch, &work_dir, &state, &role, resume, verbs, &guard);
                run(options, prompt, images.blocks, abort, &self.halt(&project)).await
            }
            Err(why) => Ran {
                session: None,
                cost_usd: 0.0,
                input_tokens: 0,
                first_tokens: 0,
                text: String::new(),
                error: Some(why),
            },
        };
        let kind = if conversation {
            "conversation"
        } else {
            "watching"
        };
        // Claude reports what its session cost so far, not this wake.
        let before = state["sdkSessionCostUsd"].as_f64().filter(|_| !fresh);
        let own = if ran.cost_usd > 0.0 {
            marvin_sessions::cost::cumulative_delta(ran.cost_usd, before)
        } else {
            0.0
        };
        let cost = crate::util::number(own);
        let mut spent = json!({"addSpendUsd": own, "spendKind": kind});
        if ran.cost_usd > 0.0 && (ran.error.is_none() || !fresh) {
            spent["sdkSessionCostUsd"] = crate::util::number(ran.cost_usd);
        }
        if let Some(error) = ran.error {
            if let Err(why) = self.update_runtime(&project, &spent) {
                crate::util::warn(&format!("[supervisor] spend not saved: {why}"));
            }
            ledger.append(
                &project,
                &json!({"kind": "wake", "verb": "end", "tab": null, "wakeId": wake_id,
                    "mode": mode, "reason": format!("failed: {error}"), "costUsd": cost}),
            );
            return WakeResult {
                ok: false,
                cost_usd: own,
                session: ran.session,
                error: Some(error),
            };
        }
        let mut patch = spent;
        patch["lastInputTokens"] = if ran.input_tokens > 0 {
            ran.input_tokens
        } else {
            last
        }
        .into();
        let same = self.state(&project)["personality"] == state["personality"];
        if let Some(session) = ran.session.as_ref().filter(|_| same) {
            patch["sdkSessionId"] = session.as_str().into();
            if fresh {
                self.keep_session_base(&project, ran.first_tokens);
            }
        }
        if fresh {
            patch["sdkSessionStartedAt"] = self.now_iso().into();
        }
        if let Err(why) = self.update_runtime(&project, &patch) {
            crate::util::warn(&format!("[supervisor] the wake's state not saved: {why}"));
        }
        ledger.append(
            &project,
            &json!({"kind": "wake", "verb": "end", "tab": null, "wakeId": wake_id,
                "mode": mode, "reason": "done", "costUsd": cost}),
        );
        WakeResult {
            ok: true,
            cost_usd: own,
            session: ran.session,
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_that_panics_refuses_the_call() {
        let answer = checked(|| panic!("the gate broke"));
        let output = &answer["hookSpecificOutput"];
        assert_eq!(output["permissionDecision"], "deny");
        assert!(
            output["permissionDecisionReason"]
                .as_str()
                .is_some_and(|r| r.contains("it panicked"))
        );
        assert_eq!(checked(|| ToolDecision::Allow), json!({}));
    }
}
