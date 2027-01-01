//! The machine-wide gate of graph refreshes (`refresh-gate.ts`): a few at once
//! (one by default), the rest wait their turn, none when memory is short.

use marvin_base::spawn::Start as _;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use marvin_base::js;
use tokio::sync::watch;

use crate::exec::{self, Run};
use crate::graphify::var;
use crate::read::bounded;
use crate::steps::stamped;

pub const DEFAULT_MAX: u64 = 1;
pub const DEFAULT_MIN_FREE_PCT: u64 = 30;
pub const STALE_MS: i64 = 10 * 60 * 1000;
const SKIP_LOG_EVERY_MS: i64 = 60 * 1000;

/// `MARVIN_GRAPH_REFRESH_MAX`: integer 1..4, anything else is the default.
pub fn refresh_max(env: &[(String, String)]) -> usize {
    bounded(var(env, "MARVIN_GRAPH_REFRESH_MAX"), 1, 4, DEFAULT_MAX) as usize
}

/// `MARVIN_GRAPH_REFRESH_MIN_FREE_PCT`: integer 5..90, else the default.
pub fn refresh_min_free_pct(env: &[(String, String)]) -> u64 {
    bounded(
        var(env, "MARVIN_GRAPH_REFRESH_MIN_FREE_PCT"),
        5,
        90,
        DEFAULT_MIN_FREE_PCT,
    )
}

fn total_memory() -> Option<f64> {
    static TOTAL: OnceLock<Option<f64>> = OnceLock::new();
    *TOTAL.get_or_init(|| {
        let out = marvin_base::spawn::command("/usr/sbin/sysctl", None)
            .args(["-n", "hw.memsize"])
            .start_output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    })
}

fn pages_of(out: &str, label: &str) -> f64 {
    out.lines()
        .find_map(|l| l.strip_prefix(label)?.strip_prefix(':'))
        .map(|rest| {
            let digits: String = js::trim(rest)
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().unwrap_or(0.0)
        })
        .unwrap_or(0.0)
}

/// Memory that can be had without paging, in percent; `None` when unknown.
pub fn percent_of(vm_stat: &str, total: f64) -> Option<f64> {
    let page: f64 = vm_stat
        .split_once("page size of ")
        .and_then(|(_, rest)| rest.split_once(' '))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or(16384.0);
    let available: f64 = [
        "Pages free",
        "Pages inactive",
        "Pages speculative",
        "Pages purgeable",
    ]
    .iter()
    .map(|label| pages_of(vm_stat, label))
    .sum();
    (total > 0.0).then(|| (available * page / total * 100.0).min(100.0))
}

pub async fn available_memory_pct() -> Option<f64> {
    let out = exec::run(Run {
        timeout: Duration::from_secs(3),
        ..Run::new("/usr/bin/vm_stat", &[], &[])
    })
    .await
    .ok()?;
    percent_of(&out.stdout, total_memory()?)
}

pub type Running = Pin<Box<dyn Future<Output = ()> + Send>>;
/// Starts the child and gives what ends with it; `None` when it did not start.
pub type Start = Box<dyn FnOnce() -> Option<Running> + Send>;

pub type FreePct = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<f64>> + Send>> + Send + Sync>;

/// The clock, the memory reader and the log, replaceable by a test.
#[derive(Clone)]
pub struct Deps {
    pub free_pct: FreePct,
    pub now: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub log: Arc<dyn Fn(&str) + Send + Sync>,
}

impl Default for Deps {
    fn default() -> Self {
        Deps {
            free_pct: Arc::new(|| Box::pin(available_memory_pct())),
            now: Arc::new(js::now_ms),
            log: Arc::new(|line| println!("{}", stamped("graph-refresh", line))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Started,
    Queued,
    Coalesced,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Started => "started",
            Outcome::Queued => "queued",
            Outcome::Coalesced => "coalesced",
        }
    }
}

/// How long the job ran in milliseconds, `None` when it never did.
pub type Done = watch::Receiver<Option<Option<i64>>>;

pub async fn finished(mut done: Done) -> Option<i64> {
    match done.wait_for(Option::is_some).await {
        Ok(value) => (*value).flatten(),
        Err(_) => None,
    }
}

pub struct Request {
    pub outcome: Outcome,
    pub done: Done,
}

struct Job {
    key: String,
    start: Start,
    queued_at: i64,
    settle: watch::Sender<Option<Option<i64>>>,
    done: Done,
}

#[derive(Default)]
struct State {
    running: Vec<(String, Done)>,
    queue: VecDeque<Job>,
    last_skip_log: Option<i64>,
}

#[derive(Clone)]
pub struct Gate {
    state: Arc<Mutex<State>>,
    deps: Deps,
    max: usize,
    min_free: u64,
}

impl Gate {
    pub fn new(env: &[(String, String)], deps: Deps) -> Gate {
        Gate {
            state: Arc::default(),
            deps,
            max: refresh_max(env),
            min_free: refresh_min_free_pct(env),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `{running, queued, max}`.
    pub fn status(&self) -> (usize, usize, usize) {
        let state = self.state();
        (state.running.len(), state.queue.len(), self.max)
    }

    /// Ask for a refresh. It runs when a slot is free and memory allows.
    pub fn request(&self, key: &str, start: Start) -> Request {
        let mut state = self.state();
        let existing = state
            .running
            .iter()
            .map(|(k, done)| (k, done))
            .chain(state.queue.iter().map(|j| (&j.key, &j.done)))
            .find(|(k, _)| *k == key)
            .map(|(_, done)| done.clone());
        if let Some(done) = existing {
            (self.deps.log)(&format!("coalesced key={key}"));
            return Request {
                outcome: Outcome::Coalesced,
                done,
            };
        }
        let (settle, done) = watch::channel(None);
        let job = Job {
            key: key.to_string(),
            start,
            queued_at: (self.deps.now)(),
            settle,
            done: done.clone(),
        };
        if state.running.len() < self.max && state.queue.is_empty() {
            self.launch(&mut state, job);
            return Request {
                outcome: Outcome::Started,
                done,
            };
        }
        state.queue.push_back(job);
        (self.deps.log)(&format!(
            "queued key={key} running={} queued={}",
            state.running.len(),
            state.queue.len()
        ));
        Request {
            outcome: Outcome::Queued,
            done,
        }
    }

    fn launch(&self, state: &mut State, job: Job) {
        state.running.push((job.key.clone(), job.done.clone()));
        let gate = self.clone();
        tokio::spawn(async move { gate.run(job).await });
    }

    async fn run(&self, job: Job) {
        let Job {
            key, start, settle, ..
        } = job;
        let free = (self.deps.free_pct)().await;
        if let Some(free) = free.filter(|f| *f < self.min_free as f64) {
            let now = (self.deps.now)();
            let mut state = self.state();
            if state
                .last_skip_log
                .is_none_or(|at| now - at >= SKIP_LOG_EVERY_MS)
            {
                state.last_skip_log = Some(now);
                (self.deps.log)(&format!(
                    "skipped-low-memory key={key} available={free:.0}% min={}%",
                    self.min_free
                ));
            }
            drop(state);
            return self.release(&key, &settle, None);
        }
        let started = (self.deps.now)();
        let Some(running) = start() else {
            return self.release(&key, &settle, None);
        };
        {
            let state = self.state();
            (self.deps.log)(&format!(
                "started key={key} running={} queued={}",
                state.running.len(),
                state.queue.len()
            ));
        }
        running.await;
        let ms = (self.deps.now)() - started;
        (self.deps.log)(&format!("finished key={key} duration={ms}ms"));
        self.release(&key, &settle, Some(ms));
    }

    /// Give the slot back, on every path.
    fn release(&self, key: &str, settle: &watch::Sender<Option<Option<i64>>>, ms: Option<i64>) {
        let mut state = self.state();
        state.running.retain(|(k, _)| k != key);
        // The sender's receivers may all be gone.
        let _ = settle.send(Some(ms));
        self.pump(&mut state);
    }

    fn pump(&self, state: &mut State) {
        while state.running.len() < self.max {
            let Some(job) = state.queue.pop_front() else {
                return;
            };
            let waited = (self.deps.now)() - job.queued_at;
            if waited > STALE_MS {
                (self.deps.log)(&format!("dropped-stale key={} waited={waited}ms", job.key));
                let _ = job.settle.send(Some(None));
                continue;
            }
            self.launch(state, job);
        }
    }
}
