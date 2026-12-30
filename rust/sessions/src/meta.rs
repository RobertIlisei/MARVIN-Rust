//! `session-meta.ts`: the mutable record beside each transcript. It is kept as
//! the JSON it is, so a field this code does not know survives a rewrite.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use marvin_base::keyed_lock::with_keyed_lock;
use marvin_base::paths::DataDir;
use marvin_base::{fsx, js, json};
use serde_json::{Map, Value};

use crate::transcript::Unreadable;

pub const SESSION_META_MAX_BYTES: usize = 64 * 1024;
/// Closed sessions older than this are left out of the watch's listing.
pub const CLOSED_META_SKIP_MS: i64 = 7 * 24 * 3600 * 1000;

/// A stored record.
pub type Meta = Map<String, Value>;
/// Fields to set; `None` is JavaScript's `undefined` and removes one.
pub type Patch<'a> = &'a [(&'a str, Option<Value>)];

/// `/^[A-Za-z0-9._-]{1,128}$/`
pub fn matches_safe_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub use marvin_base::paths::{is_safe_id, is_safe_project_dir};

/// The one validation every reader applies: a v1 meta.
fn is_record(value: &Value) -> bool {
    value.get("version").and_then(Value::as_f64) == Some(1.0)
        && json::truthy(value.get("tree"))
        && json::truthy(value.get("posture"))
        && ["workDir", "marvinSessionId", "projectId"]
            .iter()
            .all(|k| value.get(*k).is_some_and(Value::is_string))
}

/// Nothing for what is not a record.
pub fn parse_session_meta(raw: &str) -> Result<Option<Meta>, Unreadable> {
    match json::parse(raw).filter(is_record) {
        Some(Value::Object(meta)) => Ok(Some(meta)),
        _ => Ok(None),
    }
}

/// Nothing for an unsafe id, a missing file or a damaged one.
pub fn read_session_meta(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Meta>, Unreadable> {
    if !is_safe_project_dir(project_id) {
        return Ok(None);
    }
    let Some(path) = data.session_meta_file(project_id, session_id) else {
        return Ok(None);
    };
    match fsx::read_text(&path) {
        Ok(text) => parse_session_meta(&text),
        Err(_) => Ok(None),
    }
}

/// The record a tab's turn starts from. One that is there and cannot be read
/// is an error: read as none, the tab would get another tree and posture.
pub fn session_meta_to_start(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Meta>, Unreadable> {
    if !is_safe_project_dir(project_id) {
        return Ok(None);
    }
    let Some(path) = data.session_meta_file(project_id, session_id) else {
        return Ok(None);
    };
    match fsx::read_text(&path) {
        Ok(text) => parse_session_meta(&text),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(Unreadable::Thrown(fsx::cannot_be_read(&path, &why))),
    }
}

/// The key of a tab's record that names the backlog item the runtime started it
/// for (ADR-0139).
pub const PULLED_KEY: &str = "pulledItem";

/// That item. A record that is there and cannot be read may name one, so the
/// tab gets a name no item has.
pub fn pulled_item(data: &DataDir, project_id: &str, session_id: &str) -> Option<String> {
    match read_session_meta(data, project_id, session_id) {
        Ok(Some(meta)) => meta.get(PULLED_KEY)?.as_str().map(str::to_string),
        Ok(None) => {
            let file = data.session_meta_file(project_id, session_id)?;
            file.exists().then(|| "?".into())
        }
        Err(_) => Some("?".into()),
    }
}

fn text<'a>(meta: &'a Meta, key: &str) -> &'a str {
    meta.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Atomically, through `<file>.tmp`. The error is the original's text.
pub fn write_session_meta(data: &DataDir, meta: &Meta) -> Result<(), String> {
    let project_id = text(meta, "projectId");
    let session_id = text(meta, "marvinSessionId");
    if !is_safe_project_dir(project_id) || !is_safe_id(session_id) {
        return Err("invalid projectId or sessionId".into());
    }
    let serialized = json::stringify_pretty(&Value::Object(meta.clone()));
    if serialized.len() > SESSION_META_MAX_BYTES {
        return Err(format!("meta exceeds {SESSION_META_MAX_BYTES} bytes"));
    }
    let (Some(path), Some(dir)) = (
        data.session_meta_file(project_id, session_id),
        data.sessions_dir(project_id),
    ) else {
        return Err("invalid projectId or sessionId".into());
    };
    fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
    fsx::keep_unreadable(&path, |v| {
        v["version"] == 1 && v["tree"].is_object() && v["posture"].is_object()
    })?;
    let mut tmp = path.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, format!("{serialized}\n")).map_err(|e| fsx::node_error(&e, "open", &tmp))?;
    fs::rename(&tmp, &path).map_err(|e| fsx::node_error(&e, "rename", &tmp))?;
    meta_cache().remove(&path);
    Ok(())
}

fn apply(meta: &mut Meta, patch: Patch) {
    for (key, value) in patch {
        match value {
            Some(value) => {
                meta.insert((*key).into(), value.clone());
            }
            None => {
                meta.shift_remove(*key);
            }
        }
    }
}

/// What a turn start always knows.
pub struct Seed {
    pub work_dir: String,
    pub tree: Value,
    pub posture: Value,
}

/// Holds one record's read and write together. The original needs no lock: its
/// one thread cannot run another change between the two. Not reentrant: inside,
/// write with [`update_held`].
pub fn with_meta_lock<T>(project_id: &str, session_id: &str, f: impl FnOnce() -> T) -> T {
    with_keyed_lock(&format!("meta:{project_id}/{session_id}"), f)
}

/// Create from `seed`, or merge `patch` over the record. `updatedAt` is stamped.
/// A record that cannot be read is an error and stays as it is.
pub fn upsert_session_meta(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    seed: Seed,
    patch: Patch,
    now_ms: i64,
) -> Result<Option<Meta>, Unreadable> {
    with_meta_lock(project_id, session_id, || {
        let now = Value::from(js::iso(now_ms));
        let next = match session_meta_to_start(data, project_id, session_id)? {
            Some(mut existing) => {
                apply(&mut existing, patch);
                existing.insert("updatedAt".into(), now);
                existing
            }
            None => {
                let mut next = Meta::new();
                next.insert("version".into(), 1.into());
                next.insert("marvinSessionId".into(), session_id.into());
                next.insert("projectId".into(), project_id.into());
                next.insert("workDir".into(), seed.work_dir.into());
                next.insert("createdAt".into(), now.clone());
                next.insert("updatedAt".into(), now);
                next.insert("tree".into(), seed.tree);
                next.insert("posture".into(), seed.posture);
                apply(&mut next, patch);
                next
            }
        };
        Ok(write_session_meta(data, &next).is_ok().then_some(next))
    })
}

/// Patch an existing record only; a missing one is left missing.
pub fn update_session_meta(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    patch: Patch,
    now_ms: i64,
) -> Result<Option<Meta>, Unreadable> {
    with_meta_lock(project_id, session_id, || {
        update_held(data, project_id, session_id, patch, now_ms)
    })
}

/// [`update_session_meta`] for a caller that holds [`with_meta_lock`].
pub fn update_held(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    patch: Patch,
    now_ms: i64,
) -> Result<Option<Meta>, Unreadable> {
    let Some(mut next) = read_session_meta(data, project_id, session_id)? else {
        return Ok(None);
    };
    apply(&mut next, patch);
    next.insert("updatedAt".into(), js::iso(now_ms).into());
    Ok(write_session_meta(data, &next).is_ok().then_some(next))
}

fn meta_names(dir: &Path) -> Vec<(String, String)> {
    fsx::read_dir_names(dir)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|name| {
            let id = name.strip_suffix(".meta.json")?.to_string();
            Some((name, id))
        })
        .collect()
}

pub fn list_session_metas(data: &DataDir, project_id: &str) -> Result<Vec<Meta>, Unreadable> {
    if !is_safe_project_dir(project_id) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let Some(dir) = data.sessions_dir(project_id) else {
        return Ok(out);
    };
    for (_, id) in meta_names(&dir) {
        out.extend(read_session_meta(data, project_id, &id)?);
    }
    Ok(out)
}

struct Cached {
    mtime_ms: f64,
    size: u64,
    /// The folder's mtime when this file was last stat-ed.
    dir_mtime_ms: f64,
    meta: Option<Meta>,
}

/// One for the process, as the original's: every write here evicts, so that a
/// listing never skips a session this process reopened.
static META_CACHE: LazyLock<Mutex<HashMap<PathBuf, Cached>>> = LazyLock::new(Mutex::default);

fn meta_cache() -> MutexGuard<'static, HashMap<PathBuf, Cached>> {
    // A panic elsewhere leaves a map that is still sound.
    META_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The watch's listing: a file whose (mtime, size) has not changed is not read
/// again.
#[derive(Default, Clone, Copy)]
pub struct MetaCache;

#[derive(Debug, Default, Clone)]
pub struct ListOptions {
    /// Metas closed longer ago than this are neither read nor returned.
    pub skip_closed_older_than_ms: Option<i64>,
    /// Sessions checked and returned whatever their age.
    pub include: HashSet<String>,
}

fn closed_long_ago(meta: Option<&Meta>, now: i64, ms: i64) -> Result<bool, Unreadable> {
    let closed_at = meta.and_then(|m| m.get("closedAt"));
    if !json::truthy(closed_at) {
        return Ok(false);
    }
    // MARVIN only ever wrote a date string.
    let Some(Value::String(at)) = closed_at else {
        return Ok(false);
    };
    Ok(js::date_parse(at).is_some_and(|at| now - at > ms))
}

impl MetaCache {
    pub fn list(
        self,
        data: &DataDir,
        project_id: &str,
        options: &ListOptions,
        now: i64,
    ) -> Result<Vec<Meta>, Unreadable> {
        if !is_safe_project_dir(project_id) {
            return Ok(Vec::new());
        }
        let Some(dir) = data.sessions_dir(project_id) else {
            return Ok(Vec::new());
        };
        // Before the listing: a change made during it is seen by the next one.
        let Ok(dir_mtime_ms) = fs::metadata(&dir).map(|m| fsx::mtime_ms(&m)) else {
            return Ok(Vec::new());
        };
        let names = meta_names(&dir);
        let mut entries = meta_cache();
        let mut present = HashSet::new();
        let mut out = Vec::new();
        for (name, id) in names {
            let path = dir.join(&name);
            present.insert(path.clone());
            if !is_safe_id(&id) {
                continue;
            }
            let skip = options
                .skip_closed_older_than_ms
                .filter(|_| !options.include.contains(&id));
            // A long-closed meta is not stat-ed again while its folder is
            // untouched: a writer renames the new file in, so a reopen by
            // another process shows there.
            if let Some(ms) = skip
                && let Some(hit) = entries.get(&path)
                && hit.dir_mtime_ms == dir_mtime_ms
                && closed_long_ago(hit.meta.as_ref(), now, ms)?
            {
                continue;
            }
            let Ok(stat) = fs::metadata(&path) else {
                entries.remove(&path);
                continue;
            };
            let (mtime_ms, size) = (fsx::mtime_ms(&stat), stat.len());
            let meta = match entries.get(&path) {
                Some(hit) if hit.mtime_ms == mtime_ms && hit.size == size => hit.meta.clone(),
                _ => match fsx::read_text(&path) {
                    Ok(text) => parse_session_meta(&text)?,
                    Err(_) => None,
                },
            };
            let skipped = match skip {
                Some(ms) => closed_long_ago(meta.as_ref(), now, ms)?,
                None => false,
            };
            if !skipped {
                out.extend(meta.clone());
            }
            entries.insert(
                path,
                Cached {
                    mtime_ms,
                    size,
                    dir_mtime_ms,
                    meta,
                },
            );
        }
        entries.retain(|path, _| !path.starts_with(&dir) || present.contains(path));
        Ok(out)
    }
}

/// The folder a session's turns run in, and whether it is on disk.
pub fn resolve_session_cwd(meta: &Meta) -> (String, bool) {
    let tree = meta.get("tree");
    let worktree = tree.and_then(|t| t.get("mode")).and_then(Value::as_str) == Some("worktree");
    let cwd = if worktree {
        tree.and_then(|t| t.get("path"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    } else {
        text(meta, "workDir")
    };
    let present = Path::new(cwd).exists();
    (cwd.to_string(), present)
}

/// `posix.normalize` of a relative path, without a trailing slash. Empty: "".
fn normalize_relative(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Lane entries are repo-relative prefixes. Nothing when it is not a usable list.
pub fn normalise_lane(lane: &Value) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for raw in lane.as_array()? {
        let Some(raw) = raw.as_str() else { continue };
        let s = js::trim(raw).replace('\\', "/");
        if s.is_empty() {
            continue;
        }
        if s.starts_with('/') {
            return None;
        }
        let mut s = normalize_relative(&s);
        if s.is_empty() {
            s = ".".into();
        } else if s == ".." || s.starts_with("../") || s.contains("/../") {
            return None;
        }
        if !out.contains(&s) {
            out.push(s);
        }
        if out.len() >= 32 {
            break;
        }
    }
    Some(out)
}

/// Who started a turn.
#[derive(Debug, Clone, Copy)]
pub struct TurnStart {
    /// A person or the supervisor wrote its message, not a machine.
    pub human: bool,
    pub by_supervisor: bool,
}

impl TurnStart {
    fn someone_spoke(self) -> bool {
        self.human || self.by_supervisor
    }
}

/// `failedTurnsInARow`: an error adds one, a completed turn clears it, a stop or
/// an interruption leaves it.
pub fn next_failed_turns_in_a_row(prev: Option<u64>, outcome: &str) -> Option<u64> {
    match outcome {
        "completed" => None,
        "error" => Some(prev.unwrap_or(0) + 1),
        _ => prev,
    }
}

/// `scopeMetAt` at a turn start: `true` clears it.
pub fn clears_scope_met(start: TurnStart) -> bool {
    start.someone_spoke()
}

/// `scopeMetAt` at a turn end: the value to set, or leave it.
pub fn scope_met_at_end(scope_met: bool, at_ms: i64) -> Option<String> {
    scope_met.then(|| js::iso(at_ms))
}

/// The `attention` patch of a turn start: cleared, and a turn the user started
/// stamps `lastUserTurnAt`.
pub fn attention_at_start(start: TurnStart, at_ms: i64) -> Vec<(&'static str, Option<Value>)> {
    let mut patch = vec![("attention", None)];
    if start.human && !start.by_supervisor {
        patch.push(("lastUserTurnAt", Some(js::iso(at_ms).into())));
    }
    patch
}

/// The patch of a turn end: set when something was raised, else nothing.
pub fn attention_at_end(
    raised: Option<&crate::attention::Raised>,
    at_ms: i64,
) -> Option<Vec<(&'static str, Option<Value>)>> {
    let raised = raised?;
    let value = serde_json::json!({
        "kind": raised.kind,
        "excerpt": raised.excerpt,
        "turnId": raised.turn_id,
        "since": js::iso(at_ms),
    });
    Some(vec![("attention", Some(value))])
}
