//! The package as the engine holds it: one object, which the turn core calls
//! through its `Followups` trait and the routes use.

use std::sync::{Arc, OnceLock, Weak};

use marvin_base::paths::DataDir;
use marvin_sessions::watch::own_waits;
use marvin_trees::Trees;
use marvin_turns::engine::Engine;
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use marvin_turns::registry::Event;
use serde_json::{Value, json};

use crate::checkback;
use crate::clock::Clock;
use crate::control::{Control, ControlCtx};
use crate::graph_usage::GraphUsage;
use crate::jobs::Jobs;
use crate::machine::Machine;
use crate::own_consequence::OwnBlocks;
use crate::stop_all;
use crate::supervisor::ledger::Ledger;
use crate::supervisor::state::SupervisorState;
use crate::telemetry;
use crate::wakeups::{Host, MAX_CHAIN_DEPTH, Wakeups};
use crate::watch::WatchMemos;

pub struct Followups {
    pub data: DataDir,
    pub clock: Arc<dyn Clock>,
    pub trees: Trees,
    pub wakeups: Wakeups,
    pub jobs: Jobs,
    /// The limits of the Mac.
    pub machine: Arc<Machine>,
    pub ledger: Arc<Ledger>,
    pub supervisor: SupervisorState,
    pub graph_usage: GraphUsage,
    pub own_blocks: OwnBlocks,
    /// When this engine came up.
    pub(crate) started_at: i64,
    pub(crate) watch_memos: WatchMemos,
    engine: OnceLock<Weak<Engine>>,
}

/// The engine as the scheduler sees it. Weak: the engine holds the scheduler.
struct EngineHost {
    engine: Weak<Engine>,
    trees: Trees,
}

impl Host for EngineHost {
    fn busy(&self, session: &str) -> bool {
        self.engine
            .upgrade()
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()))
    }

    fn rewinding(&self, session: &str) -> bool {
        self.trees.is_rewinding(session)
    }

    fn stopping(&self) -> bool {
        self.engine.upgrade().is_none_or(|e| e.stopping())
    }

    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        Box::pin(async move {
            match self.engine.upgrade() {
                Some(engine) => engine.start_scheduled(record).await,
                None => None,
            }
        })
    }
}

impl Followups {
    /// Must be called inside a tokio runtime. `home` is the user's folder.
    pub fn new(data: DataDir, home: String, clock: Arc<dyn Clock>, trees: Trees) -> Arc<Self> {
        let ledger = Arc::new(Ledger::new(data.clone(), clock.clone()));
        let wakeups = Wakeups::new(data.clone(), clock.clone(), ledger.clone());
        let machine = Machine::new(data.clone());
        let jobs = Jobs::new(
            data.clone(),
            home,
            clock.clone(),
            wakeups.clone(),
            trees.clone(),
            machine.clone(),
        );
        Arc::new(Self {
            machine,
            supervisor: SupervisorState::new(data.clone(), clock.clone()),
            graph_usage: GraphUsage::new(data.clone()),
            own_blocks: OwnBlocks::default(),
            started_at: clock.now_ms(),
            watch_memos: WatchMemos::default(),
            engine: OnceLock::new(),
            data,
            clock,
            trees,
            wakeups,
            jobs,
            ledger,
        })
    }

    /// Once, when the engine that holds this stands.
    pub fn attach(&self, engine: &Arc<Engine>) {
        let weak = Arc::downgrade(engine);
        let _ = self.engine.set(weak.clone());
        self.wakeups.set_host(Arc::new(EngineHost {
            engine: weak.clone(),
            trees: self.trees.clone(),
        }));
        self.ledger.set_announce(Box::new(move |data| {
            if let Some(engine) = weak.upgrade() {
                engine.turns.announce(Event {
                    name: "supervisor.ledger",
                    data: Arc::new(data),
                });
            }
        }));
    }

    /// The check-back guard, for a turn that ended well: a promise to look
    /// again that nothing backs gets its wakeup (ADR-0055). True if one was
    /// armed.
    pub fn arm_check_back(
        &self,
        ctx: &ControlCtx,
        turn: &str,
        final_text: &str,
        armed_wakeup: bool,
        armed_job: bool,
    ) -> bool {
        if ctx.marvin_session_id.is_empty() || ctx.project_id.is_empty() {
            return false;
        }
        let Some(found) = checkback::detect(final_text)
            .filter(|d| !checkback::is_covered(d, armed_wakeup, armed_job))
        else {
            return false;
        };
        let (reason, prompt) = checkback::wakeup_for(&found);
        let request = ctx.request(found.delay_seconds, &reason, &prompt);
        let armed = self.wakeups.schedule(&request);
        let mut fields = json!({
            "kind": "checkback.autoarm",
            "turnId": turn,
            "armed": armed.is_ok(),
            "delaySeconds": found.delay_seconds,
        });
        match &armed {
            Ok(record) => fields["wakeupId"] = record.text("id").unwrap_or_default().into(),
            Err(refusal) => {
                ctx.told_of(refusal, false, &found.quote);
                fields["skipped"] = refusal.error.clone().into();
            }
        }
        telemetry(fields);
        armed.is_ok()
    }

    pub fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    pub fn control(&self) -> Control {
        Control {
            wakeups: self.wakeups.clone(),
            jobs: self.jobs.clone(),
            trees: self.trees.clone(),
            clock: self.clock.clone(),
        }
    }

    /// The start-up work of plan 1.5 that is this package's: the supervisor's
    /// token, then what an earlier engine left. Wakeups are armed by the
    /// caller after the cut-off turns are marked.
    pub async fn start(&self) -> Result<(), String> {
        self.wakeups.arm_all();
        self.supervisor.boot(&self.ledger)?;
        self.jobs.stop_leftovers().await;
        self.jobs.recover_interrupted();
        Ok(())
    }

    /// The engine is stopping.
    pub fn stop_jobs(&self) {
        self.jobs.stop_for_shutdown();
    }

    /// The session's jobs and wakeups as (count, earliest start).
    fn waits(&self, project: &str, session: &str) -> (usize, Option<String>) {
        if session.is_empty() {
            return (0, None);
        }
        let jobs = self.jobs.list(Some(session));
        let wakeups = self.wakeups.list(Some(project), Some(session));
        let starts = jobs.iter().map(|j| j.started_at.as_str()).chain(
            wakeups
                .iter()
                .filter(|w| w.text("author") != Some("supervisor"))
                .filter_map(|w| w.text("createdAt")),
        );
        let (count, since) = own_waits(starts);
        (count, since.map(str::to_string))
    }

    /// The folders other tabs' jobs write into (for the trees' `World`).
    pub fn foreign_job_dirs(&self, session: &str) -> Vec<String> {
        self.jobs.foreign_cwds(session)
    }

    /// What a tab's running job is for.
    pub fn job_running(&self, session: &str) -> Option<String> {
        let job = self.jobs.list(Some(session)).into_iter().next()?;
        Some(if job.reason.is_empty() {
            job.command
        } else {
            job.reason
        })
    }

    pub fn trees_wakeups(&self, project: &str, session: &str) -> Vec<marvin_trees::Wakeup> {
        self.wakeups
            .list(Some(project), Some(session))
            .iter()
            .map(|w| marvin_trees::Wakeup {
                id: w.text("id").unwrap_or_default().into(),
                author: w.text("author").map(Into::into),
                created_at: w.text("createdAt").unwrap_or_default().into(),
            })
            .collect()
    }
}

impl marvin_turns::host::Followups for Followups {
    fn schedule(&self, request: Value) -> Result<(), String> {
        self.wakeups
            .schedule(&request)
            .map(|_| ())
            .map_err(|r| r.error)
    }

    fn defer_if_busy(&self, record: &WakeupRecord, busy: bool) -> bool {
        self.wakeups.defer(record, busy)
    }

    fn rearm_preempted(&self, record: &WakeupRecord, turn_started_at: i64) {
        self.wakeups.rearm_preempted(record, turn_started_at);
    }

    fn note_machine_turn(&self, session: &str) {
        self.wakeups.note_machine_turn(session);
    }

    fn at_limit(&self, depth: i64) -> bool {
        depth >= MAX_CHAIN_DEPTH
    }

    fn own_waits(&self, project: &str, session: &str) -> (usize, Option<String>) {
        self.waits(project, session)
    }

    fn waiting(&self, session: &str) -> bool {
        !session.is_empty()
            && (!self.jobs.list(Some(session)).is_empty()
                || (self.wakeups.list(None, Some(session)).iter()).any(|w| !answers_a_question(w)))
    }
}

/// The supervisor's answer to the question a tab stopped with. It is dropped
/// once another turn has run, so a tab that stops again does not wait on it.
fn answers_a_question(wakeup: &WakeupRecord) -> bool {
    let mark = wakeup.0.get("supervisor");
    mark.is_some_and(|m| m["answers"].is_object())
}

impl stop_all::Turns for EngineTurns {
    fn holds_turn(&self, session: &str) -> bool {
        self.0.turns.get(session).is_some()
    }

    fn cancel(&self, session: &str) -> bool {
        self.0.turns.cancel(session, "stop-all")
    }
}

/// The engine as stop-all sees it.
pub struct EngineTurns(pub Arc<Engine>);
