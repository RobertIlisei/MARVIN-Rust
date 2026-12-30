//! `wakeup-tools.ts`: the `marvin-control` server, built for each turn around
//! that turn's own settings, so that a follow-up resumes the same session under
//! the same posture. The listing was recorded from the original.

use marvin_turns::host::RunInput;
use std::sync::Arc;

use marvin_base::{js, json};
use marvin_claude::{McpServer, Tool, ToolResult};
use marvin_notes::tools::schema::{Field, Kind, optional, required, validate};
use marvin_sessions::attention::ChainCapRefusal;
use marvin_trees::Trees;
use marvin_trees::lifecycle::describe_worktree;
use serde_json::{Map, Value};

use crate::clock::Clock;
use crate::jobs::{JobContext, Jobs};
use crate::wakeups::{MAX_DELAY_SECONDS, MIN_DELAY_SECONDS, Wakeups};

const LISTING: &str = include_str!("control_tools.json");

/// Told of a refusal by the chain cap (ADR-0130).
pub type OnChainCap = Arc<dyn Fn(ChainCapRefusal) + Send + Sync>;

/// Who had a hand in the turn beside the user, asked when it arms something.
pub type MarksNow = Arc<dyn Fn() -> Map<String, Value> + Send + Sync>;

/// The turn's identity and settings.
#[derive(Clone, Default)]
pub struct ControlCtx {
    pub marvin_session_id: String,
    pub project_id: String,
    pub cwd: String,
    pub work_dir: Option<String>,
    pub model: String,
    pub advisor_model: Option<String>,
    pub personality: String,
    pub permission_strategy: String,
    pub playwright_enabled: Option<bool>,
    pub thinking_mode: String,
    pub advisor_thinking_mode: Option<String>,
    /// Of this turn in a chain of follow-ups; 0 when a person started it.
    pub depth: i64,
    /// The folder of MARVIN's own skills the turn loads.
    pub skills: Option<String>,
    pub on_chain_cap: Option<OnChainCap>,
    pub marks: Option<MarksNow>,
}

impl ControlCtx {
    /// What the runner holds of its turn. It may set the model it resolved.
    #[must_use]
    pub fn of(input: &RunInput, on_chain_cap: Option<OnChainCap>, marks: Option<MarksNow>) -> Self {
        Self {
            marvin_session_id: input.marvin_session_id.clone(),
            project_id: input.project_id.clone(),
            cwd: input.cwd.clone(),
            work_dir: input.work_dir.clone(),
            model: input.model.clone(),
            advisor_model: input.advisor_model.clone(),
            personality: input.personality.clone(),
            permission_strategy: input.permission_strategy.clone(),
            playwright_enabled: input.playwright_enabled,
            thinking_mode: input.thinking_mode.clone(),
            advisor_thinking_mode: input.advisor_thinking_mode.clone(),
            depth: input.wakeup_depth.unwrap_or(0),
            skills: None,
            on_chain_cap,
            marks,
        }
    }

    fn root(&self) -> &str {
        self.work_dir.as_deref().unwrap_or(&self.cwd)
    }

    /// A wakeup of this turn as `Wakeups::schedule` takes it.
    pub fn request(&self, delay: i64, reason: &str, prompt: &str) -> Value {
        let mut request = self.inherited(true);
        request.insert("delaySeconds".into(), delay.into());
        request.insert("reason".into(), reason.into());
        request.insert("prompt".into(), prompt.into());
        request.insert("schedulingDepth".into(), self.depth.into());
        Value::Object(request)
    }

    /// The settings a follow-up inherits, in the original's order.
    fn inherited(&self, playwright: bool) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "marvinSessionId".into(),
            self.marvin_session_id.clone().into(),
        );
        m.insert("projectId".into(), self.project_id.clone().into());
        m.insert("cwd".into(), self.cwd.clone().into());
        m.insert("workDir".into(), self.root().into());
        m.insert("model".into(), self.model.clone().into());
        m.insert(
            "advisorModel".into(),
            self.advisor_model
                .clone()
                .map_or(Value::Null, Value::String),
        );
        m.insert("personality".into(), self.personality.clone().into());
        m.insert(
            "permissionStrategy".into(),
            self.permission_strategy.clone().into(),
        );
        if let Some(on) = self.playwright_enabled.filter(|_| playwright) {
            m.insert("playwrightEnabled".into(), on.into());
        }
        m.insert("thinkingMode".into(), self.thinking_mode.clone().into());
        if let Some(effort) = &self.advisor_thinking_mode {
            m.insert("advisorThinkingMode".into(), effort.clone().into());
        }
        if let Some(marks) = &self.marks {
            m.extend(marks());
        }
        m
    }
}

/// What the tools act on.
#[derive(Clone)]
pub struct Control {
    pub wakeups: Wakeups,
    pub jobs: Jobs,
    pub trees: Trees,
    pub clock: Arc<dyn Clock>,
}

const fn text_field(name: &'static str) -> Field {
    required(
        name,
        Kind::Str {
            min: Some(1),
            max: None,
        },
    )
}

fn fields(tool: &str) -> Vec<Field> {
    match tool {
        "schedule_wakeup" => vec![
            required(
                "delaySeconds",
                Kind::Int {
                    above: (MIN_DELAY_SECONDS, true),
                    max: Some(MAX_DELAY_SECONDS),
                },
            ),
            text_field("reason"),
            text_field("prompt"),
            optional(
                "effort",
                Kind::Enum(&["low", "medium", "high", "xhigh", "max"]),
            ),
        ],
        "cancel_wakeup" | "cancel_background_job" => vec![text_field("id")],
        "run_background_job" => vec![text_field("command"), text_field("reason")],
        "worktree_create" => vec![required(
            "task",
            Kind::Str {
                min: Some(3),
                max: Some(200),
            },
        )],
        "worktree_merge" => vec![text_field("slug")],
        "worktree_remove" => vec![text_field("slug"), optional("force", Kind::Bool)],
        _ => Vec::new(),
    }
}

fn chain_cap_text(what: &str) -> String {
    format!(
        "The chain cap refused this {what}: this session has run too many automatic follow-up turns in a row. The user has been notified and will restart it. END THE TURN NOW — do not retry, and do not tell the user to \"send any message\" to start it."
    )
}

fn error(text: impl Into<String>) -> ToolResult {
    ToolResult::error(text)
}

impl Control {
    fn fire_at(&self, record: &marvin_turns::host::WakeupRecord) -> String {
        let at = record.0.get("fireAt").and_then(Value::as_i64).unwrap_or(0);
        // `Math.round`, which takes a half upwards.
        let secs = (at - self.clock.now_ms() + 500).div_euclid(1000);
        format!("{} (~{secs}s from now)", js::iso(at))
    }

    /// One call, its arguments already checked against the schema.
    pub async fn call(&self, ctx: &ControlCtx, tool: &str, args: &Value) -> ToolResult {
        let args = match validate(tool, &fields(tool), args) {
            Ok(args) => args,
            Err(why) => return error(why),
        };
        let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
        match tool {
            "schedule_wakeup" => {
                let mut request = ctx.inherited(true);
                if let Some(effort) = args.get("effort") {
                    request.insert("effort".into(), effort.clone());
                }
                for key in ["delaySeconds", "reason", "prompt"] {
                    request.insert(key.into(), args.get(key).cloned().unwrap_or(Value::Null));
                }
                request.insert("schedulingDepth".into(), ctx.depth.into());
                match self.wakeups.schedule(&Value::Object(request)) {
                    Ok(record) => ToolResult::text(format!(
                        "Wakeup scheduled (id {}). It will fire at {} and run: \"{}\". Tell the user it's armed and end the turn — do NOT narrate watching; the turn really will start on its own.",
                        record.text("id").unwrap_or_default(),
                        self.fire_at(&record),
                        arg("reason")
                    )),
                    Err(refusal) if refusal.chain_depth => {
                        if let Some(told) = &ctx.on_chain_cap {
                            told(ChainCapRefusal {
                                job: false,
                                label: arg("reason").into(),
                            });
                        }
                        ToolResult::text(chain_cap_text("wakeup"))
                    }
                    Err(refusal) => {
                        ToolResult::text(format!("Could not schedule wakeup: {}", refusal.error))
                    }
                }
            }
            "cancel_wakeup" => {
                let id = arg("id");
                ToolResult::text(if self.wakeups.cancel(id, Some(&ctx.project_id)) {
                    format!("Cancelled wakeup {id}.")
                } else {
                    format!("No pending wakeup with id {id}.")
                })
            }
            "list_wakeups" => {
                let pending = self.wakeups.list(None, Some(&ctx.marvin_session_id));
                if pending.is_empty() {
                    return ToolResult::text("No pending wakeups for this session.");
                }
                let lines: Vec<String> = pending
                    .iter()
                    .map(|w| {
                        format!(
                            "- {} — fires {} — \"{}\"",
                            w.text("id").unwrap_or_default(),
                            self.fire_at(w),
                            w.text("reason").unwrap_or_default()
                        )
                    })
                    .collect();
                ToolResult::text(format!(
                    "Pending wakeups ({}):\n{}",
                    pending.len(),
                    lines.join("\n")
                ))
            }
            "run_background_job" => {
                let command = arg("command");
                let mut job = ctx.inherited(false);
                job.insert("depth".into(), ctx.depth.into());
                if let Some(skills) = &ctx.skills {
                    job.insert("skillsDir".into(), skills.clone().into());
                }
                match self.jobs.start(command, arg("reason"), JobContext(job)) {
                    Ok((id, pid)) => ToolResult::text(format!(
                        "Background job started (id {id}, pid {pid}): `{command}`. END THE TURN now — when it finishes, a new turn will start automatically with the result. Do NOT narrate watching it; the completion turn is real."
                    )),
                    Err(refusal) if refusal.chain_depth => {
                        if let Some(told) = &ctx.on_chain_cap {
                            let label = if js::len(command) > 120 {
                                format!("{}…", js::slice_to(command, 119))
                            } else {
                                command.to_string()
                            };
                            told(ChainCapRefusal { job: true, label });
                        }
                        ToolResult::text(chain_cap_text("background job"))
                    }
                    Err(refusal) => ToolResult::text(format!(
                        "Could not start background job: {}",
                        refusal.error
                    )),
                }
            }
            "list_background_jobs" => {
                let jobs = self.jobs.list(Some(&ctx.marvin_session_id));
                if jobs.is_empty() {
                    return ToolResult::text("No background jobs running for this session.");
                }
                let lines: Vec<String> = jobs
                    .iter()
                    .map(|j| {
                        format!(
                            "- {} (pid {}) — `{}` — \"{}\"",
                            j.id, j.pid, j.command, j.reason
                        )
                    })
                    .collect();
                ToolResult::text(format!(
                    "Running background jobs ({}):\n{}",
                    jobs.len(),
                    lines.join("\n")
                ))
            }
            "cancel_background_job" => {
                let id = arg("id");
                ToolResult::text(if self.jobs.cancel(id) {
                    format!("Cancelling background job {id}.")
                } else {
                    format!("No running job with id {id}.")
                })
            }
            "worktree_create" => {
                let task = arg("task");
                match self
                    .trees
                    .create_worktree_for(ctx.root(), task, &ctx.marvin_session_id)
                    .await
                {
                    Ok(rec) => {
                        let get = |k: &str| rec.get(k).and_then(Value::as_str).unwrap_or_default();
                        let (path, branch, base) = (get("path"), get("branch"), get("base"));
                        ToolResult::text(format!(
                            "Worktree ready.\npath: {path}\nbranch: {branch}\nbase: {base}\n\nDispatch: Agent {{ subagent_type: \"implementer\", prompt: \"Your worktree is {path} (branch {branch}). Task: {task} …\" }}"
                        ))
                    }
                    Err(why) => error(format!("worktree_create failed: {why}")),
                }
            }
            "worktree_list" => match self.trees.reconcile(ctx.root(), js::now_ms()).await {
                Err(why) => error(why),
                Ok(all) if all.is_empty() => ToolResult::text("No worktrees registered."),
                Ok(all) => {
                    let ready = all
                        .iter()
                        .filter(|w| w.get("state").and_then(Value::as_str) == Some("ready"))
                        .count();
                    let lines: Vec<String> = all.iter().map(describe_worktree).collect();
                    let hint = if ready > 0 {
                        format!(
                            "\n\n{ready} branch(es) ready. Merge locally with worktree_merge — that costs no CI run, because the commits ride along in whatever pipeline the current branch already runs. Never push an implementer branch on its own."
                        )
                    } else {
                        String::new()
                    };
                    ToolResult::text(format!("{}{hint}", lines.join("\n")))
                }
            },
            "worktree_merge" => {
                let out = self.trees.merge_worktree(ctx.root(), arg("slug")).await;
                if out.ok {
                    ToolResult::text(out.message)
                } else {
                    error(out.message)
                }
            }
            "worktree_sweep" => match self.trees.sweep(ctx.root(), js::now_ms()).await {
                Err(why) => error(why),
                Ok(swept) if swept.is_empty() => {
                    ToolResult::text("Nothing to reclaim — no empty or merged worktrees.")
                }
                Ok(swept) => ToolResult::text(
                    swept
                        .iter()
                        .map(|s| format!("{} ({}): {}", s.slug, s.state, s.reason))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
            },
            "worktree_remove" => {
                let slug = arg("slug");
                let force = args.get("force") == Some(&Value::Bool(true));
                match self.trees.remove_worktree(ctx.root(), slug, force).await {
                    Err(why) => error(why),
                    Ok(out) => match (out.refused, out.removed) {
                        (Some(refused), _) if !refused.is_empty() => error(refused),
                        (_, Some(rec)) => {
                            let get =
                                |k: &str| rec.get(k).and_then(Value::as_str).unwrap_or_default();
                            ToolResult::text(format!(
                                "Removed checkout {}; branch {} kept.",
                                get("path"),
                                get("branch")
                            ))
                        }
                        _ => ToolResult::text(format!("No worktree named {slug}.")),
                    },
                }
            }
            other => error(format!("MCP error -32602: Tool {other} not found")),
        }
    }

    /// The server of one turn.
    pub fn server(&self, ctx: ControlCtx) -> McpServer {
        let listed = json::parse(LISTING).unwrap_or_default();
        let ctx = Arc::new(ctx);
        let tools = listed
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let name = entry.get("name")?.as_str()?.to_string();
                let description = entry.get("description")?.as_str()?.to_string();
                let input = entry.get("inputSchema")?.clone();
                let loaded = entry.get("_meta")?.get("anthropic/alwaysLoad")?.as_bool()?;
                let (mine, ctx, called) = (self.clone(), ctx.clone(), name.clone());
                let tool = Tool::new(name, description, input, move |args| {
                    let (mine, ctx, called) = (mine.clone(), ctx.clone(), called.clone());
                    async move { Ok(mine.call(&ctx, &called, &args).await) }
                });
                // The server is `always_load`: only the deferred tools say otherwise.
                Some(if loaded {
                    tool
                } else {
                    tool.always_load(false)
                })
            })
            .collect();
        let mut server = McpServer::new("marvin-control", "0.0.1", tools);
        server.always_load = true;
        server
    }
}
