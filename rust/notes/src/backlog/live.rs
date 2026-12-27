//! `backlog-live.ts`: one debounced signal per project for any change of its
//! backlog, with the new counts.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use marvin_base::{fsx, js, paths, sha1};

use super::index::field;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub provisional: usize,
    pub open: usize,
    pub doing: usize,
    pub done: usize,
    pub dismissed: usize,
    pub blocked: usize,
    pub active: usize,
}

impl Counts {
    /// The object the original serialises, keys in its order.
    pub fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "provisional": self.provisional,
            "open": self.open,
            "doing": self.doing,
            "done": self.done,
            "dismissed": self.dismissed,
            "blocked": self.blocked,
            "active": self.active,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub work_dir: String,
    pub revision: u64,
    pub counts: Counts,
    /// `snapshot` or `change`.
    pub reason: &'static str,
}

pub const MAX_BACKLOG_FILES: usize = 20_000;

/// Counts by status; a status nobody knows is open.
pub fn counts_from_rows<'a>(rows: impl IntoIterator<Item = (&'a str, bool)>) -> Counts {
    let mut c = Counts::default();
    for (status, blocked) in rows {
        match status {
            "provisional" => c.provisional += 1,
            "doing" => c.doing += 1,
            "done" => c.done += 1,
            "dismissed" => c.dismissed += 1,
            _ => c.open += 1,
        }
        if blocked {
            c.blocked += 1;
        }
    }
    c.active = c.provisional + c.open + c.doing;
    c
}

#[derive(Debug, Clone)]
struct Row {
    mtime_ms: f64,
    size: u64,
    status: String,
    blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub counts: Counts,
    pub signature: String,
}

/// Counts a project's items, reading only files that moved.
#[derive(Default)]
pub struct Counter {
    caches: Mutex<HashMap<PathBuf, HashMap<String, Row>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Counter {
    pub fn scan(&self, work_dir: &Path) -> Scan {
        let dir = work_dir.join(".marvin").join("backlog");
        // A symlinked folder is not followed out of the project.
        let names = fs::symlink_metadata(&dir)
            .ok()
            .filter(fs::Metadata::is_dir)
            .and_then(|_| fsx::read_dir_names(&dir).ok());
        let Some(mut names) = names else {
            lock(&self.caches).remove(work_dir);
            return Scan {
                counts: Counts::default(),
                signature: "absent".into(),
            };
        };
        names.retain(|n| n.ends_with(".md"));
        names.truncate(MAX_BACKLOG_FILES);
        let cache = lock(&self.caches)
            .get(work_dir)
            .cloned()
            .unwrap_or_default();
        let mut next = HashMap::new();
        for name in &names {
            let path = dir.join(name);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let (mtime_ms, size) = (fsx::mtime_ms(&meta), meta.len());
            if let Some(hit) = cache.get(name)
                && hit.mtime_ms == mtime_ms
                && hit.size == size
            {
                next.insert(name.clone(), hit.clone());
                continue;
            }
            let Ok(content) = fsx::read_text(&path) else {
                continue;
            };
            next.insert(
                name.clone(),
                Row {
                    mtime_ms,
                    size,
                    status: field(&content, "status"),
                    blocked: field(&content, "blocked") == "true",
                },
            );
        }
        let counts = counts_from_rows(next.values().map(|r| (r.status.as_str(), r.blocked)));
        let mut sorted: Vec<&String> = next.keys().collect();
        sorted.sort_by(|a, b| js::cmp_utf16(a, b));
        let mut text = String::new();
        for name in sorted {
            if let Some(r) = next.get(name) {
                text.push_str(&format!(
                    "{name}\0{}\0{}\n",
                    js::number_to_string(r.mtime_ms),
                    r.size
                ));
            }
        }
        lock(&self.caches).insert(work_dir.to_path_buf(), next);
        Scan {
            counts,
            signature: sha1::hex(text.as_bytes()),
        }
    }
}

/// Dropped or closed, it stops watching.
pub trait WatchHandle: Send {
    fn close(&mut self);
}

pub type OnEvent = Arc<dyn Fn(Option<&str>) + Send + Sync>;
pub type OnError = Arc<dyn Fn() + Send + Sync>;
pub type Watcher =
    Box<dyn Fn(&Path, OnEvent, OnError) -> Option<Box<dyn WatchHandle>> + Send + Sync>;

/// Stand-ins for the folder scan and the inode read, for tests.
pub type ScanFn = Box<dyn Fn(&str) -> Result<Scan, String> + Send + Sync>;
pub type InodeFn = Box<dyn Fn(&Path) -> Option<String> + Send + Sync>;

pub struct Options {
    pub debounce_ms: u64,
    pub max_wait_ms: u64,
    pub health_ms: u64,
    /// An error keeps the hub quiet until the next write.
    pub scan: Option<ScanFn>,
    pub watcher: Option<Watcher>,
    pub inode: Option<InodeFn>,
    /// Milliseconds since some start. With one, nothing runs on its own:
    /// call `run_due`.
    pub clock: Option<Box<dyn Fn() -> u64 + Send + Sync>>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            debounce_ms: 300,
            max_wait_ms: 1500,
            health_ms: 30_000,
            scan: None,
            watcher: None,
            inode: None,
            clock: None,
        }
    }
}

/// The names, sizes and times of a folder, looked at every 200 ms. The
/// original asks the operating system; a safe std-only program cannot.
struct Poller(Arc<AtomicBool>);

impl WatchHandle for Poller {
    fn close(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}
impl Drop for Poller {
    fn drop(&mut self) {
        self.close();
    }
}

fn listing(dir: &Path) -> Option<HashMap<String, (i64, i64, u64)>> {
    let entries = fs::read_dir(dir).ok()?;
    Some(
        entries
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((
                    e.file_name().to_string_lossy().into_owned(),
                    (m.mtime(), m.mtime_nsec(), m.len()),
                ))
            })
            .collect(),
    )
}

fn real_watcher(dir: &Path, on_event: OnEvent, on_error: OnError) -> Option<Box<dyn WatchHandle>> {
    let mut seen = listing(dir)?;
    let closed = Arc::new(AtomicBool::new(false));
    let (dir, flag) = (dir.to_path_buf(), closed.clone());
    thread::Builder::new()
        .name("backlog-watch".into())
        .spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(200));
                let Some(now) = listing(&dir) else {
                    if !flag.load(Ordering::SeqCst) {
                        on_error();
                    }
                    return;
                };
                if now != seen && !flag.load(Ordering::SeqCst) {
                    let changed = now
                        .iter()
                        .find(|(k, v)| seen.get(*k) != Some(v))
                        .or_else(|| seen.iter().find(|(k, _)| !now.contains_key(*k)));
                    on_event(changed.map(|(k, _)| k.as_str()));
                    seen = now;
                }
            }
        })
        .ok()?;
    Some(Box::new(Poller(closed)))
}

/// The folder's identity: inode and birth time. Nothing for a symlink.
fn real_inode(dir: &Path) -> Option<String> {
    let m = fs::symlink_metadata(dir).ok()?;
    m.is_dir()
        .then(|| format!("{}:{:?}", m.ino(), m.created().ok()))
}

type Listener = Arc<dyn Fn(&Change) + Send + Sync>;

struct Sub {
    id: u64,
    listener: Listener,
    known: Option<String>,
    snapshot_next: bool,
}

#[derive(Default)]
struct Slot {
    revision: u64,
    listeners: Vec<Sub>,
    quiet: Option<u64>,
    max: Option<u64>,
    health: Option<u64>,
    flushing: bool,
    dirty: bool,
    watch_refs: usize,
    watcher: Option<Box<dyn WatchHandle>>,
    watched_ino: Option<String>,
    /// Which watcher may speak; an older one is ignored.
    generation: u64,
    last_signature: Option<String>,
}

struct Inner {
    opts: Options,
    counter: Counter,
    slots: Mutex<HashMap<String, Slot>>,
    next_id: AtomicU64,
    started: Instant,
    wake: Condvar,
    driver: AtomicBool,
}

/// One hub serves every project of a process.
#[derive(Clone)]
pub struct Hub(Arc<Inner>);

impl Hub {
    pub fn new(opts: Options) -> Self {
        Hub(Arc::new(Inner {
            opts,
            counter: Counter::default(),
            slots: Mutex::default(),
            next_id: AtomicU64::new(1),
            started: Instant::now(),
            wake: Condvar::new(),
            driver: AtomicBool::new(false),
        }))
    }

    fn now(&self) -> u64 {
        match &self.0.opts.clock {
            Some(clock) => clock(),
            None => u64::try_from(self.0.started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }

    fn key(raw: &str) -> String {
        paths::absolute(Path::new(raw))
            .to_string_lossy()
            .into_owned()
    }

    fn scan(&self, key: &str) -> Result<Scan, String> {
        match &self.0.opts.scan {
            Some(scan) => scan(key),
            None => Ok(self.0.counter.scan(Path::new(key))),
        }
    }

    fn inode(&self, key: &str) -> Option<String> {
        let dir = Path::new(key).join(".marvin").join("backlog");
        match &self.0.opts.inode {
            Some(inode) => inode(&dir),
            None => real_inode(&dir),
        }
    }

    fn flush(&self, key: &str) {
        {
            let mut slots = lock(&self.0.slots);
            let slot = slots.entry(key.to_string()).or_default();
            slot.quiet = None;
            slot.max = None;
            if slot.flushing {
                slot.dirty = true;
                return;
            }
            slot.flushing = true;
        }
        loop {
            let nobody = {
                let mut slots = lock(&self.0.slots);
                let slot = slots.entry(key.to_string()).or_default();
                slot.dirty = false;
                slot.listeners.is_empty()
            };
            if nobody {
                break;
            }
            // Unreadable now: stay quiet, the next write tries again.
            let Ok(found) = self.scan(key) else { break };
            let mut told: Vec<(Listener, Change)> = Vec::new();
            {
                let mut slots = lock(&self.0.slots);
                let slot = slots.entry(key.to_string()).or_default();
                // The revision moves with the folder, not with an event.
                if slot.last_signature.as_deref() != Some(found.signature.as_str()) {
                    slot.last_signature = Some(found.signature.clone());
                    slot.revision += 1;
                }
                let revision = slot.revision;
                // Per listener: what one knows must not hide a change from another.
                for sub in &mut slot.listeners {
                    if sub.known.as_deref() == Some(found.signature.as_str()) {
                        continue;
                    }
                    sub.known = Some(found.signature.clone());
                    let reason = if sub.snapshot_next {
                        "snapshot"
                    } else {
                        "change"
                    };
                    sub.snapshot_next = false;
                    told.push((
                        sub.listener.clone(),
                        Change {
                            work_dir: key.to_string(),
                            revision,
                            counts: found.counts,
                            reason,
                        },
                    ));
                }
            }
            for (listener, change) in told {
                // One listener must not break the others.
                let _ = catch_unwind(AssertUnwindSafe(|| listener(&change)));
            }
            if !lock(&self.0.slots).get(key).is_some_and(|s| s.dirty) {
                break;
            }
        }
        if let Some(slot) = lock(&self.0.slots).get_mut(key) {
            slot.flushing = false;
        }
    }

    pub fn note_write(&self, raw: &str) {
        let key = Self::key(raw);
        let now = self.now();
        {
            let mut slots = lock(&self.0.slots);
            let slot = slots.entry(key).or_default();
            slot.quiet = Some(now + self.0.opts.debounce_ms);
            if slot.max.is_none() {
                slot.max = Some(now + self.0.opts.max_wait_ms);
            }
        }
        self.arm();
    }

    fn add(&self, key: &str, listener: Listener, snapshot_next: bool) -> u64 {
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        lock(&self.0.slots)
            .entry(key.to_string())
            .or_default()
            .listeners
            .push(Sub {
                id,
                listener,
                known: None,
                snapshot_next,
            });
        id
    }

    /// Changes only.
    pub fn subscribe(
        &self,
        work_dir: &str,
        listener: impl Fn(&Change) + Send + Sync + 'static,
    ) -> u64 {
        self.add(&Self::key(work_dir), Arc::new(listener), false)
    }

    /// The state now, as a `snapshot`, then changes.
    pub fn attach(
        &self,
        work_dir: &str,
        listener: impl Fn(&Change) + Send + Sync + 'static,
    ) -> u64 {
        let key = Self::key(work_dir);
        let id = self.add(&key, Arc::new(listener), true);
        self.flush(&key);
        id
    }

    pub fn unsubscribe(&self, work_dir: &str, id: u64) {
        if let Some(slot) = lock(&self.0.slots).get_mut(&Self::key(work_dir)) {
            slot.listeners.retain(|s| s.id != id);
        }
    }

    pub fn snapshot(&self, work_dir: &str) -> Result<Change, String> {
        let key = Self::key(work_dir);
        // Read before the scan: a change landing meanwhile is newer.
        let revision = lock(&self.0.slots).entry(key.clone()).or_default().revision;
        let counts = self.scan(&key)?.counts;
        Ok(Change {
            work_dir: key,
            revision,
            counts,
            reason: "snapshot",
        })
    }

    fn attach_watcher(&self, key: &str) {
        // No folder yet (the health check attaches when it appears), or a symlink.
        let Some(ino) = self.inode(key) else { return };
        let generation = {
            let mut slots = lock(&self.0.slots);
            let slot = slots.entry(key.to_string()).or_default();
            slot.generation += 1;
            slot.generation
        };
        let (weak, owned) = (Arc::downgrade(&self.0), key.to_string());
        let on_event: OnEvent = {
            let (weak, key) = (weak.clone(), owned.clone());
            Arc::new(move |name| {
                let Some(hub) = Weak::upgrade(&weak).map(Hub) else {
                    return;
                };
                // The watched folder's own removal is reported under its name.
                if name == Some("backlog") {
                    hub.detach(&key);
                    hub.attach_watcher(&key);
                    hub.note_write(&key);
                } else if name.is_none_or(|n| n.is_empty() || n.ends_with(".md")) {
                    hub.note_write(&key);
                }
            })
        };
        let on_error: OnError = Arc::new(move || {
            if let Some(hub) = Weak::upgrade(&weak).map(Hub) {
                hub.detach(&owned);
            }
        });
        let dir = Path::new(key).join(".marvin").join("backlog");
        let handle = match &self.0.opts.watcher {
            Some(watcher) => watcher(&dir, on_event, on_error),
            None => real_watcher(&dir, on_event, on_error),
        };
        let Some(handle) = handle else { return };
        let mut slots = lock(&self.0.slots);
        if let Some(slot) = slots.get_mut(key)
            && slot.generation == generation
        {
            slot.watcher = Some(handle);
            slot.watched_ino = Some(ino);
        }
    }

    fn detach(&self, key: &str) {
        let old = {
            let mut slots = lock(&self.0.slots);
            let slot = slots.get_mut(key);
            slot.and_then(|s| {
                s.watched_ino = None;
                s.watcher.take()
            })
        };
        if let Some(mut watcher) = old {
            watcher.close();
        }
    }

    /// Watch the folder while anybody asks; the answer is the release.
    pub fn watch(&self, work_dir: &str) -> Watch {
        let key = Self::key(work_dir);
        let first = {
            let mut slots = lock(&self.0.slots);
            let slot = slots.entry(key.clone()).or_default();
            slot.watch_refs += 1;
            slot.watch_refs == 1
        };
        if first {
            self.attach_watcher(&key);
            // One recount closes the gap before the watch went live.
            self.note_write(&key);
            let due = self.now() + self.0.opts.health_ms;
            if let Some(slot) = lock(&self.0.slots).get_mut(&key) {
                slot.health = Some(due);
            }
            self.arm();
        }
        Watch {
            hub: self.clone(),
            key,
            released: AtomicBool::new(false),
        }
    }

    /// A folder replaced under the watch leaves it on a dead one.
    fn health_check(&self, key: &str) {
        let ino = self.inode(key);
        let same = lock(&self.0.slots)
            .get(key)
            .is_some_and(|s| s.watched_ino == ino);
        if same {
            return;
        }
        self.detach(key);
        if ino.is_some() {
            self.attach_watcher(key);
        }
        self.note_write(key);
    }

    pub fn watched_count(&self) -> usize {
        lock(&self.0.slots)
            .values()
            .filter(|s| s.watch_refs > 0)
            .count()
    }

    /// The next moment something is due, on this hub's clock.
    pub fn next_due(&self) -> Option<u64> {
        lock(&self.0.slots)
            .values()
            .flat_map(|s| [s.quiet, s.max, s.health])
            .flatten()
            .min()
    }

    /// Run what is due now.
    pub fn run_due(&self) {
        loop {
            let now = self.now();
            let due = |t: Option<u64>| t.is_some_and(|t| t <= now);
            let job = {
                let mut slots = lock(&self.0.slots);
                let health = self.0.opts.health_ms.max(1);
                slots.iter_mut().find_map(|(key, s)| {
                    if due(s.quiet) || due(s.max) {
                        s.quiet = None;
                        s.max = None;
                        Some((key.clone(), false))
                    } else if due(s.health) {
                        s.health = Some(now + health);
                        Some((key.clone(), true))
                    } else {
                        None
                    }
                })
            };
            match job {
                Some((key, true)) => self.health_check(&key),
                Some((key, false)) => self.flush(&key),
                None => return,
            }
        }
    }

    /// Start, or wake, the thread that runs what is due.
    fn arm(&self) {
        if self.0.opts.clock.is_some() {
            return;
        }
        if self.0.driver.swap(true, Ordering::SeqCst) {
            self.0.wake.notify_all();
            return;
        }
        let weak = Arc::downgrade(&self.0);
        let spawned = thread::Builder::new()
            .name("backlog-live".into())
            .spawn(move || {
                while let Some(hub) = Weak::upgrade(&weak).map(Hub) {
                    hub.run_due();
                    // At most 100 ms: a dropped hub ends its thread soon.
                    let wait = hub
                        .next_due()
                        .map_or(100, |t| t.saturating_sub(hub.now()).clamp(1, 100));
                    let slots = lock(&hub.0.slots);
                    let _ = hub.0.wake.wait_timeout(slots, Duration::from_millis(wait));
                }
            });
        if spawned.is_err() {
            self.0.driver.store(false, Ordering::SeqCst);
        }
    }
}

/// A held watch; releasing twice is releasing once.
pub struct Watch {
    hub: Hub,
    key: String,
    released: AtomicBool,
}

impl Watch {
    pub fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        let last = {
            let mut slots = lock(&self.hub.0.slots);
            let Some(slot) = slots.get_mut(&self.key) else {
                return;
            };
            slot.watch_refs = slot.watch_refs.saturating_sub(1);
            if slot.watch_refs == 0 {
                slot.health = None;
                slot.generation += 1;
            }
            slot.watch_refs == 0
        };
        if last {
            self.hub.detach(&self.key);
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.release();
    }
}

static HUB: LazyLock<Hub> = LazyLock::new(|| Hub::new(Options::default()));
static OVERRIDE: LazyLock<RwLock<Option<Hub>>> = LazyLock::new(RwLock::default);

/// The hub of this process.
pub fn hub() -> Hub {
    OVERRIDE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| HUB.clone())
}

/// For tests: what the store's writes are told to.
pub fn set_hub(hub: Option<Hub>) {
    *OVERRIDE.write().unwrap_or_else(PoisonError::into_inner) = hub;
}

pub fn note_backlog_write(work_dir: &Path) {
    hub().note_write(&work_dir.to_string_lossy());
}
