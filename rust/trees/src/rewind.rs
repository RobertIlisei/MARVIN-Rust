//! `rewind.ts` (ADR-0144): a tab's conversation and files back to how they
//! were before one of its messages.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_base::async_lock::LockGuard;
use marvin_base::keyed_lock::session_lock_key;
use marvin_base::{js, json, sha1};
use marvin_sessions::meta::{self, Meta};
use marvin_sessions::transcript;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::paths::{self, canonical};
use crate::rewind_git::{Disk, Entry, Limits, Snapshot, is_marvin_state_path, plain_parents};
use crate::{Trees, lock};

pub const MAX_INTERVALS: usize = 50;
/// A turn does not wait for its first snapshot: it is taken beside the turn,
/// and only a call that can change the checkout waits for it. Where a turn has
/// to wait at start after all (the user's own hooks can write before any call),
/// this is the longest it waits. Also how long a closing session waits.
pub const BEFORE_DEADLINE: Duration = Duration::from_secs(3);
const MAX_MANIFEST: u64 = 64 * 1024 * 1024;
const NO_MESSAGE: &str = "That message cannot be rewound to: it is not in this conversation, or it was sent into a turn that was already running.";
const OUTSIDE: &str = "changed outside this tab's turns since that message";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Both,
    Conversation,
    Files,
}

impl Scope {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "both" => Some(Self::Both),
            "conversation" => Some(Self::Conversation),
            "files" => Some(Self::Files),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Conversation => "conversation",
            Self::Files => "files",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub project_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub error: String,
}

fn refuse(code: &str, error: impl Into<String>) -> Refusal {
    Refusal {
        code: code.into(),
        error: error.into(),
    }
}

/// Why a rewind did not answer: a refusal, or a record that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Refused(Refusal),
    Failed(String),
}

impl From<Refusal> for Stop {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

fn failed(error: impl std::fmt::Display) -> Stop {
    Stop::Failed(error.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub action: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
}

fn changes_value(changes: &[FileChange]) -> Vec<Value> {
    changes
        .iter()
        .map(|c| json!({"path": c.path, "action": c.action}))
        .collect()
}

fn skipped_value(skipped: &[SkippedFile]) -> Vec<Value> {
    skipped
        .iter()
        .map(|s| json!({"path": s.path, "reason": s.reason}))
        .collect()
}

/// One capture in flight.
struct Active {
    session: String,
    root: String,
    overlapped: AtomicBool,
    abandoned: AtomicBool,
    /// Until the first snapshot is over: no rewind restores here meanwhile.
    taking: AtomicBool,
    user_touched: Mutex<Vec<String>>,
    /// Turns true once the first snapshot is taken and recorded, or given up.
    recorded: watch::Receiver<bool>,
    /// Set while the closing snapshot is taken.
    settling: Mutex<Option<watch::Receiver<bool>>>,
}

/// Where a first snapshot stands. `Voided`: a change may have gone ahead
/// without it, so it is never recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    Pending,
    Taken,
    Voided,
}

/// How a wait for the first snapshot ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    Taken,
    Voided,
    Stopped,
}

impl Waited {
    pub fn name(self) -> &'static str {
        match self {
            Self::Taken => "taken",
            Self::Voided => "voided",
            Self::Stopped => "stopped",
        }
    }
}

struct Open {
    tab: Tab,
    turn_id: String,
    repo: (String, String),
    active: Arc<Active>,
    first: watch::Receiver<First>,
    /// The first snapshot is in the manifest.
    captured: Arc<AtomicBool>,
    limits: Limits,
}

/// The captures of this process.
#[derive(Default)]
pub struct Captures {
    active: Mutex<Vec<Arc<Active>>>,
    open: Mutex<HashMap<u64, Open>>,
    next: AtomicU64,
}

impl Captures {
    fn remove(&self, capture: &Arc<Active>) {
        lock(&self.active).retain(|c| !Arc::ptr_eq(c, capture));
    }

    fn all(&self) -> Vec<Arc<Active>> {
        lock(&self.active).clone()
    }
}

fn settling(
    captures: &[Arc<Active>],
    which: impl Fn(&Active) -> bool,
) -> Vec<watch::Receiver<bool>> {
    captures
        .iter()
        .filter(|c| which(c))
        .filter_map(|c| lock(&c.settling).clone())
        .collect()
}

async fn wait_all(pending: Vec<watch::Receiver<bool>>) {
    for mut done in pending {
        // A sender that is gone is a capture that ended.
        let _ = done.wait_for(|d| *d).await;
    }
}

fn late_reason(limit: Duration) -> String {
    let seconds = (limit.as_millis() + 500) / 1000;
    format!("it was not ready within {seconds} s (a large checkout or a busy Mac)")
}

/// Can anything of the user's write into the checkout before the first
/// snapshot is taken, past the wait each changing call makes? Any hook of theirs
/// can (a `PostToolUse` after a read, a `Stop` of a short turn), so any counts.
/// MARVIN loads the `user` settings source only; project hooks are not loaded
/// and plugin hooks are stripped (ADR-0054, ADR-0118). `settings`: the user's
/// `settings.json`.
pub fn user_has_hooks(settings: &std::path::Path) -> bool {
    let text = match fs::read(settings) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    let Some(value) = json::parse(&text) else {
        return true;
    };
    value["hooks"].as_object().is_some_and(|hooks| {
        hooks
            .values()
            .any(|set| set.as_array().is_some_and(|set| !set.is_empty()))
    })
}

fn ref_segment(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn ref_prefix(session: &str) -> String {
    format!("refs/marvin/rewind/{}/", ref_segment(session))
}

fn snapshot_ref(session: &str, id: &str, which: &str) -> String {
    format!("{}{}-{which}", ref_prefix(session), ref_segment(id))
}

struct Manifest {
    root: String,
    common_dir: String,
    intervals: Vec<Value>,
    /// Turns with no snapshot, and why, for the rewind that is then refused.
    missing: Map<String, Value>,
}

fn snapshot_value(s: &Snapshot) -> Value {
    json!({"tree": s.tree, "head": s.head, "excluded": s.excluded})
}

fn snapshot_of(value: Option<&Value>) -> Option<Snapshot> {
    let value = value?.as_object()?;
    let text = |k: &str| {
        value
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    Some(Snapshot {
        tree: text("tree"),
        head: text("head"),
        excluded: strings(value.get("excluded")),
    })
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

pub(crate) fn tree_lock_key(cwd: &str) -> String {
    format!("rewind-tree:{}", canonical(cwd))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

struct Target {
    user_index: usize,
    user_message: String,
    user_at: String,
    fresh: bool,
}

/// The message that started the turn, when it can be rewound to.
fn find_target(turns: &[Value], turn_id: &str) -> Option<Target> {
    let at = turns
        .iter()
        .position(|t| t["type"] == "turn.started" && text(t, "turnId") == turn_id)?;
    for i in (0..at).rev() {
        if turns[i]["type"] == "turn.started" {
            break;
        }
        if turns[i]["type"] == "turn.user" {
            return Some(Target {
                user_index: i,
                user_message: text(&turns[i], "message").to_string(),
                user_at: text(&turns[i], "at").to_string(),
                fresh: turns[at].get("sdkSessionFresh") == Some(&Value::Bool(true)),
            });
        }
    }
    None
}

/// The conversation to fork and the message ids to fork it at, newest first.
fn fork_point(visible: &[Value], target: &Target) -> Option<(String, Vec<String>)> {
    if target.fresh {
        return None;
    }
    let mut session = String::new();
    let mut uuids = Vec::new();
    for t in visible[..target.user_index].iter().rev() {
        if uuids.len() >= 50 {
            break;
        }
        if t["type"] != "cli.event" {
            continue;
        }
        let e = &t["event"];
        if !matches!(e["type"].as_str(), Some("assistant" | "user"))
            || json::truthy(e.get("parent_tool_use_id"))
        {
            continue;
        }
        let (Some(uuid), Some(id)) = (e["uuid"].as_str(), e["session_id"].as_str()) else {
            continue;
        };
        if session.is_empty() {
            session = id.to_string();
        }
        if id == session {
            uuids.push(uuid.to_string());
        }
    }
    (!session.is_empty()).then_some((session, uuids))
}

struct FilePlan {
    repo: (String, String),
    current: Snapshot,
    target: Snapshot,
    changes: Vec<FileChange>,
    skipped: Vec<SkippedFile>,
    not_captured: Vec<String>,
    token: String,
}

/// The newest rewind with no message and no undo after it.
fn undoable(turns: &[Value]) -> Option<&Value> {
    for t in turns.iter().rev() {
        match t["type"].as_str() {
            Some("turn.user" | "turn.rewind-undone") => return None,
            Some("turn.rewound") => return Some(t),
            _ => {}
        }
    }
    None
}

/// What the next turn is told.
fn model_note(scope: Scope, message: &str, restored: &[String], skipped: &[SkippedFile]) -> String {
    let collapsed = js::collapse_ws(message);
    let from = json::stringify(&Value::from(js::slice_to(&collapsed, 120)));
    let list = |paths: &[&str]| {
        if paths.len() > 20 {
            format!("{} and {} more", paths[..20].join(", "), paths.len() - 20)
        } else {
            paths.join(", ")
        }
    };
    if scope == Scope::Conversation {
        return format!(
            "The user rewound this conversation to before their message {from}. The files were NOT rewound: they may still hold changes made after that point. Read a file before editing it."
        );
    }
    let what = if scope == Scope::Files {
        "The conversation was not rewound, so earlier edits you remember may be gone."
    } else {
        "The conversation was rewound with them."
    };
    let mut parts = vec![format!(
        "The user restored files to how they were before their message {from}. {what} Read a file before editing it."
    )];
    let restored: Vec<&str> = restored.iter().map(String::as_str).collect();
    parts.push(if restored.is_empty() {
        "No file needed restoring.".into()
    } else {
        format!("Restored: {}.", list(&restored))
    });
    if !skipped.is_empty() {
        let paths: Vec<&str> = skipped.iter().map(|s| s.path.as_str()).collect();
        parts.push(format!("Left as they are now: {}.", list(&paths)));
    }
    parts.join(" ")
}

impl Trees {
    fn rewind_file(&self, tab: &Tab) -> Option<PathBuf> {
        let safe = marvin_base::paths::is_safe_project_dir(&tab.project_id)
            && !matches!(tab.session_id.as_str(), "" | "." | "..")
            && !tab.session_id.contains(['/', '\0']);
        safe.then(|| {
            self.data()
                .0
                .join("rewind")
                .join(&tab.project_id)
                .join(format!("{}.json", tab.session_id))
        })
    }

    fn read_rewind(&self, tab: &Tab) -> Option<Manifest> {
        let path = self.rewind_file(tab)?;
        let raw = paths::read_small(&path.to_string_lossy(), MAX_MANIFEST)?;
        Self::rewind_of(&json::parse(&raw)?)
    }

    /// What a change starts from. A file that cannot be read names snapshots
    /// that would be forgotten.
    fn rewind_to_change(&self, tab: &Tab) -> Result<Option<Manifest>, String> {
        let Some(path) = self.rewind_file(tab) else {
            return Ok(None);
        };
        let whole = |v: &Value| v["intervals"].is_array();
        let held = marvin_base::fsx::read_to_change(&path, whole)?;
        Ok(held.as_ref().and_then(Self::rewind_of))
    }

    fn rewind_of(value: &Value) -> Option<Manifest> {
        if value.get("version").and_then(Value::as_f64) != Some(1.0) {
            return None;
        }
        Some(Manifest {
            root: text(value, "root").to_string(),
            common_dir: text(value, "commonDir").to_string(),
            intervals: value.get("intervals")?.as_array()?.clone(),
            missing: value
                .get("missing")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    }

    fn write_rewind(&self, tab: &Tab, m: &Manifest) -> Result<(), String> {
        let file = self
            .rewind_file(tab)
            .ok_or("invalid projectId or sessionId")?;
        marvin_base::fsx::keep_unreadable(&file, |v| v["intervals"].is_array())?;
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)?;
            }
            let mut tmp = file.clone().into_os_string();
            tmp.push(".tmp");
            let mut value = json!({"version": 1, "root": m.root, "commonDir": m.common_dir, "intervals": m.intervals});
            if !m.missing.is_empty() {
                value["missing"] = Value::Object(m.missing.clone());
            }
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?
                .write_all(json::stringify(&value).as_bytes())?;
            fs::rename(&tmp, &file)
        };
        write().map_err(|e| e.to_string())
    }

    /// Holds the tab's manifest for one read-modify-write; no await inside.
    fn with_rewind<R>(&self, tab: &Tab, f: impl FnOnce() -> R) -> R {
        let held = self
            .inner
            .capture_files
            .get(&format!("rewind:{}/{}", tab.project_id, tab.session_id));
        let _held = lock(&held);
        f()
    }

    async fn add_interval(
        &self,
        tab: &Tab,
        repo: &(String, String),
        interval: Value,
    ) -> Result<(), String> {
        let prefix = ref_prefix(&tab.session_id);
        if let Some(old) = self.read_rewind(tab).filter(|m| m.root != repo.0) {
            let _ = self.delete_refs(&old.common_dir, &prefix, None).await;
        }
        let pair = |i: &Value, which: &str| {
            i.get(which).map(|s| {
                (
                    snapshot_ref(&tab.session_id, text(i, "id"), which),
                    text(s, "tree").to_string(),
                )
            })
        };
        let refs: Vec<(String, String)> = ["pre", "post"]
            .iter()
            .filter_map(|w| pair(&interval, w))
            .collect();
        let dropped = self.with_rewind(tab, || {
            let (mut intervals, missing) = self
                .rewind_to_change(tab)?
                .filter(|m| m.root == repo.0)
                .map(|m| (m.intervals, m.missing))
                .unwrap_or_default();
            intervals.push(interval);
            let over = intervals.len().saturating_sub(MAX_INTERVALS);
            let dropped: Vec<Value> = intervals.drain(..over).collect();
            let m = Manifest {
                root: repo.0.clone(),
                common_dir: repo.1.clone(),
                intervals,
                missing,
            };
            self.write_rewind(tab, &m).map(|()| dropped)
        })?;
        self.set_refs(&repo.0, &refs).await?;
        if !dropped.is_empty() {
            let names = dropped
                .iter()
                .flat_map(|d| ["pre", "post"].iter().filter_map(|w| pair(d, w)))
                .map(|(name, _)| name)
                .collect();
            self.delete_refs(&repo.0, &prefix, Some(names)).await?;
        }
        Ok(())
    }

    /// The tab is closing: its snapshots go.
    pub async fn drop_session_rewind(&self, tab: &Tab) {
        let captures = self.inner.captures.all();
        for c in captures.iter().filter(|c| c.session == tab.session_id) {
            c.abandoned.store(true, Ordering::SeqCst);
        }
        let mine = |c: &Active| c.session == tab.session_id;
        let mut pending = settling(&captures, mine);
        pending.extend(
            captures
                .iter()
                .filter(|c| mine(c))
                .map(|c| c.recorded.clone()),
        );
        let _ = tokio::time::timeout(BEFORE_DEADLINE, wait_all(pending)).await;
        let Some(m) = self.read_rewind(tab) else {
            return;
        };
        let _ = self
            .delete_refs(&m.common_dir, &ref_prefix(&tab.session_id), None)
            .await;
        if let Some(file) = self.rewind_file(tab) {
            let _ = fs::remove_file(file);
        }
    }

    /// The user wrote a file while turns run: theirs, not the turn's.
    pub fn note_user_write(&self, abs_path: &str) {
        let real = fs::canonicalize(paths::dirname(abs_path))
            .map(|d| paths::join(&d.to_string_lossy(), paths::basename(abs_path)))
            .unwrap_or_else(|_| abs_path.to_string());
        for c in self.inner.captures.all() {
            let Some(rel) = real.strip_prefix(&c.root).and_then(|r| r.strip_prefix('/')) else {
                continue;
            };
            let mut touched = lock(&c.user_touched);
            if !rel.is_empty() && !rel.starts_with("..") && !touched.iter().any(|t| t == rel) {
                touched.push(rel.to_string());
            }
        }
    }

    fn foreign_job_in(&self, root: &str, session: &str) -> bool {
        let key = tree_lock_key(root);
        self.world()
            .foreign_job_dirs(session)
            .iter()
            .any(|dir| tree_lock_key(dir) == key)
    }

    fn capture_failed(&self, session: &str, turn_id: &str, when: &str, reason: &str) {
        self.world().telemetry(
            json!({"kind": "rewind.capture.failed", "marvinSessionId": session,
            "turnId": turn_id, "when": when, "reason": js::slice_to(reason, 200)}),
        );
    }

    /// Remember why a turn has no snapshot: the newest `MAX_INTERVALS`.
    fn note_missing(&self, tab: &Tab, repo: &(String, String), turn_id: &str, why: String) {
        // Only the explanation is lost if this fails.
        let _ = self.with_rewind(tab, || {
            let mut m = self.rewind_to_change(tab)?.unwrap_or_else(|| Manifest {
                root: repo.0.clone(),
                common_dir: repo.1.clone(),
                intervals: Vec::new(),
                missing: Map::new(),
            });
            m.missing.insert(turn_id.to_string(), why.into());
            while m.missing.len() > MAX_INTERVALS {
                let Some(oldest) = m.missing.keys().next().cloned() else {
                    break;
                };
                m.missing.shift_remove(&oldest);
            }
            self.write_rewind(tab, &m)
        });
    }

    /// Before a turn: register it and start the snapshot of the checkout,
    /// without waiting for it (`await_before_snapshot` does, for a call that
    /// can change the checkout). Never fails the turn. `None` outside git; else
    /// the id to close.
    pub async fn begin_turn_capture(
        &self,
        tab: &Tab,
        turn_id: &str,
        cwd: &str,
        limits: Limits,
    ) -> Option<u64> {
        let limit = limits.deadline.min(*lock(&self.inner.capture_deadline));
        let until = Instant::now() + limit;
        let repo = tokio::time::timeout(limit, self.repo_info(cwd))
            .await
            .ok()??;
        let captures = &self.inner.captures;
        let foreign = self.foreign_job_in(&repo.0, &tab.session_id);
        let (first_tx, first) = watch::channel(First::Pending);
        let (recorded_tx, recorded) = watch::channel(false);
        // Turns that have ended here and are still taking their closing
        // snapshot: not writing any more, and to be waited for first.
        let mut previous = Vec::new();
        let active = {
            let mut all = lock(&captures.active);
            let mut overlapped = foreign;
            for other in all.iter().filter(|c| c.root == repo.0) {
                if lock(&other.settling).is_some() {
                    previous.push(other.clone());
                } else {
                    other.overlapped.store(true, Ordering::SeqCst);
                    overlapped = true;
                }
            }
            let active = Arc::new(Active {
                session: tab.session_id.clone(),
                root: repo.0.clone(),
                overlapped: AtomicBool::new(overlapped),
                abandoned: AtomicBool::new(false),
                taking: AtomicBool::new(true),
                user_touched: Mutex::default(),
                recorded,
                settling: Mutex::default(),
            });
            all.push(active.clone());
            active
        };
        let id = captures.next.fetch_add(1, Ordering::SeqCst) + 1;
        let captured = Arc::new(AtomicBool::new(false));
        lock(&captures.open).insert(
            id,
            Open {
                tab: tab.clone(),
                turn_id: turn_id.into(),
                repo: repo.clone(),
                active: active.clone(),
                first,
                captured: captured.clone(),
                limits,
            },
        );
        let (trees, tab, turn_id) = (self.clone(), tab.clone(), turn_id.to_string());
        tokio::spawn(async move {
            let left = || until.saturating_duration_since(Instant::now());
            let closings: Vec<_> = previous
                .iter()
                .filter_map(|c| lock(&c.settling).clone())
                .collect();
            if tokio::time::timeout(left(), wait_all(closings))
                .await
                .is_err()
            {
                // Not done by now: a write of this turn may be in it.
                lock(&trees.inner.captures.active).retain(|c| {
                    let stuck = previous.iter().any(|p| Arc::ptr_eq(p, c));
                    if stuck {
                        c.abandoned.store(true, Ordering::SeqCst);
                    }
                    !stuck
                });
            }
            let limited = Limits {
                deadline: left(),
                ..limits
            };
            let pre = tokio::time::timeout(left(), trees.capture_snapshot(&repo.0, limited))
                .await
                .unwrap_or_else(|_| Err("snapshot took too long".into()));
            let abandoned = || active.abandoned.load(Ordering::SeqCst);
            let recording = match pre {
                _ if abandoned() => {
                    first_tx.send_replace(First::Voided);
                    Ok(())
                }
                Ok(pre) => {
                    // The tree is written: whatever changes from here is not in
                    // it. Recording is not cut: listed and without a closing
                    // snapshot, the turn's files would count as someone else's.
                    first_tx.send_replace(First::Taken);
                    let interval = json!({"id": turn_id, "kind": "turn", "at": js::now_iso(), "pre": snapshot_value(&pre)});
                    let added = trees.add_interval(&tab, &repo, interval).await;
                    captured.store(added.is_ok(), Ordering::SeqCst);
                    added
                }
                Err(why) => Err(why),
            };
            if let Err(why) = recording {
                trees.capture_failed(&tab.session_id, &turn_id, "before", &why);
                if !abandoned() {
                    let said = if why.contains("took too long") {
                        late_reason(limit)
                    } else {
                        js::slice_to(&why, 200)
                    };
                    trees.note_missing(&tab, &repo, &turn_id, said);
                }
                trees.warm_snapshot_index(&repo.0);
                first_tx.send_if_modified(|f| {
                    let pending = *f == First::Pending;
                    if pending {
                        *f = First::Voided;
                    }
                    pending
                });
            }
            active.taking.store(false, Ordering::SeqCst);
            let _ = recorded_tx.send(true);
        });
        Some(id)
    }

    /// Held until the first snapshot is taken or given up, or `stopped` ends.
    /// Every call of a turn waits on the same one. `None` when there was nothing
    /// to wait for.
    pub async fn await_before_snapshot(
        &self,
        id: u64,
        stopped: impl std::future::Future<Output = ()>,
    ) -> Option<Waited> {
        let (mut first, session, turn_id) = {
            let open = lock(&self.inner.captures.open);
            let open = open.get(&id)?;
            if *open.first.borrow() != First::Pending {
                return None;
            }
            (
                open.first.clone(),
                open.tab.session_id.clone(),
                open.turn_id.clone(),
            )
        };
        let from = Instant::now();
        let outcome = tokio::select! {
            biased;
            () = stopped => Waited::Stopped,
            seen = first.wait_for(|f| *f != First::Pending) => match seen {
                Ok(f) if *f == First::Taken => Waited::Taken,
                // A sender that is gone took nothing.
                _ => Waited::Voided,
            },
        };
        self.world().telemetry(
            json!({"kind": "rewind.capture.waited", "marvinSessionId": session,
            "turnId": turn_id, "ms": u64::try_from(from.elapsed().as_millis()).unwrap_or(u64::MAX),
            "outcome": outcome.name()}),
        );
        Some(outcome)
    }

    /// The first snapshot of this capture is recorded or given up.
    pub async fn capture_ready(&self, id: u64) {
        let recorded = lock(&self.inner.captures.open)
            .get(&id)
            .map(|o| o.active.recorded.clone());
        if let Some(recorded) = recorded {
            wait_all(vec![recorded]).await;
        }
    }

    /// Every snapshot under way is written: the closing ones, and the first one
    /// of a turn that has not ended.
    pub async fn captures_settled(&self) {
        let captures = self.inner.captures.all();
        let mut pending = settling(&captures, |_| true);
        pending.extend(captures.iter().map(|c| c.recorded.clone()));
        wait_all(pending).await;
    }

    /// The turn ended: the closing snapshot is taken in the background. The
    /// handle ends when it is written.
    pub fn end_turn_capture(&self, id: u64) -> Option<tokio::task::JoinHandle<()>> {
        let open = lock(&self.inner.captures.open).remove(&id)?;
        if *open.first.borrow() == First::Voided {
            self.inner.captures.remove(&open.active);
            return None;
        }
        let (done, watching) = watch::channel(false);
        *lock(&open.active.settling) = Some(watching);
        let trees = self.clone();
        Some(tokio::spawn(async move {
            wait_all(vec![open.active.recorded.clone()]).await;
            if open.captured.load(Ordering::SeqCst)
                && let Err(why) = trees.close_capture(&open).await
            {
                trees.capture_failed(&open.tab.session_id, &open.turn_id, "after", &why);
            }
            trees.inner.captures.remove(&open.active);
            let _ = done.send(true);
        }))
    }

    async fn close_capture(&self, open: &Open) -> Result<(), String> {
        let (tab, turn_id, repo, active) =
            (&open.tab, open.turn_id.as_str(), &open.repo, &open.active);
        let post = self.capture_snapshot(&repo.0, open.limits).await?;
        let mine = |m: &Manifest| {
            (!active.abandoned.load(Ordering::SeqCst))
                .then(|| m.intervals.iter().position(|i| text(i, "id") == turn_id))
                .flatten()
        };
        if self.read_rewind(tab).as_ref().and_then(mine).is_none() {
            return Ok(());
        }
        let post_ref = snapshot_ref(&tab.session_id, turn_id, "post");
        self.set_refs(&repo.0, &[(post_ref.clone(), post.tree.clone())])
            .await?;
        let foreign = self.foreign_job_in(&repo.0, &tab.session_id);
        let written = self.with_rewind(tab, || {
            let Some(mut m) = self.rewind_to_change(tab)? else {
                return Ok(false);
            };
            let Some(at) = mine(&m) else { return Ok(false) };
            let Some(interval) = m.intervals[at].as_object_mut() else {
                return Ok(false);
            };
            interval.insert("post".into(), snapshot_value(&post));
            if active.overlapped.load(Ordering::SeqCst) || foreign {
                interval.insert("overlapped".into(), true.into());
            }
            let touched = lock(&active.user_touched).clone();
            if !touched.is_empty() {
                interval.insert("userTouched".into(), touched.into());
            }
            self.write_rewind(tab, &m).map(|()| true)
        })?;
        if !written {
            self.delete_refs(&repo.0, &ref_prefix(&tab.session_id), Some(vec![post_ref]))
                .await?;
        }
        Ok(())
    }

    fn job_busy(&self, session: &str) -> bool {
        self.world().session_busy(session) || self.world().job_running(session).is_some()
    }

    fn busy_refusal(&self, tab: &Tab) -> Result<(), Refusal> {
        let world = self.world();
        if world.is_supervisor_session(&tab.project_id, &tab.session_id) {
            return Err(refuse(
                "supervisor-session",
                "The supervisor's conversation is not a tab and cannot be rewound.",
            ));
        }
        if world.session_busy(&tab.session_id) {
            return Err(refuse(
                "turn-live",
                "A turn is running in this tab. Stop it or wait for it to finish.",
            ));
        }
        match world.job_running(&tab.session_id) {
            Some(what) => Err(refuse(
                "job-running",
                format!("A background job is still running in this tab (\"{what}\")."),
            )),
            None => Ok(()),
        }
    }

    fn shared_refusal(&self, tab: &Tab, meta: &Meta) -> Result<(), Stop> {
        let shared = |m: &Meta| m.get("tree").is_some_and(|t| t["mode"] == "shared");
        if !shared(meta) {
            return Ok(());
        }
        let metas = meta::list_session_metas(self.data(), &tab.project_id).map_err(failed)?;
        let id = |m: &Meta| {
            m.get("marvinSessionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let other = metas.iter().find(|m| {
            id(m) != tab.session_id
                && shared(m)
                && m.get("workDir") == meta.get("workDir")
                && self.job_busy(&id(m))
        });
        let Some(other) = other else { return Ok(()) };
        let name = other
            .get("title")
            .and_then(Value::as_str)
            .map_or_else(|| js::slice_to(&id(other), 8), str::to_string);
        Err(refuse(
            "shared-busy",
            format!("Another session ({name}) is working in the shared checkout this tab uses."),
        )
        .into())
    }

    async fn plan_files(&self, tab: &Tab, meta: &Meta, turn_id: &str) -> Result<FilePlan, Stop> {
        self.shared_refusal(tab, meta)?;
        let (cwd, present) = meta::resolve_session_cwd(meta);
        if !present {
            return Err(refuse("no-checkout", "This tab's checkout is no longer on disk.").into());
        }
        let Some(repo) = self.repo_info(&cwd).await else {
            return Err(refuse(
                "not-git",
                "This project is not a git repository, so no file snapshots are taken.",
            )
            .into());
        };
        let pending = settling(&self.inner.captures.all(), |c| c.root == repo.0);
        wait_all(pending).await;
        // Another session's first snapshot is being taken here, beside its
        // turn: files restored now could be half in it.
        if self.inner.captures.all().iter().any(|c| {
            c.root == repo.0
                && c.session != tab.session_id
                && c.taking.load(Ordering::SeqCst)
                && lock(&c.settling).is_none()
        }) {
            return Err(refuse(
                "shared-busy",
                "Another session is starting a turn in the checkout this tab uses. Try again in a moment.",
            )
            .into());
        }
        let manifest = self.read_rewind(tab).filter(|m| m.root == repo.0);
        let why = manifest
            .as_ref()
            .and_then(|m| m.missing.get(turn_id))
            .and_then(Value::as_str)
            .map(str::to_string);
        let none = || {
            if let Some(why) = &why {
                return refuse(
                    "no-checkpoint",
                    format!(
                        "No file snapshot for this message: {why}. Only the conversation can be rewound."
                    ),
                );
            }
            refuse(
                "no-checkpoint",
                format!(
                    "No file snapshot for this message (it failed, was taken in another checkout, or is older than the last {MAX_INTERVALS})."
                ),
            )
        };
        let m = manifest.ok_or_else(none)?;
        let k = m
            .intervals
            .iter()
            .position(|i| text(i, "id") == turn_id && text(i, "kind") == "turn")
            .ok_or_else(none)?;
        let current = self
            .capture_snapshot(&repo.0, Limits::default())
            .await
            .map_err(|e| {
                refuse(
                    "capture-failed",
                    format!("The checkout could not be snapshotted: {e}"),
                )
            })?;
        let since: Vec<(Snapshot, Option<Snapshot>, &Value)> = m.intervals[k..]
            .iter()
            .map(|i| {
                (
                    snapshot_of(i.get("pre")).unwrap_or_default(),
                    snapshot_of(i.get("post")),
                    i,
                )
            })
            .collect();
        let snapshots: Vec<&Snapshot> = since
            .iter()
            .flat_map(|(pre, post, _)| std::iter::once(pre).chain(post.as_ref()))
            .chain(std::iter::once(&current))
            .collect();
        if snapshots.iter().any(|s| s.head != current.head) {
            return Err(refuse("head-moved", "HEAD has moved since that message (a commit, checkout or reset). Restoring files would undo part of that history, so only the conversation can be rewound.").into());
        }
        let target = since[0].0.clone();
        let excluded: BTreeSet<&str> = snapshots
            .iter()
            .flat_map(|s| s.excluded.iter().map(String::as_str))
            .collect();
        let compared = async {
            let mut outside: HashSet<String> = HashSet::new();
            for (i, (pre, post, interval)) in since.iter().enumerate() {
                let next = since.get(i + 1).map_or(&current, |n| &n.0);
                match post {
                    Some(post) if !json::truthy(interval.get("overlapped")) => {
                        outside.extend(strings(interval.get("userTouched")));
                        outside.extend(self.changed_paths(&repo.0, &post.tree, &next.tree).await?);
                    }
                    _ => {
                        let end = post.as_ref().map_or(&next.tree, |p| &p.tree);
                        outside.extend(self.changed_paths(&repo.0, &pre.tree, end).await?);
                        if let Some(post) = post {
                            outside
                                .extend(self.changed_paths(&repo.0, &post.tree, &next.tree).await?);
                        }
                    }
                }
            }
            let changed: Vec<String> = self
                .changed_paths(&repo.0, &target.tree, &current.tree)
                .await?
                .into_iter()
                .filter(|p| !is_marvin_state_path(p))
                .collect();
            let was = self.tree_entries(&repo.0, &target.tree, &changed).await?;
            let now = self.tree_entries(&repo.0, &current.tree, &changed).await?;
            Ok::<_, String>((outside, changed, was, now))
        };
        let (outside, changed, was, now) = compared.await.map_err(|e| {
            refuse(
                "capture-failed",
                format!("The snapshots could not be compared: {e}"),
            )
        })?;
        let submodule =
            |m: &HashMap<String, Entry>, p: &str| m.get(p).is_some_and(|e| e.mode == "160000");
        let mut changes = Vec::new();
        let mut skipped = Vec::new();
        for p in changed {
            if outside.contains(&p) {
                skipped.push(SkippedFile {
                    path: p,
                    reason: OUTSIDE.into(),
                });
            } else if excluded.contains(p.as_str()) {
                continue;
            } else if submodule(&was, &p) || submodule(&now, &p) {
                skipped.push(SkippedFile {
                    path: p,
                    reason: "a submodule".into(),
                });
            } else {
                let action = if !was.contains_key(&p) {
                    "delete"
                } else if now.contains_key(&p) {
                    "restore"
                } else {
                    "recreate"
                };
                changes.push(FileChange { path: p, action });
            }
        }
        let listed: Vec<Value> = changes
            .iter()
            .map(|c| {
                json!([
                    c.path,
                    c.action,
                    now.get(&c.path).map_or("", |e| e.oid.as_str())
                ])
            })
            .collect();
        let token = sha1::hex(json::stringify(&json!([turn_id, current.head, listed])).as_bytes());
        let mut not_captured: Vec<String> = excluded.iter().map(|p| (*p).to_string()).collect();
        not_captured.sort_by(|a, b| js::cmp_utf16(a, b));
        not_captured.truncate(30);
        Ok(FilePlan {
            repo,
            current,
            target,
            changes,
            skipped,
            not_captured,
            token,
        })
    }

    /// Writes the files of `paths` that still hold what `expected` says.
    async fn restore_paths(
        &self,
        root: &str,
        paths: &[String],
        expected: &HashMap<String, Entry>,
        target: &HashMap<String, Entry>,
        target_tree: &str,
    ) -> Result<(Vec<String>, Vec<SkippedFile>), String> {
        let mut skipped = Vec::new();
        let same = |disk: &Disk, entry: Option<&Entry>| match (disk, entry) {
            (Disk::None, None) => true,
            (Disk::File(a), Some(b)) => a == b,
            _ => false,
        };
        let mut remove = Vec::new();
        let mut write = Vec::new();
        for (written, list) in [(false, &mut remove), (true, &mut write)] {
            // Removals first: a file may have to make way for a folder.
            for p in paths.iter().filter(|p| target.contains_key(*p) == written) {
                if !plain_parents(root, p) {
                    skipped.push(SkippedFile {
                        path: p.clone(),
                        reason: "a folder above it is now a link or a file".into(),
                    });
                } else if !same(&self.disk_entry(root, p).await?, expected.get(p)) {
                    skipped.push(SkippedFile {
                        path: p.clone(),
                        reason: "changed on disk since, or never captured".into(),
                    });
                } else {
                    list.push(p.clone());
                }
            }
            if written {
                // What could not be written is found below.
                let _ = self.restore_files(root, target_tree, list, &[]).await;
            } else {
                self.restore_files(root, target_tree, &[], list).await?;
            }
        }
        let mut restored = Vec::new();
        for p in remove.into_iter().chain(write) {
            if same(&self.disk_entry(root, &p).await?, target.get(&p)) {
                restored.push(p);
            } else {
                skipped.push(SkippedFile {
                    path: p,
                    reason: "could not be written".into(),
                });
            }
        }
        restored.sort_by(|a, b| js::cmp_utf16(a, b));
        Ok((restored, skipped))
    }

    async fn add_restore_interval(
        &self,
        tab: &Tab,
        repo: &(String, String),
        id: &str,
        pre: &Snapshot,
    ) -> Result<(), String> {
        let post = self.capture_snapshot(&repo.0, Limits::default()).await.ok();
        let mut interval =
            json!({"id": id, "kind": "rewind", "at": js::now_iso(), "pre": snapshot_value(pre)});
        if let Some(post) = post {
            interval["post"] = snapshot_value(&post);
        }
        self.add_interval(tab, repo, interval).await
    }

    fn transcript_values(&self, tab: &Tab, visible: bool) -> Result<Vec<Value>, Stop> {
        let lines = transcript::load_session(self.data(), &tab.project_id, &tab.session_id)
            .map_err(failed)?
            .unwrap_or_default();
        let lines = if visible {
            transcript::apply_rewinds(lines).map_err(failed)?
        } else {
            lines
        };
        Ok(lines.iter().map(transcript::Line::value).collect())
    }

    fn read_meta(&self, tab: &Tab) -> Result<Option<Meta>, Stop> {
        meta::read_session_meta(self.data(), &tab.project_id, &tab.session_id).map_err(failed)
    }

    fn read_target(&self, tab: &Tab, turn_id: &str) -> Result<(Meta, Vec<Value>, Target), Stop> {
        let meta = self.read_meta(tab)?;
        let visible = self.transcript_values(tab, true)?;
        match (meta, find_target(&visible, turn_id)) {
            (Some(meta), Some(target)) => Ok((meta, visible, target)),
            _ => Err(refuse("no-message", NO_MESSAGE).into()),
        }
    }

    /// What a rewind to this message would do.
    pub async fn preview_rewind(&self, tab: &Tab, turn_id: &str) -> Result<Value, Stop> {
        self.busy_refusal(tab)?;
        let (meta, visible, target) = self.read_target(tab, turn_id)?;
        let point = fork_point(&visible, &target);
        let hidden = visible[target.user_index..]
            .iter()
            .filter(|t| t["type"] == "turn.user")
            .count();
        let cwd = meta::resolve_session_cwd(&meta).0;
        let on_disk = match &point {
            Some((session, _)) => self
                .world()
                .session_message_ids(session, &cwd)
                .await
                .is_some_and(|ids| !ids.is_empty()),
            None => true,
        };
        let mut conversation = json!({"available": on_disk});
        if !on_disk {
            conversation["reason"] = "The model's saved conversation is no longer on disk.".into();
        }
        conversation["hiddenMessages"] = hidden.into();
        conversation["fresh"] = point.is_none().into();
        let files = match self.plan_files(tab, &meta, turn_id).await {
            Ok(p) => json!({"available": true, "changes": changes_value(&p.changes),
                "skipped": skipped_value(&p.skipped), "notCaptured": p.not_captured, "token": p.token}),
            Err(Stop::Refused(r)) => json!({"available": false, "reason": r.error, "changes": [],
                "skipped": [], "notCaptured": [], "token": ""}),
            Err(stop) => return Err(stop),
        };
        Ok(
            json!({"ok": true, "turnId": turn_id, "message": target.user_message,
            "conversation": conversation, "files": files}),
        )
    }

    /// Holds the tab, and its checkout when files are touched, so that no turn
    /// and no other rewind runs in between.
    async fn hold_for_rewind(&self, tab: &Tab, files: bool) -> Result<Held, Stop> {
        let session = self
            .inner
            .locks
            .hold(&session_lock_key(&tab.session_id))
            .await;
        lock(&self.inner.rewinding).insert(tab.session_id.clone());
        let mut held = Held {
            trees: self.clone(),
            session: tab.session_id.clone(),
            _tree: None,
            _session: session,
        };
        if files && let Some(meta) = self.read_meta(tab)? {
            let cwd = meta::resolve_session_cwd(&meta).0;
            held._tree = Some(self.inner.locks.hold(&tree_lock_key(&cwd)).await);
        }
        Ok(held)
    }

    pub async fn apply_rewind(
        &self,
        tab: &Tab,
        turn_id: &str,
        scope: Scope,
        expect: Option<&str>,
    ) -> Result<Value, Stop> {
        let wants_files = scope != Scope::Conversation;
        let wants_conversation = scope != Scope::Files;
        let _held = self.hold_for_rewind(tab, wants_files).await?;
        self.busy_refusal(tab)?;
        let (session_meta, visible, target) = self.read_target(tab, turn_id)?;
        let (cwd, _) = meta::resolve_session_cwd(&session_meta);

        let plan = if wants_files {
            let plan = self.plan_files(tab, &session_meta, turn_id).await?;
            if expect != Some(plan.token.as_str()) {
                return Err(refuse(
                    "changed-since-preview",
                    "The files changed since the list was shown. Look at it again.",
                )
                .into());
            }
            Some(plan)
        } else {
            None
        };

        let mut fork: Option<String> = None;
        let mut before = Value::Null;
        if wants_conversation {
            before = transcript::SdkSessionIds::default()
                .last(self.data(), &tab.project_id, &tab.session_id)
                .map_err(failed)?;
            if let Some((from, uuids)) = fork_point(&visible, &target) {
                let cannot = |e: String| {
                    refuse(
                        "fork-failed",
                        format!("The conversation could not be forked: {e}"),
                    )
                };
                let chain: HashSet<String> = self
                    .world()
                    .session_message_ids(&from, &cwd)
                    .await
                    .ok_or_else(|| cannot("it is no longer on disk".into()))?
                    .into_iter()
                    .collect();
                let up_to = uuids
                    .iter()
                    .find(|u| chain.contains(*u))
                    .or_else(|| uuids.first());
                let up_to = up_to.ok_or_else(|| cannot("it has no message to fork at".into()))?;
                fork = Some(
                    self.world()
                        .fork_session(&from, up_to, &cwd)
                        .await
                        .map_err(cannot)?,
                );
            }
        }

        let rewind_id = uuid::Uuid::new_v4().to_string();
        let mut restored = Vec::new();
        let mut skipped = Vec::new();
        let mut files = None;
        if let Some(plan) = plan {
            let (repo, current) = (&plan.repo, &plan.current);
            let undo = |which: &str, tree: &str| {
                (
                    snapshot_ref(&tab.session_id, "undo", which),
                    tree.to_string(),
                )
            };
            self.set_refs(
                &repo.0,
                &[
                    undo("before", &current.tree),
                    undo("after", &plan.target.tree),
                ],
            )
            .await
            .map_err(failed)?;
            let paths: Vec<String> = plan.changes.iter().map(|c| c.path.clone()).collect();
            let expected = self
                .tree_entries(&repo.0, &current.tree, &paths)
                .await
                .map_err(failed)?;
            let wanted = self
                .tree_entries(&repo.0, &plan.target.tree, &paths)
                .await
                .map_err(failed)?;
            let done = self
                .restore_paths(&repo.0, &paths, &expected, &wanted, &plan.target.tree)
                .await
                .map_err(failed)?;
            restored = done.0;
            skipped = plan.skipped.clone();
            skipped.extend(done.1);
            self.add_restore_interval(tab, repo, &rewind_id, current)
                .await
                .map_err(failed)?;
            files = Some(
                json!({"head": current.head, "before": current.tree, "after": plan.target.tree,
                "paths": restored, "skipped": skipped.len()}),
            );
        }

        let mut record = json!({"type": "turn.rewound", "at": js::now_iso(), "rewindId": rewind_id,
            "targetTurnId": turn_id, "scope": scope.name()});
        if wants_conversation {
            record["sdkSessionId"] = fork.clone().into();
            record["sdkSessionBefore"] = before;
        }
        if let Some(files) = files {
            record["files"] = files;
        }
        transcript::append_session_turn(self.data(), &tab.project_id, &tab.session_id, &record)
            .map_err(failed)?;
        let mut cancelled = 0;
        if wants_conversation {
            self.world().sdk_session_after_rewind(
                &tab.project_id,
                &tab.session_id,
                fork.as_deref(),
            );
            for w in self.world().wakeups(&tab.project_id, &tab.session_id) {
                if w.author.as_deref() != Some("supervisor")
                    && js::cmp_utf16(&w.created_at, &target.user_at).is_ge()
                    && self.world().cancel_wakeup(&tab.project_id, &w.id)
                {
                    cancelled += 1;
                }
            }
        }
        let mut patch: Vec<(&str, Option<Value>)> = Vec::new();
        if wants_conversation {
            forget_since(&session_meta, &target.user_at, &mut patch);
        }
        if !restored.is_empty() {
            patch.push(("lastEditAt", Some(js::now_iso().into())));
        }
        let note = model_note(scope, &target.user_message, &restored, &skipped);
        patch.push(("rewindNote", Some(note.into())));
        meta::update_session_meta(
            self.data(),
            &tab.project_id,
            &tab.session_id,
            &patch,
            js::now_ms(),
        )
        .map_err(failed)?;
        if wants_conversation {
            self.world()
                .forget_skill_runs(&tab.project_id, &tab.session_id, &cwd);
        }
        self.world().telemetry(
            json!({"kind": "rewind.applied", "marvinSessionId": tab.session_id,
            "scope": scope.name(), "restored": restored.len(), "skipped": skipped.len(),
            "cancelledWakeups": cancelled}),
        );
        Ok(
            json!({"ok": true, "rewindId": rewind_id, "message": target.user_message,
            "conversation": wants_conversation, "restored": restored,
            "skipped": skipped_value(&skipped), "cancelledWakeups": cancelled}),
        )
    }

    pub async fn undo_rewind(&self, tab: &Tab) -> Result<Value, Stop> {
        let had_files = undoable(&self.transcript_values(tab, false)?)
            .is_some_and(|m| m.get("files").is_some());
        let _held = self.hold_for_rewind(tab, had_files).await?;
        self.busy_refusal(tab)?;
        let turns = self.transcript_values(tab, false)?;
        let (Some(marker), Some(session_meta)) = (undoable(&turns), self.read_meta(tab)?) else {
            return Err(refuse(
                "nothing-to-undo",
                "There is no rewind to undo: a message was sent since, or it was already undone.",
            )
            .into());
        };

        let mut restored = Vec::new();
        let mut skipped = Vec::new();
        if let Some(files) = marker.get("files").filter(|f| f.is_object()) {
            self.shared_refusal(tab, &session_meta)?;
            let cwd = meta::resolve_session_cwd(&session_meta).0;
            let Some(repo) = self.repo_info(&cwd).await else {
                return Err(
                    refuse("no-checkout", "This tab's checkout is no longer on disk.").into(),
                );
            };
            let (head, before, after) = (
                text(files, "head"),
                text(files, "before"),
                text(files, "after"),
            );
            let paths = strings(files.get("paths"));
            if self.head_sha(&repo.0, Duration::from_secs(20)).await != head {
                return Err(refuse(
                    "head-moved",
                    "HEAD has moved since the rewind, so the files are left as they are.",
                )
                .into());
            }
            let brought = async {
                let current = self.capture_snapshot(&repo.0, Limits::default()).await?;
                let left = self.tree_entries(&repo.0, after, &paths).await?;
                let wanted = self.tree_entries(&repo.0, before, &paths).await?;
                let done = self
                    .restore_paths(&repo.0, &paths, &left, &wanted, before)
                    .await?;
                let id = uuid::Uuid::new_v4().to_string();
                self.add_restore_interval(tab, &repo, &id, &current).await?;
                Ok::<_, String>(done)
            };
            (restored, skipped) = brought.await.map_err(|e| {
                refuse(
                    "undo-failed",
                    format!("The files could not be brought back: {e}"),
                )
            })?;
        }
        let conversation = text(marker, "scope") != "files";
        let previous = marker
            .get("sdkSessionBefore")
            .cloned()
            .unwrap_or(Value::Null);
        let mut record = json!({"type": "turn.rewind-undone", "at": js::now_iso()});
        if let Some(id) = marker.get("rewindId") {
            record["rewindId"] = id.clone();
        }
        if conversation {
            record["sdkSessionId"] = previous.clone();
        }
        record["restored"] = restored.len().into();
        record["skipped"] = skipped.len().into();
        transcript::append_session_turn(self.data(), &tab.project_id, &tab.session_id, &record)
            .map_err(failed)?;
        if conversation {
            self.world().sdk_session_after_rewind(
                &tab.project_id,
                &tab.session_id,
                previous.as_str(),
            );
        }
        let mut patch: Vec<(&str, Option<Value>)> = vec![("rewindNote", None)];
        if !restored.is_empty() {
            patch.push(("lastEditAt", Some(js::now_iso().into())));
        }
        meta::update_session_meta(
            self.data(),
            &tab.project_id,
            &tab.session_id,
            &patch,
            js::now_ms(),
        )
        .map_err(failed)?;
        let message = find_target(&turns, text(marker, "targetTurnId"))
            .map_or_else(String::new, |t| t.user_message);
        let mut out = json!({"ok": true});
        if let Some(id) = marker.get("rewindId") {
            out["rewindId"] = id.clone();
        }
        out["message"] = message.into();
        out["conversation"] = conversation.into();
        out["restored"] = restored.into();
        out["skipped"] = skipped_value(&skipped).into();
        out["cancelledWakeups"] = 0.into();
        Ok(out)
    }
}

/// What the tab knew only because of the messages now hidden.
fn forget_since(session_meta: &Meta, at: &str, patch: &mut Vec<(&str, Option<Value>)>) {
    patch.extend([
        ("scopeMetAt", None),
        ("attention", None),
        (marvin_sessions::attention::ASIDE, None),
        ("waitStretch", None),
    ]);
    let empty = Map::new();
    let runs = session_meta
        .get("skillsRunAt")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let stale = |ran: &Value| js::cmp_utf16(ran.as_str().unwrap_or(""), at).is_ge();
    if runs.values().any(stale) {
        let kept: Vec<Value> = session_meta
            .get("skillsRun")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|n| !n.as_str().and_then(|n| runs.get(n)).is_some_and(stale))
            .cloned()
            .collect();
        let at_kept: Map<String, Value> = runs
            .iter()
            .filter(|(_, ran)| !stale(ran))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        patch.push(("skillsRun", Some(kept.into())));
        patch.push(("skillsRunAt", Some(at_kept.into())));
    }
}

struct Held {
    trees: Trees,
    session: String,
    _tree: Option<LockGuard>,
    _session: LockGuard,
}

impl Drop for Held {
    fn drop(&mut self) {
        lock(&self.trees.inner.rewinding).remove(&self.session);
    }
}
