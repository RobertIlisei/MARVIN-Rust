//! `backlog.ts`: one item, one small file under `<workDir>/.marvin/backlog/`,
//! an index of the open ones in `.marvin/backlog.md` and of the closed ones in
//! `.marvin/backlog-closed.idx`. A parking lot, not a queue.

pub mod derive;
pub mod groom;
pub mod index;
pub mod links;
pub mod live;
pub mod notify;
pub mod similarity;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::keyed_lock::with_keyed_lock;
use marvin_base::{fsx, js, json};
use marvin_files::links::leaves_project;
use regex::Regex;
use serde_json::Value;

use links::{AdrIndex, build_adr_index, link_trailer_for, strip_link_trailer};
pub use similarity::{
    NEAR_DUPLICATE_MIN_TOKENS, NEAR_DUPLICATE_SCORE, RELATED_MAX, RELATED_MIN_SCORE,
    backlog_similarity, extract_path_refs, related_backlog_items,
};
use similarity::{Signature, is_live};

pub const INDEX_HEADER: &str = "# Project Backlog";
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_BODY_CHARS: usize = 2000;
/// Dated notes (`> ` lines) have their own budget.
pub const MAX_NOTES_CHARS: usize = 4000;
/// A guard against a runaway queue, not a workload target.
pub const MAX_OPEN_ITEMS: usize = 1000;
const MAX_RELEASE_CHARS: usize = 40;
const MAX_ORIGIN_CHARS: usize = 80;

/// Why a body cannot be stored. Refused, never cut.
pub fn body_limit_error(body: &str, id: Option<&str>) -> Option<String> {
    let (notes, description): (Vec<&str>, Vec<&str>) =
        body.split('\n').partition(|l| l.starts_with('>'));
    let description = js::len(js::trim(&description.join("\n")));
    if description > MAX_BODY_CHARS {
        return Some(format!(
            "the description is {description} chars (max {MAX_BODY_CHARS}); a backlog item is a pointer, not a doc \u{2014} condense it and retry. Nothing was written."
        ));
    }
    let notes = js::len(&notes.join("\n"));
    if notes > MAX_NOTES_CHARS {
        let id = id.unwrap_or("<this item's slug>");
        return Some(format!(
            "the notes are {notes} chars (max {MAX_NOTES_CHARS}); this item cannot take more. \
             File the new point as its own item with backlog_add and `relatesTo: \"{id}\"`, \
             or condense the older notes with backlog_update (move history to the item's source doc). Nothing was written."
        ));
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Provisional,
    Open,
    Doing,
    Done,
    Dismissed,
}

impl Status {
    pub const ALL: [Status; 5] = [
        Status::Provisional,
        Status::Open,
        Status::Doing,
        Status::Done,
        Status::Dismissed,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Provisional => "provisional",
            Status::Open => "open",
            Status::Doing => "doing",
            Status::Done => "done",
            Status::Dismissed => "dismissed",
        }
    }
    pub fn parse(text: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|s| s.as_str() == text)
    }
    /// Done and dismissed are closed; everything else is open work.
    pub fn is_resolved(self) -> bool {
        matches!(self, Status::Done | Status::Dismissed)
    }
    fn mark(self) -> &'static str {
        match self {
            Status::Provisional => "[?]",
            Status::Open => "[ ]",
            Status::Doing => "[~]",
            Status::Done => "[x]",
            Status::Dismissed => "[-]",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Low => "low",
            Severity::Medium => "medium",
            Severity::High => "high",
        }
    }
    /// The spelling the macOS pane still reads.
    pub fn legacy(self) -> &'static str {
        match self {
            Severity::Medium => "med",
            other => other.as_str(),
        }
    }
    /// Highest first.
    pub fn rank(self) -> u8 {
        match self {
            Severity::High => 0,
            Severity::Medium => 1,
            Severity::Low => 2,
        }
    }
}

/// Any spelling a file or an older client used, or nothing.
pub fn lenient_severity(raw: &str) -> Option<Severity> {
    Some(match js::trim(raw).to_lowercase().as_str() {
        "low" | "lo" | "minor" | "trivial" => Severity::Low,
        "medium" | "med" | "mid" | "normal" | "moderate" => Severity::Medium,
        "high" | "hi" | "major" | "urgent" | "critical" => Severity::High,
        _ => return None,
    })
}

/// Read side: an unknown value is `medium`, never a refusal.
pub fn normalize_severity(raw: &str) -> Severity {
    lenient_severity(raw).unwrap_or(Severity::Medium)
}

/// Write side: exactly `low | medium | high`.
pub fn parse_severity(raw: &Value) -> Result<Severity, String> {
    let text = raw.as_str().unwrap_or_default();
    match js::trim(text).to_lowercase().as_str() {
        "low" => return Ok(Severity::Low),
        "medium" => return Ok(Severity::Medium),
        "high" => return Ok(Severity::High),
        _ => {}
    }
    let hint = lenient_severity(text)
        .map(|h| format!(" (did you mean \"{}\"?)", h.as_str()))
        .unwrap_or_default();
    Err(format!(
        "severity (priority) {} is not valid \u{2014} use exactly one of low, medium, high{hint}. Nothing was written.",
        json::stringify(raw)
    ))
}

pub const KINDS: [&str; 7] = [
    "unspecified",
    "bug",
    "feature",
    "investigate",
    "test",
    "docs",
    "chore",
];

/// `type` is an input alias of `kind`, not a second field.
pub const TYPE_ALIASES: [(&str, &str); 4] = [
    ("bug", "bug"),
    ("chore", "chore"),
    ("debt", "chore"),
    ("idea", "feature"),
];

fn alias_of(kind: &str) -> Option<&'static str> {
    TYPE_ALIASES
        .iter()
        .find(|(from, _)| *from == kind)
        .map(|(_, to)| *to)
}

fn bad_type(value: &str) -> String {
    format!(
        "type {} is not valid \u{2014} it is an alias of kind: use one of bug, chore, debt, idea, or set kind ({}). Nothing was written.",
        json::stringify(&Value::from(value)),
        KINDS.join(", ")
    )
}

/// A single line with a cap; refuses, never cuts.
fn line_field(name: &str, raw: Option<&str>, max: usize) -> Result<String, String> {
    let collapsed = js::collapse_ws(raw.unwrap_or_default());
    let v = js::trim(&collapsed);
    if js::len(v) > max {
        return Err(format!(
            "{name} is {} chars (max {max}); keep it to one short line. Nothing was written.",
            js::len(v)
        ));
    }
    Ok(v.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BacklogItem {
    pub id: String,
    pub title: String,
    pub body: String,
    pub status: Status,
    pub severity: Severity,
    pub kind: String,
    pub release: String,
    pub origin: String,
    pub relates_to: String,
    /// `derived` when git closed it, otherwise empty.
    pub resolved_by: String,
    pub evidence: String,
    pub reopened_at: String,
    pub blocked: bool,
    pub blocked_on: String,
    pub session_id: String,
    pub claimed_by: String,
    pub claimed_branch: String,
    pub claimed_at: String,
    /// `pull` when the runtime started the tab for this item (ADR-0139).
    pub claimed_via: String,
    /// The ledger line of that pull.
    pub claimed_ledger: String,
    /// What a pulled tab says it did; nothing follows from it.
    pub proposed: String,
    /// What the user reads. Whether an item may be pulled is kept by the
    /// supervisor, outside the project.
    pub ready: bool,
    pub ready_reason: String,
    pub created: String,
    pub updated: String,
}

impl BacklogItem {
    /// The tab noted it down itself and nobody has decided about it.
    pub fn filed_by(&self, session: &str) -> bool {
        self.status == Status::Provisional && !session.is_empty() && self.session_id == session
    }

    /// The item as the original's object serialises it: same keys, same order.
    pub fn to_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (key, value) in [
            ("id", &self.id),
            ("title", &self.title),
            ("body", &self.body),
        ] {
            map.insert(key.into(), Value::from(value.as_str()));
        }
        map.insert("status".into(), self.status.as_str().into());
        map.insert("severity".into(), self.severity.as_str().into());
        for (key, value) in [
            ("kind", &self.kind),
            ("release", &self.release),
            ("origin", &self.origin),
            ("relatesTo", &self.relates_to),
            ("resolvedBy", &self.resolved_by),
            ("evidence", &self.evidence),
            ("reopenedAt", &self.reopened_at),
        ] {
            map.insert(key.into(), Value::from(value.as_str()));
        }
        map.insert("blocked".into(), self.blocked.into());
        for (key, value) in [
            ("blockedOn", &self.blocked_on),
            ("sessionId", &self.session_id),
            ("claimedBy", &self.claimed_by),
            ("claimedBranch", &self.claimed_branch),
            ("claimedAt", &self.claimed_at),
            ("created", &self.created),
            ("updated", &self.updated),
        ] {
            map.insert(key.into(), Value::from(value.as_str()));
        }
        // Not in the original: only on an item that has them (ADR-0139).
        if self.ready {
            map.insert("ready".into(), true.into());
        }
        for (key, value) in [
            ("readyReason", &self.ready_reason),
            ("claimedVia", &self.claimed_via),
            ("claimedLedger", &self.claimed_ledger),
            ("proposed", &self.proposed),
        ] {
            if !value.is_empty() {
                map.insert(key.into(), Value::from(value.as_str()));
            }
        }
        Value::Object(map)
    }
}

/// The holder of a `doing` item.
#[derive(Debug, Clone, Default)]
pub struct Claim {
    pub session_id: String,
    pub branch: Option<String>,
}

/// `tab: <branch>` or `session <id>`, whichever the claim recorded.
pub fn describe_claim(claimed_by: &str, claimed_branch: &str) -> Option<String> {
    if claimed_by.is_empty() {
        return None;
    }
    if !claimed_branch.is_empty() {
        let short = claimed_branch
            .strip_prefix("marvin/tab/")
            .unwrap_or(claimed_branch);
        return Some(format!("tab: {short}"));
    }
    Some(format!("session {}", js::slice_to(claimed_by, 8)))
}

#[derive(Debug, Clone, Default)]
pub struct AddInput {
    pub title: String,
    pub body: Option<String>,
    /// As sent; checked here.
    pub severity: Option<Value>,
    pub kind: Option<String>,
    pub r#type: Option<String>,
    pub release: Option<String>,
    pub origin: Option<String>,
    /// Alias of `blocked_on`; marks the item blocked unless `blocked` says no.
    pub waits_on: Option<String>,
    pub relates_to: Option<String>,
    pub blocked: Option<bool>,
    pub blocked_on: Option<String>,
    pub session_id: Option<String>,
    /// Captured the moment it was noticed, for the user to keep or dismiss.
    pub provisional: bool,
    /// Past the near-duplicate gate.
    pub force: bool,
}

/// Why a write did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// The original answers `{ ok: false, error }`.
    Refused(String),
    /// The original throws, with this message.
    Thrown(String),
}

impl Fail {
    pub fn message(&self) -> &str {
        match self {
            Fail::Refused(m) | Fail::Thrown(m) => m,
        }
    }
}

fn refused<T>(message: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Refused(message.into()))
}

#[derive(Debug, Clone)]
pub struct Added {
    pub item: BacklogItem,
    pub created: bool,
    /// Live items that look like the same work. Advisory.
    pub related: Vec<BacklogItem>,
    pub duplicate_of: Option<String>,
    pub duplicate_held_by: Option<String>,
}

fn slugify(title: &str) -> String {
    let mut mapped = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            mapped.push(c);
        } else if !mapped.ends_with('-') {
            mapped.push('-');
        }
    }
    let trimmed = mapped.trim_matches('-');
    let short = &trimmed[..trimmed.len().min(60)];
    let short = short.trim_end_matches('-');
    if short.is_empty() {
        "item".into()
    } else {
        short.to_string()
    }
}

fn backlog_dir(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("backlog")
}
fn index_file(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("backlog.md")
}

/// A slug is a file name inside the store; anything that could leave it is not.
fn valid_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !id.contains("..")
}
fn item_path(work_dir: &Path, id: &str) -> PathBuf {
    backlog_dir(work_dir).join(format!("{id}.md"))
}

fn locate(work_dir: &Path, id: &str) -> Option<PathBuf> {
    let path = valid_id(id).then(|| item_path(work_dir, id))?;
    path.exists().then_some(path)
}

static SWALLOWED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(?:id|title|status|severity|kind|blocked|blockedOn|sessionId|created|updated):{ws}",
        ws = js::WS
    ))
    .ok()
});

/// A value that is really the next field's line, taken by an old parser.
pub fn repair_swallowed_field(value: &str) -> String {
    if SWALLOWED.as_ref().is_some_and(|re| re.is_match(value)) {
        String::new()
    } else {
        value.to_string()
    }
}

pub(crate) fn parse_item(slug: &str, content: &str) -> BacklogItem {
    let after = index::find_closing(content).and_then(|start| {
        content[start + 1..]
            .find('\n')
            .map(|i| &content[start + 1 + i + 1..])
    });
    // The link trailer is derived: it never counts and never round-trips.
    let body = strip_link_trailer(js::trim(after.unwrap_or_default()));
    let fm = index::frontmatter(content);
    let field = |name: &str| index::field(fm, name);
    let or_slug = |v: String| if v.is_empty() { slug.to_string() } else { v };
    let kind = field("kind");
    BacklogItem {
        id: or_slug(field("id")),
        title: or_slug(field("title")),
        body: js::trim(&body).to_string(),
        status: Status::parse(&field("status")).unwrap_or(Status::Open),
        severity: normalize_severity(&field("severity")),
        kind: if KINDS.contains(&kind.as_str()) {
            kind
        } else {
            "unspecified".into()
        },
        release: field("release"),
        origin: field("origin"),
        relates_to: field("relatesTo"),
        resolved_by: if field("resolvedBy") == "derived" {
            "derived".into()
        } else {
            String::new()
        },
        evidence: field("evidence"),
        reopened_at: field("reopenedAt"),
        blocked: field("blocked") == "true",
        blocked_on: repair_swallowed_field(&field("blockedOn")),
        session_id: field("sessionId"),
        claimed_by: field("claimedBy"),
        claimed_branch: field("claimedBranch"),
        claimed_at: field("claimedAt"),
        claimed_via: field("claimedVia"),
        claimed_ledger: field("claimedLedger"),
        proposed: field("proposed"),
        ready: field("ready") == "true",
        ready_reason: field("readyReason"),
        created: field("created"),
        updated: field("updated"),
    }
}

fn serialize(item: &BacklogItem, link_trailer: &str) -> String {
    let flat = |s: &str| s.replace('\n', " ");
    let line = |name: &str, value: &str| {
        if value.is_empty() {
            String::new()
        } else {
            format!("{name}: {value}\n")
        }
    };
    let claim = if item.claimed_by.is_empty() {
        String::new()
    } else {
        format!(
            "claimedBy: {}\nclaimedBranch: {}\nclaimedAt: {}\n{}{}",
            item.claimed_by,
            item.claimed_branch,
            item.claimed_at,
            line("claimedVia", &item.claimed_via),
            line("claimedLedger", &item.claimed_ledger),
        )
    };
    let ready = if item.ready { "ready: true\n" } else { "" };
    format!(
        "---\nid: {}\ntitle: {}\nstatus: {}\nseverity: {}\nkind: {}\n{}{}{}blocked: {}\nblockedOn: {}\nsessionId: {}\n{claim}{}{ready}{}{}{}{}created: {}\nupdated: {}\n---\n\n{}\n{link_trailer}",
        item.id,
        js::trim(&flat(&item.title)),
        item.status.as_str(),
        item.severity.as_str(),
        item.kind,
        line("release", &item.release),
        line("origin", &flat(&item.origin)),
        line("relatesTo", &item.relates_to),
        item.blocked,
        js::trim(&flat(&item.blocked_on)),
        item.session_id,
        line("proposed", &flat(&item.proposed)),
        line("readyReason", &flat(&item.ready_reason)),
        line("resolvedBy", &item.resolved_by),
        line("evidence", &item.evidence),
        line("reopenedAt", &item.reopened_at),
        item.created,
        item.updated,
        if item.body.is_empty() {
            &item.title
        } else {
            &item.body
        },
    )
}

// Parallel tabs share one store, so every read-change-write holds a lock
// (ADR-0044 addendum). Three kinds, always taken in this order:
//   add    one per project: a new slug, the open cap, the duplicate check
//   item   one per item, around its read, change and write
//   index  one per project, around a rebuild of `backlog.md`
// In-process only: another process writing the same store is not held off.
fn lock_key(kind: &str, work_dir: &Path) -> String {
    let dir: PathBuf = work_dir.components().collect();
    format!("backlog:{kind}:{}", dir.display())
}

fn with_item_lock<T>(work_dir: &Path, id: &str, f: impl FnOnce() -> T) -> T {
    // Lower case: two spellings of an id are one file on a case-insensitive disk.
    let key = format!("{}\0{}", lock_key("item", work_dir), id.to_lowercase());
    with_keyed_lock(&key, f)
}

/// The one write of an item: its trailer follows its text, the closed index
/// follows the item, and the counts hear about it.
fn write_item(work_dir: &Path, item: &BacklogItem, adr: Option<&AdrIndex>) -> Result<(), String> {
    let built;
    let adr = match adr {
        Some(adr) => adr,
        None => {
            built = build_adr_index(work_dir);
            &built
        }
    };
    let trailer = link_trailer_for(&format!("{}\n{}", item.title, item.body), work_dir, adr);
    // An item whose own `id:` line was edited is written under that name, as
    // the original does, but never outside the store.
    let path = item_path(work_dir, &item.id);
    fsx::write_atomic(&path, serialize(item, &trailer))?;
    index::note_item_written(
        work_dir,
        &item.id,
        item.status.as_str(),
        &item.updated,
        &item.title,
    );
    live::note_backlog_write(work_dir);
    Ok(())
}

/// Give every open item its link trailer again.
pub fn relink_backlog_notes(work_dir: &Path) -> usize {
    let items = active_files(work_dir);
    if items.is_empty() {
        return 0;
    }
    let adr = build_adr_index(work_dir);
    items
        .iter()
        .filter(|(file, _)| {
            // A note that is a link out of the project is not written through.
            if locate(work_dir, file).is_none_or(|path| leaves_project(work_dir, &path)) {
                return false;
            }
            with_item_lock(work_dir, file, || {
                existing_item(work_dir, file).is_ok_and(|item| {
                    !item.status.is_resolved() && write_item(work_dir, &item, Some(&adr)).is_ok()
                })
            })
        })
        .count()
}

/// The open items (read) and the closed index (closed files are not read).
struct Store {
    open: Vec<BacklogItem>,
    done: usize,
    dismissed: usize,
}

fn read_store(work_dir: &Path) -> Store {
    let scan = index::scan_store(work_dir);
    Store {
        open: scan
            .open_files
            .iter()
            .map(|(id, content)| parse_item(id, content))
            .collect(),
        done: scan.done,
        dismissed: scan.dismissed,
    }
}

fn read_active(work_dir: &Path) -> Vec<BacklogItem> {
    read_store(work_dir).open
}

/// The open items with the file each was read from, in file order. A writer
/// locks and reads by FILE name: an edited `id:` line may name another one.
fn active_files(work_dir: &Path) -> Vec<(String, BacklogItem)> {
    index::scan_store(work_dir)
        .open_files
        .iter()
        .map(|(file, content)| (file.clone(), parse_item(file, content)))
        .collect()
}

/// Every item's slug, open or closed: file names only.
pub fn backlog_slugs(work_dir: &Path) -> HashSet<String> {
    fsx::read_dir_names(&backlog_dir(work_dir))
        .unwrap_or_default()
        .iter()
        .filter_map(|n| n.strip_suffix(".md").map(str::to_string))
        .collect()
}

/// One item by id, open or closed.
pub fn get_backlog_item(work_dir: &Path, id: &str) -> Option<BacklogItem> {
    let path = locate(work_dir, id)?;
    Some(parse_item(id, &fsx::read_text(&path).ok()?))
}

#[derive(Debug)]
pub struct ResolvedPage {
    pub items: Vec<BacklogItem>,
    pub total: usize,
    pub offset: f64,
    pub has_more: bool,
}

/// How many closed items there are.
pub fn closed_counts(work_dir: &Path) -> (usize, usize) {
    let scan = index::scan_store(work_dir);
    (scan.done, scan.dismissed)
}

/// `Math.max` and `Math.min` keep a NaN, which `f64::max` would drop.
fn clamp(value: f64, low: f64, high: f64) -> f64 {
    if value.is_nan() {
        value
    } else {
        value.trunc().max(low).min(high)
    }
}

/// A page of closed items, newest first. Only the page's files are read.
pub fn list_resolved(
    work_dir: &Path,
    status: Option<Status>,
    limit: Option<f64>,
    offset: Option<f64>,
) -> ResolvedPage {
    let limit = clamp(limit.unwrap_or(100.0), 1.0, 500.0);
    let offset = clamp(offset.unwrap_or(0.0), 0.0, f64::INFINITY);
    let scan = index::scan_store(work_dir);
    let rows: Vec<&index::ClosedEntry> = scan
        .closed
        .iter()
        .filter(|e| status.is_none_or(|s| e.status == s.as_str()))
        .collect();
    // `slice(offset, offset + limit)`: a NaN is 0 at either end.
    let start = (offset as usize).min(rows.len());
    let end = ((offset + limit) as usize).min(rows.len());
    let slice = rows.get(start..end.max(start)).unwrap_or_default();
    let items = slice
        .iter()
        .filter_map(|e| {
            let path = item_path(work_dir, &e.id);
            Some(parse_item(&e.id, &fsx::read_text(&path).ok()?))
        })
        .collect();
    ResolvedPage {
        items,
        total: rows.len(),
        offset,
        has_more: offset + (slice.len() as f64) < rows.len() as f64,
    }
}

/// The open items and the counts by status, from one scan.
pub struct Overview {
    pub open: Vec<BacklogItem>,
    pub counts: live::Counts,
    pub done: usize,
    pub dismissed: usize,
}

pub fn backlog_overview(work_dir: &Path) -> Overview {
    let store = read_store(work_dir);
    let mut counts =
        live::counts_from_rows(store.open.iter().map(|i| (i.status.as_str(), i.blocked)));
    counts.done = store.done;
    counts.dismissed = store.dismissed;
    Overview {
        open: store.open,
        counts,
        done: store.done,
        dismissed: store.dismissed,
    }
}

/// Rebuild `.marvin/backlog.md`, the index of open work. Returns its length.
pub fn rewrite_backlog_index(work_dir: &Path) -> Result<usize, String> {
    // Read and write under one lock: an older read must not be written last.
    with_keyed_lock(&lock_key("index", work_dir), || rebuild_index(work_dir))
}

fn rebuild_index(work_dir: &Path) -> Result<usize, String> {
    let store = read_store(work_dir);
    let mut active = store.open;
    active.sort_by(|a, b| {
        a.severity
            .rank()
            .cmp(&b.severity.rank())
            .then_with(|| js::locale_compare(&a.created, &b.created))
    });
    let lines: Vec<String> = active
        .iter()
        .map(|i| {
            let mut meta = Vec::new();
            if !i.release.is_empty() {
                meta.push(i.release.clone());
            }
            if !i.blocked_on.is_empty() && i.blocked {
                meta.push(format!("waits on {}", i.blocked_on));
            }
            let claim = (i.status == Status::Doing)
                .then(|| describe_claim(&i.claimed_by, &i.claimed_branch))
                .flatten()
                .map(|c| format!(" \u{b7} {c}"))
                .unwrap_or_default();
            let meta = if meta.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {}", meta.join(" \u{b7} "))
            };
            // A wikilink, so that a vault connects the index to its items.
            format!(
                "- {} ({}) {}{claim}{meta} \u{2014} [[backlog/{}]]",
                i.status.mark(),
                i.severity.as_str(),
                i.title,
                i.id
            )
        })
        .collect();
    let closed = store.done + store.dismissed;
    let closed_note = if closed > 0 {
        format!(
            " {closed} closed items are not listed here (`backlog_list status: done | dismissed | all` reads them; index: `.marvin/{}`).",
            index::CLOSED_INDEX_FILE
        )
    } else {
        String::new()
    };
    let list = if lines.is_empty() {
        "_No open backlog items._".to_string()
    } else {
        lines.join("\n")
    };
    let body = format!(
        "{INDEX_HEADER}\n\n\
         Parked follow-ups (open + in-progress; `[?]` = auto-captured, awaiting your \
         keep/dismiss). One line per item; details in `.marvin/backlog/<slug>.md`. \
         A PARKING LOT, not a queue agents pull from (ADR-0044) \u{2014} resolve via the \
         `backlog_resolve` tool or the backlog panel.{closed_note}\n\n{list}\n"
    );
    let dir = work_dir.join(".marvin");
    fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
    let path = index_file(work_dir);
    fsx::write_atomic(&path, body)?;
    Ok(active.len())
}

/// The items. Closed ones are read only when asked for; nothing asked for is
/// every open one.
pub fn list_backlog(work_dir: &Path, status: Option<&str>) -> Vec<BacklogItem> {
    if let Some(closed @ (Status::Done | Status::Dismissed)) = status.and_then(Status::parse) {
        let mut out = Vec::new();
        let mut offset = 0.0;
        // By the page asked for, not by what came back: a page whose files have
        // vanished comes back empty.
        loop {
            let page = list_resolved(work_dir, Some(closed), Some(500.0), Some(offset));
            out.extend(page.items);
            if !page.has_more {
                return out;
            }
            offset += 500.0;
        }
    }
    let mut active = read_active(work_dir);
    match status {
        None | Some("") => active,
        Some("all") => {
            active.extend(list_backlog(work_dir, Some("done")));
            active.extend(list_backlog(work_dir, Some("dismissed")));
            active
        }
        Some(wanted) => {
            active.retain(|i| i.status.as_str() == wanted);
            active
        }
    }
}

fn read_item(path: &Path, id: &str) -> Result<BacklogItem, Fail> {
    match fsx::read_text(path) {
        Ok(text) => Ok(parse_item(id, &text)),
        Err(e) => Err(Fail::Thrown(fsx::node_error(&e, "open", path))),
    }
}

fn waits_line(raw: Option<&str>) -> Option<String> {
    raw.map(|w| js::trim(&js::collapse_ws(w)).to_string())
}

/// Add an item, or update the one with the same slug.
pub fn add_backlog_item(work_dir: &Path, input: &AddInput) -> Result<Added, Fail> {
    let slug = slugify(js::trim(&js::collapse_ws(&input.title)));
    with_keyed_lock(&lock_key("add", work_dir), || {
        with_item_lock(work_dir, &slug, || add_locked(work_dir, input))
    })
}

fn add_locked(work_dir: &Path, input: &AddInput) -> Result<Added, Fail> {
    let title = js::trim(&js::collapse_ws(&input.title)).to_string();
    if title.is_empty() {
        return refused("title is empty");
    }
    if js::len(&title) > MAX_TITLE_CHARS {
        return refused(format!(
            "title is {} chars (max {MAX_TITLE_CHARS}) \u{2014} keep it to one actionable line.",
            js::len(&title)
        ));
    }
    let body = js::trim(input.body.as_deref().unwrap_or_default()).to_string();
    if let Some(error) = body_limit_error(&body, None) {
        return refused(error);
    }
    let severity = match &input.severity {
        Some(raw) => parse_severity(raw).map_err(Fail::Refused)?,
        None => Severity::Medium,
    };
    if let Some(t) = &input.r#type
        && alias_of(t).is_none()
    {
        return refused(bad_type(t));
    }
    let release = line_field("release", input.release.as_deref(), MAX_RELEASE_CHARS)
        .map_err(Fail::Refused)?;
    let origin =
        line_field("origin", input.origin.as_deref(), MAX_ORIGIN_CHARS).map_err(Fail::Refused)?;
    let slug = slugify(&title);
    let relates_to = js::trim(input.relates_to.as_deref().unwrap_or_default()).to_string();
    if !relates_to.is_empty() {
        if relates_to == slug {
            return refused("relatesTo names this item itself. Nothing was written.");
        }
        if locate(work_dir, &relates_to).is_none() {
            return refused(format!(
                "relatesTo \"{relates_to}\" is not a backlog item \u{2014} pass the slug from backlog_list. Nothing was written."
            ));
        }
    }
    let now = js::now_iso();
    let existing = match locate(work_dir, &slug) {
        Some(path) => Some(read_item(&path, &slug)?),
        None => None,
    };
    let all = read_active(work_dir);

    // The rail holds only genuinely new, confirmed items.
    if existing.is_none() && !input.provisional {
        let active = all
            .iter()
            .filter(|i| matches!(i.status, Status::Open | Status::Doing))
            .count();
        if active >= MAX_OPEN_ITEMS {
            return refused(format!(
                "backlog already has {active} open items (cap {MAX_OPEN_ITEMS}); resolve some before adding more."
            ));
        }
    }

    let session = input.session_id.as_deref().unwrap_or_default();
    // Parked again while another tab works it: say who, change nothing.
    if let Some(held) = &existing
        && held.status == Status::Doing
        && !held.claimed_by.is_empty()
        && held.claimed_by != session
    {
        return Ok(Added {
            item: held.clone(),
            created: false,
            related: related_backlog_items(held, &all),
            duplicate_of: Some(held.id.clone()),
            duplicate_held_by: Some(
                describe_claim(&held.claimed_by, &held.claimed_branch)
                    .unwrap_or_else(|| "another session".into()),
            ),
        });
    }
    let status = match &existing {
        Some(e) if matches!(e.status, Status::Open | Status::Doing) => e.status,
        _ if input.provisional => Status::Provisional,
        _ => Status::Open,
    };
    let reopening = existing.as_ref().is_some_and(|e| e.status.is_resolved());
    let waits = waits_line(input.waits_on.as_deref());
    let waits_blocks = waits.as_ref().filter(|w| !w.is_empty()).map(|_| true);

    let old =
        |f: fn(&BacklogItem) -> &String| existing.as_ref().map(f).cloned().unwrap_or_default();
    // An omitted optional field keeps what is there.
    let kind = input
        .kind
        .clone()
        .or_else(|| {
            input
                .r#type
                .as_deref()
                .and_then(alias_of)
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            existing
                .as_ref()
                .map_or_else(|| "unspecified".into(), |e| e.kind.clone())
        });
    let blocked_on = input
        .blocked_on
        .clone()
        .or_else(|| waits.clone())
        .unwrap_or_else(|| old(|e| &e.blocked_on));
    let created = old(|e| &e.created);
    let item = BacklogItem {
        id: slug,
        title,
        body,
        status,
        severity,
        kind,
        release: if input.release.is_some() {
            release
        } else {
            old(|e| &e.release)
        },
        origin: if input.origin.is_some() {
            origin
        } else {
            old(|e| &e.origin)
        },
        relates_to: if relates_to.is_empty() {
            old(|e| &e.relates_to)
        } else {
            relates_to
        },
        resolved_by: if reopening {
            String::new()
        } else {
            old(|e| &e.resolved_by)
        },
        evidence: if reopening {
            String::new()
        } else {
            old(|e| &e.evidence)
        },
        reopened_at: if reopening {
            now.clone()
        } else {
            old(|e| &e.reopened_at)
        },
        blocked: input
            .blocked
            .or(waits_blocks)
            .or(existing.as_ref().map(|e| e.blocked))
            .unwrap_or(false),
        blocked_on: js::slice_to(js::trim(&blocked_on), 200),
        session_id: input
            .session_id
            .clone()
            .unwrap_or_else(|| old(|e| &e.session_id)),
        claimed_by: old(|e| &e.claimed_by),
        claimed_branch: old(|e| &e.claimed_branch),
        claimed_at: old(|e| &e.claimed_at),
        claimed_via: old(|e| &e.claimed_via),
        claimed_ledger: old(|e| &e.claimed_ledger),
        proposed: old(|e| &e.proposed),
        // What is written anew was not looked at.
        ready: false,
        ready_reason: String::new(),
        created: if created.is_empty() {
            now.clone()
        } else {
            created
        },
        updated: now,
    };
    let related = related_backlog_items(&item, &all);

    // A near-identical restatement is refused instead of written; the caller
    // gets the existing one, and `force` admits a really different item.
    if existing.is_none() && !input.force {
        let signature = Signature::of(&item);
        let dupe = all.iter().find(|o| {
            if !is_live(o.status) || signature.tokens.len() < NEAR_DUPLICATE_MIN_TOKENS {
                return false;
            }
            let other = Signature::of(o);
            other.tokens.len() >= NEAR_DUPLICATE_MIN_TOKENS
                && signature.score(&other) >= NEAR_DUPLICATE_SCORE
        });
        if let Some(dupe) = dupe {
            let held_by = (dupe.status == Status::Doing)
                .then(|| describe_claim(&dupe.claimed_by, &dupe.claimed_branch))
                .flatten();
            return Ok(Added {
                item: dupe.clone(),
                created: false,
                related,
                duplicate_of: Some(dupe.id.clone()),
                duplicate_held_by: held_by,
            });
        }
    }

    let written = (|| {
        let dir = backlog_dir(work_dir);
        fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
        write_item(work_dir, &item, None)?;
        rewrite_backlog_index(work_dir)
    })();
    match written {
        Ok(_) => Ok(Added {
            item,
            created: existing.is_none(),
            related,
            duplicate_of: None,
            duplicate_held_by: None,
        }),
        Err(e) => refused(format!("failed to write backlog item: {e}")),
    }
}

/// Close an item as done or dismissed, and say which live items look like it.
pub fn resolve_backlog_item(
    work_dir: &Path,
    id: &str,
    resolution: Status,
    note: Option<&str>,
) -> Result<(BacklogItem, Vec<BacklogItem>), Fail> {
    let item = set_backlog_status(work_dir, id, resolution, note, None)?;
    let related = related_backlog_items(&item, &read_active(work_dir));
    Ok((item, related))
}

#[derive(Debug, Clone, Default)]
pub struct UpdateFields {
    pub severity: Option<Value>,
    pub body: Option<String>,
    pub kind: Option<String>,
    pub r#type: Option<String>,
    pub release: Option<String>,
    pub origin: Option<String>,
    pub blocked: Option<bool>,
    pub blocked_on: Option<String>,
    pub waits_on: Option<String>,
    /// Appended as a dated `> note` line; status and claim stay.
    pub note: Option<String>,
}

fn save(work_dir: &Path, item: &BacklogItem, verb: &str) -> Result<(), Fail> {
    write_item(work_dir, item, None)
        .and_then(|()| rewrite_backlog_index(work_dir))
        .map(|_| ())
        .map_err(|e| Fail::Refused(format!("failed to {verb} backlog item: {e}")))
}

fn existing_item(work_dir: &Path, id: &str) -> Result<BacklogItem, Fail> {
    match locate(work_dir, id) {
        Some(path) => read_item(&path, id),
        None => refused(format!("no backlog item \"{id}\".")),
    }
}

/// Edit fields by id. The title is not editable: the id comes from it.
pub fn update_backlog_item(
    work_dir: &Path,
    id: &str,
    fields: &UpdateFields,
    now_ms: i64,
) -> Result<BacklogItem, Fail> {
    with_item_lock(work_dir, id, || update_locked(work_dir, id, fields, now_ms))
}

fn update_locked(
    work_dir: &Path,
    id: &str,
    fields: &UpdateFields,
    now_ms: i64,
) -> Result<BacklogItem, Fail> {
    let mut item = existing_item(work_dir, id)?;
    let severity = match &fields.severity {
        Some(raw) => Some(parse_severity(raw).map_err(Fail::Refused)?),
        None => None,
    };
    if let Some(t) = &fields.r#type
        && alias_of(t).is_none()
    {
        return refused(bad_type(t));
    }
    let release = match &fields.release {
        Some(raw) => {
            Some(line_field("release", Some(raw), MAX_RELEASE_CHARS).map_err(Fail::Refused)?)
        }
        None => None,
    };
    let origin = match &fields.origin {
        Some(raw) => {
            Some(line_field("origin", Some(raw), MAX_ORIGIN_CHARS).map_err(Fail::Refused)?)
        }
        None => None,
    };
    let mut body = fields.body.clone();
    if let Some(note) = fields.note.as_deref().map(js::trim)
        && !note.is_empty()
    {
        let base = body.as_deref().map_or(item.body.as_str(), js::trim);
        let day = js::slice_to(&js::iso(now_ms), 10);
        body = Some(js::trim(&format!("{base}\n\n> note {day} \u{2014} {note}")).to_string());
    }
    // Refused, never cut.
    if let Some(error) = body
        .as_deref()
        .and_then(|b| body_limit_error(js::trim(b), Some(id)))
    {
        return refused(error);
    }
    if let Some(severity) = severity {
        item.severity = severity;
    }
    let touched_work = body.is_some() || severity.is_some();
    if let Some(body) = &body {
        item.body = js::trim(body).to_string();
    }
    if let Some(kind) = fields.kind.clone().or_else(|| {
        fields
            .r#type
            .as_deref()
            .and_then(alias_of)
            .map(str::to_string)
    }) {
        item.kind = kind;
    }
    if let Some(release) = release {
        item.release = release;
    }
    if let Some(origin) = origin {
        item.origin = origin;
    }
    let waits = waits_line(fields.waits_on.as_deref());
    if let Some(blocked) = fields.blocked {
        item.blocked = blocked;
    } else if waits.as_ref().is_some_and(|w| !w.is_empty()) {
        item.blocked = true;
    }
    if let Some(blocked_on) = &fields.blocked_on {
        item.blocked_on = js::slice_to(js::trim(blocked_on), 200);
    } else if let Some(waits) = &waits {
        item.blocked_on = js::slice_to(waits, 200);
    }
    // `updated` drives staleness: labelling an item is not working on it.
    if touched_work {
        item.updated = js::now_iso();
    }
    if item.ready {
        item.ready = false;
        item.ready_reason = "changed after it was marked ready".into();
    }
    save(work_dir, &item, "update")?;
    Ok(item)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimRefusal {
    Held {
        error: String,
        holder: String,
        holder_session_id: String,
    },
    Other(Fail),
}

impl From<Fail> for ClaimRefusal {
    fn from(fail: Fail) -> Self {
        ClaimRefusal::Other(fail)
    }
}

/// Take an item: open or provisional to doing. A second claimant is told who
/// holds it; the same session claiming again succeeds.
pub fn claim_backlog_item(
    work_dir: &Path,
    id: &str,
    claim: &Claim,
    now: &str,
) -> Result<(BacklogItem, bool), ClaimRefusal> {
    with_item_lock(work_dir, id, || claim_locked(work_dir, id, claim, now))
}

fn claim_locked(
    work_dir: &Path,
    id: &str,
    claim: &Claim,
    now: &str,
) -> Result<(BacklogItem, bool), ClaimRefusal> {
    let mut item = existing_item(work_dir, id)?;
    if item.status.is_resolved() {
        return Err(Fail::Refused(format!(
            "backlog item \"{id}\" is {}; reopen it (backlog_resolve keep) before claiming.",
            item.status.as_str()
        ))
        .into());
    }
    let doing = item.status == Status::Doing;
    if doing && !item.claimed_by.is_empty() && item.claimed_by != claim.session_id {
        let holder = describe_claim(&item.claimed_by, &item.claimed_branch)
            .unwrap_or_else(|| "another session".into());
        return Err(ClaimRefusal::Held {
            error: format!("backlog item \"{id}\" is already being worked ({holder})."),
            holder,
            holder_session_id: item.claimed_by,
        });
    }
    let already_held = doing && item.claimed_by == claim.session_id;
    item.status = Status::Doing;
    item.claimed_by = claim.session_id.clone();
    if let Some(branch) = &claim.branch {
        item.claimed_branch = branch.clone();
    }
    if !already_held {
        item.claimed_at = now.to_string();
        clear_pull(&mut item);
    }
    item.updated = now.to_string();
    save(work_dir, &item, "claim")?;
    Ok((item, already_held))
}

/// What belongs to a claim of the runtime, and a mark that no longer counts.
fn clear_pull(item: &mut BacklogItem) {
    item.claimed_via.clear();
    item.claimed_ledger.clear();
    item.proposed.clear();
    item.ready = false;
    item.ready_reason.clear();
}

/// Shows an open item as ready to be pulled, or why it is not (ADR-0139). The
/// supervisor's own record decides; a tab has no way here.
pub fn show_ready(work_dir: &Path, id: &str, ready: bool, reason: &str) -> Result<(), Fail> {
    with_item_lock(work_dir, id, || {
        let mut item = existing_item(work_dir, id)?;
        if ready && item.status != Status::Open {
            return refused(format!(
                "backlog item \"{id}\" is {}, not open.",
                item.status.as_str()
            ));
        }
        item.ready = ready;
        item.ready_reason = js::slice_to(js::trim(&js::collapse_ws(reason)), 200);
        write_item(work_dir, &item, None).map_err(Fail::Refused)
    })
}

/// The runtime takes an open item for the tab it is about to start. Asking
/// again for the same tab changes nothing.
pub fn claim_for_pull(
    work_dir: &Path,
    id: &str,
    session: &str,
    ledger_id: &str,
    now: &str,
) -> Result<BacklogItem, Fail> {
    with_item_lock(work_dir, id, || {
        let mut item = existing_item(work_dir, id)?;
        if item.status == Status::Doing && item.claimed_by == session {
            return Ok(item);
        }
        if item.status != Status::Open {
            return refused(format!(
                "backlog item \"{id}\" is {}, not open.",
                item.status.as_str()
            ));
        }
        clear_pull(&mut item);
        item.status = Status::Doing;
        item.claimed_by = session.to_string();
        item.claimed_branch.clear();
        item.claimed_at = now.to_string();
        item.claimed_via = "pull".into();
        item.claimed_ledger = ledger_id.to_string();
        item.updated = now.to_string();
        save(work_dir, &item, "claim")?;
        Ok(item)
    })
}

/// The tab of a pulled item ended without finishing it: open again, not ready,
/// with a dated note. Without a reason no tab ever was: ready as before. False
/// when the item is no longer that tab's.
pub fn release_pull(
    work_dir: &Path,
    id: &str,
    session: &str,
    why: Option<&str>,
    now_ms: i64,
) -> Result<bool, Fail> {
    with_item_lock(work_dir, id, || {
        let mut item = existing_item(work_dir, id)?;
        if item.status != Status::Doing || item.claimed_by != session {
            return Ok(false);
        }
        clear_pull(&mut item);
        item.status = Status::Open;
        item.claimed_by.clear();
        item.claimed_branch.clear();
        item.claimed_at.clear();
        let at = js::iso(now_ms);
        let Some(why) = why else {
            item.ready = true;
            save(work_dir, &item, "release")?;
            return Ok(true);
        };
        item.ready_reason = js::slice_to(why, 200);
        let noted = format!(
            "{}\n\n> note {} \u{2014} {why}",
            item.body,
            js::slice_to(&at, 10)
        );
        // A full item goes back without the note: the reason is in the header.
        if body_limit_error(js::trim(&noted), Some(id)).is_none() {
            item.body = js::trim(&noted).to_string();
        }
        item.updated = at;
        save(work_dir, &item, "release")?;
        Ok(true)
    })
}

/// A pulled tab says its item is done, or not worth doing. The item stays as
/// it is until git shows the commit or somebody else resolves it.
pub fn propose_resolution(
    work_dir: &Path,
    id: &str,
    session: &str,
    resolution: Status,
    note: Option<&str>,
    now: &str,
) -> Result<(), Fail> {
    with_item_lock(work_dir, id, || {
        let mut item = existing_item(work_dir, id)?;
        let held = item.status == Status::Doing && item.claimed_by == session;
        if !held && !item.filed_by(session) {
            return refused(format!("backlog item \"{id}\" is not held by this tab."));
        }
        let note = js::collapse_ws(note.unwrap_or_default());
        let note = match js::trim(&note) {
            "" => String::new(),
            note => format!(": {note}"),
        };
        let said = format!("{} {}{note}", resolution.as_str(), js::slice_to(now, 10));
        item.proposed = js::slice_to(&said, 300);
        save(work_dir, &item, "update")
    })
}

/// The branch of a claim became known after the claim.
pub fn note_claim_branch(work_dir: &Path, session_id: &str, branch: &str) -> usize {
    let wants = |item: &BacklogItem| {
        item.status == Status::Doing
            && item.claimed_by == session_id
            && item.claimed_branch != branch
    };
    let mut n = 0;
    for (file, _) in active_files(work_dir).iter().filter(|(_, i)| wants(i)) {
        with_item_lock(work_dir, file, || {
            // It may have been released or taken since the list was read.
            let Ok(mut item) = existing_item(work_dir, file) else {
                return;
            };
            if wants(&item) {
                item.claimed_branch = branch.to_string();
                if write_item(work_dir, &item, None).is_ok() {
                    n += 1;
                }
            }
        });
    }
    if n > 0 {
        let _ = rewrite_backlog_index(work_dir);
    }
    n
}

/// Set any status. Anything but `doing` releases the claim.
pub fn set_backlog_status(
    work_dir: &Path,
    id: &str,
    status: Status,
    note: Option<&str>,
    claim: Option<&Claim>,
) -> Result<BacklogItem, Fail> {
    with_item_lock(work_dir, id, || {
        set_status_locked(work_dir, id, Some(status), note, claim)
    })
}

/// Append a `> <status> — note` line and keep the status the item has NOW: for
/// a caller that read the item before something slow (the issue export).
pub fn append_backlog_note(work_dir: &Path, id: &str, note: &str) -> Result<BacklogItem, Fail> {
    with_item_lock(work_dir, id, || {
        set_status_locked(work_dir, id, None, Some(note), None)
    })
}

fn set_status_locked(
    work_dir: &Path,
    id: &str,
    to: Option<Status>,
    note: Option<&str>,
    claim: Option<&Claim>,
) -> Result<BacklogItem, Fail> {
    let mut item = existing_item(work_dir, id)?;
    let status = to.unwrap_or(item.status);
    let with_note = note.map(js::trim).filter(|n| !n.is_empty()).map(|note| {
        js::trim(&format!(
            "{}\n\n> {} \u{2014} {note}",
            item.body,
            status.as_str()
        ))
        .to_string()
    });
    if let Some(error) = with_note
        .as_deref()
        .and_then(|b| body_limit_error(b, Some(id)))
    {
        return refused(format!("adding this note: {error}"));
    }
    let was_resolved = item.status.is_resolved();
    item.status = status;
    item.updated = js::now_iso();
    // Whoever resolves or reopens by hand replaces what git derived.
    item.resolved_by.clear();
    item.evidence.clear();
    if was_resolved && !status.is_resolved() {
        item.reopened_at = item.updated.clone();
    }
    item.ready = false;
    item.ready_reason.clear();
    if status != Status::Doing {
        clear_pull(&mut item);
        item.claimed_by.clear();
        item.claimed_branch.clear();
        item.claimed_at.clear();
    } else if let Some(claim) = claim {
        item.claimed_by = claim.session_id.clone();
        item.claimed_branch = claim.branch.clone().unwrap_or_default();
        item.claimed_at = item.updated.clone();
    }
    if let Some(body) = with_note {
        item.body = body;
    }
    save(work_dir, &item, "update")?;
    Ok(item)
}

/// Close an item because its fix is on the project's branch.
pub fn resolve_derived_backlog_item(
    work_dir: &Path,
    id: &str,
    sha: &str,
    subject: &str,
    branch: &str,
    // Asked about the item as it is under the lock; false leaves it open.
    still_holds: impl FnOnce(&BacklogItem) -> bool,
) -> Result<BacklogItem, Fail> {
    with_item_lock(work_dir, id, || {
        resolve_derived_locked(work_dir, id, sha, subject, branch, still_holds)
    })
}

fn resolve_derived_locked(
    work_dir: &Path,
    id: &str,
    sha: &str,
    subject: &str,
    branch: &str,
    still_holds: impl FnOnce(&BacklogItem) -> bool,
) -> Result<BacklogItem, Fail> {
    let mut item = existing_item(work_dir, id)?;
    if !matches!(item.status, Status::Open | Status::Doing) {
        return refused(format!(
            "backlog item \"{id}\" is {}, not open.",
            item.status.as_str()
        ));
    }
    if !still_holds(&item) {
        return refused(format!(
            "backlog item \"{id}\" changed since it was checked."
        ));
    }
    let note = format!(
        "> done \u{2014} derived: commit {} \"{}\" carries `Fixes-Backlog: {id}` and is on {branch}.",
        js::slice_to(sha, 12),
        js::slice_to(subject, 90)
    );
    let with_note = js::trim(&format!("{}\n\n{note}", item.body)).to_string();
    if body_limit_error(&with_note, Some(id)).is_none() {
        item.body = with_note;
    }
    item.status = Status::Done;
    item.resolved_by = "derived".into();
    item.evidence = sha.to_string();
    item.updated = js::now_iso();
    clear_pull(&mut item);
    item.claimed_by.clear();
    item.claimed_branch.clear();
    item.claimed_at.clear();
    save(work_dir, &item, "resolve")?;
    Ok(item)
}

/// What a commit message or a title may not be: a fact, a status, a decision.
pub fn classify_backlog_text(title: &str, body: &str) -> Result<(), &'static str> {
    static BANNED: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (
                r"(?i-u)\bnot committed\b|\bnot pushed\b|\bcommitted/pushed\b".to_string(),
                "commit state lives in git, not a backlog",
            ),
            (
                r"(?i-u)\bvitest\b|\btsc clean\b|\beslint\b|\b[0-9]+/[0-9]+ (tests|passing)\b|\ball tests pass\b"
                    .to_string(),
                "test/verification status is ephemeral (\u{2192} git/CI)",
            ),
            (
                format!(
                    r"(?-u:\b)(?i-u:we (chose|decided|will use))(?-u:\b)|(?-u:\b)(?i-u:decision:){ws}|(?-u:\b)(?i-u:as-built)(?-u:\b)",
                    ws = js::WS
                ),
                "a decision belongs in an ADR, not a backlog",
            ),
        ]
        .into_iter()
        .filter_map(|(re, why)| Regex::new(&re).ok().map(|re| (re, why)))
        .collect()
    });
    let haystack = format!("{title}\n{body}");
    match BANNED.iter().find(|(re, _)| re.is_match(&haystack)) {
        Some((_, why)) => Err(why),
        None => Ok(()),
    }
}
