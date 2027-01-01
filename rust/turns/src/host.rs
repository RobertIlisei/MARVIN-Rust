//! What the turn core is given by the other packages. Each trait's default is
//! the stand-in: it does nothing, or refuses.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use marvin_sessions::attention::ChainCapRefusal;
use marvin_sessions::posture::ModelCost;
use serde_json::{Map, Value};

use crate::registry::LiveTurn;
use crate::turn_input::TurnInput;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// `RunAgentInput`.
pub struct RunInput {
    pub message: String,
    /// Messages sent while the turn runs.
    pub input: Arc<TurnInput>,
    /// Aborted: the program is to be stopped.
    pub turn: Arc<LiveTurn>,
    pub plan_context: Option<String>,
    pub session_context: Option<String>,
    pub cwd: String,
    pub session_tree: Option<Value>,
    pub work_dir: Option<String>,
    pub model: String,
    pub advisor_model: Option<String>,
    pub advisor_thinking_mode: Option<String>,
    pub turn_id: String,
    pub session_id: Option<String>,
    pub permission_strategy: String,
    pub playwright_enabled: Option<bool>,
    pub mode: Option<String>,
    pub thinking_mode: String,
    pub append_system_prompt: String,
    pub marvin_session_id: String,
    pub project_id: String,
    pub personality: String,
    pub wakeup_depth: Option<i64>,
}

/// `RunAgentResult`.
#[derive(Debug, Clone, Default)]
pub struct RunResult {
    pub ok: bool,
    pub error: Option<String>,
    /// What the app does something about, beside the words of `error`.
    pub code: Option<&'static str>,
    pub session_id: Option<String>,
    pub duration_ms: Option<Value>,
    pub cost_usd: Option<Value>,
    pub token_usage: Option<Value>,
    pub model_usage: Option<Value>,
    pub auth_mode: Option<String>,
    pub permission_denials: Option<u64>,
    pub scope_met: bool,
    pub final_text: Option<String>,
    pub asked_user_question: bool,
    pub chain_cap: Option<ChainCapRefusal>,
    /// The engine stopped the turn on a fault it found itself: an error with
    /// this text, never a Stop, and nothing continues it.
    pub fault: bool,
}

impl RunResult {
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Self::default()
        }
    }
}

/// What runs one turn (P3).
pub trait Runner: Send + Sync {
    /// Why no turn may start in this checkout or project, if none may. Asked
    /// before anything is written there.
    fn refusal(&self, _cwd: &str, _work_dir: Option<&str>) -> Option<String> {
        None
    }
    fn run(&self, input: RunInput, host: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult>;
}

/// What a runner tells the turn core. Each call records and then sends, so the
/// transcript and the stream keep one order.
pub trait TurnHost: Send + Sync {
    /// The snapshot, before the program is started.
    fn before_start(&self) -> BoxFuture<'_, ()>;
    /// Before a call that can change the checkout: until the snapshot is taken
    /// or given up, or the turn is stopped.
    fn before_change(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
    fn event(&self, event: Value);
    fn confirm_request(&self, payload: Value);
    fn worktree_finished(&self, payload: Value);
}

/// `WakeupRecord`, as it is stored: a field this code does not know survives.
#[derive(Debug, Clone, Default)]
pub struct WakeupRecord(pub Map<String, Value>);

impl WakeupRecord {
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }
}

/// A turn that was started and is running.
pub type TurnDone = tokio::task::JoinHandle<()>;

/// What starts turns, called by the schedulers (P6, later P9).
pub trait StartTurn: Send + Sync {
    fn scheduled(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>>;
}

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

/// The system prompt's parts (P8).
pub trait Prompts: Send + Sync {
    /// `buildTurnSystemPrompt`.
    fn system_prompt<'a>(
        &'a self,
        _work_dir: &'a str,
        _personality: &'a str,
        _skip_project_context: bool,
    ) -> BoxFuture<'a, String> {
        ready(String::new())
    }
}

/// A worktree made for a new tab.
pub struct NewTree {
    pub tree: Value,
    pub cwd: String,
    pub setup: Option<Value>,
    /// A closed tab's: cut from the current state, without its earlier branch.
    pub fresh: bool,
}

/// Worktrees and the snapshot of a tree (P5).
pub trait Trees: Send + Sync {
    /// The tree a new tab gets, or why none. Never a shared one instead.
    fn create<'a>(
        &'a self,
        _work_dir: &'a str,
        _session: &'a str,
        _title: Option<&'a str>,
    ) -> BoxFuture<'a, Result<NewTree, String>> {
        ready(Err("worktrees are not available in this engine yet".into()))
    }

    /// The tree of a closed tab that is opened again, when it changes.
    fn reopen<'a>(
        &'a self,
        _work_dir: &'a str,
        _session: &'a str,
        _tree: &'a Value,
        _title: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Option<NewTree>, String>> {
        ready(Ok(None))
    }

    /// The first of the tab's own ports.
    fn port_base(&self, _work_dir: &str, _tree_path: &str) -> Option<u64> {
        None
    }

    /// Names a tab's branch after its first commit: the old and the new name.
    fn name_branch<'a>(
        &'a self,
        _work_dir: &'a str,
        _session: &'a str,
    ) -> BoxFuture<'a, Option<(String, String)>> {
        ready(None)
    }

    fn begin_capture<'a>(
        &'a self,
        _project: &'a str,
        _session: &'a str,
        _turn: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Option<Value>> {
        ready(None)
    }

    /// Until the capture's first snapshot is taken or given up, or `stopped`.
    fn await_capture<'a>(
        &'a self,
        _capture: Value,
        _stopped: BoxFuture<'a, ()>,
    ) -> BoxFuture<'a, ()> {
        ready(())
    }

    fn end_capture(&self, _capture: Value) {}

    /// A rewind holds the tab: a wakeup waits for it.
    fn is_rewinding(&self, _session: &str) -> bool {
        false
    }

    /// A turn has ended and no other is live in the tab: what it recorded
    /// and never wrote can be forgotten.
    fn turn_over(&self, _project: &str, _session: &str) {}
}

/// Wakeups and background jobs (P6).
pub trait Followups: Send + Sync {
    /// Arms a wakeup. The error is why none was armed.
    fn schedule(&self, _request: Value) -> Result<(), String> {
        Err("wakeups are not available in this engine yet".into())
    }

    /// True when the session is busy and the record was armed again.
    fn defer_if_busy(&self, _record: &WakeupRecord, busy: bool) -> bool {
        busy
    }

    fn rearm_preempted(&self, _record: &WakeupRecord, _turn_started_at: i64) {}

    fn note_machine_turn(&self, _session: &str) {}

    /// No automatic turn may follow one of this depth.
    fn at_limit(&self, _depth: i64) -> bool {
        false
    }

    /// The session's own pending jobs and wakeups, and the earliest start.
    fn own_waits(&self, _project: &str, _session: &str) -> (usize, Option<String>) {
        (0, None)
    }

    /// The session waits on a job or a wakeup, anyone's. Not on an answer to
    /// the question it had stopped with: that one does not outlast a turn.
    fn waiting(&self, _session: &str) -> bool {
        false
    }
}

/// The supervisor's part (P9).
pub trait Oversight: Send + Sync {
    /// Why a supervisor's message may not start a turn now: a code and the
    /// reason. Nothing else starts in its session meanwhile.
    fn fire_refusal<'a>(
        &'a self,
        _record: &'a WakeupRecord,
    ) -> BoxFuture<'a, Option<(&'static str, String)>> {
        let why = "the supervisor is not available in this engine yet";
        ready(Some(("refused", why.into())))
    }

    /// That message is gone. Its session is free again.
    fn dropped<'a>(
        &'a self,
        _record: &'a WakeupRecord,
        _code: &'a str,
        _why: &'a str,
    ) -> BoxFuture<'a, ()> {
        ready(())
    }

    /// The mandate category under which the supervisor is given a card that
    /// waits. None: it never gets this card, only the user does.
    fn handed_as(&self, _turn: &str, _tool_use: &str) -> Option<&'static str> {
        None
    }

    fn tab_spend(&self, _project: &str, _cost_usd: Option<f64>) {}
}

/// Models, money and what is refreshed around a turn (ported crates, or later
/// packages: graphs P7, practice P4).
pub trait Surroundings: Send + Sync {
    fn model_costs(&self) -> BoxFuture<'_, Vec<(String, ModelCost)>> {
        ready(Vec::new())
    }

    /// The model of a tab that chose none.
    fn default_model(&self) -> BoxFuture<'_, String> {
        ready(String::new())
    }

    fn provider_is_openrouter(&self) -> bool {
        false
    }

    fn estimated_cost<'a>(
        &'a self,
        _model: &'a str,
        _usage: Option<&'a Value>,
    ) -> BoxFuture<'a, Option<f64>> {
        ready(None)
    }

    fn poll_balance(&self) {}

    fn refresh_tab_graph(&self, _work_dir: &str, _cwd: &str, _source: &'static str) {}

    /// `builtin:prose-question` is off in this project.
    fn prose_question_off(&self, _project: &str) -> bool {
        false
    }

    fn touch_project(&self, _project: &str) {}
}

#[derive(Default)]
pub struct StandIn;

impl Prompts for StandIn {}
impl Trees for StandIn {}
impl Followups for StandIn {}
impl Oversight for StandIn {}
impl Surroundings for StandIn {}
