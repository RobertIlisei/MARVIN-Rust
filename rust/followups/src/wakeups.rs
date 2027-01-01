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
use marvin_sessions::{attention, meta};
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::clock::Clock;
use crate::supervisor::ledger::Ledger;
use crate::{lock, warn};

/// Who had a hand in the turn that armed a follow-up (`marvin_turns::supervisor`).
pub(crate) const WHOSE: [&str; 3] = ["supervisorTouched", "external", "fromTurn"];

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

/// Who may start a turn beside the ones that run (step 4.2 of the mandate
/// plan). The user's own messages never ask.
pub trait Places: Send + Sync {
    /// For each tab of `line`, the one that waits the longest first, whether
    /// it may start. `starting` has its place already and does not run yet.
    fn granted(&self, project: &str, starting: &[String], line: &[String]) -> Vec<bool>;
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

/// A wakeup that was given a place.
enum Placed {
    /// Its turn is being started: project and session.
    Starting(String, String),
    /// It ran. Kept for one that had waited: a second timer of it may still
    /// come.
    Started,
}

fn starting(placed: &HashMap<String, Placed>, project: &str) -> Vec<String> {
    placed
        .values()
        .filter_map(|p| match p {
            Placed::Starting(of, session) if of == project => Some(session.clone()),
            _ => None,
        })
        .collect()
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
    places: OnceLock<Arc<dyn Places>>,
    /// Wakeups that were given a place, by id.
    placed: Mutex<HashMap<String, Placed>>,
}

#[derive(Clone)]
pub struct Wakeups {
    inner: Arc<Inner>,
}

fn id_of(record: &WakeupRecord) -> &str {
    record.text("id").unwrap_or_default()
}

fn has_id(row: &Value, id: &str) -> bool {
    row.is_object() && row["id"].as_str().unwrap_or_default() == id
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

/// Since when it waits for a place.
const PLACE_SINCE: &str = "placeSince";

/// Since when its turn could have started.
fn due_since(record: &WakeupRecord) -> Option<i64> {
    number(record, PLACE_SINCE).or_else(|| number(record, "fireAt"))
}

/// Set on a message of the supervisor's that a start found a day late.
pub const LATE: &str = "late";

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
                places: OnceLock::new(),
                placed: Mutex::default(),
            }),
        }
    }

    /// Once, when the engine stands.
    pub fn set_host(&self, host: Arc<dyn Host>) {
        let _ = self.inner.host.set(host);
    }

    /// Once: the limits on how many tabs work at a time.
    pub fn set_places(&self, places: Arc<dyn Places>) {
        let _ = self.inner.places.set(places);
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
        // A file with an empty row runs nothing.
        if all.iter().any(Value::is_null) {
            return Vec::new();
        }
        all.iter()
            .filter_map(Value::as_object)
            .map(|m| WakeupRecord(m.clone()))
            .collect()
    }

    /// The rows a change starts from. A row that is not a record stays in
    /// them; a file that cannot be read may hold wakeups and is an error.
    fn rows_to_change(&self, project: &str) -> Result<Vec<Value>, String> {
        let path = self
            .file(project)
            .ok_or_else(|| format!("unsafe projectId: {project}"))?;
        let held = fsx::read_to_change(&path, |v| v["wakeups"].is_array())?;
        let rows = held
            .and_then(|mut v| v["wakeups"].as_array_mut().map(std::mem::take))
            .unwrap_or_default();
        if rows.iter().any(Value::is_null) {
            return Err(format!(
                "{} holds an empty record, so nothing was changed",
                path.display()
            ));
        }
        Ok(rows)
    }

    fn write(&self, project: &str, rows: &[Value]) -> Result<(), String> {
        let path = self
            .file(project)
            .ok_or_else(|| format!("unsafe projectId: {project}"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| fsx::node_error(&e, "mkdir", dir))?;
        }
        fsx::write_atomic(&path, json::stringify_pretty(&json!({ "wakeups": rows })))
    }

    /// With the files' lock held.
    fn persist_held(&self, record: &WakeupRecord) -> Result<(), String> {
        let project = record.text("projectId").unwrap_or_default();
        let mut rows = self.rows_to_change(project)?;
        rows.retain(|row| !has_id(row, id_of(record)));
        rows.push(Value::Object(record.0.clone()));
        self.write(project, &rows)
    }

    fn unpersist_held(&self, project: &str, id: &str) -> Result<bool, String> {
        if !self.read(project).iter().any(|w| id_of(w) == id) {
            return Ok(false);
        }
        let mut rows = self.rows_to_change(project)?;
        rows.retain(|row| !has_id(row, id));
        self.write(project, &rows)?;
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
        for key in WHOSE {
            copy(key, true);
        }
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
        again.0.shift_remove(PLACE_SINCE);
        lock(&self.inner.placed).remove(id_of(record));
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

    /// Arms what is on disk, once. What is more than a day late is dropped. A
    /// message of the supervisor's is marked instead: it is refused where its
    /// turn would start, and what waits for it hears of that.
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
                let (mut kept, mut late): (Vec<WakeupRecord>, Vec<WakeupRecord>) =
                    all.into_iter().partition(|w| {
                        number(w, "fireAt")
                            .is_none_or(|at| now.saturating_sub(at) <= STALE_AFTER_MS)
                    });
                for mut told in late.extract_if(.., |w| by_supervisor(w)) {
                    told.0.insert(LATE.into(), true.into());
                    kept.push(told);
                }
                stats.dropped += late.len();
                if !late.is_empty() {
                    let written = self.rows_to_change(&project).and_then(|mut rows| {
                        rows.retain(|row| !late.iter().any(|w| has_id(row, id_of(w))));
                        self.write(&project, &rows)
                    });
                    if let Err(why) = written {
                        warn(&format!("[wakeup-scheduler] {project}: {why}"));
                    }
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
        self.arm_if(record, |_| true);
    }

    /// `may` is asked whether the record has a timer now.
    fn arm_if(&self, record: WakeupRecord, may: impl FnOnce(bool) -> bool) {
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
        if !may(timers.contains_key(&id)) {
            return;
        }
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

    /// The last machine turn of the tab began less than a minute ago.
    fn too_soon(&self, session: &str) -> bool {
        let now = self.inner.clock.now_ms();
        lock(&self.inner.last_machine)
            .get(session)
            .is_some_and(|last| now - last < MIN_MACHINE_TURN_SPACING_MS)
    }

    pub(crate) fn defer(&self, record: &WakeupRecord, busy: bool) -> bool {
        let session = record.text("marvinSessionId").unwrap_or_default();
        let now = self.inner.clock.now_ms();
        let too_soon = self.too_soon(session);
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
            } else {
                self.tell_dropped(record, busy);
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

    /// The tab promised this follow-up: the user is told that it will not come.
    fn tell_dropped(&self, record: &WakeupRecord, busy: bool) {
        let text = |key: &str| record.text(key).unwrap_or_default();
        let (project, session) = (text("projectId"), text("marvinSessionId"));
        let now = self.inner.clock.now_ms();
        let item = attention::dropped(text("reason"), text("fromTurn"), now);
        let data = &self.inner.data;
        meta::with_meta_lock(project, session, || {
            let kept = meta::read_session_meta(data, project, session)
                .ok()
                .flatten();
            let patch = kept.and_then(|m| attention::drop_patch(item, busy, &m));
            if let Some(patch) = patch
                && let Err(why) = meta::update_held(data, project, session, &[patch], now)
            {
                warn(&format!("[wakeup-scheduler] {why}"));
            }
        });
    }

    /// True when the record must not be started now: all places are taken and
    /// it waits on disk, or another timer of it has started it already.
    fn wait_for_place(&self, record: &WakeupRecord) -> bool {
        let (Some(places), Some(host)) = (self.inner.places.get(), self.inner.host.get()) else {
            return false;
        };
        let project = record.text("projectId").unwrap_or_default();
        let session = record.text("marvinSessionId").unwrap_or_default();
        let id = id_of(record);
        let now = self.inner.clock.now_ms();
        let held = lock(&self.inner.files);
        let mut placed = lock(&self.inner.placed);
        if placed.contains_key(id) {
            return true;
        }
        let mut line: Vec<(i64, String, String)> = self
            .read(project)
            .iter()
            .filter(|w| {
                let other = w.text("marvinSessionId").unwrap_or_default();
                due_since(w).is_some_and(|at| at <= now)
                    && id_of(w) != id
                    && !placed.contains_key(id_of(w))
                    // It cannot start now, so it keeps nobody waiting.
                    && !host.busy(other)
                    && !host.rewinding(other)
            })
            .map(|w| {
                let session = w.text("marvinSessionId").unwrap_or_default();
                (due_since(w).unwrap_or(now), id_of(w).into(), session.into())
            })
            .collect();
        let since = due_since(record).map_or(now, |at| at.min(now));
        line.push((since, id.into(), session.into()));
        line.sort();
        let starting = starting(&placed, project);
        let waiting: Vec<String> = line.iter().map(|(_, _, session)| session.clone()).collect();
        let granted = places.granted(project, &starting, &waiting);
        let mine = line.iter().position(|(_, other, _)| other == id);
        if mine.and_then(|at| granted.get(at)) == Some(&true) {
            placed.insert(id.into(), Placed::Starting(project.into(), session.into()));
            return false;
        }
        drop(placed);
        let mut later = record.clone();
        later.0.insert(PLACE_SINCE.into(), since.into());
        later
            .0
            .insert("fireAt".into(), (now + FIRE_DEFER_BACKOFF_MS).into());
        if let Err(why) = self.persist_held(&later) {
            warn(&format!(
                "[wakeup-scheduler] {id} could not be saved: {why}"
            ));
        }
        drop(held);
        self.arm(later);
        true
    }

    /// The start is over: the turn runs, and counts by itself, or there is none.
    fn leave_place(&self, record: &WakeupRecord, runs: bool) {
        let waited = record.0.contains_key(PLACE_SINCE);
        let mut placed = lock(&self.inner.placed);
        if placed.remove(id_of(record)).is_none() {
            return;
        }
        if runs && waited {
            placed.insert(id_of(record).into(), Placed::Started);
        }
        drop(placed);
        if !runs {
            self.place_freed(record.text("projectId").unwrap_or_default());
        }
    }

    /// The tabs of a project whose turn is being started, and those that wait
    /// for a place, each with the time it waits since, the longest first.
    pub fn places(&self, project: &str) -> (Vec<String>, Vec<(String, i64)>) {
        let _held = lock(&self.inner.files);
        let waiting = self
            .line(project)
            .iter()
            .filter(|w| !lock(&self.inner.placed).contains_key(id_of(w)))
            .filter_map(|w| {
                let session = w.text("marvinSessionId")?.to_string();
                Some((session, number(w, PLACE_SINCE)?))
            })
            .collect();
        (starting(&lock(&self.inner.placed), project), waiting)
    }

    fn line(&self, project: &str) -> Vec<WakeupRecord> {
        let mut line: Vec<_> = self
            .read(project)
            .into_iter()
            .filter(|w| w.0.contains_key(PLACE_SINCE))
            .collect();
        line.sort_by_key(|w| (number(w, PLACE_SINCE), id_of(w).to_string()));
        line
    }

    /// A turn of the project ended, or its limits changed: who waits for a
    /// place asks again now, and so does the report of a job that ended while
    /// its tab was working. Without this word they ask after the usual delay.
    pub fn place_freed(&self, project: &str) {
        let now = self.inner.clock.now_ms();
        let _held = lock(&self.inner.files);
        for mut record in self.line(project) {
            if !lock(&self.inner.placed).contains_key(id_of(&record)) {
                record.0.insert("fireAt".into(), now.into());
                self.arm(record);
            }
        }
        let Some(host) = self.inner.host.get() else {
            return;
        };
        for mut record in self.read(project) {
            let session = record.text("marvinSessionId").unwrap_or_default();
            if record.0.contains_key("deferrals")
                && !record.0.contains_key(PLACE_SINCE)
                && is_job_done(&record)
                && !host.busy(session)
                && !host.rewinding(session)
                && !self.too_soon(session)
            {
                record.0.insert("fireAt".into(), now.into());
                // Without a timer it is being started already.
                self.arm_if(record, |waits| waits);
            }
        }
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
        if host.stopping() || self.defer_if_busy(&record) || self.wait_for_place(&record) {
            return;
        }
        self.step("wakeup.firing");
        {
            let _held = lock(&self.inner.files);
            let project = record.text("projectId").unwrap_or_default();
            // What stays on disk would fire again, so it is not started now.
            if let Err(why) = self.unpersist_held(project, id_of(&record)) {
                warn(&format!("[wakeup-scheduler] {}: {why}", id_of(&record)));
                lock(&self.inner.placed).remove(id_of(&record));
                return;
            }
        }
        self.step("wakeup.unpersisted");
        self.start(host.clone(), record).await;
    }

    async fn start(&self, host: Arc<dyn Host>, record: WakeupRecord) -> Option<TurnDone> {
        let done = host.start(record.clone()).await;
        self.leave_place(&record, done.is_some());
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
        if self.defer_if_busy(&record) || self.wait_for_place(&record) {
            return None;
        }
        self.start(host, record).await
    }
}
