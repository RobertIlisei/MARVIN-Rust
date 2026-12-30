//! What an item needs before a tab may be started for it (ADR-0139 §1). Asked
//! when it is marked and again when it would be pulled.

use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use marvin_hooks::matching_boundary;
use marvin_notes::backlog::{self, BacklogItem, Status, body_limit_error};
use marvin_sessions::secrets::contains_secret_shape;
use regex::Regex;
use serde_json::json;

use crate::evidence::not_evidence;
use crate::util::digest;

const MAX_BRIEF_CHARS: usize = 12_000;

/// The task, and a digest of everything that was looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    pub text: String,
    pub digest: String,
}

/// The parts of the template a tool files an item with.
const PARTS: [(&str, &str); 5] = [
    ("why", r"why"),
    ("where", r"where"),
    ("evidence", r"evidence"),
    ("how to verify", r"(?:how to )?verify|verification"),
    ("out of scope", r"out of scope|not in scope"),
];

fn re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// A line that begins a part: its name, then a colon, a dash or nothing.
static HEADS: LazyLock<Vec<(&str, Option<Regex>)>> = LazyLock::new(|| {
    PARTS
        .iter()
        .map(|(name, words)| {
            let line =
                format!(r"(?i)^\s*(?:#+\s*|[-*]\s+)?\**(?:{words})\**\s*(?::\**|$|\u{{2014}}|\()");
            (*name, re(&line))
        })
        .collect()
});
static FILE_LINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"[A-Za-z0-9_./\-]*[A-Za-z0-9_\-](?:\.[A-Za-z0-9]+)?:[0-9]+"));
static BRIEF_LINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"(?im)^\s*(?:[-*]\s+)?\**brief\**\s*:\**\s*`?([^\s`]+)`?\s*$"));
static ENTRY: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"^\s*(?:[0-9]+[.)]|[-*]\s+\[[ xX~-]\])\s+"));

fn is(re: &Option<Regex>, text: &str) -> bool {
    re.as_ref().is_some_and(|re| re.is_match(text))
}

/// The body cut at the template's headings. The first piece has no name.
fn parts(body: &str) -> Vec<(&'static str, String)> {
    let mut out = vec![("", String::new())];
    for line in body.split('\n').filter(|l| !l.starts_with('>')) {
        if let Some((name, _)) = HEADS.iter().find(|(_, re)| is(re, line)) {
            out.push((name, String::new()));
        }
        if let Some((_, text)) = out.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    out
}

/// Something is said in this part, beside its heading.
fn says(text: &str) -> bool {
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default();
    let after = first.split_once([':', '\u{2014}']).map_or("", |(_, t)| t);
    let word = |t: &str| t.chars().any(char::is_alphanumeric);
    word(after) || lines.any(word)
}

/// The first word of a text that names a path only the user may let a tab
/// write to.
fn boundary(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || "`'\"()[]{}<>,;|".contains(c))
        .map(|w| {
            w.trim_matches(|c: char| ":!?*".contains(c))
                .trim_end_matches('.')
        })
        .map(|w| w.split(':').next().unwrap_or_default())
        .filter(|w| w.contains(['/', '.']) || w.eq_ignore_ascii_case("dockerfile"))
        .find_map(|w| {
            let label = matching_boundary(w.trim_start_matches("./"))?;
            Some(format!("{w} ({label})"))
        })
}

/// The path an item names that stays with the user.
pub fn names_boundary(item: &BacklogItem) -> Option<String> {
    boundary(&format!("{}\n{}", item.title, item.body))
}

/// The file an item names as its brief: committed in the main checkout, so no
/// tab wrote it a moment ago.
fn brief_file(work_dir: &str, name: &str) -> Result<String, String> {
    let file = Path::new(work_dir).join(name);
    if let Some(why) = not_evidence(work_dir, &file, None) {
        return Err(format!("its brief {name} cannot be used: {why}"));
    }
    let text = fsx::read_text(&file).map_err(|_| format!("its brief {name} cannot be read"))?;
    let long = js::len(&text);
    if long > MAX_BRIEF_CHARS {
        return Err(format!(
            "its brief {name} is {long} characters long; one tab's work fits in {MAX_BRIEF_CHARS}"
        ));
    }
    if js::trim(&text).is_empty() {
        return Err(format!("its brief {name} is empty"));
    }
    Ok(text)
}

/// Whether this item can go to a tab as it is, or the first thing that is
/// missing.
pub fn check(work_dir: &str, item: &BacklogItem, allow_boundary: bool) -> Result<Brief, String> {
    if item.status != Status::Open {
        return Err(format!("it is {}, not open", item.status.as_str()));
    }
    if item.blocked || !item.blocked_on.is_empty() {
        let on = item.blocked_on.as_str();
        let done = backlog::get_backlog_item(Path::new(work_dir), on)
            .is_some_and(|other| other.status == Status::Done);
        if !done {
            return Err(match on {
                "" => "it is blocked".to_string(),
                on => format!("it waits on {on}"),
            });
        }
    }
    if item.release.is_empty() {
        return Err("it names no release".into());
    }
    if let Some(why) = body_limit_error(&item.body, Some(&item.id)) {
        return Err(why);
    }
    let named = BRIEF_LINE
        .as_ref()
        .and_then(|re| re.captures(&item.body))
        .map(|c| c[1].to_string());
    let file = match &named {
        Some(name) => Some(brief_file(work_dir, name)?),
        None => None,
    };
    let parts = parts(&item.body);
    if file.is_none() {
        let of = |name: &str| parts.iter().find(|(n, t)| *n == name && says(t));
        if let Some((missing, _)) = PARTS.iter().find(|(name, _)| of(name).is_none()) {
            return Err(format!(
                "it has no brief: the part \"{missing}\" is missing (why, where, evidence, how to verify, out of scope)"
            ));
        }
        if !of("where").is_some_and(|(_, text)| is(&FILE_LINE, text)) {
            return Err("its brief names no place as file:line".into());
        }
    }
    let changes = parts
        .iter()
        .filter(|(name, _)| matches!(*name, "" | "why"))
        .flat_map(|(_, text)| text.split('\n'))
        .filter(|line| is(&ENTRY, line))
        .count();
    if changes > 1 {
        return Err(format!(
            "it is a list of {changes} changes, not one tab's work \u{2014} file them one by one"
        ));
    }
    let text = match &file {
        Some(file) => format!("{}\n\n{file}", item.body),
        None => item.body.clone(),
    };
    let whole = format!("{}\n{text}", item.title);
    if contains_secret_shape(&whole) {
        return Err("it carries a secret-shaped string".into());
    }
    if !allow_boundary && let Some(path) = boundary(&whole) {
        return Err(format!("it names {path}, which stays with the user"));
    }
    let looked_at = json!([
        item.id,
        item.title,
        item.severity.as_str(),
        item.kind,
        item.release,
        item.blocked,
        item.blocked_on,
        text,
    ]);
    Ok(Brief {
        text,
        digest: digest(&looked_at.to_string()),
    })
}
