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

static FIRST: LazyLock<Regex> = LazyLock::new(|| re(r"(?i-u)\bfirst\b"));

/// The names in backticks, each with whether the note right after it says
/// `first`.
fn named(fragment: &str, out: &mut Vec<(String, bool)>) {
    static PIECE: LazyLock<Regex> = LazyLock::new(|| re(r"`([^`\n]+)`|\(([^)]*)\)"));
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

/// The names without backticks, as they are written, each with whether the note
/// after it says `first`.
fn bare(fragment: &str) -> Vec<(String, bool)> {
    const MARK: char = '\u{1}';
    static NOTES: LazyLock<Regex> = LazyLock::new(|| re(r"\([^)]*\)"));
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`\n]*`"));
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i-u)[,;]|\band\b"));
    let without = NOTES.replace_all(fragment, |note: &regex::Captures<'_>| {
        let first = note.get(0).is_some_and(|n| FIRST.is_match(n.as_str()));
        if first { MARK } else { ' ' }.to_string()
    });
    let without = QUOTED.replace_all(&without, " ");
    SPLIT
        .split(&without)
        .filter_map(|piece| {
            // A note before the full stop left its space.
            let raw = js::trim(js::trim(piece).trim_end_matches(['.', ':']));
            let name = js::trim(raw.trim_end_matches(MARK));
            is_skill_name(name).then(|| (name.to_string(), raw.ends_with(MARK)))
        })
        .collect()
}

// A line that ends in `\r` is no label.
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

/// A list whose line ends with a comma goes on in the next one: both as one.
fn on_one_line(message: &str) -> String {
    let labelled = |line: &str| LABEL.is_match(line) || FIRST_LABEL.is_match(line);
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in message.split('\n') {
        let label = labelled(line);
        match out.last_mut() {
            Some(list) if open && !label => {
                list.push(' ');
                list.push_str(js::trim(line));
            }
            _ => {
                open = label;
                out.push(line.to_string());
            }
        }
        open = open && js::trim(line).ends_with(',');
    }
    out.join("\n")
}

/// A `Skills:` line, a bold label, or a `## Skills` list. Names must be in
/// backticks, but for the bare ones of a `Skills first:` line.
pub fn parse(message: &str) -> Option<SkillsBrief> {
    parse_with(&on_one_line(message), &[])
}

/// Of the names on the `Skills:` lines without backticks: those that are
/// installed, and what is left of each line that says something else.
fn unquoted(message: &str, installed: impl Fn(&str) -> bool) -> (Vec<(String, bool)>, Vec<Unread>) {
    static NOTHING: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i-u)^(?:none|no|n/a|-|\u{2013}|\u{2014})?\.?$"));
    let (mut counted, mut unread) = (Vec::new(), Vec::new());
    for line in message.split('\n') {
        let Some(line) = LABEL.captures(line).and_then(|c| c.get(1)) else {
            continue;
        };
        let line = js::trim(line.as_str());
        if NOTHING.is_match(line) {
            continue;
        }
        let mut quoted = Vec::new();
        named(line, &mut quoted);
        let (known, other): (Vec<_>, Vec<_>) =
            bare(line).into_iter().partition(|(n, _)| installed(n));
        if !other.is_empty() {
            unread.push(Unread::Names(other.into_iter().map(|(n, _)| n).collect()));
        } else if known.is_empty() && quoted.is_empty() {
            unread.push(Unread::Line(js::slice_to(line, 200).to_string()));
        }
        counted.extend(known);
    }
    (counted, unread)
}

enum Unread {
    Names(Vec<String>),
    Line(String),
}

fn parse_with(message: &str, unquoted: &[(String, bool)]) -> Option<SkillsBrief> {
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
            bare_first.extend(bare(&line).iter().map(|(n, _)| normalise_skill_name(n)));
            continue;
        }
        if let Some(line) = rest(&LABEL, line) {
            named(&line, &mut found);
        }
    }
    found.extend(
        unquoted
            .iter()
            .map(|(n, first)| (normalise_skill_name(n), *first)),
    );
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

/// What a session's first message says about its work.
#[derive(Default)]
pub struct FirstMessage {
    /// The `skills` record; nothing without a list.
    pub skills: Option<Value>,
    /// What looks like a list of skills or steps and was not read as one, for
    /// the session's record.
    pub unread: Option<Value>,
    /// The same, for the model.
    pub note: Option<String>,
}

/// Nothing is read from a message no one wrote. `with_skills` and `with_steps`
/// say which of the rules about them work.
pub fn first_message(
    message: &str,
    work_dir: &Path,
    at: &str,
    (with_skills, with_steps): (bool, bool),
    installed: impl Fn(&str) -> bool,
) -> FirstMessage {
    static MACHINE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"^\[(scheduled wakeup|queued |[0-9]+ messages queued|Message from the MARVIN supervisor)",
        )
    });
    let mut out = FirstMessage::default();
    if MACHINE.is_match(message) {
        return out;
    }
    let (mut unread, mut notes) = (serde_json::Map::new(), Vec::new());
    if with_skills {
        let message = &on_one_line(message);
        let (counted, left) = unquoted(message, installed);
        out.skills = parse_with(message, &counted).map(|brief| {
            let project = read_project_first(work_dir);
            let first: Vec<&String> = brief
                .required
                .iter()
                .filter(|n| brief.first.contains(n) || project.contains(n))
                .collect();
            json!({"required": brief.required, "first": first, "seededAt": at})
        });
        let mut lines = Vec::new();
        for left in left {
            match left {
                Unread::Names(names) => {
                    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
                    notes.push(format!(
                        "On the brief's `Skills:` line these are no names of installed skills \
                         and were not counted: {}.",
                        quoted.join(", ")
                    ));
                    lines.push(names.join(", "));
                }
                Unread::Line(line) => {
                    notes.push(format!(
                        "The brief's `Skills:` line names no skill that could be read: \"{line}\"."
                    ));
                    lines.push(line);
                }
            }
        }
        if !lines.is_empty() {
            notes.push("If the user meant a skill, say so once in your answer.".into());
            unread.insert("skills".into(), lines.join("; ").into());
        }
    }
    let steps = if with_steps {
        marvin_notes::plans::seed::unread_steps(message)
    } else {
        0
    };
    if steps > 0 {
        notes.push(format!(
            "The brief lists {steps} steps as `[1]`, `[2]` and so on. No plan was made from them: \
             that takes a numbered list (`1.`) or a list under a heading such as Steps. Keep them \
             in `TodoWrite` yourself."
        ));
        unread.insert("steps".into(), steps.into());
    }
    if !notes.is_empty() {
        out.unread = Some(unread.into());
        out.note = Some(notes.join(" "));
    }
    out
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
    let list = |names: &[String]| {
        let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        quoted.join(", ")
    };
    // Their rules let the work by; the user learns it from the answer.
    let absent = (!gone.is_empty()).then(|| {
        format!(
            "Skills this brief named that are not installed: {}. Say so in your final message.",
            list(&gone)
        )
    });
    if missing.is_empty() {
        return absent;
    }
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
    let owed = format!(
        "Skills this brief named and not yet used: {}.{now}",
        list(&missing)
    );
    Some(match absent {
        Some(absent) => format!("{owed} {absent}"),
        None => owed,
    })
}
