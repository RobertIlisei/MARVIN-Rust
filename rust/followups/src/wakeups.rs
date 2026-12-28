//! `wakeup-scheduler.ts` (ADR-0031): timers that start a turn later, kept on
//! disk so that a restart arms them again.
//!
//! A record is taken off the disk before its turn is started, so it fires once
//! at most. A process that dies between the two loses it, as the original does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{fsx, js, json};
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::clock::Clock;
use crate::supervisor::ledger::Ledger;
use crate::{lock, warn};

pub const MIN_DELAY_SECONDS: i64 = 60;
pub const MAX_DELAY_SECONDS: i64 = 86_400;
pub const MAX_PENDING_PER_SESSION: usize = 5;
pub const MAX_CHAIN_DEPTH: i64 = 8;
pub const FIRE_DEFER_BACKOFF_MS: i64 = 20_000;
pub const MAX_FIRE_DEFERRALS: i64 = 60;
pub const MAX_JOB_DONE_DEFERRALS: i64 = 6 * 60 * 60 * 1000 / FIRE_DEFER_BACKOFF_MS;
pub const JOB_DONE_REASON_PREFIX: &str = "background job done:";
pub const MIN_MACHINE_TURN_SPACING_MS: i64 = 60_000;
const STALE_AFTER_MS: i64 = MAX_DELAY_SECONDS * 1000;

/// What the scheduler asks of the engine.
pub trait Host: Send + Sync {
    /// A turn of this tab is running.
    fn busy(&self, session: &str) -> bool;
    /// A rewind is rewriting what a turn would resume.
    fn rewinding(&self, _session: &str) -> bool {
        false
    }
    /// The engine is going down: nothing starts.
    fn stopping(&self) -> bool {
        false
    }
    /// Starts the turn; answers once it has started, never when it ends.
    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>>;
}

/// Why none was armed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub error: String,
    /// The chain-depth refusal (ADR-0130).
    pub chain_depth: bool,
}

impl Refusal {
    fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            chain_depth: false,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ArmStats {
    pub armed: usize,
    pub fired_immediately: usize,
    pub dropped: usize,
}

type Step = Box<dyn Fn(&str) + Send + Sync>;

struct Inner {
    data: DataDir,
    clock: Arc<dyn Clock>,
    ledger: Arc<Ledger>,
    runtime: Handle,
    host: OnceLock<Arc<dyn Host>>,
    /// The one lock of the wakeup files.
    files: Mutex<()>,
    timers: Mutex<HashMap<String, (u64, AbortHandle)>>,
    generation: AtomicU64,
    last_machine: Mutex<HashMap<String, i64>>,
    armed: AtomicBool,
    step: OnceLock<Step>,
}

#[derive(Clone)]
pub struct Wakeups {
    inner: Arc<Inner>,
}

fn id_of(record: &WakeupRecord) -> &str {
    record.text("id").unwrap_or_default()
}

fn number(record: &WakeupRecord, key: &str) -> Option<i64> {
    let n = record.0.get(key)?.as_f64()?;
    #[allow(clippy::cast_possible_truncation)]
    Some(n as i64)
}

pub fn is_job_done(record: &WakeupRecord) -> bool {
    record
        .text("reason")
        .is_some_and(|r| r.starts_with(JOB_DONE_REASON_PREFIX))
}

fn by_supervisor(record: &WakeupRecord) -> bool {
    record.text("author") == Some("supervisor")
}

impl Wakeups {
    /// Must be called inside a tokio runtime, which the timers then run on.
    pub fn new(data: DataDir, clock: Arc<dyn Clock>, ledger: Arc<Ledger>) -> Self {
        Self {
            inner: Arc::new(Inner {
                data,
                clock,
                ledger,
                runtime: Handle::current(),
                host: OnceLock::new(),
                files: Mutex::default(),
                timers: Mutex::default(),
                generation: AtomicU64::new(0),
                last_machine: Mutex::default(),
                armed: AtomicBool::new(false),
                step: OnceLock::new(),
            }),
        }
    }

    /// Once, when the engine stands.
    pub fn set_host(&self, host: Arc<dyn Host>) {
        let _ = self.inner.host.set(host);
    }

    /// The named points of a firing (the crash test).
    pub fn set_step(&self, step: Step) {
        let _ = self.inner.step.set(step);
    }

    fn step(&self, name: &str) {
        if let Some(step) = self.inner.step.get() {
            step(name);
        }
    }

    fn dir(&self) -> std::path::PathBuf {
        self.inner.data.0.join("wakeups")
    }

    fn file(&self, project: &str) -> Option<std::path::PathBuf> {
        is_safe_project_dir(project).then(|| self.dir().join(format!("{project}.json")))
    }

    /// An unsafe id, or a file that cannot be read, is no wakeups.
    fn read(&self, project: &str) -> Vec<WakeupRecord> {
        let Some(path) = self.file(project) else {
            return Vec::new();
        };
        let Ok(text) = fsx::read_text(&path) else {
            return Vec::new();
        };
        let parsed = json::parse(&text);
        let Some(all) = parsed
            .as_ref()
            .and_then(|v| v.get("wakeups"))
            .and_then(Value::as_array)
        else {
            return Vec::new();
        };
        // The original throws on a null row and runs none of the file.
        if all.iter().any(Value::is_null) {
            return Vec::new();
        }
        all.iter()
            .filter_map(Value::as_object)
            .map(|m| WakeupRecord(m.clone()))
            .collect()
    }

    fn write(&self, project: &str, records: &[WakeupRecord]) -> Result<(), String> {
        let path = self
            .file(project)
            .ok_or_else(|| format!("unsafe projectId: {project}"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fsx::node_error(&e, "mkdir", dir))?;
        }
        // A file that is there and cannot be understood is put aside, not
        // written over. A row that is not a record stays in it.
        let mut all: Vec<Value> = Vec::new();
        if let Ok(text) = fsx::read_text(&path) {
            match json::parse(&text).and_then(|mut v| match v.get_mut("wakeups")?.take() {
                Value::Array(rows) => Some(rows),
                _ => None,
            }) {
                Some(rows) if rows.iter().any(Value::is_null) => {
                    return Err("Cannot read properties of null (reading 'id')".into());
                }
                Some(rows) => all.extend(rows.into_iter().filter(|r| !r.is_object())),
                None => {
                    let aside = path.with_extension("json.unreadable");
                    let _ = std::fs::rename(&path, &aside);
                    warn(&format!(
                        "[wakeup-scheduler] {} could not be read; kept as {}",
                        path.display(),
                        aside.display()
                    ));
                }
            }
        }
        all.extend(records.iter().map(|r| Value::Object(r.0.clone())));
        fsx::write_atomic(&path, json::stringify_pretty(&json!({ "wakeups": all })))
    }

    /// With the files' lock held.
    fn persist_held(&self, record: &WakeupRecord) -> Result<(), String> {
        let project = record.text("projectId").unwrap_or_default();
        let mut all = self.read(project);
        all.retain(|w| id_of(w) != id_of(record));
        all.push(record.clone());
        self.write(project, &all)
    }

    fn unpersist_held(&self, project: &str, id: &str) -> Result<bool, String> {
        let mut all = self.read(project);
        let before = all.len();
        all.retain(|w| id_of(w) != id);
        if all.len() == before {
            return Ok(false);
        }
        self.write(project, &all)?;
        Ok(true)
    }

    fn project_ids(&self) -> Vec<String> {
        fsx::read_dir_names(&self.dir())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.strip_suffix(".json").map(str::to_string))
            .collect()
    }

    /// The pending ones, the next to fire first.
    pub fn list(&self, project: Option<&str>, session: Option<&str>) -> Vec<WakeupRecord> {
        let projects = match project.filter(|p| !p.is_empty()) {
            Some(p) => vec![p.to_string()],
            None => self.project_ids(),
        };
        let session = session.filter(|s| !s.is_empty());
        let mut out: Vec<WakeupRecord> = projects
            .iter()
            .flat_map(|p| self.read(p))
            .filter(|w| session.is_none_or(|s| w.text("marvinSessionId") == Some(s)))
            .collect();
        out.sort_by_key(|w| number(w, "fireAt").unwrap_or(0));
        out
    }

    /// `scheduleWakeup`: the request holds the turn's own settings.
    pub fn schedule(&self, request: &Value) -> Result<WakeupRecord, Refusal> {
        let get = |key: &str| request.get(key).filter(|v| !v.is_null());
        let delay = request
            .get("delaySeconds")
            .and_then(Value::as_f64)
            .map(|d| (d + 0.5).floor());
        #[allow(clippy::cast_precision_loss)]
        let delay = match delay {
            Some(d) if d.is_finite() && d >= MIN_DELAY_SECONDS as f64 => d,
            _ => {
                return Err(Refusal::new(format!(
                    "delaySeconds must be ≥ {MIN_DELAY_SECONDS} (1 minute)."
                )));
            }
        };
        #[allow(clippy::cast_precision_loss)]
        if delay > MAX_DELAY_SECONDS as f64 {
            return Err(Refusal::new(format!(
                "delaySeconds must be ≤ {MAX_DELAY_SECONDS} (24 hours)."
            )));
        }
        #[allow(clippy::cast_possible_truncation)]
        let delay = delay as i64;
        let depth = request
            .get("schedulingDepth")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .saturating_add(1);
        if depth > MAX_CHAIN_DEPTH {
            return Err(Refusal {
                error: format!(
                    "wakeup chain depth {depth} exceeds the cap of {MAX_CHAIN_DEPTH} — refusing to schedule another self-wakeup."
                ),
                chain_depth: true,
            });
        }
        let session = get("marvinSessionId").and_then(Value::as_str).unwrap_or("");

        let held = lock(&self.inner.files);
        let pending = self.list(None, Some(session)).len();
        if pending >= MAX_PENDING_PER_SESSION {
            return Err(Refusal::new(format!(
                "this session already has {pending} pending wakeups (cap {MAX_PENDING_PER_SESSION}); cancel one first."
            )));
        }
        let now = self.inner.clock.now_ms();
        let mut record = Map::new();
        record.insert("id".into(), uuid::Uuid::new_v4().to_string().into());
        let mut copy = |key: &str, keep: bool| {
            if let Some(value) = request.get(key).filter(|_| keep) {
                record.insert(key.into(), value.clone());
            }
        };
        copy("marvinSessionId", true);
        copy("projectId", true);
        copy("cwd", true);
        copy("workDir", json::truthy(get("workDir")));
        copy("model", true);
        copy("advisorModel", true);
        copy("personality", true);
        copy("permissionStrategy", true);
        copy("playwrightEnabled", get("playwrightEnabled").is_some());
        copy("thinkingMode", true);
        copy("effort", json::truthy(get("effort")));
        copy(
            "advisorThinkingMode",
            json::truthy(get("advisorThinkingMode")),
        );
        copy("prompt", true);
        copy("reason", true);
        record.insert("createdAt".into(), js::iso(now).into());
        record.insert("fireAt".into(), (now + delay * 1000).into());
        record.insert("depth".into(), depth.into());
        let record = WakeupRecord(record);
        self.persist_held(&record).map_err(Refusal::new)?;
        drop(held);
        self.arm(record.clone());
        Ok(record)
    }

    /// Persists and arms a ready-made record, past the caps: the runtime's own
    /// recovery, never a model's request.
    pub fn enqueue(&self, record: WakeupRecord) {
        let kept = {
            let _held = lock(&self.inner.files);
            self.persist_held(&record)
        };
        // A full disk must not lose what a running engine can still fire.
        if let Err(why) = kept {
            warn(&format!(
                "[wakeup-scheduler] {} could not be saved: {why}",
                id_of(&record)
            ));
        }
        self.arm(record);
    }

    /// ADR-0069: a user's message cut the turn this wakeup started.
    pub fn rearm_preempted(&self, record: &WakeupRecord, turn_started_at: i64) {
        let followed_up = !is_job_done(record)
            && !by_supervisor(record)
            && self
                .list(None, record.text("marvinSessionId"))
                .iter()
                .any(|w| {
                    id_of(w) != id_of(record)
                        && w.text("createdAt")
                            .and_then(js::date_parse)
                            .is_some_and(|at| at >= turn_started_at)
                });
        if followed_up {
            return;
        }
        let mut again = record.clone();
        again.0.insert("preempted".into(), true.into());
        again.0.insert("deferrals".into(), 0.into());
        again.0.insert(
            "fireAt".into(),
            (self.inner.clock.now_ms() + FIRE_DEFER_BACKOFF_MS).into(),
        );
        self.enqueue(again);
    }

    pub fn cancel(&self, id: &str, project: Option<&str>) -> bool {
        let timer = lock(&self.inner.timers).remove(id);
        if let Some((_, handle)) = &timer {
            handle.abort();
        }
        let _held = lock(&self.inner.files);
        let projects = match project.filter(|p| !p.is_empty()) {
            Some(p) => vec![p.to_string()],
            None => self.project_ids(),
        };
        let mut removed = false;
        for project in projects {
            match self.unpersist_held(&project, id) {
                Ok(was) => removed |= was,
                Err(why) => warn(&format!(
                    "[wakeup-scheduler] {id} could not be removed: {why}"
                )),
            }
        }
        removed || timer.is_some()
    }

    /// Arms what is on disk, once. What is more than a day late is dropped.
    pub fn arm_all(&self) -> ArmStats {
        let mut stats = ArmStats::default();
        if self.inner.armed.swap(true, Ordering::SeqCst) {
            return stats;
        }
        let now = self.inner.clock.now_ms();
        let mut survivors = Vec::new();
        {
            let _held = lock(&self.inner.files);
            for project in self.project_ids() {
                let all = self.read(&project);
                let count = all.len();
                let kept: Vec<WakeupRecord> = all
                    .into_iter()
                    .filter(|w| {
                        number(w, "fireAt")
                            .is_none_or(|at| now.saturating_sub(at) <= STALE_AFTER_MS)
                    })
                    .collect();
                stats.dropped += count - kept.len();
                if kept.len() != count
                    && let Err(why) = self.write(&project, &kept)
                {
                    warn(&format!("[wakeup-scheduler] {project}: {why}"));
                }
                survivors.extend(kept);
            }
        }
        for record in survivors {
            if number(&record, "fireAt").is_none_or(|at| now >= at) {
                stats.fired_immediately += 1;
            } else {
                stats.armed += 1;
            }
            self.arm(record);
        }
        stats
    }

    fn arm(&self, record: WakeupRecord) {
        let id = id_of(&record).to_string();
        let now = self.inner.clock.now_ms();
        let wait = number(&record, "fireAt").map_or(0, |at| at.saturating_sub(now).max(0));
        let wait = Duration::from_millis(u64::try_from(wait).unwrap_or(0));
        let generation = self.inner.generation.fetch_add(1, Ordering::Relaxed);
        let mine = self.clone();
        let key = id.clone();
        // The map is held until the handle is in it, so the task cannot look
        // for itself too early.
        let mut timers = lock(&self.inner.timers);
        let task = self.inner.runtime.spawn(async move {
            tokio::time::sleep(wait).await;
            {
                let mut timers = lock(&mine.inner.timers);
                if timers.get(&key).map(|(g, _)| *g) != Some(generation) {
                    return;
                }
                // Off the map: a cancel can no longer abort the start itself.
                timers.remove(&key);
            }
            mine.fire(record).await;
        });
        if let Some((_, old)) = timers.insert(id, (generation, task.abort_handle())) {
            old.abort();
        }
    }

    /// True when the record must not be started now: it was armed again, or
    /// dropped after waiting too long.
    pub fn defer_if_busy(&self, record: &WakeupRecord) -> bool {
        let session = record.text("marvinSessionId").unwrap_or_default();
        let host = self.inner.host.get();
        let busy = host.is_some_and(|h| h.busy(session));
        self.defer(record, busy)
    }

    pub(crate) fn defer(&self, record: &WakeupRecord, busy: bool) -> bool {
        let session = record.text("marvinSessionId").unwrap_or_default();
        let now = self.inner.clock.now_ms();
        let too_soon = lock(&self.inner.last_machine)
            .get(session)
            .is_some_and(|last| now - last < MIN_MACHINE_TURN_SPACING_MS);
        let rewinding = self.inner.host.get().is_some_and(|h| h.rewinding(session));
        if !busy && !too_soon && !rewinding {
            return false;
        }
        let deferrals = number(record, "deferrals").unwrap_or(0).saturating_add(1);
        let max = if is_job_done(record) || json::truthy(record.0.get("preempted")) {
            MAX_JOB_DONE_DEFERRALS
        } else {
            MAX_FIRE_DEFERRALS
        };
        let project = record.text("projectId").unwrap_or_default();
        if deferrals > max {
            {
                let _held = lock(&self.inner.files);
                if let Err(why) = self.unpersist_held(project, id_of(record)) {
                    warn(&format!("[wakeup-scheduler] {why}"));
                }
            }
            if by_supervisor(record) {
                self.inner.ledger.append(
                    project,
                    &json!({
                        "kind": "verb",
                        "verb": "send",
                        "tab": session,
                        "wakeId": null,
                        "decision": "drop",
                        "reason": format!("queued message dropped: the tab stayed busy through {max} deferrals"),
                        "reasonCode": "deferral-exhausted",
                    }),
                );
            }
            warn(&format!(
                "[wakeup-scheduler] dropping wakeup {} ({}) — session {session} stayed busy through {max} deferrals.",
                id_of(record),
                record.text("reason").unwrap_or_default()
            ));
            return true;
        }
        let mut later = record.clone();
        later.0.insert("deferrals".into(), deferrals.into());
        later
            .0
            .insert("fireAt".into(), (now + FIRE_DEFER_BACKOFF_MS).into());
        self.enqueue(later);
        true
    }

    /// A machine turn of this tab has begun.
    pub fn note_machine_turn(&self, session: &str) {
        let now = self.inner.clock.now_ms();
        lock(&self.inner.last_machine).insert(session.into(), now);
    }

    async fn fire(&self, record: WakeupRecord) {
        let Some(host) = self.inner.host.get() else {
            warn("[wakeup-scheduler] a wakeup fired with no engine wired; it stays on disk");
            return;
        };
        // Still on disk, so the next start fires it.
        if host.stopping() || self.defer_if_busy(&record) {
            return;
        }
        self.step("wakeup.firing");
        {
            let _held = lock(&self.inner.files);
            let project = record.text("projectId").unwrap_or_default();
            // What stays on disk would fire again, so it is not started now.
            if let Err(why) = self.unpersist_held(project, id_of(&record)) {
                warn(&format!("[wakeup-scheduler] {}: {why}", id_of(&record)));
                return;
            }
        }
        self.step("wakeup.unpersisted");
        self.start(host.clone(), record).await;
    }

    async fn start(&self, host: Arc<dyn Host>, record: WakeupRecord) -> Option<TurnDone> {
        let done = host.start(record.clone()).await;
        // The engine began to stop in between: nothing was started.
        if done.is_none() && host.stopping() {
            self.enqueue(record);
            return None;
        }
        self.step("wakeup.started");
        done
    }

    /// Starts a record at once, past the timer and the disk: an event's wakeup.
    pub async fn fire_now(&self, record: WakeupRecord) -> Option<TurnDone> {
        let Some(host) = self.inner.host.get().cloned() else {
            warn("[wakeup-scheduler] fire_now with no engine wired; kept for later");
            self.enqueue(record);
            return None;
        };
        if host.stopping() {
            let _held = lock(&self.inner.files);
            if let Err(why) = self.persist_held(&record) {
                warn(&format!("[wakeup-scheduler] {why}"));
            }
            return None;
        }
        if self.defer_if_busy(&record) {
            return None;
        }
        self.start(host, record).await
    }
}
