//! `supervisor-queue-scope.ts`: a queued brief is held when the plan document
//! it was approved under no longer lists it, or lists it as deferred.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::js;
use marvin_trees::setup;
use regex::Regex;
use serde_json::Value;

const MAX_PLAN_BYTES: u64 = 2 * 1024 * 1024;

pub struct Held {
    pub reason: String,
    pub detail: String,
}

struct Heading {
    line: usize,
    level: usize,
    text: String,
}

static HASHES: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\s*#+\s*").ok());
static FENCE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\s{0,3}(`{3,}|~{3,})").ok());
static HEADING: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$").ok());

fn norm(text: &str) -> String {
    let stripped = HASHES
        .as_ref()
        .map_or_else(|| text.into(), |re| re.replace(text, ""));
    js::trim(&stripped).to_string()
}

fn clip(text: &str) -> String {
    if js::len(text) > 120 {
        format!("{}…", js::slice_to(text, 119))
    } else {
        text.to_string()
    }
}

fn headings(lines: &[&str]) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut fence: Option<char> = None;
    for (i, raw) in lines.iter().enumerate() {
        if let Some(mark) = FENCE.as_ref().and_then(|re| re.captures(raw)) {
            let mark = mark[1].chars().next();
            if fence.is_none() {
                fence = mark;
            } else if fence == mark {
                fence = None;
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if let Some(found) = HEADING.as_ref().and_then(|re| re.captures(raw)) {
            out.push(Heading {
                line: i + 1,
                level: found[1].len(),
                text: js::trim(&found[2]).to_string(),
            });
        }
    }
    out
}

/// `id` as its own word: no letter, digit, dot, dash or underscore beside it.
fn names(line: &str, id: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    !id.is_empty()
        && line.char_indices().any(|(at, _)| {
            line[at..].starts_with(id)
                && !line[..at].chars().next_back().is_some_and(word)
                && !line[at + id.len()..].chars().next().is_some_and(word)
        })
}

fn first_under<'h>(
    lines: &[&str],
    all: &'h [Heading],
    wanted: impl Fn(&Heading) -> bool,
    id: &str,
) -> Option<(&'h Heading, usize)> {
    for (h, head) in all.iter().enumerate().filter(|(_, h)| wanted(h)) {
        let end = all[h + 1..]
            .iter()
            .find(|x| x.level <= head.level)
            .map_or(lines.len() + 1, |x| x.line);
        for n in head.line + 1..end {
            if lines.get(n - 1).is_some_and(|l| names(l, id)) {
                return Some((head, n));
            }
        }
    }
    None
}

fn resolve(work_dir: &str, rel: &str) -> Result<PathBuf, &'static str> {
    if rel.is_empty() || Path::new(rel).is_absolute() || rel.split(['\\', '/']).any(|p| p == "..") {
        return Err("the path must be relative and stay inside the project");
    }
    let (Ok(root), Ok(real)) = (
        fs::canonicalize(work_dir),
        fs::canonicalize(Path::new(work_dir).join(rel)),
    ) else {
        return Err("the plan document does not exist");
    };
    if !real.starts_with(&root) {
        return Err("the path resolves outside the project root");
    }
    match fs::metadata(&real) {
        Ok(m) if m.is_file() && m.len() <= MAX_PLAN_BYTES => Ok(real),
        Ok(_) => Err("the plan document is not a regular file under 2 MB"),
        Err(_) => Err("the plan document cannot be read"),
    }
}

/// `checkScopeRef`: `None` when the entry may open.
pub fn check(work_dir: &str, entry: &Value) -> Option<Held> {
    let reference = entry.get("scopeRef").filter(|r| r.is_object())?;
    let path = reference["path"].as_str().unwrap_or_default();
    let id = entry["id"].as_str().unwrap_or_default();
    let held = |reason: String, detail: Option<String>| {
        Some(Held {
            detail: detail.unwrap_or_else(|| reason.clone()),
            reason,
        })
    };
    let file = match resolve(work_dir, path) {
        Ok(file) => file,
        Err(why) => return held(format!("scopeRef {path}: {why}"), None),
    };
    let Ok(text) = marvin_base::fsx::read_text(&file) else {
        return held(
            format!("scopeRef {path}: the plan document cannot be read"),
            None,
        );
    };
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let all = headings(&lines);
    let want = norm(reference["heading"].as_str().unwrap_or_default());
    let Some(first) = all.iter().find(|h| h.text == want) else {
        return held(format!("scopeRef {path}: no heading \"{want}\""), None);
    };
    let deferred: Vec<String> = setup::read_setup_config(work_dir)
        .deferred_headings
        .unwrap_or_default()
        .iter()
        .map(|h| norm(h))
        .collect();
    let in_deferred = first_under(&lines, &all, |h| deferred.contains(&h.text), id);
    let in_wanted = first_under(&lines, &all, |h| h.text == want, id);
    let queued = format!("{path} line {}: \"{}\"", first.line, clip(&first.text));
    if let Some((heading, line)) = in_deferred {
        let under = clip(&heading.text);
        let place = format!(
            "{path} line {line} under \"{under}\" (a deferred heading): {}",
            clip(js::trim(lines.get(line - 1).copied().unwrap_or_default()))
        );
        return held(
            format!("\"{id}\" is under the deferred heading \"{under}\""),
            Some(format!(
                "the brief was queued under {queued}, but now {place}"
            )),
        );
    }
    if in_wanted.is_none() {
        return held(
            format!("\"{id}\" no longer appears under \"{want}\""),
            Some(format!(
                "the brief was queued under {queued}, but \"{id}\" is not under it any more"
            )),
        );
    }
    None
}
