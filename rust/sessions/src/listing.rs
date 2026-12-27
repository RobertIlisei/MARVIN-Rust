//! The session list (ADR-0072): it never parses a transcript. The count is a
//! byte count, one line is read for the preview, and both are cached on
//! `(mtime, size)` in `.summaries.json`.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};

use marvin_base::paths::DataDir;
use marvin_base::{fsx, js, json};
use memchr::memmem;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::jsonx;
use crate::transcript::Unreadable;

#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub session_id: String,
    pub updated_at: String,
    pub bytes: u64,
    /// `updatedAt` as a number.
    pub mtime_ms: i64,
    mtime: f64,
}

/// Newest first by the transcript's modification time.
pub fn list_sessions(data: &DataDir, project_id: &str) -> Result<Vec<Listed>, Unreadable> {
    let Some(dir) = data.sessions_dir(project_id).filter(|d| d.exists()) else {
        return Ok(Vec::new());
    };
    let names = fsx::read_dir_names(&dir)
        .map_err(|e| Unreadable::Thrown(fsx::node_error(&e, "scandir", &dir)))?;
    let mut out = Vec::new();
    for name in names {
        let Some(session_id) = name.strip_suffix(".jsonl") else {
            continue;
        };
        let Ok(meta) = fs::metadata(dir.join(&name)) else {
            continue;
        };
        let mtime = fsx::mtime_ms(&meta);
        // `new Date` drops the fraction, towards zero.
        let mtime_ms = mtime as i64;
        out.push(Listed {
            session_id: session_id.to_string(),
            updated_at: js::iso(mtime_ms),
            bytes: meta.len(),
            mtime_ms,
            mtime,
        });
    }
    out.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
    Ok(out)
}

/// The two summary fields as their JSON text, absent when the cache had none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub first_user_message: Option<String>,
    pub turn_count: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub listed: Listed,
    pub summary: Summary,
}

impl SessionSummary {
    fn fields(&self) -> String {
        let mut out = String::new();
        if let Some(first) = &self.summary.first_user_message {
            out.push_str(",\"firstUserMessage\":");
            out.push_str(first);
        }
        if let Some(count) = &self.summary.turn_count {
            out.push_str(",\"turnCount\":");
            out.push_str(count);
        }
        out
    }

    /// The row of `GET /api/sessions`.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"sessionId\":{},\"updatedAt\":{},\"bytes\":{}{}}}",
            jsonx::quote(&self.listed.session_id),
            jsonx::quote(&self.listed.updated_at),
            self.listed.bytes,
            self.fields()
        )
    }

    /// Its entry in the cache file.
    fn cache_entry(&self) -> String {
        let fields = self.fields();
        format!(
            "{{{}{}\"mtimeMs\":{},\"bytes\":{}}}",
            fields.strip_prefix(',').unwrap_or(&fields),
            if fields.is_empty() { "" } else { "," },
            self.listed.mtime_ms,
            self.listed.bytes
        )
    }
}

enum Cache {
    Object(HashMap<String, Box<RawValue>>),
    /// A list is an object too: its keys are its indexes.
    Array(Vec<Box<RawValue>>),
}

impl Cache {
    fn read(path: &Path) -> Cache {
        let empty = Cache::Object(HashMap::new());
        let Ok(text) = fsx::read_text(path) else {
            return empty;
        };
        if let Ok(map) = serde_json::from_str(&text) {
            return Cache::Object(map);
        }
        serde_json::from_str(&text).map_or(empty, Cache::Array)
    }

    fn get(&self, key: &str) -> Option<&RawValue> {
        match self {
            Cache::Object(map) => map.get(key).map(Box::as_ref),
            Cache::Array(items) => items
                .get(key.parse::<usize>().ok().filter(|n| n.to_string() == key)?)
                .map(Box::as_ref),
        }
    }

    fn len(&self) -> usize {
        match self {
            Cache::Object(map) => map.len(),
            Cache::Array(items) => items.len(),
        }
    }
}

/// The cached summary, when both size and time still match.
fn fresh(entry: &RawValue, listed: &Listed) -> Option<Summary> {
    let mut entry: HashMap<String, Box<RawValue>> = serde_json::from_str(entry.get()).ok()?;
    let number =
        |v: Option<&Box<RawValue>>| v.and_then(|v| serde_json::from_str::<f64>(v.get()).ok());
    let same = number(entry.get("mtimeMs")) == Some(listed.mtime_ms as f64)
        && number(entry.get("bytes")) == Some(listed.bytes as f64);
    same.then(|| {
        let mut raw = |key: &str| entry.remove(key).map(|v| v.get().to_string());
        Summary {
            first_user_message: raw("firstUserMessage"),
            turn_count: raw("turnCount"),
        }
    })
}

/// An array index comes first among an object's keys.
fn index_key(key: &str) -> Option<u32> {
    key.parse::<u32>()
        .ok()
        .filter(|n| *n < u32::MAX && n.to_string() == key)
}

fn write_cache(path: &Path, rows: &[SessionSummary]) {
    let mut order: Vec<&SessionSummary> = rows.iter().collect();
    order.sort_by_key(|r| match index_key(&r.listed.session_id) {
        Some(n) => (0, n),
        None => (1, 0),
    });
    let entries: Vec<String> = order
        .iter()
        .map(|r| format!("{}:{}", jsonx::quote(&r.listed.session_id), r.cache_entry()))
        .collect();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    // The cache is an optimisation: a failure must not fail the listing.
    // One rename, so that a reader never sees half a cache.
    let mut tmp = path.to_path_buf().into_os_string();
    tmp.push(format!(".{}.tmp", std::process::id()));
    if fs::write(&tmp, format!("{{{}}}", entries.join(","))).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// Marker counted to derive `turnCount` without parsing.
const USER_TURN_MARKER: &[u8] = b"\"type\":\"turn.user\"";
const HEAD_SCAN_BYTES: usize = 256 * 1024;

/// The first `turn.user` message of a transcript's head, as a JSON literal cut
/// to 120 UTF-16 units.
fn first_user_message_in(head: &str) -> Result<Option<String>, Unreadable> {
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Fields(HashMap<String, Box<RawValue>>);

    let finder = memmem::Finder::new(USER_TURN_MARKER);
    for line in head.split('\n') {
        if finder.find(line.as_bytes()).is_none() {
            continue;
        }
        // A line cut by the head's end is expected: the next one gets a chance.
        let Ok(whole) = serde_json::from_str::<&RawValue>(line) else {
            continue;
        };
        if !whole.get().starts_with('{') {
            return Ok(None);
        }
        // A key that is not Unicode: the next line gets a chance.
        let Ok(Fields(fields)) = serde_json::from_str(line) else {
            continue;
        };
        return Ok(fields
            .get("message")
            .filter(|m| m.get().starts_with('"'))
            .map(|m| {
                let units = jsonx::units(m.get());
                jsonx::literal(&units[..units.len().min(120)])
            }));
    }
    Ok(None)
}

/// A transcript only grows, so its first message is read once.
static FIRST_MESSAGES: LazyLock<Mutex<HashMap<std::path::PathBuf, String>>> =
    LazyLock::new(Mutex::default);

/// One session's title source (a JSON literal) and last write, from the head
/// and the stat: the watch poll's read.
pub fn session_preview(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<Option<(Option<String>, String)>, Unreadable> {
    let Some(path) = data.session_file(project_id, session_id) else {
        return Ok(None);
    };
    let Ok(meta) = fs::metadata(&path) else {
        return Ok(None);
    };
    let updated_at = js::iso(fsx::mtime_ms(&meta) as i64);
    let mut memo = FIRST_MESSAGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = memo.get(&path) {
        return Ok(Some((Some(known.clone()), updated_at)));
    }
    let Ok(file) = File::open(&path) else {
        return Ok(None);
    };
    let mut head = Vec::new();
    file.take(HEAD_SCAN_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|e| Unreadable::Thrown(fsx::node_error(&e, "read", &path)))?;
    let first = first_user_message_in(&String::from_utf8_lossy(&head))?;
    if let Some(first) = &first {
        memo.insert(path, first.clone());
    }
    Ok(Some((first, updated_at)))
}

/// One session's summary, by scanning. Unreadable is an empty summary.
pub fn scan_session_summary(path: &Path) -> Result<Summary, Unreadable> {
    let mut count = 0u64;
    let mut head = Vec::new();
    // One chunk at a time, keeping what could be the start of a marker.
    let scanned = File::open(path).and_then(|mut file| {
        let finder = memmem::Finder::new(USER_TURN_MARKER);
        let mut buf = vec![0; 1 << 20];
        let mut held = 0;
        loop {
            let n = file.read(&mut buf[held..])?;
            if n == 0 {
                return Ok(());
            }
            let take = n.min(HEAD_SCAN_BYTES - head.len());
            head.extend_from_slice(&buf[held..held + take]);
            let end = held + n;
            let mut after = 0;
            for at in finder.find_iter(&buf[..end]) {
                count += 1;
                after = at + USER_TURN_MARKER.len();
            }
            let keep = after.max(end.saturating_sub(USER_TURN_MARKER.len() - 1));
            buf.copy_within(keep..end, 0);
            held = end - keep;
        }
    });
    let (first, count) = match scanned {
        Ok(()) => (
            first_user_message_in(&String::from_utf8_lossy(&head))?,
            count,
        ),
        Err(_) => (None, 0),
    };
    Ok(Summary {
        first_user_message: Some(first.unwrap_or_else(|| "null".into())),
        turn_count: Some(count.to_string()),
    })
}

/// Every session's summary, newest first. A hit costs a stat.
pub fn list_session_summaries(
    data: &DataDir,
    project_id: &str,
) -> Result<Vec<SessionSummary>, Unreadable> {
    let base = list_sessions(data, project_id)?;
    let Some(dir) = data.sessions_dir(project_id) else {
        return Ok(Vec::new());
    };
    let cache_path = dir.join(".summaries.json");
    let cache = Cache::read(&cache_path);
    let mut dirty = false;
    let mut out = Vec::with_capacity(base.len());
    for listed in base {
        let hit = cache
            .get(&listed.session_id)
            .and_then(|e| fresh(e, &listed));
        let summary = match hit {
            Some(summary) => summary,
            None => {
                dirty = true;
                // Listed, so its file is there: the name is taken as it is.
                scan_session_summary(&dir.join(format!("{}.jsonl", listed.session_id)))?
            }
        };
        out.push(SessionSummary { listed, summary });
    }
    if dirty || cache.len() != out.len() {
        write_cache(&cache_path, &out);
    }
    Ok(out)
}

/// The cache file as a value, for tests and tools.
pub fn read_summary_cache(data: &DataDir, project_id: &str) -> Value {
    data.sessions_dir(project_id)
        .and_then(|d| fsx::read_text(&d.join(".summaries.json")).ok())
        .and_then(|t| json::parse(&t))
        .unwrap_or_default()
}
