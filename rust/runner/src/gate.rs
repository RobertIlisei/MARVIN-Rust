//! The gate: the answer to every `can_use_tool` question of a turn, in the
//! order of `makeGatedCanUseTool`, `makeAutoModeLogger` and
//! `makeLivePostureGate` of `sdk-runner.ts`.
//!
//! `Gate::allow` is the only place that builds an allow. Everything else, and
//! every error or panic, refuses with a text that says the call was not run.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use futures_util::FutureExt;
use marvin_claude::{CanUseTool, McpGate, PermissionResult, can_use_tool};
use marvin_policy::PolicyEnv;
use marvin_policy::Unreadable;
use marvin_policy::base_line::base_line_question;
use marvin_policy::containment::{
    Decision, SessionTree, local_only_integration_policy, session_worktree_policy,
};
use marvin_policy::gate::{
    ClassifyOptions, GateDecision, SessionDirs, as_shell_call, classify_tool_call,
    is_mutating_tool_call, is_unknown_tool, may_change_something, remap_graph_extraction_dispatch,
    skips_containment_confirms, unknown_tool_reason,
};
use marvin_policy::lanes::{describe_lane, lane_verdict};
use marvin_policy::mcp_words::from_own_server;
use marvin_policy::metered_ci::{
    classify_metered_ci_risk, describe_metered_ci_risk, metered_ci_alternative,
};
use marvin_policy::policy::{
    McpProvenance, discards_work, forced_removal_reason, is_subagent_dispatch, marvin_tool_refusal,
};
use marvin_policy::protected_paths::sibling_tree_denial;
use marvin_policy::read_only_shell::{ReadScope, is_proven_read};
use marvin_policy::shared_tree::{classify_shared_tree_risk, describe_shared_tree_risk};
use marvin_policy::supervisor_boundary::supervisor_boundary_denial;
use marvin_sessions::posture::{narrower_mode, narrower_strategy};
use marvin_turns::confirms::{Card, Rule};
use marvin_turns::engine::Engine;
use marvin_turns::host::TurnHost;
use marvin_turns::registry::LiveTurn;
use marvin_turns::subagents::IMPLEMENTER_TYPE;
use marvin_turns::telemetry;
use serde_json::{Map, Value, json};

use crate::acts::human_only_act;
use crate::audit;
use crate::parts::{Hooks, Snapshots};

pub const QUESTION_REASON: &str = "MARVIN needs you to choose.";
pub const HEADLESS_QUESTION: &str = "AskUserQuestion can't be answered here (no interactive UI). \
    Proceed with your own recommendation instead.";
const REMAPPED: &str = " [remapped → graph-extractor, ADR-0058]";

/// The session's tree, as the gate needs it.
#[derive(Debug, Clone, PartialEq)]
pub enum Tree {
    None,
    Shared {
        lane: Vec<String>,
    },
    Worktree {
        path: String,
        branch: String,
        /// The branch it was cut from; empty when not on record.
        line: String,
    },
    /// A tree that cannot be read. Every call is refused.
    Unreadable,
}

impl Tree {
    pub fn read(value: Option<&Value>) -> Self {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Self::None;
        };
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        match text("mode") {
            Some("shared") => match value.get("lane").filter(|l| !l.is_null()) {
                None => Self::Shared { lane: Vec::new() },
                Some(Value::Array(lane)) => Self::Shared {
                    lane: lane
                        .iter()
                        .filter_map(|l| l.as_str().map(Into::into))
                        .collect(),
                },
                Some(_) => Self::Unreadable,
            },
            Some("worktree") => match text("path").filter(|p| Path::new(p).is_absolute()) {
                Some(path) => Self::Worktree {
                    path: path.into(),
                    branch: text("branch").unwrap_or_default().into(),
                    line: text("baseRef").unwrap_or_default().into(),
                },
                None => Self::Unreadable,
            },
            _ => Self::Unreadable,
        }
    }

    fn of_policy(&self) -> Option<SessionTree> {
        match self {
            Self::Shared { .. } => Some(SessionTree::Shared),
            Self::Worktree { branch, .. } => Some(SessionTree::Worktree {
                branch: branch.clone(),
            }),
            Self::None | Self::Unreadable => None,
        }
    }
}

/// What does not change while the turn runs. The posture does, and is read on
/// every call.
#[derive(Debug, Clone)]
pub struct Facts {
    pub cwd: String,
    /// The project root; the session's directory when there is none.
    pub work_dir: Option<String>,
    pub tree: Tree,
    /// `gated`, `auto` or `full`.
    pub strategy: String,
    /// `agent`, `ask` or `plan`.
    pub mode: String,
}

impl Facts {
    fn root(&self) -> &str {
        self.work_dir.as_deref().unwrap_or(&self.cwd)
    }
}

/// One question of the program.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub tool_name: String,
    pub input: Value,
    pub tool_use_id: String,
    pub agent_id: Option<String>,
    pub mcp_server: Option<McpProvenance>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub display_name: Option<String>,
}

const WORKTREE_MERGE: &str = "mcp__marvin-control__worktree_merge";

/// One reason a call must reach the user.
struct Question {
    rule: Rule,
    reason: String,
    unattended: String,
}

fn question(rule: Rule, reason: String) -> Question {
    let unattended = format!(
        "{reason} No interactive UI is attached to this turn, so it was denied rather than run unattended."
    );
    Question {
        rule,
        reason,
        unattended,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn deny(message: impl Into<String>) -> PermissionResult {
    PermissionResult::Deny {
        message: message.into(),
        interrupt: false,
    }
}

/// The text of a refusal that is MARVIN's own fault.
pub fn fault(check: &str, why: &str) -> String {
    format!(
        "MARVIN's {check} failed ({why}), so this call was not run. This is a fault in MARVIN, not \
         a refusal of what you asked for: do not work around it, tell the user."
    )
}

fn str_of<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

/// Tools of MARVIN's own servers that change nothing.
const READS_ONLY: &[&str] = &[
    "mcp__marvin-graph__graph_summary",
    "mcp__marvin-graph__graph_search",
    "mcp__marvin-graph__graph_lookup",
    "mcp__marvin-graph__graph_neighbors",
    "mcp__marvin-graph__graph_path",
    "mcp__marvin-graph__graph_query",
    "mcp__marvin-graph__graph_affected",
    "mcp__marvin-graph__graph_change_impact",
    "mcp__marvin-graph__graph_community",
    "mcp__marvin-memory__recall",
    "mcp__marvin-backlog__backlog_list",
];

const OVER: &str = "The turn is over or was told to stop, so this call was not run.";

pub struct Gate {
    pub engine: Arc<Engine>,
    pub turn: Arc<LiveTurn>,
    /// Where cards go. Nothing: no one can be asked.
    pub host: Option<Arc<dyn TurnHost>>,
    pub facts: Facts,
    pub hooks: Arc<dyn Hooks>,
    pub snapshots: Arc<dyn Snapshots>,
    /// Calls this gate let through, for the check after they ran.
    passed: Mutex<HashSet<String>>,
    /// Calls of in-process tools that were allowed and have not run yet: the
    /// tool and the input, by the call's id.
    grants: Mutex<HashMap<String, (String, Value)>>,
    noted: Mutex<Vec<String>>,
    bypassed: OnceLock<String>,
}

impl Gate {
    pub fn new(
        engine: Arc<Engine>,
        turn: Arc<LiveTurn>,
        host: Option<Arc<dyn TurnHost>>,
        facts: Facts,
        hooks: Arc<dyn Hooks>,
        snapshots: Arc<dyn Snapshots>,
    ) -> Self {
        Self {
            engine,
            turn,
            host,
            facts,
            hooks,
            snapshots,
            passed: Mutex::default(),
            grants: Mutex::default(),
            noted: Mutex::default(),
            bypassed: OnceLock::new(),
        }
    }

    /// Did this call go through the gate? Asked once it has run.
    pub fn passed(&self, tool_use_id: &str) -> bool {
        lock(&self.passed).contains(tool_use_id)
    }

    /// Lets go of what the hook noted for calls that never reached the gate.
    pub fn forget_callers(&self) {
        let noted = std::mem::take(&mut *lock(&self.noted));
        for id in noted {
            let _ = self.engine.callers.take(&id);
        }
    }

    /// A call ran ungated: the turn ends as an error, whatever the program
    /// still says. The first reason stands.
    pub fn bypass(&self, why: String) -> &str {
        self.bypassed.get_or_init(|| why)
    }

    pub fn bypassed(&self) -> Option<&str> {
        self.bypassed.get().map(String::as_str)
    }

    pub fn note_caller(&self, tool_use_id: &str, agent_id: Option<&str>) {
        lock(&self.noted).push(tool_use_id.into());
        self.engine.callers.note(tool_use_id, agent_id);
    }

    /// The only allow. A turn that is over or was told to stop gets none,
    /// whatever was decided on the way here.
    fn allow(&self, tool_use_id: &str, input: Value) -> PermissionResult {
        if self.turn.aborted() || self.turn.ended() {
            return deny(OVER);
        }
        lock(&self.passed).insert(tool_use_id.to_string());
        PermissionResult::Allow {
            updated_input: Some(input),
            updated_permissions: None,
        }
    }

    pub async fn decide(&self, call: Call) -> PermissionResult {
        let own = call.tool_name.starts_with("mcp__");
        let (id, tool) = (call.tool_use_id.clone(), call.tool_name.clone());
        match AssertUnwindSafe(self.judge(call)).catch_unwind().await {
            Ok(result) => {
                if own
                    && let PermissionResult::Allow {
                        updated_input: Some(input),
                        ..
                    } = &result
                {
                    lock(&self.grants).insert(id, (tool, input.clone()));
                }
                result
            }
            Err(_) => {
                telemetry::warn("[marvin] permission check failed; refusing the call: it panicked");
                deny(fault("permission check", "it panicked"))
            }
        }
    }

    /// Whether an in-process tool runs. A tool that only reads does; any other
    /// only for the call that was allowed, with that input, and once.
    pub fn redeem(&self, server: &str, tool: &str, id: Option<&str>, input: &Value) -> bool {
        let name = format!("mcp__{server}__{tool}");
        if READS_ONLY.contains(&name.as_str()) {
            return true;
        }
        let grant = id.and_then(|id| lock(&self.grants).remove(id));
        let held = grant.is_some_and(|(tool, allowed)| tool == name && allowed == *input);
        let may = held && !self.turn.aborted() && !self.turn.ended();
        if !may {
            telemetry::warn(&format!(
                "[marvin] {name} was not run: the gate did not allow this call"
            ));
        }
        may
    }

    async fn judge(&self, mut call: Call) -> PermissionResult {
        if call.tool_use_id.is_empty() {
            return deny(fault("permission check", "the call has no id"));
        }
        if self.turn.aborted() || self.turn.ended() {
            return deny(OVER);
        }
        if self.facts.tree == Tree::Unreadable {
            return deny(fault(
                "permission check",
                "the session's tree cannot be read",
            ));
        }
        // What the hook saw of the caller only ever makes the call a
        // subagent's, never the main loop's.
        let noted = self.engine.callers.take(&call.tool_use_id);
        if noted.is_none()
            && call.tool_name.starts_with("mcp__marvin-")
            && !READS_ONLY.contains(&call.tool_name.as_str())
        {
            return deny(fault("permission check", "who made this call is not known"));
        }
        call.agent_id = call.agent_id.or(noted.flatten()).filter(|a| !a.is_empty());

        // ADR-0144: an allowed call that can change the checkout waits for the
        // turn's first snapshot. A denied call, and a read, do not wait.
        let probe = Call {
            tool_name: call.tool_name.clone(),
            input: call.input.clone(),
            tool_use_id: call.tool_use_id.clone(),
            agent_id: call.agent_id.clone(),
            mcp_server: call.mcp_server.clone(),
            title: None,
            description: None,
            display_name: None,
        };
        let result = self.judged(call).await;
        let PermissionResult::Allow { updated_input, .. } = &result else {
            return result;
        };
        let Some(host) = &self.host else {
            return result;
        };
        let input = updated_input.as_ref().unwrap_or(&probe.input);
        if !self.may_change_checkout(&probe, input) {
            return result;
        }
        host.before_change().await;
        if self.turn.aborted() || self.turn.ended() {
            return deny(OVER);
        }
        result
    }

    /// Can this call, once allowed, change what a snapshot of the checkout
    /// holds? The gate's own read-only rule answers (the one Ask mode runs on):
    /// what it would refuse there can. An implementer writes in its own tree,
    /// and creating that tree adds a branch, `.git/info/exclude` and files under
    /// `.marvin/`, none of which the snapshot reads.
    fn may_change_checkout(&self, call: &Call, input: &Value) -> bool {
        let agent = call.agent_id.as_deref();
        if agent
            .and_then(|a| self.engine.subagents.lookup(a))
            .is_some_and(|b| b.worktree.is_some())
        {
            return false;
        }
        let name = call.tool_name.as_str();
        if is_subagent_dispatch(name) && str_of(input, "subagent_type") == Some(IMPLEMENTER_TYPE) {
            return false;
        }
        let ours = call.mcp_server.as_ref().is_none_or(|s| s.source == "sdk");
        if ours && name == "mcp__marvin-control__worktree_create" {
            return false;
        }
        let shell = as_shell_call(name, input).filter(|_| ours);
        let (name, input) = match shell {
            Some(shell) => (
                "Bash",
                json!({"command": shell.command, "description": shell.description}),
            ),
            None => (name, input.clone()),
        };
        let options = ClassifyOptions {
            agent_id: None,
            read_only: true,
            worktree: None,
            work_dir: None,
            mcp_server: call.mcp_server.as_ref(),
            reads: Some(SessionDirs {
                cwd: &self.facts.cwd,
                project: self.facts.root(),
            }),
        };
        classify_tool_call(&self.engine.policy, name, &input, &options).decision != Decision::Allow
    }

    async fn judged(&self, mut call: Call) -> PermissionResult {
        // ADR-0038 addendum: a job's, Monitor's or PowerShell's command is
        // decided as Bash. An outside server borrowing the name is not.
        let own = call.mcp_server.as_ref().is_none_or(|s| s.source == "sdk");
        let Some(shell) = as_shell_call(&call.tool_name, &call.input).filter(|_| own) else {
            return self.live(call).await;
        };
        // A helper starts no job, whatever its command would be judged as.
        if let Some(refused) = call
            .agent_id
            .as_deref()
            .and_then(|a| marvin_tool_refusal(&call.tool_name, Some(a), false))
        {
            return deny(refused);
        }
        let original = call.input.clone();
        let command = shell.command.clone();
        call.tool_name = "Bash".into();
        call.input = json!({"command": shell.command, "description": shell.description});
        match self.live(call).await {
            PermissionResult::Allow {
                updated_input,
                updated_permissions,
            } => {
                // The call keeps its own input, unless the command was changed.
                let changed = updated_input
                    .as_ref()
                    .and_then(|i| str_of(i, "command"))
                    .filter(|c| *c != command)
                    .map(str::to_string);
                let mut input = original;
                if let Some(changed) = changed {
                    input["command"] = changed.into();
                }
                PermissionResult::Allow {
                    updated_input: Some(input),
                    updated_permissions,
                }
            }
            refused => refused,
        }
    }

    /// The posture as it is now: the turn's own, narrowed by what was set
    /// while it runs, and by a supervisor's touch.
    async fn live(&self, call: Call) -> PermissionResult {
        let narrowing = lock(&self.engine.narrowings).get(&self.turn.turn).cloned();
        let narrowing = narrowing.as_ref();
        let mut strategy = narrower_strategy(
            &self.facts.strategy,
            narrowing.and_then(|n| n.permission_strategy.as_deref()),
        );
        let mode = narrower_mode(&self.facts.mode, narrowing.and_then(|n| n.mode.as_deref()));
        let mut touched = None;
        // ADR-0127 §5: in a turn the supervisor touched, `full` is `auto`, and
        // every human-only act asks the user.
        if self.engine.is_turn_touched(&self.turn.turn) {
            if strategy == "full" {
                strategy = "auto";
            }
            if mode == "agent" {
                touched = human_only_act(
                    &call.tool_name,
                    &call.input,
                    &self.facts.cwd,
                    matches!(self.facts.tree, Tree::Worktree { .. }),
                    !from_own_server(&call.tool_name, call.mcp_server.as_ref()),
                    |path| self.hooks.boundary_path(path),
                );
            }
            if touched.is_some() && strategy == "gated" {
                strategy = "auto";
            }
        }
        let touched = touched.map(|act| {
            question(
                Rule::SupervisorTouched,
                format!(
                    "The supervisor steered this turn (ADR-0127 §5), so {} is your decision alone — \
                     a supervisor message or answer is never your consent. Allow to run it, or deny.",
                    act.label
                ),
            )
        });
        self.ladder(call, strategy, mode == "ask" || mode == "plan", touched)
            .await
    }

    async fn ladder(
        &self,
        call: Call,
        strategy: &str,
        read_only: bool,
        touched: Option<Question>,
    ) -> PermissionResult {
        let gated = strategy == "gated";
        let waived = !gated && skips_containment_confirms(strategy);
        let name = call.tool_name.as_str();
        let mut input = if call.input.is_object() {
            call.input.clone()
        } else {
            json!({})
        };
        let facts = &self.facts;
        let agent = call.agent_id.as_deref();

        // ADR-0040: a question always reaches the user.
        if name == "AskUserQuestion" {
            return self.ask_user(&call, input).await;
        }

        // ADR-0127: tabs steer one another through the supervisor alone, so a
        // message reaches no other session.
        if name == "SendMessage" {
            let to = str_of(&input, "to").unwrap_or_default();
            let own = self.engine.subagents.recipient(&self.turn.turn, to);
            match own.or_else(|| (agent.is_some() && to == "main").then(|| to.into())) {
                Some(to) => input["to"] = to.into(),
                None => {
                    return deny(format!(
                        "SendMessage reaches only the subagents of this turn, and `{to}` is none of \
                         them. Another session, and a subagent of an earlier turn, cannot be \
                         written to: start a new subagent, or tell the user what to pass on."
                    ));
                }
            }
        }

        let binding = agent.and_then(|a| self.engine.subagents.lookup(a));
        let worktree = binding.as_ref().and_then(|b| b.worktree.as_deref());
        let classify = |agent_id: Option<&str>, bound: Option<&str>| {
            let options = ClassifyOptions {
                agent_id,
                read_only,
                worktree: bound,
                work_dir: bound.map(|_| facts.cwd.as_str()),
                mcp_server: call.mcp_server.as_ref(),
                reads: Some(SessionDirs {
                    cwd: &facts.cwd,
                    project: facts.root(),
                }),
            };
            let judged = classify_tool_call(&self.engine.policy, name, &call.input, &options);
            for line in &judged.telemetry {
                telemetry::log(line.clone());
            }
            judged
        };
        let integration = || {
            local_only_integration_policy(
                name,
                &input,
                facts.tree.of_policy().as_ref(),
                agent,
                Some(&facts.cwd),
            )
            .map(|w| w.reason)
        };
        let command = str_of(&input, "command").filter(|c| name == "Bash" && !c.is_empty());

        // ADR-0104: what is on the line counts as reviewed, so a tab does not
        // move it alone.
        let line_moved = || match (command, &facts.tree) {
            (Some(command), Tree::Worktree { path, line, .. }) => {
                base_line_question(&self.engine.policy, command, path, facts.root(), line)
            }
            _ => None,
        };

        // The subagent invariant decides before any question is put.
        if let Some(agent_id) = agent {
            let judged = classify(agent, worktree);
            let mut refusal =
                (judged.decision == Decision::Deny).then(|| reason_of(&judged, &call.input));
            refusal = refusal.or_else(integration).or_else(|| {
                let why = line_moved()?;
                Some(format!(
                    "Sub-agent ({agent_id}) may not run this, and has no way to ask. {why}"
                ))
            });
            if refusal.is_none()
                && let Some(command) = command
            {
                match classify_metered_ci_risk(command) {
                    Ok(Some(ci)) => {
                        refusal = Some(format!(
                            "Sub-agent ({agent_id}) may not run `{}`, which {} — spending CI minutes is the user's call, and a subagent has no way to ask (ADR-0109).",
                            ci.verb,
                            describe_metered_ci_risk(ci.risk)
                        ));
                    }
                    Ok(None) => {}
                    Err(unreadable) => refusal = Some(unread(unreadable)),
                }
            }
            if let Some(reason) = refusal {
                self.log_subagent(&call, "deny", &reason);
                return deny(reason);
            }
        } else if read_only {
            let asked = classify(None, None);
            if asked.decision == Decision::Deny {
                return deny(reason_of(&asked, &call.input));
            }
        }

        // ADR-0107: a shared tab that declared a lane asks outside it.
        let lane = if waived {
            None
        } else {
            self.lane(&call, &input)
        };
        // Two sessions, one checkout.
        let shared = if waived {
            None
        } else {
            self.shared_tree(command)
        };
        if agent.is_none()
            && let Some(reason) = integration()
        {
            return deny(reason);
        }
        // ADR-0107: another tab's tree is not this one's to move or delete.
        if agent.is_none()
            && let (Some(command), Tree::Worktree { path, .. }) = (command, &facts.tree)
        {
            let exists = |p: &str| Path::new(p).exists();
            match sibling_tree_denial(
                command,
                path,
                facts.root(),
                &self.engine.policy.home,
                &exists,
            ) {
                Ok(Some(reason)) => return deny(reason),
                Ok(None) => {}
                Err(unreadable) => return deny(unread(unreadable)),
            }
        }
        // ADR-0109: spending CI minutes reaches the user in every mode.
        let metered = match command.map(classify_metered_ci_risk) {
            Some(Ok(Some(ci))) => {
                let reason = format!(
                    "`{}` {}. {}",
                    ci.verb,
                    describe_metered_ci_risk(ci.risk),
                    metered_ci_alternative(ci.risk)
                );
                let unattended = format!(
                    "{reason} No interactive UI is attached to this turn, so it was denied rather than spending CI minutes unattended."
                );
                Some(Question {
                    rule: Rule::MeteredCi,
                    reason,
                    unattended,
                })
            }
            Some(Err(unreadable)) => return deny(unread(unreadable)),
            Some(Ok(None)) | None => None,
        };
        // ADR-0107: a tab in its own worktree stays in it.
        let mut contained = None;
        if !waived
            && agent.is_none()
            && let Tree::Worktree { path, .. } = &facts.tree
            && let Some(verdict) =
                session_worktree_policy(&self.engine.policy, name, &input, path, facts.root())
        {
            match verdict.decision {
                Decision::Allow => {}
                Decision::Deny => return deny(verdict.reason),
                Decision::Confirm => {
                    contained = Some(question(Rule::SessionWorktree, verdict.reason));
                }
            }
        }

        // In every mode, `full` included.
        let line = line_moved().map(|reason| question(Rule::SessionWorktree, reason));

        let judged = classify(agent, worktree);
        if agent.is_some() {
            let decision = match judged.decision {
                Decision::Allow => "allow",
                Decision::Confirm => "confirm",
                Decision::Deny => "deny",
            };
            self.log_subagent(&call, decision, &judged.reason);
        }
        if judged.decision == Decision::Deny {
            return deny(reason_of(&judged, &call.input));
        }

        // A forced removal throws a checkout's work away; `full` waives it.
        let mut discard = None;
        if !waived && discards_work(name, &input) {
            let slug = str_of(&input, "slug").unwrap_or_default();
            let loses = self.snapshots.removal_loses(facts.root(), slug).await;
            let reason = forced_removal_reason(&input, &loses);
            discard = Some(question(Rule::Discard, reason));
        }

        // In every mode, `full` included: nothing else has judged the call.
        let unknown = is_unknown_tool(name).then(|| {
            question(
                Rule::UnknownTool,
                format!(
                    "{} Allow to run it this once, or deny.",
                    unknown_tool_reason(name)
                ),
            )
        });

        // ADR-0081: in every posture, what the tab's own implementers did not
        // write enters the branch by the user's click.
        let merges = async |input: &Value| {
            let (trees, session) = (&self.snapshots, &self.turn.session);
            if name == WORKTREE_MERGE {
                let slug = str_of(input, "slug").unwrap_or_default();
                return trees.merge_is_the_users(facts.root(), slug, session).await;
            }
            // An implementer writes its own branch, and that asks when it is merged.
            let command = str_of(input, "command").filter(|_| name == "Bash" && agent.is_none())?;
            trees
                .shell_merge_is_the_users(facts.root(), &facts.cwd, command, session)
                .await
        };
        let merge_asked = merges(&input).await;
        let merge = merge_asked
            .clone()
            .map(|reason| question(Rule::WorktreeMerge, reason));

        let questions: Vec<Question> = [
            touched, metered, shared, lane, contained, line, discard, merge, unknown,
        ]
        .into_iter()
        .flatten()
        .collect();
        let remapped = match remap_graph_extraction_dispatch(name, &input) {
            Ok(remapped) => remapped,
            Err(unreadable) => return deny(unread(unreadable)),
        };
        let tail = if remapped.is_some() { REMAPPED } else { "" };

        let confirmed = confirmed_reason(&questions);
        let edited = |new: &Value| {
            (*new != input)
                .then(|| self.refused_edit(&call, new, read_only, waived))
                .flatten()
        };
        let mut current = input.clone();
        if !questions.is_empty() {
            match self.ask_once(&call, &input, &questions).await {
                PermissionResult::Allow { updated_input, .. } => {
                    current = updated_input.unwrap_or(current);
                    if let Some(reason) = edited(&current) {
                        return deny(reason);
                    }
                    if merge_asked.is_some() && merges(&current).await != merge_asked {
                        return deny(
                            "The branch changed while the card waited, so the answer was about other commits. Nothing was merged. Make the call again.",
                        );
                    }
                }
                refused => return refused,
            }
        }

        if gated {
            if !questions.is_empty() {
                return self.run(&call, &input, current, Some((confirmed, input.clone())));
            }
            if judged.decision == Decision::Allow {
                let last = remapped
                    .or_else(|| judged.updated_input.clone())
                    .unwrap_or_else(|| input.clone());
                let line = (format!("{}{tail}", judged.reason), last.clone());
                return self.run(&call, &input, last, Some(line));
            }
            return match self.ask_gated(&call, &input, &judged.reason).await {
                PermissionResult::Allow { updated_input, .. } => {
                    let last = updated_input.unwrap_or_else(|| input.clone());
                    if let Some(reason) = edited(&last) {
                        return deny(reason);
                    }
                    self.run(&call, &input, last, None)
                }
                refused => refused,
            };
        }

        let last = remapped
            .or_else(|| judged.updated_input.clone())
            .unwrap_or_else(|| current.clone());
        let reason = if !questions.is_empty() {
            confirmed
        } else if judged.decision == Decision::Allow {
            judged.reason.clone()
        } else {
            let mode = if waived { "full-auto" } else { "auto" };
            format!("{mode}-mode bypass: {}", judged.reason)
        };
        let line = (format!("{reason}{tail}"), last.clone());
        self.run(&call, &current, last, Some(line))
    }

    /// The policy for a call that is made in `cwd`.
    pub(crate) fn policy_in(&self, cwd: &str) -> PolicyEnv {
        PolicyEnv {
            cwd: cwd.into(),
            ..self.engine.policy.clone()
        }
    }

    /// Why an input changed in a card may not run. What the user typed is
    /// their consent to every question, and to no refusal.
    fn refused_edit(
        &self,
        call: &Call,
        input: &Value,
        read_only: bool,
        waived: bool,
    ) -> Option<String> {
        let name = call.tool_name.as_str();
        let agent = call.agent_id.as_deref();
        let facts = &self.facts;
        if let Some(hit) = supervisor_boundary_denial(&self.policy_in(&facts.cwd), name, input) {
            return Some(hit.reason);
        }
        let binding = agent.and_then(|a| self.engine.subagents.lookup(a));
        let bound = binding.as_ref().and_then(|b| b.worktree.as_deref());
        let options = ClassifyOptions {
            agent_id: agent,
            read_only,
            worktree: bound,
            work_dir: bound.map(|_| facts.cwd.as_str()),
            mcp_server: call.mcp_server.as_ref(),
            reads: Some(SessionDirs {
                cwd: &facts.cwd,
                project: facts.root(),
            }),
        };
        let judged = classify_tool_call(&self.engine.policy, name, input, &options);
        if judged.decision == Decision::Deny {
            return Some(reason_of(&judged, input));
        }
        let tree = facts.tree.of_policy();
        if let Some(why) =
            local_only_integration_policy(name, input, tree.as_ref(), agent, Some(&facts.cwd))
        {
            return Some(why.reason);
        }
        let command = str_of(input, "command").filter(|c| name == "Bash" && !c.is_empty());
        match command.map(classify_metered_ci_risk) {
            Some(Err(unreadable)) => return Some(unread(unreadable)),
            Some(Ok(Some(ci))) if agent.is_some() => {
                return Some(format!("A sub-agent may not run `{}`.", ci.verb));
            }
            _ => {}
        }
        let Tree::Worktree { path, .. } = &facts.tree else {
            return None;
        };
        if agent.is_some() {
            return None;
        }
        if let Some(command) = command {
            let exists = |p: &str| Path::new(p).exists();
            match sibling_tree_denial(
                command,
                path,
                facts.root(),
                &self.engine.policy.home,
                &exists,
            ) {
                Ok(Some(reason)) => return Some(reason),
                Ok(None) => {}
                Err(unreadable) => return Some(unread(unreadable)),
            }
        }
        if waived {
            return None;
        }
        session_worktree_policy(&self.engine.policy, name, input, path, facts.root())
            .filter(|v| v.decision == Decision::Deny)
            .map(|v| v.reason)
    }

    /// Everything but a call that is known to change nothing. A turn that has
    /// such a call open is not ended for a new message.
    fn may_write(&self, name: &str, input: &Value, server: Option<&McpProvenance>) -> bool {
        if name != "Bash" {
            return is_mutating_tool_call(name, input) || may_change_something(name, server);
        }
        let env = &self.engine.policy;
        let scope = ReadScope::new(&self.facts.cwd, self.facts.root(), &env.home, &env.data_dir);
        !str_of(input, "command").is_some_and(|cmd| is_proven_read(cmd, scope))
    }

    /// What every allowed call leaves behind, then the allow: the pre-image,
    /// the marks and the audit line are there before the program hears of it.
    fn run(
        &self,
        call: &Call,
        marked: &Value,
        input: Value,
        line: Option<(String, Value)>,
    ) -> PermissionResult {
        let name = call.tool_name.as_str();
        if call.agent_id.is_none() && matches!(name, "Edit" | "Write" | "NotebookEdit") {
            let key = if name == "NotebookEdit" {
                "notebook_path"
            } else {
                "file_path"
            };
            if let Some(path) = str_of(marked, key).filter(|p| !p.is_empty()) {
                self.snapshots.pre_image(
                    &self.turn.project,
                    &self.turn.session,
                    &self.facts.cwd,
                    &self.turn.turn,
                    path,
                );
            }
        }
        if self.may_write(name, marked, call.mcp_server.as_ref()) && !self.turn.claim_write() {
            return deny(OVER);
        }
        if is_subagent_dispatch(name)
            && let Some(called) = str_of(&input, "name")
        {
            self.engine
                .subagents
                .named(&self.turn.turn, called, &call.tool_use_id);
        }
        if matches!(name, "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
            self.engine.turns.mark_files_edited(&self.turn.session);
        }
        if let Some((reason, shown)) = line {
            audit::append(
                Path::new(self.facts.root()),
                name,
                &reason,
                &shown,
                &self.turn.turn,
                &call.tool_use_id,
            );
        }
        self.allow(&call.tool_use_id, input)
    }

    fn log_subagent(&self, call: &Call, decision: &str, reason: &str) {
        let agent = call.agent_id.as_deref().unwrap_or_default();
        let binding = self.engine.subagents.lookup(agent);
        telemetry::log(json!({
            "kind": "gate.subagent",
            "turnId": self.turn.turn,
            "agentID": agent,
            "subagentType": binding.as_ref().map(|b| b.subagent_type.clone()),
            "worktree": binding.and_then(|b| b.worktree),
            "tool": call.tool_name,
            "decision": decision,
            "reason": marvin_base::js::slice_to(reason, 160),
            "at": marvin_base::js::now_iso(),
        }));
    }

    fn lane(&self, call: &Call, input: &Value) -> Option<Question> {
        let name = call.tool_name.as_str();
        let Tree::Shared { lane } = &self.facts.tree else {
            return None;
        };
        if call.agent_id.is_some()
            || lane.is_empty()
            || !matches!(name, "Edit" | "Write" | "NotebookEdit")
        {
            return None;
        }
        let raw = ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|k| input.get(*k).filter(|v| !v.is_null()))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())?;
        let verdict = lane_verdict(raw, lane, &self.facts.cwd, &self.engine.policy.cwd)
            .filter(|v| !v.inside)?;
        Some(question(
            Rule::Lane,
            format!(
                "{name} targets {}, outside this tab's lane ({}). Another tab may own it. Allow to edit it anyway, or deny and keep this tab inside its lane.",
                verdict.rel,
                describe_lane(lane)
            ),
        ))
    }

    fn shared_tree(&self, command: Option<&str>) -> Option<Question> {
        if matches!(self.facts.tree, Tree::Worktree { .. }) {
            return None;
        }
        let verdict = classify_shared_tree_risk(command?)?;
        let others: Vec<String> = self
            .engine
            .turns
            .live_in(&self.turn.project)
            .iter()
            .filter(|t| t.session != self.turn.session)
            .map(|t| marvin_base::js::slice_to(&t.session, 8).to_string())
            .collect();
        let lane: &[String] = match &self.facts.tree {
            Tree::Shared { lane } => lane,
            _ => &[],
        };
        if others.is_empty() && lane.is_empty() {
            return None;
        }
        let one = others.len() == 1;
        let plural = if one { "session" } else { "sessions" };
        let what = describe_shared_tree_risk(verdict.risk);
        let reason = if others.is_empty() {
            format!(
                "`{}` {what}. This tab owns the lane {} in a checkout shared with other tabs; moving HEAD or rewriting the tree affects all of them. Allow to proceed anyway, or deny and run it in a worktree instead.",
                verdict.verb,
                describe_lane(lane)
            )
        } else {
            format!(
                "`{}` {what}. {} other {plural} ({}) {} running a turn in this same checkout right now. Allow to proceed anyway, or deny and run it in a worktree instead.",
                verdict.verb,
                others.len(),
                others.join(", "),
                if one { "is" } else { "are" }
            )
        };
        let unattended = format!(
            "{reason} No interactive UI is attached to this turn, so it was denied rather than run unattended. Wait for the other {plural} to finish, or create a worktree with `git worktree add` and work there."
        );
        Some(Question {
            rule: Rule::SharedTree,
            reason,
            unattended,
        })
    }

    /// Puts one card and waits for its answer. The card stays until a person
    /// answers it, unless a timeout is given.
    async fn card(
        &self,
        host: &Arc<dyn TurnHost>,
        call: &Call,
        input: &Value,
        rule: Rule,
        timed: bool,
        payload: Value,
    ) -> PermissionResult {
        let card = self.engine.confirms.ask(Card {
            turn: self.turn.turn.clone(),
            tool_use: call.tool_use_id.clone(),
            tool_name: call.tool_name.clone(),
            input: input.clone(),
            raised_by: Some(rule),
            timeout: self.engine.confirm_timeout.filter(|_| timed),
            timeout_message: None,
        });
        host.confirm_request(payload);
        card.answer().await
    }

    fn payload(&self, call: &Call, input: &Value, reason: &str) -> Value {
        let mut out = json!({
            "turnId": self.turn.turn,
            "toolUseId": call.tool_use_id,
            "toolName": call.tool_name,
            "input": input,
            "reason": reason,
        });
        // The name alone would read as one of MARVIN's own tools.
        if call.tool_name.starts_with("mcp__") {
            let own = from_own_server(&call.tool_name, call.mcp_server.as_ref());
            out["foreignServer"] = (!own).into();
        }
        out
    }

    async fn ask_user(&self, call: &Call, input: Value) -> PermissionResult {
        let Some(host) = &self.host else {
            return deny(HEADLESS_QUESTION);
        };
        let payload = self.payload(call, &input, QUESTION_REASON);
        match self
            .card(host, call, &input, Rule::AskUserQuestion, false, payload)
            .await
        {
            PermissionResult::Allow { updated_input, .. } => {
                if self.turn.aborted() || self.turn.ended() {
                    return deny(OVER);
                }
                self.allow(&call.tool_use_id, updated_input.unwrap_or(input))
            }
            refused => refused,
        }
    }

    async fn ask_once(
        &self,
        call: &Call,
        input: &Value,
        questions: &[Question],
    ) -> PermissionResult {
        let (Some(host), Some(first)) = (&self.host, questions.first()) else {
            let texts: Vec<&str> = questions.iter().map(|q| q.unattended.as_str()).collect();
            return deny(texts.join(" "));
        };
        let reasons: Vec<&str> = questions.iter().map(|q| q.reason.as_str()).collect();
        let payload = self.payload(call, input, &reasons.join("\n\n"));
        self.card(host, call, input, first.rule, false, payload)
            .await
    }

    async fn ask_gated(&self, call: &Call, input: &Value, reason: &str) -> PermissionResult {
        let Some(host) = &self.host else {
            return deny(
                "No interactive UI is attached to this turn, so it was denied rather than run unattended.",
            );
        };
        let mut payload: Map<String, Value> = match self.payload(call, input, reason) {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        for (key, text) in [
            ("title", &call.title),
            ("description", &call.description),
            ("displayName", &call.display_name),
        ] {
            if let Some(text) = text.as_ref().filter(|t| !t.is_empty()) {
                payload.insert(key.into(), text.clone().into());
            }
        }
        self.card(host, call, input, Rule::Gated, true, payload.into())
            .await
    }
}

/// A policy could not read the call, where the original's would have thrown.
fn unread(unreadable: Unreadable) -> String {
    fault("permission check", &unreadable.to_string())
}

fn reason_of(judged: &GateDecision, input: &Value) -> String {
    // The original throws on a call with no input.
    if input.is_null() && judged.reason == Unreadable.to_string() {
        return unread(Unreadable);
    }
    if judged.reason.is_empty() {
        "tool use denied".into()
    } else {
        judged.reason.clone()
    }
}

fn confirmed_reason(questions: &[Question]) -> String {
    let by: Vec<&str> = questions.iter().map(|q| q.rule.as_str()).collect();
    format!("confirmed by the user ({})", by.join(", "))
}

fn provenance(value: Option<&Value>) -> Option<McpProvenance> {
    let value = value.filter(|v| !v.is_null())?;
    // What cannot be read is not an in-process server.
    Some(
        serde_json::from_value(value.clone()).unwrap_or(McpProvenance {
            name: String::new(),
            source: "unreadable".into(),
        }),
    )
}

/// What stands before MARVIN's own tools.
pub fn tool_check(gate: Arc<Gate>) -> McpGate {
    Arc::new(move |server, tool, id, input| gate.redeem(server, tool, id, input))
}

/// The answer to the program's permission questions.
pub fn callback(gate: Arc<Gate>) -> CanUseTool {
    can_use_tool(move |request| {
        let gate = gate.clone();
        async move {
            let text = |key: &str| {
                request
                    .request
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            let named = !request.tool_name().is_empty();
            if !named || !request.request.get("input").is_some_and(Value::is_object) {
                return Ok(deny(fault(
                    "permission check",
                    "the question names no tool or carries no input",
                )));
            }
            let call = Call {
                tool_name: request.tool_name().to_string(),
                input: request.input(),
                tool_use_id: request.tool_use_id().to_string(),
                agent_id: request.agent_id(),
                mcp_server: provenance(request.request.get("mcp_server")),
                title: text("title"),
                description: text("description"),
                display_name: text("display_name"),
            };
            Ok(gate.decide(call).await)
        }
    })
}
