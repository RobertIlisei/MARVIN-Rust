//! The skills a brief names (`skill-brief.ts`, ADR-0138): read from the first
//! message, recorded on the session, reminded while they have not run.

use std::path::Path;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_settings::Ctx;
use marvin_settings::brief::{
    is_skill_name, normalise_skill_name, read_project_first, unavailable,
};
use regex::Regex;
use serde_json::{Value, json};

const SKILLS_MAX: usize = 20;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SkillsBrief {
    pub required: Vec<String>,
    pub first: Vec<String>,
}

#[allow(clippy::unwrap_used)] // Constant patterns, each used by a test.
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

/// The names in backticks, each with whether the note right after it says
/// `first`.
fn named(fragment: &str, out: &mut Vec<(String, bool)>) {
    static PIECE: LazyLock<Regex> = LazyLock::new(|| re(r"`([^`\n]+)`|\(([^)]*)\)"));
    static FIRST: LazyLock<Regex> = LazyLock::new(|| re(r"(?i-u)\bfirst\b"));
    let start = out.len();
    let mut last_end: Option<usize> = None;
    for found in PIECE.captures_iter(fragment) {
        let Some(whole) = found.get(0) else { continue };
        if let Some(name) = found.get(1) {
            let raw = js::trim(name.as_str());
            if !is_skill_name(raw) {
                continue;
            }
            out.push((normalise_skill_name(raw), false));
            last_end = Some(whole.end());
            continue;
        }
        let note = found.get(2).map_or("", |m| m.as_str());
        if out.len() > start
            && let Some(end) = last_end
            && fragment
                .get(end..whole.start())
                .is_some_and(|gap| js::trim(gap).is_empty())
            && FIRST.is_match(note)
            && let Some(last) = out.last_mut()
        {
            last.1 = true;
        }
        last_end = None;
    }
}

/// The names without backticks on a `Skills first:` line.
fn bare(fragment: &str) -> Vec<String> {
    static NOTES: LazyLock<Regex> = LazyLock::new(|| re(r"\([^)]*\)"));
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`\n]*`"));
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i-u)[,;]|\band\b"));
    let without = NOTES.replace_all(fragment, " ");
    let without = QUOTED.replace_all(&without, " ");
    SPLIT
        .split(&without)
        .filter_map(|piece| {
            let raw = js::trim(piece).trim_end_matches(['.', ':']);
            is_skill_name(raw).then(|| normalise_skill_name(raw))
        })
        .collect()
}

/// A `Skills:` line, a bold label, or a `## Skills` list. Names must be in
/// backticks, but for the bare ones of a `Skills first:` line.
pub fn parse(message: &str) -> Option<SkillsBrief> {
    // The original's `.` and `$`: a line that ends in `\r` is no label.
    const REST: &str = r"([^\n\r\x{2028}\x{2029}]*)$";
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i-u:^\s*(?:[-*>]\s+)?(?:\*\*)?skills(?:\*\*)?\s*:(?:\*\*)?\s*){REST}"
        ))
    });
    static FIRST_LABEL: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            r"(?i-u:^\s*(?:[-*>]\s+)?(?:\*\*)?skills\s+first(?:\*\*)?\s*:(?:\*\*)?\s*){REST}"
        ))
    });
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i-u)^\s{0,3}#{1,6}\s*skills\s*:?\s*$"));
    static NEXT_HEADING: LazyLock<Regex> = LazyLock::new(|| re(r"^\s{0,3}#{1,6}\s"));
    static LIST_ITEM: LazyLock<Regex> =
        LazyLock::new(|| re(&format!(r"^\s*(?:[-*+]|[0-9]+[.)])\s+{REST}")));
    let mut found: Vec<(String, bool)> = Vec::new();
    let mut bare_first: Vec<String> = Vec::new();
    let mut in_list = false;
    let rest = |re: &Regex, line: &str| {
        re.captures(line)
            .map(|c| c.get(1).map_or("", |m| m.as_str()).to_string())
    };
    for line in message.split('\n') {
        if in_list {
            if NEXT_HEADING.is_match(line) {
                in_list = false;
            } else if let Some(item) = rest(&LIST_ITEM, line) {
                named(&item, &mut found);
                continue;
            } else if js::trim(line).is_empty() {
                continue;
            } else {
                in_list = false;
            }
        }
        if HEADING.is_match(line) {
            in_list = true;
            continue;
        }
        if let Some(line) = rest(&FIRST_LABEL, line) {
            let from = found.len();
            named(&line, &mut found);
            found.iter_mut().skip(from).for_each(|n| n.1 = true);
            bare_first.extend(bare(&line));
            continue;
        }
        if let Some(line) = rest(&LABEL, line) {
            named(&line, &mut found);
        }
    }
    let mut required: Vec<String> = Vec::new();
    for (name, _) in &found {
        if !required.contains(name) {
            required.push(name.clone());
        }
    }
    required.truncate(SKILLS_MAX);
    if required.is_empty() {
        return None;
    }
    let first = required
        .iter()
        .filter(|name| bare_first.contains(name) || found.iter().any(|(n, f)| n == *name && *f))
        .cloned()
        .collect();
    Some(SkillsBrief { required, first })
}

/// The `skills` record of a session's first message; nothing for a message no
/// one wrote, or without a list.
pub fn record(message: &str, work_dir: &Path, at: &str) -> Option<Value> {
    static MACHINE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^\[(scheduled wakeup|queued |[0-9]+ messages queued|Message from the MARVIN supervisor)",
        )
    });
    if MACHINE.is_match(message) {
        return None;
    }
    let brief = parse(message)?;
    let project = read_project_first(work_dir);
    let first: Vec<&String> = brief
        .required
        .iter()
        .filter(|n| brief.first.contains(n) || project.contains(n))
        .collect();
    Some(json!({"required": brief.required, "first": first, "seededAt": at}))
}

/// The per-turn line naming what the brief asked for and has not run.
pub fn reminder(ctx: &Ctx, meta: &Value, project_id: &str, work_dir: &Path) -> Option<String> {
    let names = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(str::to_string))
            .collect()
    };
    let run = names(&meta["skillsRun"]);
    let not_run: Vec<String> = names(&meta["skills"]["required"])
        .into_iter()
        .filter(|n| !run.contains(n))
        .collect();
    if not_run.is_empty() {
        return None;
    }
    let gone = unavailable(ctx, project_id, work_dir, &not_run);
    let missing: Vec<String> = not_run.into_iter().filter(|n| !gone.contains(n)).collect();
    if missing.is_empty() {
        return None;
    }
    let list = |names: &[String]| {
        let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        quoted.join(", ")
    };
    let first = names(&meta["skills"]["first"]);
    let start: Vec<String> = missing
        .iter()
        .filter(|n| first.contains(n))
        .cloned()
        .collect();
    let now = if start.is_empty() {
        String::new()
    } else {
        format!(" Run now, before your first change: {}.", list(&start))
    };
    Some(format!(
        "Skills this brief named and not yet used: {}.{now}",
        list(&missing)
    ))
}
