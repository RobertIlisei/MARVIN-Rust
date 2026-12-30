//! What the other packages give a turn. The stand-ins, for what is not wired,
//! refuse where a rule would decide and do nothing, saying so, elsewhere.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};

use marvin_claude::{HookCallback, McpServer, hook};
use marvin_hooks::OwnConsequence;
use marvin_sessions::attention::ChainCapRefusal;
use marvin_turns::host::{BoxFuture, RunInput};
use marvin_turns::telemetry;
use serde_json::{Value, json};

/// What a turn is, for the parts that are made for one.
#[derive(Debug, Clone, Default)]
pub struct TurnStart {
    pub project: String,
    pub session: String,
    pub turn: String,
    pub message: String,
    pub cwd: String,
    pub work_dir: String,
    pub mode: String,
    pub model: String,
    pub advisor_model: String,
    pub resume: Option<String>,
    /// A wakeup of a tab that already asked the graph (ADR-0124).
    pub oriented_earlier: bool,
    /// The message is the supervisor's, not the user's.
    pub by_supervisor: bool,
    /// Nor is it when another program than the app sent it.
    pub external: bool,
}

/// A tab's graph calls against its source reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphCounts {
    pub graph_calls: u64,
    pub file_reads: u64,
    pub bash_reads: u64,
}

/// What the runner saw of a turn, for the guards at its end.
#[derive(Debug, Clone, Default)]
pub struct Closing {
    pub ok: bool,
    pub final_text: String,
    pub armed_wakeup: bool,
    pub armed_job: bool,
    pub asked_user_question: bool,
    /// The last `TodoWrite` list of the turn.
    pub todos: Option<Value>,
    pub edited_paths: Vec<String>,
    pub edited_adrs: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Closed {
    /// The closing guard found the scope-met claim unsupported.
    pub scope_rejected: bool,
}

/// The design rules of one turn (P4).
pub trait TurnRules: Send + Sync {
    /// The PreToolUse design hook. It may refuse; it never allows.
    fn design(&self) -> HookCallback;
    fn after_tool(&self) -> Vec<HookCallback> {
        Vec::new()
    }
    fn after_failure(&self) -> Vec<HookCallback> {
        Vec::new()
    }
    fn stop(&self) -> Vec<HookCallback> {
        Vec::new()
    }
    /// Whether one of MARVIN's working rules is on in this project (ADR-0158).
    fn rule_on(&self, _id: &str) -> bool {
        true
    }
    fn spine_reminder(&self) -> Option<String> {
        None
    }
    fn skills_reminder(&self) -> Option<String> {
        None
    }
    /// The engine made the turn's first graph call itself, and this is what it
    /// said.
    fn oriented<'a>(&'a self, _query: &'a str, _answer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
    /// The program's first message, which says what the turn has loaded.
    fn loaded(&self, _init: &Value) {}
    fn compacted(&self) {}
    /// What the turn has counted so far.
    fn graph_counts(&self) -> GraphCounts {
        GraphCounts::default()
    }
    /// The turn is over: what was held for it is let go and its guards run.
    fn close(
        &self,
        _closing: Closing,
        _follow_up: Option<Arc<dyn FollowUp>>,
    ) -> BoxFuture<'_, Closed> {
        Box::pin(std::future::ready(Closed::default()))
    }
}

pub trait Hooks: Send + Sync {
    /// The ship-review gate's path list: why a path needs a review.
    fn boundary_path(&self, rel: &str) -> Option<String>;
    fn turn(&self, turn: &TurnStart) -> Arc<dyn TurnRules>;
}

/// The pre-image of a file and the implementers' trees (P5).
pub trait Snapshots: Send + Sync {
    fn pre_image(&self, project: &str, session: &str, cwd: &str, turn: &str, path: &str);
    /// The paths of the registered worktrees.
    fn worktrees(&self, _work_dir: &str) -> Vec<String> {
        Vec::new()
    }
    fn bind_task(&self, _work_dir: &str, _worktree: &str, _task_id: &str) {}
    /// What a forced removal of this tree would throw away, for its card.
    fn removal_loses<'a>(&'a self, _work_dir: &'a str, _slug: &'a str) -> BoxFuture<'a, String> {
        Box::pin(std::future::ready(
            "What it holds could not be read.".to_string(),
        ))
    }
    /// Why merging this tree's branch is the user's decision and not this
    /// session's, or nothing.
    fn merge_is_the_users<'a>(
        &'a self,
        _work_dir: &'a str,
        _slug: &'a str,
        _session: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(std::future::ready(Some(
            "Merge this branch? Whose work it is could not be read.".into(),
        )))
    }
    /// The same for what a shell command takes into the branch it runs on.
    fn shell_merge_is_the_users<'a>(
        &'a self,
        work_dir: &'a str,
        cwd: &'a str,
        command: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Option<String>>;
    /// An implementer finished: the record to announce, if its branch holds any.
    fn finished<'a>(
        &'a self,
        _work_dir: &'a str,
        _task_id: &'a str,
    ) -> BoxFuture<'a, Option<Value>> {
        Box::pin(std::future::ready(None))
    }
    /// What a tab in its own worktree adds to the environment: the project's
    /// variables and its ports.
    fn tree_env(&self, _work_dir: &str, _worktree: &str) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// Told when the chain cap refuses a follow-up (ADR-0130).
pub type OnChainCap = Arc<dyn Fn(ChainCapRefusal) + Send + Sync>;

/// What a turn arms its follow-ups through, under its own settings (P6).
pub trait FollowUp: Send + Sync {
    /// The `marvin-control` server. `skills` is the folder of MARVIN's own
    /// skills this turn loads: its jobs may read it.
    fn server(&self, skills: Option<&Path>) -> Option<McpServer>;
    /// A promise to look again that nothing backs gets its wakeup.
    fn check_back(&self, closing: &Closing);
    /// The corrective turn of the close guard: the wakeup's id, or why none.
    fn reconcile(&self, reason: &str, prompt: &str) -> Result<String, String>;
    /// The parked items about this tab's own changes it must still answer.
    fn own_consequences<'a>(&'a self, closing: &'a Closing) -> BoxFuture<'a, Vec<OwnConsequence>>;
}

/// What outlives a turn (P6).
pub trait After: Send + Sync {
    /// Nothing for a turn with no project or no tab.
    fn turn(&self, _input: &RunInput, _capped: OnChainCap) -> Option<Arc<dyn FollowUp>> {
        None
    }
    fn graph_calls(&self, _project: &str, _session: &str) -> u64 {
        0
    }
    fn count_live(
        &self,
        _project: &str,
        _session: &str,
        _read: Box<dyn Fn() -> GraphCounts + Send + Sync>,
    ) {
    }
    fn fold_turn(&self, _project: &str, _session: &str, _turn: GraphCounts) {}
}

/// MARVIN's own plugins of a turn, ahead of the ones the project enabled.
pub trait Extras: Send + Sync {
    /// MARVIN's core skills, the project's own, the code navigation servers.
    fn plugins(&self, _work_dir: &str, _cwd: &str) -> Vec<PathBuf> {
        Vec::new()
    }
}

pub const NO_RULES: &str = "MARVIN Rust does not run tools yet: its design rules are not ported. \
    The call was not run.";

struct Refusing;

impl TurnRules for Refusing {
    fn design(&self) -> HookCallback {
        hook(|input, _| async move {
            // No design rule refuses a question to the user.
            if input["tool_name"] == "AskUserQuestion" {
                return Ok(json!({}));
            }
            Ok(json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": NO_RULES,
            }}))
        })
    }
}

/// The stand-ins.
#[derive(Default)]
pub struct StandIn {
    said: Once,
}

impl Hooks for StandIn {
    fn boundary_path(&self, _rel: &str) -> Option<String> {
        Some("the path list is not ported".into())
    }

    fn turn(&self, _turn: &TurnStart) -> Arc<dyn TurnRules> {
        Arc::new(Refusing)
    }
}

impl Snapshots for StandIn {
    fn pre_image(&self, _: &str, _: &str, _: &str, _: &str, path: &str) {
        self.said.call_once(|| {
            telemetry::warn(&format!(
                "[marvin] no snapshot is taken (not ported): {}",
                Path::new(path).display()
            ));
        });
    }

    fn shell_merge_is_the_users<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(std::future::ready(None))
    }
}

impl After for StandIn {}
impl Extras for StandIn {}
