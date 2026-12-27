//! The supervisor (ADR-0127, ADR-0128): what it may do, the cards it raises,
//! the verbs it acts through, and the user's routes. It ships off.
//!
//! [`runtime`] wakes it from the session feed and runs the queue's opener and
//! the merge pass; this module reaches that through [`Loop`].

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod actions;
pub mod control;
pub mod dispatch;
pub mod facts;
pub mod follows;
pub mod gate;
pub mod inbox;
pub mod locks;
pub mod mcp;
pub mod merge;
pub mod merge_pass;
pub mod messages;
pub mod opener;
pub mod perform;
pub mod policy;
pub mod queue;
pub mod routes;
pub mod runtime;
pub mod scope;
pub mod send;
pub mod shell;
pub mod status;
pub mod touch;
mod util;
pub mod verbs;
pub mod view;
pub mod wake;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_followups::Followups;
use marvin_sessions::meta::{self, Meta};
use marvin_turns::engine::Engine;
use marvin_turns::host::{Oversight, WakeupRecord};
use marvin_turns::registry::Event;
use serde_json::{Value, json};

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
    pub(crate) in_flight: Mutex<HashSet<String>>,
    pub limiter: Mutex<policy::Limiter>,
}

impl Supervisor {
    pub fn new(
        followups: Arc<Followups>,
        loops: Arc<dyn Loop>,
        model_info: ModelInfo,
    ) -> Arc<Self> {
        Arc::new(Self {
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
            in_flight: Mutex::default(),
            limiter: Mutex::default(),
        })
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

    pub fn work_dir(&self, project: &str) -> Option<String> {
        marvin_files::projects::get_project(&self.data, &Value::from(project))
            .ok()
            .flatten()
            .and_then(|p| p["workDir"].as_str().map(str::to_string))
    }
}

/// The turn core's view of the supervisor.
impl Oversight for Supervisor {
    fn fire_refusal(&self, record: &WakeupRecord) -> Option<String> {
        self.queued_refusal(record).map(|r| r.reason)
    }

    fn dropped(&self, record: &WakeupRecord, why: &str) {
        self.ledger_dropped_send(record, why);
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
