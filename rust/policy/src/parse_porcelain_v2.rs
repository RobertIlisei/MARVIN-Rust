//! Parse `git status --porcelain=v2 --branch -z` output (ADR-0012).

use serde::Serialize;

use crate::js::{self, js_re};

/// `.`, `M`, `A`, `D`, `R`, `C`, `U`, `T` or `?`.
pub type StatusCode = char;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryType {
    Ordinary,
    RenameCopy,
    Unmerged,
    Untracked,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusFile {
    pub path: String,
    /// Status in the index (staged).
    pub index_status: StatusCode,
    /// Status in the working tree (unstaged).
    pub working_status: StatusCode,
    /// For rename entries, the source path.
    pub renamed_from: Option<String>,
    pub ordinary: bool,
    pub entry_type: EntryType,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatusBranch {
    /// HEAD commit; None when there are no commits yet.
    pub oid: Option<String>,
    /// Current branch; None when detached.
    pub name: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatusResult {
    pub branch: StatusBranch,
    pub files: Vec<StatusFile>,
}

/// Records are NUL-delimited; a rename (`2`) takes the next record as the
/// original path. Unknown record types are skipped.
pub fn parse_porcelain_v2(raw: &str) -> StatusResult {
    let mut out = StatusResult::default();
    let mut records = raw.split('\0');
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        if let Some(header) = record.strip_prefix("# ") {
            parse_branch_header(header, &mut out.branch);
            continue;
        }
        let file = match record.chars().next() {
            Some('1') => changed(record, 8, "..", EntryType::Ordinary, None),
            Some('2') => changed(
                record,
                9,
                "..",
                EntryType::RenameCopy,
                records.next().filter(|r| !r.is_empty()),
            ),
            Some('u') => changed(record, 10, "UU", EntryType::Unmerged, None),
            Some('?') => unlisted(record, EntryType::Untracked),
            Some('!') => unlisted(record, EntryType::Ignored),
            _ => continue,
        };
        out.files.push(file);
    }
    out
}

fn parse_branch_header(body: &str, branch: &mut StatusBranch) {
    let Some((key, value)) = body.split_once(' ') else {
        return;
    };
    match key {
        "branch.oid" => branch.oid = (value != "(initial)").then(|| value.to_string()),
        "branch.head" => branch.name = (value != "(detached)").then(|| value.to_string()),
        "branch.upstream" => branch.upstream = Some(value.to_string()),
        "branch.ab" => {
            // "+N -M"
            if let Some(m) = js_re!(r"^\+(-?\d+)\s+-(-?\d+)$").captures(value)
                && let (Some(ahead), Some(behind)) = (m.get(1), m.get(2))
            {
                branch.ahead = Some(number(ahead.as_str()));
                branch.behind = Some(number(behind.as_str()));
            }
        }
        _ => {}
    }
}

/// `-?\d+`, saturating.
fn number(s: &str) -> i64 {
    s.parse().unwrap_or(if s.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    })
}

/// A `1`, `2` or `u` entry: `header_fields` space-separated tokens, then the
/// path, which may hold spaces.
fn changed(
    record: &str,
    header_fields: usize,
    no_xy: &str,
    entry_type: EntryType,
    renamed_from: Option<&str>,
) -> StatusFile {
    let mut parts = record.splitn(header_fields + 1, ' ');
    let xy = parts.nth(1).unwrap_or(no_xy);
    let path = parts.nth(header_fields - 2).unwrap_or("");
    // Indexed by UTF-16 unit, as the original is.
    let mut units = xy.encode_utf16();
    let index_status = status_code(units.next());
    let working_status = status_code(units.next());
    StatusFile {
        path: path.to_string(),
        index_status,
        working_status,
        renamed_from: renamed_from.map(str::to_string),
        ordinary: entry_type == EntryType::Ordinary,
        entry_type,
    }
}

/// `? <path>` and `! <path>`.
fn unlisted(record: &str, entry_type: EntryType) -> StatusFile {
    // `record.slice(2)`, in UTF-16 units.
    let taken = js::head16(record, 2);
    let path = if record.starts_with(&taken) {
        record[taken.len()..].to_string()
    } else {
        // The second unit is half of a surrogate pair: the other half stays.
        format!("\u{fffd}{}", record.chars().skip(2).collect::<String>())
    };
    StatusFile {
        path,
        index_status: '.',
        working_status: '?',
        renamed_from: None,
        ordinary: false,
        entry_type,
    }
}

fn status_code(unit: Option<u16>) -> StatusCode {
    unit.and_then(|u| char::from_u32(u32::from(u)))
        .filter(|c| "MADRCUT?".contains(*c))
        .unwrap_or('.')
}
