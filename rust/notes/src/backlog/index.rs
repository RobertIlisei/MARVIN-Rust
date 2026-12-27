//! `backlog-index.ts`: the closed index, so that reading open work does not
//! read thousands of closed files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use marvin_base::keyed_lock::with_keyed_lock;
use marvin_base::{fsx, git, js, proc};

pub const CLOSED_INDEX_FILE: &str = "backlog-closed.idx";
const HEADER: &str =
    "# MARVIN backlog closed index v1 \u{2014} derived from .marvin/backlog/*.md, safe to delete.";

#[derive(Debug, Clone, PartialEq)]
pub struct ClosedEntry {
    pub id: String,
    /// `done` or `dismissed`.
    pub status: String,
    pub updated: String,
    pub mtime_ms: f64,
    pub size: f64,
    pub title: String,
}

#[derive(Debug, Default)]
pub struct StoreScan {
    /// The open items' files by id, as read, in the order of the ids.
    pub open_files: Vec<(String, String)>,
    /// Newest `updated` first.
    pub closed: Vec<ClosedEntry>,
    pub done: usize,
    pub dismissed: usize,
}

fn backlog_dir(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("backlog")
}
fn index_path(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join(CLOSED_INDEX_FILE)
}

/// The value of a `name:` line: horizontal space only, so an empty field never
/// takes the next line.
pub(crate) fn field(content: &str, name: &str) -> String {
    let mut at_line_start = true;
    for (i, c) in content.char_indices() {
        if at_line_start {
            let rest = &content[i..];
            if let Some(value) = rest.strip_prefix(name).and_then(|r| r.strip_prefix(':')) {
                let value = value.trim_start_matches(|c| c != '\n' && js::is_ws(c));
                let end = value.find(js::is_line_terminator).unwrap_or(value.len());
                return js::trim(&value[..end]).to_string();
            }
        }
        at_line_start = js::is_line_terminator(c);
    }
    String::new()
}

/// The frontmatter only, when the file closes it.
pub(crate) fn frontmatter(content: &str) -> &str {
    match find_closing(content) {
        Some(end) => &content[..end],
        None => content,
    }
}

/// `content.indexOf("\n---", 3)`.
pub(crate) fn find_closing(content: &str) -> Option<usize> {
    let mut units = 0;
    let from = content
        .char_indices()
        .find(|(_, c)| {
            let here = units;
            units += c.len_utf16();
            here >= 3
        })
        .map(|(i, _)| i)?;
    content[from..].find("\n---").map(|i| i + from)
}

pub(crate) fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if matches!(c, '\t' | '\r' | '\n') {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    js::trim(&out).to_string()
}

fn newest_first(a: &ClosedEntry, b: &ClosedEntry) -> std::cmp::Ordering {
    js::cmp_utf16(&b.updated, &a.updated).then_with(|| js::cmp_utf16(&a.id, &b.id))
}

pub fn serialize_closed_index(entries: &[ClosedEntry]) -> String {
    let mut sorted: Vec<&ClosedEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| newest_first(a, b));
    let lines: Vec<String> = sorted
        .iter()
        .map(|e| {
            [
                e.status.clone(),
                e.id.clone(),
                e.updated.clone(),
                js::number_to_string(e.mtime_ms),
                js::number_to_string(e.size),
                one_line(&e.title),
            ]
            .join("\t")
        })
        .collect();
    let end = if lines.is_empty() { "" } else { "\n" };
    format!("{HEADER}\n{}{end}", lines.join("\n"))
}

/// The entries in the order of the text; a repeated id keeps its first place
/// and its last value.
pub fn parse_closed_index(text: &str) -> Vec<ClosedEntry> {
    let mut out: Vec<ClosedEntry> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(6, '\t');
        let (Some(status), Some(id), Some(updated)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if (status != "done" && status != "dismissed") || id.is_empty() {
            continue;
        }
        let (Some(mtime), Some(size)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (mtime_ms, size) = (js::number(mtime), js::number(size));
        if !mtime_ms.is_finite() || !size.is_finite() {
            continue;
        }
        let entry = ClosedEntry {
            id: id.to_string(),
            status: status.to_string(),
            updated: updated.to_string(),
            mtime_ms,
            size,
            title: parts.next().unwrap_or_default().to_string(),
        };
        match at.get(id).and_then(|i| out.get_mut(*i)) {
            Some(slot) => *slot = entry,
            None => {
                at.insert(id.to_string(), out.len());
                out.push(entry);
            }
        }
    }
    out
}

fn read_index(work_dir: &Path) -> Option<(String, Vec<ClosedEntry>)> {
    let text = fsx::read_text(&index_path(work_dir)).ok()?;
    let entries = parse_closed_index(&text);
    Some((text, entries))
}

static EXCLUDED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

/// The index is a cache that must never show in `git status`: one line in the
/// repository's local exclude file, shared by every worktree.
fn ensure_excluded(work_dir: &Path) {
    let first = EXCLUDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(work_dir.to_path_buf());
    if !first {
        return;
    }
    let pattern = format!(".marvin/{CLOSED_INDEX_FILE}*");
    let mut command = Command::new("git");
    command
        .args(["rev-parse", "--git-common-dir"])
        .current_dir(work_dir);
    git::reads_take_no_lock(&mut command);
    let Ok(out) = proc::output(command, Duration::from_secs(20), 1024 * 1024) else {
        return; // not a repository, or no git
    };
    let git_dir = Path::new(js::trim(&out));
    let git_dir = if git_dir.is_absolute() {
        git_dir.to_path_buf()
    } else {
        work_dir.join(git_dir)
    };
    let exclude = marvin_base::paths::resolve(&git_dir.join("info").join("exclude"));
    let existing = if exclude.exists() {
        match fsx::read_text(&exclude) {
            Ok(text) => text,
            Err(_) => return,
        }
    } else {
        String::new()
    };
    if existing.split('\n').any(|l| l == pattern) {
        return;
    }
    if let Some(dir) = exclude.parent()
        && fs::create_dir_all(dir).is_err()
    {
        return;
    }
    let lead = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    if let Ok(mut file) = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&exclude)
    {
        let _ = file.write_all(format!("{lead}{pattern}\n").as_bytes());
    }
}

/// A name no other write uses, in this process or another.
pub(crate) fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}.{:x}{:x}", std::process::id(), js::now_ms(), n)
}

fn write_index(work_dir: &Path, entries: &[ClosedEntry], previous: Option<&str>) {
    let text = serialize_closed_index(entries);
    if previous == Some(text.as_str()) {
        return;
    }
    ensure_excluded(work_dir);
    let path = index_path(work_dir);
    let mut tmp = path.clone().into_os_string();
    tmp.push(format!(".{}.tmp", unique_suffix()));
    // A cache that cannot be written is only slower.
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

fn entry_of(id: &str, content: &str, meta: &fs::Metadata, status: String) -> ClosedEntry {
    let title = field(frontmatter(content), "title");
    ClosedEntry {
        id: id.to_string(),
        status,
        updated: field(frontmatter(content), "updated"),
        mtime_ms: fsx::mtime_ms(meta),
        size: meta.len() as f64,
        title: one_line(if title.is_empty() { id } else { &title }),
    }
}

// The closed index has two writers: `note_item_written` (read, change, write)
// and a scan, which may have looked at the files before a write landed. The lock
// orders them; the count lets a scan see that it is out of date. Innermost lock.
static CLOSED_WRITES: LazyLock<Mutex<HashMap<PathBuf, u64>>> = LazyLock::new(Mutex::default);

fn closed_writes(work_dir: &Path) -> u64 {
    let writes = CLOSED_WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    let dir: PathBuf = work_dir.components().collect();
    writes.get(&dir).copied().unwrap_or(0)
}

fn count_closed_write(work_dir: &Path) {
    let mut writes = CLOSED_WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    *writes.entry(work_dir.components().collect()).or_default() += 1;
}

fn with_closed_lock<T>(work_dir: &Path, f: impl FnOnce() -> T) -> T {
    let dir: PathBuf = work_dir.components().collect();
    with_keyed_lock(&format!("backlog:closed:{}", dir.display()), f)
}

/// Every item file. A closed one whose index line still matches its size and
/// time is not read; the index is rewritten when it was wrong.
pub fn scan_store(work_dir: &Path) -> StoreScan {
    let dir = backlog_dir(work_dir);
    let Ok(names) = fsx::read_dir_names(&dir) else {
        return StoreScan::default();
    };
    let writes_before = closed_writes(work_dir);
    let prior = read_index(work_dir);
    let known: HashMap<&str, &ClosedEntry> = prior
        .iter()
        .flat_map(|(_, entries)| entries)
        .map(|e| (e.id.as_str(), e))
        .collect();
    let mut closed = Vec::new();
    let mut open_files = Vec::new();
    for name in &names {
        let Some(id) = name.strip_suffix(".md") else {
            continue;
        };
        // A symlink or a folder is not an item.
        let Ok(meta) = fs::symlink_metadata(dir.join(name)) else {
            continue;
        };
        if let Some(entry) = known.get(id)
            && meta.is_file()
            && fsx::mtime_ms(&meta) == entry.mtime_ms
            && meta.len() as f64 == entry.size
        {
            closed.push((*entry).clone());
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Ok(content) = fsx::read_text(&dir.join(name)) else {
            continue;
        };
        let status = field(frontmatter(&content), "status");
        if status == "done" || status == "dismissed" {
            closed.push(entry_of(id, &content, &meta, status));
        } else {
            open_files.push((id.to_string(), content));
        }
    }
    with_closed_lock(work_dir, || {
        // An item was written while this scan ran: what it saw may be old.
        if closed_writes(work_dir) == writes_before {
            write_index(work_dir, &closed, prior.as_ref().map(|(t, _)| t.as_str()));
        }
    });
    closed.sort_by(newest_first);
    open_files.sort_by(|a, b| js::cmp_utf16(&a.0, &b.0));
    let done = closed.iter().filter(|e| e.status == "done").count();
    StoreScan {
        dismissed: closed.len() - done,
        done,
        open_files,
        closed,
    }
}

/// One item was written: its line moves with it. No index yet: the next scan
/// builds it.
pub fn note_item_written(work_dir: &Path, id: &str, status: &str, updated: &str, title: &str) {
    with_closed_lock(work_dir, || {
        count_closed_write(work_dir);
        note_locked(work_dir, id, status, updated, title);
    });
}

fn note_locked(work_dir: &Path, id: &str, status: &str, updated: &str, title: &str) {
    let Some((text, mut entries)) = read_index(work_dir) else {
        return;
    };
    let place = entries.iter().position(|e| e.id == id);
    let line = (status == "done" || status == "dismissed")
        .then(|| fs::symlink_metadata(backlog_dir(work_dir).join(format!("{id}.md"))).ok())
        .flatten()
        .map(|meta| ClosedEntry {
            id: id.to_string(),
            status: status.to_string(),
            updated: updated.to_string(),
            mtime_ms: fsx::mtime_ms(&meta),
            size: meta.len() as f64,
            title: one_line(if title.is_empty() { id } else { title }),
        });
    match (place, line) {
        (Some(i), Some(entry)) => entries[i] = entry,
        (Some(i), None) => {
            entries.remove(i);
        }
        (None, Some(entry)) => entries.push(entry),
        (None, None) => {}
    }
    write_index(work_dir, &entries, Some(&text));
}

/// Forget which projects already have their exclude line.
pub fn reset_closed_index_cache() {
    EXCLUDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}
