//! The supervisor (ADR-0127, ADR-0128): what it may do, the cards it raises,
//! the verbs it acts through, and the user's routes. It ships off.
//!
//! [`runtime`] wakes it from the session feed and runs the queue's opener and
//! the merge pass; this module reaches that through [`Loop`].

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod actions;
pub mod additive;
mod approvals;
mod card_commits;
pub mod command_runs;
pub mod command_starts;
pub mod commands;
mod conflicts;
pub mod control;
pub mod decided;
pub mod dispatch;
mod english;
mod evidence;
pub mod facts;
pub mod follows;
mod forbids;
pub mod gate;
pub mod grants;
pub mod inbox;
mod limits;
pub mod locks;
pub mod mandate;
pub mod mcp;
pub mod merge;
pub mod merge_pass;
pub mod messages;
mod nameable;
mod new_tabs;
pub mod notes;
pub mod opener;
pub mod ordinary;
mod own_words;
pub mod perform;
pub mod places;
pub mod policy;
pub mod program;
pub mod programs;
pub mod pull;
pub mod pull_policy;
pub mod queue;
pub mod ready;
pub mod reasons;
pub mod reminders;
pub mod report;
pub mod rights;
pub mod routes;
pub mod runtime;
pub mod scope;
pub mod send;
pub mod shell;
pub mod starts;
pub mod status;
pub mod stop;
mod tab_card;
pub mod templates;
pub mod touch;
mod util;
pub mod verbs;
pub mod view;
pub mod wake;
pub mod web;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_followups::Followups;
use marvin_sessions::meta::{self, Meta};
use marvin_turns::engine::Engine;
use marvin_turns::host::{BoxFuture, Oversight, WakeupRecord};
use marvin_turns::registry::Event;
use serde_json::{Value, json};

use crate::mandate::Category;

/// What the wake loop, the queue and the merge pass do when this package asks.
/// The stand-in is an engine without them: nothing wakes and nothing runs.
pub trait Loop: std::marker::Send + Sync {
    /// Makes sure the loop listens, before an act that it should see.
    fn ensure(&self) {}

    /// `loop.snapshot(projectId)`: `currentWake`, `queuedEvents`,
    /// `oldestQueuedAt`, `messageRetry`.
    fn snapshot(&self, _project: &str) -> Value {
        json!({"currentWake": null, "queuedEvents": 0, "oldestQueuedAt": null})
    }

    fn note_user_message(&self, _project: &str, _message: &str) {}

    /// The user acted on the supervisor (`onSupervisorControl`).
    fn control(&self, _project: &str, _action: &str) {}

    fn ensure_queue_opener(&self) {}

    fn ensure_merge_runner(&self) {}

    fn stop_merge(&self, _project: &str) {}

    fn kick_merge(&self, _project: &str) {}

    /// A limit of ten minutes stopped an act, which can be tried again then.
    fn held_back(&self, _project: &str, _tab: &str, _key: &str, _until: i64) {}

    /// The opener looks at this project again after so long.
    fn look_again(&self, _project: &str, _in_ms: i64) {}

    /// What starts a program with a model in it.
    fn host(&self) -> Option<Arc<dyn dispatch::Host>> {
        None
    }

    /// What runs now: `wake`, `merge`, `opener`, `command`.
    fn running(&self, _project: &str) -> Vec<&'static str> {
        Vec::new()
    }
}

/// No loop.
pub struct NoLoop;

impl Loop for NoLoop {}

/// `supervisorModelInfo()`: the role's model and effort.
pub type ModelInfo = Box<dyn Fn() -> Value + std::marker::Send + Sync>;

pub struct Supervisor {
    pub followups: Arc<Followups>,
    pub data: DataDir,
    pub(crate) loops: Arc<dyn Loop>,
    pub(crate) model_info: ModelInfo,
    pub(crate) gate_limit: std::sync::OnceLock<std::time::Duration>,
    /// One lock for each file that is read and then written.
    pub(crate) states: Mutex<()>,
    pub(crate) inbox_file: Mutex<()>,
    pub(crate) follow_file: Mutex<()>,
    pub(crate) queue_file: Mutex<()>,
    pub(crate) merge_file: Mutex<()>,
    /// One stop or release at a time.
    pub(crate) stop_file: Mutex<()>,
    pub(crate) opened_file: Mutex<()>,
    /// Held from the last look at a mandate to the effect of its act.
    pub(crate) mandate_file: Mutex<()>,
    pub(crate) refused_mandates: Mutex<HashSet<String>>,
    /// Held from the last look at a named command to its start.
    pub(crate) command_file: Mutex<()>,
    /// One look at a time for what is due.
    pub(crate) starting: Mutex<()>,
    /// This engine ends: no command starts any more.
    pub(crate) ends: AtomicBool,
    /// The starts that wait, and what for.
    pub(crate) waiting_commands: Mutex<HashMap<String, String>>,
    /// The programs over the memory limit that the user was told of.
    pub(crate) told_programs: Mutex<HashSet<String>>,
    /// Why the last look at the programs could not read their sizes.
    pub(crate) programs_error: Mutex<Option<String>>,
    /// One look at a time says what still waits for the user.
    pub(crate) reminding: Mutex<()>,
    /// The projects a web helper works for now.
    pub(crate) looking_up: web::LookingUp,
    pub(crate) report_file: Mutex<()>,
    pub(crate) running_commands: Mutex<HashMap<String, command_runs::Running>>,
    /// The engine can tell the user's own hand from another program's. Without
    /// that nobody can give a mandate, so it does not ask for one.
    keyed: std::sync::atomic::AtomicBool,
    pub(crate) notes_file: Mutex<()>,
    pub(crate) pull_file: Mutex<()>,
    pub(crate) texts_file: Mutex<()>,
    /// The projects where something the supervisor read could not be kept.
    pub(crate) reads_lost: Mutex<HashSet<String>>,
    pub(crate) halts: Mutex<HashMap<String, stop::Halt>>,
    /// The default for new tabs, read once at the start.
    pub(crate) new_tabs: Mutex<HashMap<String, Value>>,
    /// `wakes.json` of each project, as it was read or last written.
    pub(crate) books: Mutex<HashMap<String, Value>>,
    /// `starts.json` of each project.
    pub(crate) starts: Mutex<HashMap<String, starts::Starts>>,
    pub(crate) start_step: std::sync::OnceLock<starts::Step>,
    pub(crate) in_flight: Mutex<HashSet<String>>,
    pub limiter: Mutex<policy::Limiter>,
}

impl Supervisor {
    pub fn new(
        followups: Arc<Followups>,
        loops: Arc<dyn Loop>,
        model_info: ModelInfo,
    ) -> Arc<Self> {
        let made = Arc::new(Self {
            new_tabs: Mutex::new(new_tabs::load(&followups.data)),
            data: followups.data.clone(),
            followups,
            loops,
            model_info,
            gate_limit: std::sync::OnceLock::new(),
            states: Mutex::default(),
            inbox_file: Mutex::default(),
            follow_file: Mutex::default(),
            queue_file: Mutex::default(),
            merge_file: Mutex::default(),
            stop_file: Mutex::default(),
            opened_file: Mutex::default(),
            mandate_file: Mutex::default(),
            refused_mandates: Mutex::default(),
            command_file: Mutex::default(),
            starting: Mutex::default(),
            ends: AtomicBool::default(),
            waiting_commands: Mutex::default(),
            told_programs: Mutex::default(),
            programs_error: Mutex::default(),
            reminding: Mutex::default(),
            looking_up: Mutex::default(),
            report_file: Mutex::default(),
            running_commands: Mutex::default(),
            keyed: Default::default(),
            notes_file: Mutex::default(),
            pull_file: Mutex::default(),
            texts_file: Mutex::default(),
            reads_lost: Mutex::default(),
            halts: Mutex::default(),
            books: Mutex::default(),
            starts: Mutex::default(),
            start_step: std::sync::OnceLock::new(),
            in_flight: Mutex::default(),
            limiter: Mutex::default(),
        });
        made.guard_places();
        made
    }

    /// The app handed this engine the user's key.
    pub fn set_keyed(&self, keyed: bool) {
        self.keyed
            .store(keyed, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn keyed(&self) -> bool {
        self.keyed.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn now_ms(&self) -> i64 {
        self.followups.clock.now_ms()
    }

    pub(crate) fn now_iso(&self) -> String {
        marvin_base::js::iso(self.now_ms())
    }

    pub(crate) fn engine(&self) -> Option<Arc<Engine>> {
        self.followups.engine()
    }

    /// The project's folder in the data directory; never in the project.
    pub fn dir(&self, project: &str) -> Option<PathBuf> {
        is_safe_project_dir(project).then(|| self.data.0.join("supervisor").join(project))
    }

    pub(crate) fn ensure_dir(&self, project: &str) -> Result<PathBuf, String> {
        let dir = self
            .dir(project)
            .ok_or_else(|| format!("invalid projectId: {project:?}"))?;
        util::private_dir(&self.data.0.join("supervisor"))?;
        util::private_dir(&dir)?;
        Ok(dir)
    }

    /// The project event feed.
    pub(crate) fn announce(&self, name: &'static str, data: Value) {
        if let Some(engine) = self.engine() {
            engine.turns.announce(Event {
                name,
                data: Arc::new(data),
            });
        }
    }

    pub fn state(&self, project: &str) -> Value {
        self.followups.supervisor.get(project)
    }

    pub fn is_supervisor_session(&self, session: &str) -> bool {
        self.followups.supervisor.is_supervisor_session(session)
    }

    pub(crate) fn meta(&self, project: &str, session: &str) -> Option<Meta> {
        meta::read_session_meta(&self.data, project, session)
            .ok()
            .flatten()
    }

    /// The title in the tab's record; a closed tab has it too.
    pub(crate) fn tab_title(&self, project: &str, session: &str) -> Value {
        self.meta(project, session)
            .and_then(|m| m.get("title").cloned())
            .unwrap_or(Value::Null)
    }

    pub fn work_dir(&self, project: &str) -> Option<String> {
        marvin_files::projects::get_project(&self.data, &Value::from(project))
            .ok()
            .flatten()
            .and_then(|p| p["workDir"].as_str().map(str::to_string))
    }
}

/// The turn core's view of the supervisor.
impl Oversight for Supervisor {
    fn fire_refusal<'a>(
        &'a self,
        record: &'a WakeupRecord,
    ) -> BoxFuture<'a, Option<(&'static str, String)>> {
        Box::pin(async move {
            let refused = self.queued_refusal(record).await?;
            Some((refused.code, refused.reason))
        })
    }

    fn dropped<'a>(
        &'a self,
        record: &'a WakeupRecord,
        code: &'a str,
        why: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(self.message_dropped(record, code, why))
    }

    fn handed_as(&self, turn: &str, tool_use: &str) -> Option<&'static str> {
        self.card_category(turn, tool_use).map(Category::as_str)
    }

    fn tab_spend(&self, project: &str, cost_usd: Option<f64>) {
        self.note_tab_spend(project, cost_usd);
    }
}

impl Supervisor {
    /// `POST /api/sessions/close` with what closing a tab ends here: its
    /// follows. The app routes to this instead of the followups' handler.
    pub async fn close_tab(&self, body: &[u8]) -> marvin_files::reply::Reply {
        let reply = self.followups.close_post(body).await;
        let asked = marvin_base::json::parse(&String::from_utf8_lossy(body)).unwrap_or(Value::Null);
        let text = |key: &str| {
            asked[key]
                .as_str()
                .map_or("", marvin_base::js::trim)
                .to_string()
        };
        let (project, session) = (text("projectId"), text("marvinSessionId"));
        if reply.status == 200 {
            self.end_follows(&project, |f| f["sessionId"] == session.as_str(), "closed");
        }
        reply
    }
}
