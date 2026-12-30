//! The one state object of the engine (plan 3.3): what lives as long as the
//! process. There are no statics with content.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_policy::PolicyEnv;
use marvin_sessions::activity::Activities;
use marvin_sessions::context_load::Contexts;
use marvin_sessions::cost::CostFile;
use marvin_sessions::keep_awake::KeepAwake;
use marvin_sessions::posture::LiveNarrowings;
use marvin_sessions::transcript::SdkSessionIds;

use crate::confirms::{Confirms, DEFAULT_TIMEOUT};
use crate::host::{Followups, Oversight, Prompts, Runner, StandIn, Surroundings, Trees};
use crate::pending::Pending;
use crate::registry::Turns;
use crate::subagents::{Callers, Subagents};
use crate::supervisor::{Marks, Touches};

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the other packages supply.
#[derive(Clone)]
pub struct Parts {
    pub runner: Arc<dyn Runner>,
    pub prompts: Arc<dyn Prompts>,
    pub trees: Arc<dyn Trees>,
    pub followups: Arc<dyn Followups>,
    pub oversight: Arc<dyn Oversight>,
    pub around: Arc<dyn Surroundings>,
}

impl Parts {
    /// Every part a stand-in, but for the runner.
    pub fn with_runner(runner: Arc<dyn Runner>) -> Self {
        let stand_in = Arc::new(StandIn);
        Self {
            runner,
            prompts: stand_in.clone(),
            trees: stand_in.clone(),
            followups: stand_in.clone(),
            oversight: stand_in.clone(),
            around: stand_in,
        }
    }
}

pub struct Engine {
    pub data: DataDir,
    pub policy: PolicyEnv,
    pub turns: Turns,
    pub confirms: Confirms,
    /// One per chat tab, `session:<id>`, and one per tree.
    pub locks: Locks,
    pub subagents: Subagents,
    pub callers: Callers,
    pub pending: Pending,
    pub activities: Mutex<Activities>,
    /// How full the running turns' contexts are.
    pub contexts: Mutex<Contexts>,
    pub sdk_ids: Mutex<SdkSessionIds>,
    pub cost: Arc<CostFile>,
    pub narrowings: Mutex<LiveNarrowings>,
    pub(crate) touches: Mutex<Touches>,
    /// Of ended turns that were not only the user's, by turn id.
    pub(crate) marked: Mutex<HashMap<String, Marks>>,
    pub parts: Parts,
    /// `MARVIN_CONFIRM_TIMEOUT_MS`; nothing: no card times out.
    pub confirm_timeout: Option<Duration>,
    stopping: AtomicBool,
}

impl Engine {
    pub fn new(
        data: DataDir,
        policy: PolicyEnv,
        parts: Parts,
        keep_awake: Option<Arc<KeepAwake>>,
    ) -> Self {
        Self {
            pending: Pending::new(data.clone()),
            data,
            policy,
            turns: Turns::new(keep_awake),
            confirms: Confirms::default(),
            locks: Locks::default(),
            subagents: Subagents::default(),
            callers: Callers::default(),
            activities: Mutex::default(),
            contexts: Mutex::default(),
            sdk_ids: Mutex::default(),
            cost: Arc::default(),
            narrowings: Mutex::default(),
            touches: Mutex::new(HashMap::new()),
            marked: Mutex::default(),
            parts,
            confirm_timeout: Some(DEFAULT_TIMEOUT),
            stopping: AtomicBool::new(false),
        }
    }

    /// No turn starts after this.
    pub fn begin_stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Waits for the running turns to write their ends, at most `grace`. What
    /// still runs then is marked interrupted at the next start.
    pub async fn wind_down(&self, grace: Duration) {
        let end = tokio::time::Instant::now() + grace;
        while !self.turns.running().is_empty() && tokio::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
