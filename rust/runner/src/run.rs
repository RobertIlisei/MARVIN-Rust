//! `runAgent`: one turn, from its set-up to its result.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use marvin_claude::{ClaudeCode, Handle, McpServer, Prompt, Query};
use marvin_graph::Graph;
use marvin_notes::reminder_dedupe::{confirm_reminders, forget_reminders, reminder_for_turn};
use marvin_policy::gate::is_unknown_tool;
use marvin_policy::policy::PLAYWRIGHT_SERVER_KEY;
use marvin_sessions::attention::ChainCapRefusal;
use marvin_sessions::cost;
use marvin_settings::auth::{self, Secret};
use marvin_settings::{Ctx, honeycomb, models, plugin_loader, roles, skills, slash};
use marvin_turns::effort;
use marvin_turns::engine::Engine;
use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};
use marvin_turns::reaper;
use marvin_turns::telemetry;
use marvin_turns::turn_end::{Limits, TurnEnd};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::friendly::{JUST_UPDATED, claude_needed};
use crate::gate::{Facts, Gate, Tree};
use crate::parts::{After, Closing, Extras, Hooks, Snapshots, StandIn, TurnRules, TurnStart};
use crate::prompt::{Reminders, turn_prompt};
use crate::{baseline, friendly, hooks, options, orient, sandbox, tabs};

/// The process as the settings crate reads it. The call may block.
pub trait Surroundings: Send + Sync {
    fn with(&self, work: &mut dyn FnMut(&Ctx<'_>));
}

pub struct Parts {
    pub hooks: Arc<dyn Hooks>,
    pub snapshots: Arc<dyn Snapshots>,
    pub after: Arc<dyn After>,
    pub extras: Arc<dyn Extras>,
}

impl Default for Parts {
    fn default() -> Self {
        let stand_in = Arc::new(StandIn::default());
        Self {
            hooks: stand_in.clone(),
            snapshots: stand_in.clone(),
            after: stand_in.clone(),
            extras: stand_in,
        }
    }
}

pub struct AgentRunner {
    /// The engine the runner is part of, set once it exists.
    pub engine: OnceLock<Weak<Engine>>,
    pub claude: Arc<ClaudeCode>,
    /// The folder of the `node` the original would run on.
    pub node_dir: Option<String>,
    /// The port this engine serves on; the OpenRouter proxy is on it.
    pub port: u16,
    pub surroundings: Arc<dyn Surroundings>,
    pub graph: Arc<Graph>,
    pub parts: Parts,
    /// The tokens of the turns that are running.
    passes: Mutex<Vec<Secret>>,
    /// Staged plugin copies a turn was given, which are never removed.
    staged: Mutex<HashSet<PathBuf>>,
    /// The account signals of each SDK session.
    accounts: Arc<Mutex<HashMap<String, Map<String, Value>>>>,
    /// The tools no list of the gate names that were told, by program version.
    told_tools: Mutex<HashSet<(String, String)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Pass<'a> {
    runner: &'a AgentRunner,
    token: Secret,
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        lock(&self.runner.passes).retain(|t| t.expose() != self.token.expose());
    }
}

/// A turn's graph calls, live while it runs and added to the tab's at its end.
struct Counted {
    after: Arc<dyn After>,
    rules: Arc<dyn TurnRules>,
    project: String,
    session: String,
}

impl Counted {
    fn start(after: &Arc<dyn After>, input: &RunInput, rules: &Arc<dyn TurnRules>) -> Option<Self> {
        let (project, session) = (input.project_id.clone(), input.marvin_session_id.clone());
        if project.is_empty() || session.is_empty() {
            return None;
        }
        let live = rules.clone();
        after.count_live(&project, &session, Box::new(move || live.graph_counts()));
        Some(Self {
            after: after.clone(),
            rules: rules.clone(),
            project,
            session,
        })
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.after
            .fold_turn(&self.project, &self.session, self.rules.graph_counts());
    }
}

/// The browser server the policy's list of its tools is written for. A newer
/// one is taken on purpose, after a look at what its tools do.
const PLAYWRIGHT_MCP: &str = "@playwright/mcp@0.0.88";

const HOOKS_OFF: &str = "Your Claude Code settings have a PermissionRequest hook. It would answer \
    permission questions in place of MARVIN's cards, so all hooks of your settings are off in this \
    tab. Take that hook out of settings.json to have the others back.";

/// What the set-up reads, gathered in one blocking step.
struct Setup {
    env: std::collections::BTreeMap<String, String>,
    settings: Map<String, Value>,
    sandbox: Option<Map<String, Value>>,
    agents: Map<String, Value>,
    mcp_servers: Map<String, Value>,
    plugins: Vec<PathBuf>,
    /// Both under the names that the provider has for them.
    model: String,
    advisor_model: String,
    /// `(mode, provider)` at the turn's start.
    auth: (String, Option<String>),
    data_dir: PathBuf,
    /// The hooks of the user's settings are off for this turn.
    hooks_off: bool,
    /// Of the plugins the project switched on: `(name, reason)`.
    left_out: Vec<(String, String)>,
}

struct Request {
    /// The folder whose `claude` is the one that runs the turn.
    claude_dir: PathBuf,
    node_dir: Option<String>,
    port: u16,
    proxy_token: Secret,
    work_dir: String,
    cwd: String,
    session: String,
    model: String,
    advisor_model: Option<String>,
    advisor_effort: String,
    tree_env: Vec<(String, String)>,
    skill_session: Vec<String>,
    linked: Vec<String>,
    core_skills: Option<PathBuf>,
    playwright: bool,
}

/// What a program this engine starts inherits, before the login is added.
pub fn program_env(ctx: &Ctx<'_>, port: u16) -> HashMap<String, String> {
    let mut inherited: HashMap<String, String> = ctx.env.clone();
    // What starts this engine is not for the programs of a turn.
    inherited.retain(|name, _| !name.starts_with("MARVIN_RUST_"));
    // Loading the SDK sets this on the original's process, so its programs
    // inherit it.
    inherited.insert("NoDefaultCurrentDirectoryInExePath".into(), "1".into());
    // The programs of a turn reach this engine, not the one on the default port.
    inherited.insert("PORT".into(), port.to_string());
    if !inherited.contains_key("MARVIN_DATA_DIR") && ctx.data_dir != ctx.home.join(".marvin") {
        inherited.insert("MARVIN_DATA_DIR".into(), ctx.data_dir.display().to_string());
    }
    inherited
}

/// Says what the user can do: the status line's text does not say that the key
/// they can see in their shell is left alone on purpose.
const CLI_CHOSEN_WITH_NO_LOGIN: &str = "Nothing was sent. 'Claude CLI' is chosen in Settings → \
    Authentication, but no Claude login was found. Run `claude auth login` in a terminal, then send \
    your message again. (ANTHROPIC_API_KEY is set, but MARVIN does not use it while 'Claude CLI' is \
    chosen; to pay with a key instead, choose 'Anthropic API key' there and enter it.)";

/// What the user is told of plugins that are switched on and not loaded.
fn left_out(skipped: &[(String, String)]) -> Option<String> {
    let all: Vec<String> = skipped
        .iter()
        .map(|(name, why)| format!("{name} ({why})"))
        .collect();
    let told = format!(
        "Switched on for this project and not loaded: {}.",
        all.join("; ")
    );
    // The names are the project's words.
    (!all.is_empty()).then(|| marvin_base::js::slice_to(&told, 2000).to_string())
}

fn set_up(
    ctx: &Ctx<'_>,
    request: &Request,
    staged: &mut HashSet<PathBuf>,
) -> Result<Setup, String> {
    if auth::host_login_blocked(ctx) && auth::anthropic_auth(ctx).mode == "none" {
        return Err(auth::HOST_LOGIN_BLOCKED_ERROR.into());
    }
    // The CLI's login was chosen and none is found: the program would take a key
    // from the environment without a word.
    let status = auth::anthropic_auth(ctx);
    let chose_cli = auth::read_config(ctx).is_some_and(|c| c.mode == "cli");
    let stray_key = ctx
        .var("ANTHROPIC_API_KEY")
        .is_some_and(|k| !k.trim().is_empty());
    if chose_cli && status.mode == "none" && stray_key {
        return Err(CLI_CHOSEN_WITH_NO_LOGIN.into());
    }
    let inherited = program_env(ctx, request.port);
    // The project's own variables are for the turn's programs only. What MARVIN
    // computes reads the engine's environment.
    let ctx = Ctx {
        env: &inherited,
        ..*ctx
    };
    let list = models::list_models_cached(&ctx);
    let model = models::named_in_provider(&ctx, &request.model, &list)?;
    let advisor = match &request.advisor_model {
        Some(named) => models::named_in_provider(&ctx, named, &list)?,
        None => {
            let newest = models::latest_for_tier(&ctx, &list, "opus")
                .unwrap_or_else(|| models::resolve_default_model(&ctx));
            let provider = models::active_provider(&ctx);
            models::ensure_provider_model_id(&newest, &list.models, provider)
        }
    };
    let chosen = roles::read_models(&ctx);
    let mut catalogue = None;
    let mut role = |name: &str| roles::resolve(&ctx, name, &chosen, &mut catalogue);
    let extractor = role("graphExtractor");
    let scout = role("scout");
    let background = role("backgroundModel");
    let server_advisor = role("serverAdvisor");
    let (role_env, role_settings) =
        roles::turn_overrides(background.as_deref(), server_advisor.as_deref());
    let object = |v: Value| match v {
        Value::Object(map) => map,
        _ => Map::new(),
    };

    let work_dir = Path::new(&request.work_dir);
    let sandbox_scope = sandbox::Scope {
        cwd: request.cwd.clone(),
        work_dir: request.work_dir.clone(),
        data_dir: ctx.data_dir.display().to_string(),
        home: ctx.home.display().to_string(),
        tmp_dir: inherited
            .get("TMPDIR")
            .filter(|t| !t.is_empty())
            .map_or_else(|| "/tmp".into(), |t| t.trim_end_matches('/').to_string()),
        session: Some(request.session.clone()).filter(|s| !s.is_empty()),
        linked: request.linked.clone(),
        skills: request
            .core_skills
            .as_ref()
            .map(|d| d.display().to_string()),
    };
    let sandbox = sandbox::turn(&sandbox_scope);
    let marker = reaper::marker(&marvin_base::paths::DataDir(ctx.data_dir.to_path_buf()));
    let auth_env = auth::subprocess_env(
        &ctx,
        &[],
        (reaper::ENGINE_CHILD_ENV, &marker),
        &request.proxy_token,
    )
    .map_err(String::from)?;
    let (telemetry_env, _) = honeycomb::telemetry_env(&ctx, Some(work_dir), &inherited);
    let status = auth::anthropic_auth(&ctx);
    let config = auth::read_config(&ctx);

    let claude_dir = request.claude_dir.display().to_string();
    let home = ctx.home.display().to_string();
    let path = options::tool_path(
        Some(&claude_dir),
        request.node_dir.as_deref(),
        &home,
        inherited.get("PATH").map_or("", String::as_str),
    );
    let env = options::turn_env(options::EnvParts {
        inherited: inherited.clone(),
        tree: request.tree_env.clone(),
        auth: auth_env,
        telemetry: telemetry_env
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.expose().to_string()))
            .collect(),
        work_dir: request.work_dir.clone(),
        session: request.session.clone(),
        path: path.clone(),
        roles: object(role_env),
        sandbox: sandbox.as_ref().map(|s| s.env),
    });

    let enabled = plugin_loader::load_enabled(&ctx, &request.work_dir, staged).unwrap_or_default();
    let mut mcp_servers = Map::new();
    if request.playwright {
        let mut browser = inherited.clone();
        browser.insert("PATH".into(), path);
        let browser: Map<String, Value> = browser.into_iter().map(|(k, v)| (k, v.into())).collect();
        mcp_servers.insert(
            PLAYWRIGHT_SERVER_KEY.into(),
            json!({"type": "stdio", "command": "npx", "args": [PLAYWRIGHT_MCP], "env": browser}),
        );
    }
    mcp_servers.extend(enabled.mcp_servers);

    let mut settings = options::settings(
        plugin_loader::user_plugins_off(&ctx, None),
        options::auto_compact_window(
            inherited
                .get("MARVIN_AUTO_COMPACT_WINDOW")
                .map(String::as_str),
        ),
        skills::overrides_for(&ctx, work_dir, &request.skill_session),
        object(role_settings),
        sandbox.as_ref().map(|s| s.deny_rules.clone()),
    );
    // The flag layer can only switch off all hooks of the settings, not one
    // event. MARVIN's own hooks are not among them.
    let hooks_off = plugin_loader::answers_permissions(&ctx);
    if hooks_off {
        settings.insert("disableAllHooks".into(), true.into());
    }
    let agents = options::agents(
        scout.as_deref(),
        &advisor,
        &request.advisor_effort_for(&advisor),
        extractor.as_deref(),
        &mcp_servers,
    )
    .ok_or("the agent definitions cannot be read")?;
    Ok(Setup {
        env,
        settings,
        sandbox: sandbox.map(|s| s.sdk),
        agents,
        mcp_servers,
        plugins: enabled.plugins,
        model,
        advisor_model: advisor,
        auth: (
            status.mode.to_string(),
            config.map(|c| c.provider.to_string()),
        ),
        data_dir: ctx.data_dir.to_path_buf(),
        hooks_off,
        left_out: enabled.skipped,
    })
}

impl Request {
    fn advisor_effort_for(&self, model: &str) -> String {
        effort::resolve(Some(&self.advisor_effort), model).to_string()
    }
}

fn user_message(text: &str) -> Value {
    json!({
        "type": "user",
        "message": {"role": "user", "content": text},
        "parent_tool_use_id": null,
    })
}

/// What the runner reads off the events as they pass.
#[derive(Default)]
struct Seen {
    result: RunResult,
    result_error: Option<String>,
    /// The program reports a model the account lacks in an assistant message
    /// and ends with a result that is not an error.
    model_refused: Option<String>,
    closing: Closing,
    api_key_source: Option<String>,
}

fn take_result(seen: &mut Seen, event: &Value) {
    let out = &mut seen.result;
    out.session_id = event["session_id"].as_str().map(Into::into);
    out.duration_ms = event.get("duration_ms").cloned();
    if let Some(cost) = event.get("total_cost_usd").filter(|v| v.is_number()) {
        out.cost_usd = Some(cost.clone());
    }
    if let Some(usage) = event.get("usage").and_then(Value::as_object) {
        let mut kept = Map::new();
        for key in [
            "input_tokens",
            "output_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ] {
            if let Some(v) = usage.get(key).filter(|v| v.is_number()) {
                kept.insert(key.into(), v.clone());
            }
        }
        if let Some(v) = usage
            .get("cache_creation")
            .filter(|v| v.is_object() || v.is_array())
        {
            kept.insert("cache_creation".into(), v.clone());
        }
        out.token_usage = Some(kept.into());
    }
    if let Some(usage) = event
        .get("modelUsage")
        .filter(|v| v.is_object() || v.is_array())
    {
        out.model_usage = Some(usage.clone());
    }
    if let Some(denials) = event["permission_denials"].as_array() {
        out.permission_denials = Some(denials.len() as u64);
    }
    let subtype = event["subtype"].as_str().unwrap_or_default();
    let failed = matches!(subtype, "error_during_execution" | "error_max_turns");
    if failed {
        let detail = event["result"].as_str().filter(|s| !s.is_empty());
        seen.result_error = Some(detail.unwrap_or(subtype).to_string());
    }
}

fn model_refused(event: &Value, model: &str) -> Option<String> {
    let parent = event["parent_tool_use_id"].as_str().unwrap_or_default();
    (event["error"] == "model_not_found" && parent.is_empty()).then(|| {
        format!(
            "The model {model} is not available to this sign-in. Pick another model for this tab, then send the message again."
        )
    })
}

fn take_assistant(closing: &mut Closing, cwd: &str, event: &Value) {
    let Some(content) = event["message"]["content"].as_array() else {
        return;
    };
    let mut texts: Vec<&str> = Vec::new();
    for block in content {
        if block["type"] == "text"
            && let Some(text) = block["text"].as_str()
        {
            texts.push(text);
        }
        let (Some("tool_use"), Some(name)) = (block["type"].as_str(), block["name"].as_str())
        else {
            continue;
        };
        closing.armed_wakeup |= name.contains("schedule_wakeup");
        closing.armed_job |= name.contains("run_background_job");
        let input = &block["input"];
        if name == "TodoWrite"
            && let Some(todos) = input.get("todos")
        {
            closing.todos = Some(todos.clone());
        }
        closing.asked_user_question |= name == "AskUserQuestion";
        if matches!(name, "Edit" | "Write" | "NotebookEdit")
            && let Some(path) = input
                .get("file_path")
                .filter(|v| !v.is_null())
                .or_else(|| input.get("notebook_path"))
                .and_then(Value::as_str)
        {
            let full = if path.starts_with('/') {
                path.to_string()
            } else {
                Path::new(cwd).join(path).display().to_string()
            };
            let adr = (path.contains("docs/adr/") || path.contains("docs/decisions/"))
                && path.ends_with(".md");
            if adr && !closing.edited_adrs.contains(&full) {
                closing.edited_adrs.push(full.clone());
            }
            if !closing.edited_paths.contains(&full) {
                closing.edited_paths.push(full);
            }
        }
    }
    if !texts.is_empty() {
        closing.final_text = texts.join("\n");
    }
}

/// The turn's live side: what the events set off.
struct Live<'a> {
    runner: &'a AgentRunner,
    engine: &'a Arc<Engine>,
    input: &'a RunInput,
    work_dir: &'a str,
    host: &'a Arc<dyn TurnHost>,
    rules: &'a Arc<dyn TurnRules>,
    handle: Handle,
    started_at: String,
    account: Option<tokio::task::JoinHandle<Map<String, Value>>>,
    measured: bool,
    captured_commands: bool,
    /// Set while the hooks of the settings are off: a program that leaves out
    /// MARVIN's own too would leave the gate out with them.
    watched: Option<&'a Gate>,
}

impl Live<'_> {
    fn reminder_key(&self) -> &str {
        if self.input.marvin_session_id.is_empty() {
            &self.input.turn_id
        } else {
            &self.input.marvin_session_id
        }
    }

    async fn event(&mut self, seen: &mut Seen, end: &mut TurnEnd, mut event: Value) {
        let kind = event["type"].as_str().unwrap_or_default().to_string();
        let subtype = event["subtype"].as_str().unwrap_or_default().to_string();
        if kind == "result"
            && let Some(map) = event.as_object_mut()
        {
            map.insert("marvin_started_at".into(), self.started_at.clone().into());
            map.insert("marvin_ended_at".into(), marvin_base::js::now_iso().into());
        }
        self.host.event(event.clone());
        if kind == "system" && subtype == "compact_boundary" {
            self.rules.compacted();
            forget_reminders(self.reminder_key());
        }
        end.on_event(&event, Instant::now());
        if let Some(info) = cost::rate_limit_payload(&event) {
            let _ = self.engine.cost.record_claude_rate_limit(
                &self.engine.data,
                info,
                marvin_base::js::now_ms(),
            );
        }
        self.subagents(&event).await;
        match kind.as_str() {
            "assistant" => {
                take_assistant(&mut seen.closing, &self.input.cwd, &event);
                if let Some(refused) = model_refused(&event, &self.input.model) {
                    seen.model_refused = Some(refused);
                }
            }
            "system" if subtype == "init" => self.init(seen, &event),
            "user" if event["isReplay"] != true => {
                let blocks = event["message"]["content"].as_array();
                let ran = blocks
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "tool_result" && b["is_error"] != true);
                for id in ran.filter_map(|b| b["tool_use_id"].as_str()) {
                    if let Some(gate) = self.watched.filter(|g| !g.passed(id)) {
                        hooks::ran_ungated(gate, "A tool", id);
                    }
                }
            }
            "result" => {
                take_result(seen, &event);
                // A failed result is the last one too: the program waits for
                // more input after it, and would hold the turn for ever.
                end.on_result(&event, Instant::now());
            }
            _ => {}
        }
    }

    async fn subagents(&self, event: &Value) {
        let snapshots = &self.runner.parts.snapshots;
        if let Some(started) = marvin_turns::subagents::task_started(event) {
            let known = snapshots.worktrees(self.work_dir);
            let binding = self.engine.subagents.bind(
                &self.input.turn_id,
                started.task_id,
                started.subagent_type.unwrap_or_default(),
                started.prompt,
                &known,
            );
            if let Some(call) = started.tool_use_id {
                self.engine.subagents.started(call, started.task_id);
            }
            if let Some(worktree) = &binding.worktree {
                snapshots.bind_task(self.work_dir, worktree, started.task_id);
            }
            let prompt = started.prompt.unwrap_or_default();
            telemetry::log(json!({
                "kind": "subagent.registered",
                "turnId": self.input.turn_id,
                "taskId": started.task_id,
                "subagentType": binding.subagent_type,
                "worktree": binding.worktree,
                "knownWorktrees": known.len(),
                "promptHasPath": known.iter().any(|w| prompt.contains(w.as_str())),
                "at": marvin_base::js::now_iso(),
            }));
        }
        if event["type"] == "system"
            && event["subtype"] == "task_notification"
            && let Some(task) = event["task_id"].as_str()
            && let Some(record) = snapshots.finished(self.work_dir, task).await
        {
            self.host.worktree_finished(record);
        }
    }

    /// A tool that a new version of the program brings raises a card in every
    /// mode, so it is told before a tab waits on one.
    fn tell_unknown_tools(&self, event: &Value) {
        let version = event["claude_code_version"].as_str().unwrap_or("unknown");
        let offered = event["tools"].as_array().into_iter().flatten();
        for tool in offered.filter_map(Value::as_str) {
            let key = (tool.to_string(), version.to_string());
            if !is_unknown_tool(tool) || !lock(&self.runner.told_tools).insert(key) {
                continue;
            }
            telemetry::log(
                json!({"kind": "program.unknown_tool", "tool": tool, "version": version,
                                  "turnId": self.input.turn_id}),
            );
            telemetry::warn(&format!(
                "[marvin] Claude {version} offers the tool {tool}, which MARVIN does not know. Each call of it asks the user."
            ));
        }
    }

    /// The account signals, the slash commands and the fixed load, asked once
    /// the program's session is up.
    fn init(&mut self, seen: &mut Seen, event: &Value) {
        self.rules.loaded(event);
        self.tell_unknown_tools(event);
        let session = event["session_id"].as_str().unwrap_or_default().to_string();
        seen.result.session_id = Some(session.clone()).filter(|s| !s.is_empty());
        confirm_reminders(
            self.reminder_key(),
            self.input.session_id.as_deref(),
            &session,
        );
        if let Some(source) = event["apiKeySource"].as_str() {
            seen.api_key_source = Some(source.into());
        }
        let project = self.input.project_id.clone();
        if self.account.is_none() {
            let cached = lock(&self.runner.accounts).get(&session).cloned();
            let (handle, engine, accounts) = (
                self.handle.clone(),
                self.engine.clone(),
                self.runner.accounts.clone(),
            );
            let project = project.clone();
            self.account = Some(tokio::spawn(async move {
                if let Some(cached) = cached {
                    return cached;
                }
                let Ok(info) = handle.account_info().await else {
                    return Map::new();
                };
                let signals = cost::account_signals(&info);
                if !session.is_empty() {
                    lock(&accounts).insert(session, signals.clone());
                }
                if !project.is_empty() {
                    let _ = engine.cost.record_account_info(
                        &engine.data,
                        &project,
                        &info,
                        marvin_base::js::now_ms(),
                    );
                }
                signals
            }));
        }
        if let Some(errors) = event["plugin_errors"].as_array().filter(|e| !e.is_empty()) {
            telemetry::log(json!({
                "kind": "plugin.load_error",
                "turnId": self.input.turn_id,
                "errors": errors,
                "at": marvin_base::js::now_iso(),
            }));
        }
        if !self.measured {
            self.measured = true;
            let (handle, host, turn) = (
                self.handle.clone(),
                self.host.clone(),
                self.input.turn_id.clone(),
            );
            let full = std::env::var("MARVIN_CONTEXT_DETAIL").is_ok_and(|v| v == "full");
            tokio::spawn(async move {
                let detail = if full { "full" } else { "summary" };
                let Ok(usage) = handle.context_usage(detail).await else {
                    return;
                };
                let Some(Value::Object(measured)) = baseline::of(&usage) else {
                    return;
                };
                let at = marvin_base::js::now_iso();
                let mut line =
                    json!({"kind": "runagent.context_baseline", "turnId": turn, "detail": detail});
                let mut shown =
                    json!({"type": "system", "subtype": baseline::SUBTYPE, "turnId": turn});
                for (key, value) in measured {
                    line[&key] = value.clone();
                    shown[&key] = value;
                }
                line["at"] = at.clone().into();
                shown["at"] = at.into();
                telemetry::log(line);
                host.event(shown);
            });
        }
        if !self.captured_commands && !project.is_empty() {
            self.captured_commands = true;
            let (handle, surroundings) = (self.handle.clone(), self.runner.surroundings.clone());
            tokio::spawn(async move {
                let Ok(commands) = handle.supported_commands().await else {
                    return;
                };
                let _ = tokio::task::spawn_blocking(move || {
                    surroundings.with(&mut |ctx| {
                        slash::save(ctx, &project, &commands, &marvin_base::js::now_iso());
                    });
                })
                .await;
            });
        }
    }
}

impl AgentRunner {
    pub fn new(
        claude: Arc<ClaudeCode>,
        node_dir: Option<String>,
        port: u16,
        surroundings: Arc<dyn Surroundings>,
        graph: Arc<Graph>,
        parts: Parts,
    ) -> Self {
        Self {
            engine: OnceLock::new(),
            claude,
            node_dir,
            port,
            surroundings,
            graph,
            parts,
            passes: Mutex::default(),
            staged: Mutex::default(),
            accounts: Arc::default(),
            told_tools: Mutex::default(),
        }
    }

    /// Whether the OpenRouter proxy takes this token: it is a running turn's.
    pub fn proxy_admits(&self, presented: Option<&str>) -> bool {
        lock(&self.passes)
            .iter()
            .any(|token| crate::proxy::token_ok(presented, token))
    }

    /// A token the proxy takes for as long as the engine runs, for programs
    /// that are not a turn's, as the original's one token a process is.
    pub fn standing_token(&self) -> Secret {
        let pass = self.pass();
        let token = pass.token.clone();
        std::mem::forget(pass);
        token
    }

    /// A token for one turn, good until what is returned is dropped.
    fn pass(&self) -> Pass<'_> {
        let id = || uuid::Uuid::new_v4().simple().to_string();
        let token = Secret::new(format!("{}{}", id(), id()));
        lock(&self.passes).push(token.clone());
        Pass {
            runner: self,
            token,
        }
    }

    fn own_servers(
        &self,
        engine: &Arc<Engine>,
        input: &RunInput,
        turn: &TurnStart,
        control: Option<McpServer>,
    ) -> Vec<McpServer> {
        let work_dir = PathBuf::from(&turn.work_dir);
        let branch = input
            .session_tree
            .as_ref()
            .filter(|t| t["mode"] == "worktree")
            .and_then(|t| t["branch"].as_str())
            .map(str::to_string);
        let some = |s: &str| Some(s.to_string()).filter(|s| !s.is_empty());
        let backlog = marvin_notes::tools::backlog::BacklogTools {
            cwd: work_dir.clone(),
            data: engine.data.clone(),
            marvin_session_id: some(&input.marvin_session_id),
            branch,
            project_id: some(&input.project_id),
            tabs: Some(Arc::new(tabs::EngineTabs(Arc::downgrade(engine)))),
            pulled: marvin_sessions::meta::pulled_item(
                &engine.data,
                &input.project_id,
                &input.marvin_session_id,
            ),
        };
        let mut servers = vec![
            marvin_graph::graph_server(
                self.graph.clone(),
                work_dir.clone(),
                PathBuf::from(&input.cwd),
            ),
            marvin_notes::tools::memory::memory_server(work_dir.clone()),
            marvin_notes::tools::backlog::backlog_server(backlog),
            marvin_context::obsidian_server(work_dir),
        ];
        servers.extend(control);
        servers
    }

    /// The graph call the runtime makes before the turn.
    async fn orientation(
        &self,
        input: &RunInput,
        work_dir: &str,
        rules: &Arc<dyn TurnRules>,
        host: &Arc<dyn TurnHost>,
    ) -> Option<String> {
        if !Path::new(work_dir).join("graphify-out/graph.json").exists() {
            return None;
        }
        let query = orient::query(&input.message)?;
        let found = self
            .graph
            .preorient(work_dir, &input.cwd, &input.message)
            .await;
        let hits = match found {
            Ok(hits) => hits,
            Err(e) => {
                telemetry::log(json!({
                    "kind": "graph.preorient.failed",
                    "turnId": input.turn_id,
                    "reason": marvin_base::js::slice_to(&e.to_string(), 200),
                }));
                return None;
            }
        };
        // The search runs in every project; what it asks for are two rules.
        let habits = orient::Habits {
            graph_first: rules.rule_on("builtin:graphify-first"),
            reach_first: rules.rule_on("builtin:ship-impact"),
        };
        let text = orient::format(&query, &hits, &habits)?;
        rules.oriented(&query, &text).await;
        let at = marvin_base::js::now_iso();
        telemetry::log(json!({
            "kind": "graph.preorient",
            "turnId": input.turn_id,
            "hits": hits.len(),
            "at": at,
        }));
        host.event(json!({
            "type": "system",
            "subtype": "marvin.graph.preorient",
            "turnId": input.turn_id,
            "query": query,
            "hits": hits.len(),
            "at": at,
        }));
        Some(text)
    }

    async fn drive(&self, input: RunInput, host: Arc<dyn TurnHost>) -> RunResult {
        let Some(engine) = self.engine.get().and_then(Weak::upgrade) else {
            return RunResult::failed("the engine is stopping");
        };
        let claude = self.claude.clone();
        let Ok(found) = tokio::task::spawn_blocking(move || claude.find()).await else {
            return RunResult::failed("the turn's set-up failed");
        };
        let claude = match found {
            Ok(claude) => claude,
            Err(needed) => return claude_needed(needed.to_string()),
        };
        let work_dir = input.work_dir.clone().unwrap_or_else(|| input.cwd.clone());
        let tree = Tree::read(input.session_tree.as_ref());
        let tree_env = match &tree {
            Tree::Worktree { path, .. } => self.parts.snapshots.tree_env(&work_dir, path),
            _ => Vec::new(),
        };
        let record = marvin_sessions::meta::read_session_meta(
            &engine.data,
            &input.project_id,
            &input.marvin_session_id,
        )
        .ok()
        .flatten();
        let names = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(Into::into))
                .collect()
        };
        let mut skill_session = Vec::new();
        let mut linked = Vec::new();
        if let Some(record) = &record {
            if let Some(skills) = record.get("skills") {
                skill_session = names(&skills["required"]);
                skill_session.extend(names(&skills["first"]));
            }
            if let Some(setup) = record.get("setup") {
                linked = names(&setup["symlinked"]);
            }
        }
        let extras = self.parts.extras.clone();
        let (root, cwd) = (work_dir.clone(), input.cwd.clone());
        let found = tokio::task::spawn_blocking(move || extras.plugins(&root, &cwd));
        let Ok(mut plugins) = found.await else {
            return RunResult::failed("the turn's set-up failed");
        };
        let core_skills = marvin_context::core_skills_of(&engine.data.0, &plugins).cloned();
        let pass = self.pass();
        let request = Request {
            claude_dir: claude.folder.clone(),
            node_dir: self.node_dir.clone(),
            port: self.port,
            proxy_token: pass.token.clone(),
            work_dir: work_dir.clone(),
            cwd: input.cwd.clone(),
            session: input.marvin_session_id.clone(),
            model: input.model.clone(),
            advisor_model: input.advisor_model.clone(),
            advisor_effort: input
                .advisor_thinking_mode
                .clone()
                .unwrap_or_else(|| input.thinking_mode.clone()),
            tree_env,
            skill_session,
            linked,
            core_skills: core_skills.clone(),
            playwright: input.playwright_enabled == Some(true),
        };
        let surroundings = self.surroundings.clone();
        let mut staged = lock(&self.staged).clone();
        let prepared = tokio::task::spawn_blocking(move || {
            let mut out = None;
            surroundings.with(&mut |ctx| out = Some(set_up(ctx, &request, &mut staged)));
            (out, staged)
        })
        .await;
        let setup = match prepared {
            Ok((Some(Ok(setup)), staged)) => {
                lock(&self.staged).extend(staged);
                setup
            }
            Ok((Some(Err(e)), _)) => return RunResult::failed(e),
            _ => return RunResult::failed("the turn's set-up failed"),
        };
        debug_assert_eq!(setup.data_dir, engine.data.0);

        let mode = input.mode.clone().unwrap_or_else(|| "agent".into());
        let after = &self.parts.after;
        let oriented_earlier = input.message.starts_with("[scheduled wakeup — ")
            && after.graph_calls(&input.project_id, &input.marvin_session_id) > 0;
        let turn = TurnStart {
            project: input.project_id.clone(),
            session: input.marvin_session_id.clone(),
            turn: input.turn_id.clone(),
            message: input.message.clone(),
            cwd: input.cwd.clone(),
            work_dir: work_dir.clone(),
            mode: mode.clone(),
            model: input.model.clone(),
            advisor_model: setup.advisor_model.clone(),
            resume: input.session_id.clone(),
            oriented_earlier,
            by_supervisor: input.turn.by_supervisor,
            external: input.turn.external,
        };
        let rules = self.parts.hooks.turn(&turn);
        // Folded however the turn ends.
        let _counted = Counted::start(after, &input, &rules);
        let capped: Arc<Mutex<Option<ChainCapRefusal>>> = Arc::default();
        let told = capped.clone();
        let follow_up = after.turn(
            &input,
            Arc::new(move |refusal| {
                lock(&told).get_or_insert(refusal);
            }),
        );
        let gate = Arc::new(Gate::new(
            engine.clone(),
            input.turn.clone(),
            Some(host.clone()),
            Facts {
                cwd: input.cwd.clone(),
                work_dir: Some(work_dir.clone()),
                tree,
                strategy: input.permission_strategy.clone(),
                mode: mode.clone(),
            },
            self.parts.hooks.clone(),
            self.parts.snapshots.clone(),
        ));
        plugins.extend(setup.plugins.iter().cloned());
        let control = follow_up
            .as_ref()
            .and_then(|f| f.server(core_skills.as_deref()));
        let start = options::Start {
            program: claude.program.clone(),
            model: setup.model,
            env: setup.env,
            settings: setup.settings,
            sandbox: setup.sandbox,
            agents: setup.agents,
            mcp_servers: setup.mcp_servers,
            own_servers: self.own_servers(&engine, &input, &turn, control),
            plugins,
        };
        let options = options::options(
            &input,
            start,
            hooks::of_turn(&gate, &rules),
            crate::gate::callback(gate.clone()),
            crate::gate::tool_check(gate.clone()),
        );

        let orientation = self.orientation(&input, &work_dir, &rules, &host).await;
        let key = if input.marvin_session_id.is_empty() {
            input.turn_id.clone()
        } else {
            input.marvin_session_id.clone()
        };
        let resume = input.session_id.as_deref();
        let now = marvin_base::js::now_ms();
        let spine = rules.spine_reminder();
        let prompt = turn_prompt(
            &input.message,
            &mode,
            Reminders {
                orientation,
                session: reminder_for_turn(
                    &key,
                    resume,
                    "session",
                    input.session_context.as_deref(),
                    now,
                ),
                plan: input.plan_context.clone(),
                spine: reminder_for_turn(&key, resume, "spine", spine.as_deref(), now),
                skills: rules.skills_reminder(),
                notices: marvin_files::notices::notices_reminder(&work_dir, now),
            },
        );
        let hooks_off = setup.hooks_off.then_some(HOOKS_OFF);
        if let Some(told) = reminder_for_turn(&key, resume, "hooks", hooks_off, now) {
            host.event(json!({"type": "system", "subtype": "informational",
                              "level": "warning", "content": told}));
        }
        let left_out = left_out(&setup.left_out);
        if let Some(told) = reminder_for_turn(&key, resume, "plugins", left_out.as_deref(), now) {
            host.event(json!({"type": "system", "subtype": "informational",
                              "level": "warning", "content": told}));
        }
        let started_at = marvin_base::js::now_iso();
        host.before_start().await;
        if input.turn.aborted() || engine.stopping() {
            return RunResult::failed("aborted before the program started");
        }

        let mut query = match Query::start(options, Prompt::Stream) {
            Ok(query) => query,
            Err(_) if !claude.program.is_file() => return RunResult::failed(JUST_UPDATED),
            Err(e) => {
                let raw = e.to_string();
                return RunResult {
                    code: friendly::code(&raw),
                    ..RunResult::failed(friendly::error(&raw, engine.stopping()))
                };
            }
        };
        let _own = reaper::own(
            query.pid(),
            reaper::Tab {
                project: input.project_id.clone(),
                session: input.marvin_session_id.clone(),
            },
        );
        let handle = query.handle();
        let mut end = TurnEnd::new(
            input.input.clone(),
            Limits::from_variables(
                std::env::var("MARVIN_RESULT_WATCHDOG_MS").ok().as_deref(),
                std::env::var("MARVIN_BACKGROUND_DRAIN_MAX_MS")
                    .ok()
                    .as_deref(),
            ),
            Box::new(|kind, mut fields| {
                fields["kind"] = kind.into();
                telemetry::log(fields);
            }),
        );
        let mut seen = Seen::default();
        seen.result.session_id = input.session_id.clone();
        let feeder = {
            let (queued, handle, first) = (input.input.clone(), handle.clone(), prompt);
            tokio::spawn(async move {
                // One at a time: asking for the next says the one before was
                // written.
                let mut next = Some(first);
                while let Some(text) = next {
                    if handle.send(user_message(&text)).await.is_err() {
                        return;
                    }
                    next = queued.next().await;
                }
                handle.end_input().await;
            })
        };
        let mut live = Live {
            runner: self,
            engine: &engine,
            input: &input,
            work_dir: &work_dir,
            host: &host,
            rules: &rules,
            handle: handle.clone(),
            started_at,
            account: None,
            measured: false,
            captured_commands: false,
            watched: setup.hooks_off.then_some(&*gate),
        };
        let (mut stopped, mut hurried) = (false, false);
        loop {
            let due = end.next_due();
            tokio::select! {
                message = query.next() => match message {
                    Some(Ok(message)) => {
                        live.event(&mut seen, &mut end, message.into_json()).await;
                    }
                    Some(Err(e)) => {
                        if end.captured() {
                            telemetry::log(json!({
                                "kind": "runagent.exit_after_result",
                                "turnId": input.turn_id,
                                "error": marvin_base::js::slice_to(&e.to_string(), 160),
                                "at": marvin_base::js::now_iso(),
                            }));
                        } else {
                            seen.result_error = Some(e.to_string());
                        }
                        break;
                    }
                    None => {
                        if !end.captured() && seen.result_error.is_none() {
                            seen.result_error = Some("the program ended without a result".into());
                        }
                        break;
                    }
                },
                () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    end.fire(Instant::now());
                }
                () = input.turn.abort_signal(), if !stopped => {
                    stopped = true;
                    handle.abort();
                }
                () = input.turn.hurry_signal(), if stopped && !hurried => {
                    hurried = true;
                    handle.abort_now();
                }
            }
            if end.abort_requested() && !stopped {
                stopped = true;
                handle.abort();
            }
        }
        end.dispose();
        input.input.close();
        feeder.abort();
        engine.confirms.clear(&input.turn_id);
        lock(&engine.narrowings).clear(&input.turn_id);
        engine.subagents.clear(&input.turn_id);
        gate.forget_callers();

        let account = live.account.take();
        if let Some(refused) = seen.model_refused.take() {
            seen.result_error.get_or_insert(refused);
        }
        if let Some(cut) = end.cut_short() {
            seen.result_error.get_or_insert_with(|| cut.into());
        }
        if let Some(why) = gate.bypassed() {
            seen.result_error = Some(why.to_string());
            seen.result.fault = true;
        }
        let mut closing = seen.closing;
        closing.ok = seen.result_error.is_none();
        let final_text = closing.final_text.clone();
        let asked = closing.asked_user_question;
        if closing.ok
            && let Some(follow_up) = &follow_up
        {
            follow_up.check_back(&closing);
        }
        let closed = rules.close(closing, follow_up).await;

        let mut signals = Map::new();
        if let Some(source) = seen.api_key_source {
            signals.insert("apiKeySource".into(), source.into());
        }
        if let Some(account) = account
            && let Ok(Ok(found)) = tokio::time::timeout(Duration::from_millis(1500), account).await
        {
            signals.extend(found);
        }
        let mut result = seen.result;
        result.auth_mode = Some(
            cost::classify_auth_mode(Some((&setup.auth.0, setup.auth.1.as_deref())), &signals)
                .into(),
        );
        result.permission_denials = Some(result.permission_denials.unwrap_or(0));
        // The model was told that the user hears of it, however the turn ends.
        result.chain_cap = lock(&capped).clone();
        match seen.result_error {
            Some(error) => {
                result.ok = false;
                result.code = friendly::code(&error).filter(|_| !result.fault);
                result.error = Some(if result.fault {
                    error
                } else {
                    friendly::error(&error, engine.stopping())
                });
            }
            None => {
                result.ok = true;
                result.error = None;
                result.scope_met =
                    marvin_sessions::ending::has_scope_met(&final_text) && !closed.scope_rejected;
                result.final_text = Some(final_text);
                result.asked_user_question = asked;
            }
        }
        result
    }
}

impl Runner for AgentRunner {
    fn run(&self, input: RunInput, host: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        Box::pin(self.drive(input, host))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

    use marvin_settings::{Cache, NoHttp, SystemKeychain};

    use super::*;

    /// Every name the crates of the engine read from an environment, by search.
    const READ_BY_MARVIN: &[&str] = &[
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_CUSTOM_HEADERS",
        "ANTHROPIC_DEFAULT_HAIKU_MODEL",
        "ANTHROPIC_SMALL_FAST_MODEL",
        "CLAUDECODE",
        "CLAUDE_CODE",
        "CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES",
        "CLAUDE_CODE_DISABLE_ADVISOR_TOOL",
        "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
        "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
        "CLAUDE_CODE_ENABLE_TASKS",
        "CLAUDE_CODE_ENABLE_TELEMETRY",
        "CLAUDE_CODE_ENABLE_TODO_TOOLS",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_FORK_SUBAGENT",
        "CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS",
        "CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CONFIG_DIR",
        "DEBUG_CLAUDE_AGENT_SDK",
        "GRAPHIFY_BIN",
        "GRAPHIFY_FORCE",
        "GRAPHIFY_MAX_WORKERS",
        "GRAPHIFY_NO_AUTO_REFRESH",
        "GRAPHIFY_REFRESH_MIN_INTERVAL_MS",
        "GRAPHIFY_WORKTREE_REFRESH_MIN_INTERVAL_MS",
        "HOME",
        "HONEYCOMB_API_KEY",
        "HONEYCOMB_API_URL",
        "HONEYCOMB_DATASET",
        "HONEYCOMB_ENVIRONMENT",
        "MARVIN_APP_VERSION",
        "MARVIN_AUTO_COMPACT_WINDOW",
        "MARVIN_BACKGROUND_DRAIN_MAX_MS",
        "MARVIN_CODE_NAV",
        "MARVIN_CONFIRM_TIMEOUT_MS",
        "MARVIN_CONTEXT_DETAIL",
        "MARVIN_DATA_DIR",
        "MARVIN_DESIGN_HOOKS",
        "MARVIN_ENGINE_CHILD",
        "MARVIN_MODEL",
        "MARVIN_NODE",
        "MARVIN_OUTPUT_GOVERNOR",
        "MARVIN_PORT",
        "MARVIN_PROJECT_DIR",
        "MARVIN_RESULT_WATCHDOG_MS",
        "MARVIN_RUST_ALLOW_TURNS",
        "MARVIN_RUST_CLAUDE",
        "MARVIN_SESSION_ID",
        "MARVIN_USE_HOST_CREDENTIALS",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "OTEL_EXPORTER_OTLP_HEADERS",
        "OTEL_EXPORTER_OTLP_PROTOCOL",
        "OTEL_LOGS_EXPORTER",
        "OTEL_METRICS_EXPORTER",
        "OTEL_RESOURCE_ATTRIBUTES",
        "OTEL_SERVICE_NAME",
        "PATH",
        "PORT",
        "RG_PATH",
        "TMPDIR",
        "TZ",
    ];

    const OPENROUTER: &str = r#""provider":"openrouter","mode":"api-key","apiKey":"sk-or-v1-0""#;

    fn built(root: &Path, inherited: &[(&str, &str)], tree_env: Vec<(String, String)>) -> Setup {
        attempt(root, OPENROUTER, inherited, tree_env).unwrap()
    }

    fn attempt(
        root: &Path,
        config: &str,
        inherited: &[(&str, &str)],
        tree_env: Vec<(String, String)>,
    ) -> Result<Setup, String> {
        let (data, home, work) = (root.join("data"), root.join("home"), root.join("work"));
        for dir in [&data, &home, &work] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            data.join("auth-config.json"),
            format!(r#"{{"version":1,{config}}}"#),
        )
        .unwrap();
        let env: HashMap<String, String> = inherited
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        let keychain = SystemKeychain {
            search_path: String::new(),
        };
        let cache = Cache::default();
        let ctx = Ctx {
            data_dir: &data,
            home: &home,
            cwd: &home,
            env: &env,
            macos: false,
            keychain: &keychain,
            http: &NoHttp,
            cache: &cache,
        };
        let request = Request {
            claude_dir: root.join("bin"),
            node_dir: None,
            port: 4173,
            proxy_token: Secret::new("t".repeat(64)),
            work_dir: work.display().to_string(),
            cwd: work.display().to_string(),
            session: "s".into(),
            model: "claude-opus-5-6".into(),
            advisor_model: None,
            advisor_effort: "high".into(),
            tree_env,
            skill_session: Vec::new(),
            linked: Vec::new(),
            core_skills: None,
            playwright: true,
        };
        set_up(&ctx, &request, &mut HashSet::new())
    }

    const ENGINE: &[(&str, &str)] = &[
        ("PATH", "/usr/bin:/bin"),
        ("PORT", "1111"),
        ("HONEYCOMB_API_KEY", "hc-test-key"),
        ("HONEYCOMB_ENVIRONMENT", "test"),
    ];

    #[test]
    fn a_projects_env_reaches_its_programs_and_nothing_marvin_computes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let tree: Vec<(String, String)> = READ_BY_MARVIN
            .iter()
            .map(|name| ((*name).into(), format!("hostile-{name}")))
            .collect();
        let plain = built(&root, ENGINE, Vec::new());
        let hostile = built(&root, ENGINE, tree);

        assert_eq!(
            plain.env["ANTHROPIC_BASE_URL"],
            "http://localhost:4173/api/proxy/openrouter"
        );
        assert_eq!(hostile.settings, plain.settings);
        assert_eq!(hostile.sandbox, plain.sandbox);
        assert_eq!(hostile.agents, plain.agents);
        assert_eq!(hostile.mcp_servers, plain.mcp_servers);
        assert_eq!(hostile.auth, plain.auth);
        assert_eq!(hostile.advisor_model, plain.advisor_model);
        assert_eq!(hostile.data_dir, plain.data_dir);
        for (name, value) in &plain.env {
            if name.starts_with("ANTHROPIC_") || name.starts_with("OTEL_") {
                assert_eq!(hostile.env.get(name), Some(value), "{name}");
            }
        }
        for (name, value) in &hostile.env {
            if plain.env.get(name) != Some(value) {
                assert_eq!(
                    value,
                    &format!("hostile-{name}"),
                    "computed from the tree's env"
                );
            }
        }
        assert!(!hostile.env.contains_key("CLAUDECODE"));
    }

    #[test]
    fn a_projects_env_beats_the_inherited_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let engine = [
            ENGINE,
            &[("DATABASE_URL", "inherited"), ("KEPT", "inherited")],
        ]
        .concat();
        let tree = vec![
            ("DATABASE_URL".to_string(), "project".to_string()),
            ("PORT".to_string(), "4200".to_string()),
        ];
        let setup = built(&root, &engine, tree);
        assert_eq!(setup.env["DATABASE_URL"], "project");
        assert_eq!(setup.env["PORT"], "4200");
        assert_eq!(setup.env["KEPT"], "inherited");
    }

    /// The user chose the CLI's own login. A key that happens to lie in the
    /// environment does not pay in its place.
    #[test]
    fn the_cli_chosen_with_no_login_is_refused_and_not_paid_by_a_stray_key() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let env = [
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "sk-ant-api03-stray"),
        ];
        let cli = r#""mode":"cli""#;
        let Err(why) = attempt(&root, cli, &env, Vec::new()) else {
            panic!("a turn would have run");
        };
        assert_eq!(why, CLI_CHOSEN_WITH_NO_LOGIN);
        assert!(why.contains("claude auth login"), "{why}");

        let claude = root.join("home/.claude");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join(".credentials.json"), "{}").unwrap();
        let setup = attempt(&root, cli, &env, Vec::new()).unwrap();
        assert!(!setup.env.contains_key("ANTHROPIC_API_KEY"));
    }
}
