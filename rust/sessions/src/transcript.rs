//! `session.ts`: the JSONL transcripts. One object a line, append only.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};

use marvin_base::paths::DataDir;
use marvin_base::{fsx, js, json};
use memchr::memmem;
use serde_json::Value;

use crate::{jsonx, secrets};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// `JSON.parse` takes a line this reader cannot hold (a lone surrogate,
    /// nesting past 128): only the original answers it faithfully.
    Unsupported,
    /// The original throws here, with this message.
    Thrown(String),
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unreadable::Unsupported => f.write_str("a line only JavaScript can read"),
            Unreadable::Thrown(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Unreadable {}

/// The transcript of a session that is there; nothing for any other id.
pub fn existing_session_file(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Option<PathBuf> {
    data.session_file(project_id, session_id)
        .filter(|path| path.exists())
}

/// Appends one record, secrets redacted.
pub fn append_session_turn(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    turn: &Value,
) -> io::Result<()> {
    let Some(path) = data.session_file(project_id, session_id) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid projectId or sessionId",
        ));
    };
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        fs::create_dir_all(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    let first = !path.exists();
    let written = json::stringify(&secrets::redact_deep(turn));
    let mut line = secrets::scrub_lone_surrogates(&written).into_owned();
    line.push('\n');
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)?
        .write_all(line.as_bytes())?;
    if first {
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Graph and file-read tool calls of a transcript.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCounts {
    pub graph_calls: u64,
    pub graph_summary_calls: u64,
    pub file_read_calls: u64,
}

/// Counted over the raw text: a name quoted inside a tool input is escaped and
/// never matches. No match spans a line.
pub fn count_tool_use(raw: &[u8]) -> ToolCounts {
    let mut counts = ToolCounts::default();
    for at in memmem::find_iter(raw, b"\"name\":\"") {
        let name = &raw[at + 8..];
        if name.starts_with(b"mcp__marvin-graph__") {
            counts.graph_calls += 1;
            if name.starts_with(b"mcp__marvin-graph__graph_summary\"") {
                counts.graph_summary_calls += 1;
            }
        } else if [&b"Read\""[..], b"Grep\"", b"Glob\""]
            .iter()
            .any(|tool| name.starts_with(tool))
        {
            counts.file_read_calls += 1;
        }
    }
    counts
}

/// Every `\n`-separated line, one chunk and one line in memory at a time.
pub fn for_each_line(path: &Path, mut on_line: impl FnMut(&str)) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(1 << 20, File::open(path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        on_line(&String::from_utf8_lossy(&line));
    }
}

const BACK_FIRST_CHUNK: u64 = 256 * 1024;
const BACK_MAX_CHUNK: u64 = 4 * 1024 * 1024;

/// Each line, last first, until `on_line` says stop: the cost is what had to be
/// looked at, not the size of the file.
pub fn for_each_line_from_end(
    path: &Path,
    mut on_line: impl FnMut(&str) -> bool,
) -> io::Result<()> {
    let file = File::open(path)?;
    let mut end = fs::metadata(path)?.len();
    let mut chunk = BACK_FIRST_CHUNK;
    // The tail of a line that begins in an earlier chunk.
    let mut partial: Vec<u8> = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(chunk);
        let mut data = vec![0; usize::try_from(end - start).unwrap_or(0)];
        let mut read = 0;
        while read < data.len() {
            match file.read_at(&mut data[read..], start + read as u64)? {
                0 => break,
                n => read += n,
            }
        }
        data.append(&mut partial);
        let first_break = if start == 0 {
            None
        } else {
            memchr::memchr(b'\n', &data)
        };
        if start > 0 && first_break.is_none() {
            partial = data;
        } else {
            let from = first_break.map_or(0, |i| i + 1);
            let mut lines = &data[from..];
            // A chunk that ends in a newline has no last line after it.
            lines = lines.strip_suffix(b"\n").unwrap_or(lines);
            if from < data.len() {
                for line in lines.rsplit(|b| *b == b'\n') {
                    if on_line(&String::from_utf8_lossy(line)) {
                        return Ok(());
                    }
                }
            }
            data.truncate(from);
            partial = data;
        }
        end = start;
        chunk = (chunk * 2).min(BACK_MAX_CHUNK);
    }
    Ok(())
}

pub fn session_tool_counts(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<ToolCounts, Unreadable> {
    let mut total = ToolCounts::default();
    let Some(path) = existing_session_file(data, project_id, session_id) else {
        return Ok(total);
    };
    for_each_line(&path, |line| {
        let c = count_tool_use(line.as_bytes());
        total.graph_calls += c.graph_calls;
        total.graph_summary_calls += c.graph_summary_calls;
        total.file_read_calls += c.file_read_calls;
    })
    .map_err(|e| thrown(&e, &path))?;
    Ok(total)
}

fn thrown(error: &io::Error, path: &Path) -> Unreadable {
    Unreadable::Thrown(fsx::node_error(error, "read", path))
}

/// One record as a reader gets it: its JSON, and what a rewind looks at.
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub json: String,
    null: bool,
    kind: Option<Value>,
    turn_id: Option<Value>,
    target_turn_id: Option<Value>,
    rewind_id: Option<Value>,
    scope: Option<Value>,
}

impl Line {
    fn of(value: &Value) -> Self {
        let get = |key: &str| value.get(key).cloned();
        let mut line = Line {
            json: json::stringify(value),
            null: value.is_null(),
            kind: get("type"),
            ..Line::default()
        };
        match line.kind.as_ref().and_then(Value::as_str) {
            Some("turn.started") => line.turn_id = get("turnId"),
            Some("turn.rewound") => {
                line.target_turn_id = get("targetTurnId");
                line.rewind_id = get("rewindId");
                line.scope = get("scope");
            }
            Some("turn.rewind-undone") => line.rewind_id = get("rewindId"),
            _ => {}
        }
        line
    }

    pub fn is(&self, kind: &str) -> bool {
        self.kind.as_ref().and_then(Value::as_str) == Some(kind)
    }

    pub fn value(&self) -> Value {
        json::parse(&self.json).unwrap_or_default()
    }
}

/// A stored line: trimmed, scrubbed, parsed. `Ok(None)` for one to skip.
fn record(line: &str) -> Result<Option<Line>, Unreadable> {
    let trimmed = js::trim(line);
    if trimmed.is_empty() {
        return Ok(None);
    }
    let scrubbed = secrets::scrub_lone_surrogates(trimmed);
    match json::parse(&scrubbed) {
        Some(value) => Ok(Some(Line::of(&value))),
        None if jsonx::js_accepts(&scrubbed) => Err(Unreadable::Unsupported),
        None => Ok(None),
    }
}

/// The whole transcript, or nothing when there is none.
pub fn load_session(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<Option<Vec<Line>>, Unreadable> {
    let Some(path) = existing_session_file(data, project_id, session_id) else {
        return Ok(None);
    };
    let mut turns = Vec::new();
    let mut failed = None;
    for_each_line(&path, |line| match record(line) {
        Ok(Some(turn)) => turns.push(turn),
        Ok(None) => {}
        Err(e) => failed = Some(e),
    })
    .map_err(|e| thrown(&e, &path))?;
    failed.map_or(Ok(Some(turns)), Err)
}

/// The conversation as it stands after its rewinds: a standing conversation
/// rewind hides the target message and everything up to its marker.
pub fn apply_rewinds(turns: Vec<Line>) -> Result<Vec<Line>, Unreadable> {
    if turns.iter().any(|t| t.null) {
        return Err(Unreadable::Thrown(
            "Cannot read properties of null (reading 'type')".into(),
        ));
    }
    let undone: Vec<Option<Value>> = turns
        .iter()
        .filter(|t| t.is("turn.rewind-undone"))
        .map(|t| t.rewind_id.clone())
        .collect();
    let mut out: Vec<Line> = Vec::with_capacity(turns.len());
    for t in turns {
        let stands = t.is("turn.rewound")
            && t.scope.as_ref().and_then(Value::as_str) != Some("files")
            && !undone
                .iter()
                .any(|id| json::strict_eq(id.as_ref(), t.rewind_id.as_ref()));
        if stands
            && let Some(mut cut) = out.iter().position(|o| {
                o.is("turn.started")
                    && json::strict_eq(o.turn_id.as_ref(), t.target_turn_id.as_ref())
            })
        {
            while cut > 0 && !out[cut].is("turn.user") {
                cut -= 1;
            }
            out.truncate(cut);
        }
        out.push(t);
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct Tail {
    pub turns: Vec<Line>,
    pub total_turns: usize,
    pub truncated: bool,
    pub tool_counts: ToolCounts,
}

/// The last `tail` records (`tail` a whole number of at least 1) and the true
/// count, without parsing the rest.
pub fn load_session_tail(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    tail: f64,
) -> Result<Option<Tail>, Unreadable> {
    let Some(path) = existing_session_file(data, project_id, session_id) else {
        return Ok(None);
    };
    let buf = fs::read(&path).map_err(|e| thrown(&e, &path))?;
    // Saturates: a count past any file is the whole file.
    let tail = tail as usize;

    // A rewound session is read whole: a tail cut before filtering could be all
    // hidden lines.
    if memmem::find(&buf, b"\"type\":\"turn.rewound\"").is_some() {
        let tool_counts = count_tool_use(&buf);
        drop(buf);
        let mut turns =
            apply_rewinds(load_session(data, project_id, session_id)?.unwrap_or_default())?;
        let total_turns = turns.len();
        turns.drain(..total_turns.saturating_sub(tail));
        return Ok(Some(Tail {
            truncated: total_turns > turns.len(),
            turns,
            total_turns,
            tool_counts,
        }));
    }

    let mut total_turns = memchr::memchr_iter(b'\n', &buf).count();
    if buf.last().is_some_and(|b| *b != b'\n') {
        total_turns += 1;
    }

    // The file's own trailing newline ends the last line rather than opening
    // one.
    let search_end = buf.len() - usize::from(buf.last() == Some(&b'\n'));
    let from = memchr::memrchr_iter(b'\n', &buf[..search_end])
        .nth(tail.saturating_sub(1))
        .map_or(0, |i| i + 1);

    let mut turns = Vec::new();
    for line in buf[from..].split(|b| *b == b'\n') {
        if let Some(turn) = record(&String::from_utf8_lossy(line))? {
            turns.push(turn);
        }
    }
    Ok(Some(Tail {
        truncated: total_turns > turns.len(),
        turns,
        total_turns,
        tool_counts: count_tool_use(&buf),
    }))
}

pub const SDK_SESSION_ID_CACHE_MAX: usize = 512;

/// The SDK session each MARVIN session resumes, least recently used first. The
/// turn engine owns one of these; a value is whatever the transcript holds.
#[derive(Debug, Default)]
pub struct SdkSessionIds {
    entries: Vec<(String, Value)>,
}

impl SdkSessionIds {
    fn key(project_id: &str, session_id: &str) -> String {
        format!("{project_id}::{session_id}")
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn take(&mut self, key: &str) -> Option<Value> {
        let at = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(at).1)
    }

    fn put(&mut self, key: String, id: Value) {
        self.take(&key);
        self.entries.push((key, id));
        let over = self.entries.len().saturating_sub(SDK_SESSION_ID_CACHE_MAX);
        self.entries.drain(..over);
    }

    /// The newest marker of the transcript: a completed turn, a live event of
    /// one that never finished, or a rewind (`Null`: start afresh).
    pub fn last(
        &mut self,
        data: &DataDir,
        project_id: &str,
        session_id: &str,
    ) -> Result<Value, Unreadable> {
        let key = Self::key(project_id, session_id);
        if let Some(cached) = self.take(&key) {
            let truthy = json::truthy(Some(&cached));
            self.put(key.clone(), cached.clone());
            if truthy {
                return Ok(cached);
            }
        }
        let Some(path) = existing_session_file(data, project_id, session_id) else {
            return Ok(Value::Null);
        };
        let mut found = Value::Null;
        let mut unsupported = false;
        for_each_line_from_end(&path, |line| {
            let t = js::trim(line);
            if t.is_empty() {
                return false;
            }
            let Some(turn) = json::parse(t) else {
                unsupported = jsonx::js_accepts(t);
                return unsupported;
            };
            match turn.get("type").and_then(Value::as_str) {
                Some("turn.rewound" | "turn.rewind-undone")
                    if turn.get("sdkSessionId").is_some() =>
                {
                    found = turn["sdkSessionId"].clone();
                    return true;
                }
                Some("turn.completed") if json::truthy(turn.get("sessionId")) => {
                    found = turn["sessionId"].clone();
                }
                Some("cli.event") => {
                    if let Some(id) = turn
                        .pointer("/event/session_id")
                        .filter(|id| id.as_str().is_some_and(|s| !s.is_empty()))
                    {
                        found = id.clone();
                    }
                }
                _ => {}
            }
            !found.is_null()
        })
        .map_err(|e| thrown(&e, &path))?;
        if unsupported {
            return Err(Unreadable::Unsupported);
        }
        if !found.is_null() {
            self.put(key, found.clone());
        }
        Ok(found)
    }

    pub fn remember(&mut self, project_id: &str, session_id: &str, sdk_session_id: &str) {
        if !sdk_session_id.is_empty() {
            self.put(
                Self::key(project_id, session_id),
                Value::from(sdk_session_id),
            );
        }
    }

    pub fn set_after_rewind(&mut self, project_id: &str, session_id: &str, sdk: Option<&str>) {
        match sdk.filter(|s| !s.is_empty()) {
            Some(id) => self.remember(project_id, session_id, id),
            None => {
                self.take(&Self::key(project_id, session_id));
            }
        }
    }
}
