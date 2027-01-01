//! Small things the modules share.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use marvin_base::{fsx, js, json};
use serde_json::Value;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn warn(message: &str) {
    eprintln!("{message}");
}

/// The engine's own sentences say "the user", because the supervisor reads
/// them; on a page or a card they speak to the user. Only these wordings, so
/// that nobody else's words change.
pub(crate) fn to_you(text: &str) -> String {
    const WORDS: [(&str, &str); 16] = [
        (
            "the user wrote to you during this wake \u{2014} the act waits for their decision",
            "you wrote while the supervisor was working \u{2014} the act waits for your decision",
        ),
        ("no tab of the user's shows", "no tab of yours shows"),
        ("without spine progress", "without progress in the plan"),
        (
            "could leave a half-applied edit (ADR-0069)",
            "could leave a half-applied edit",
        ),
        ("the user's act", "your act"),
        ("is the user's to ", "is yours to "),
        ("is the user's \u{2014} ", "is yours \u{2014} "),
        ("is theirs to give", "is yours to give"),
        ("the user's brief", "your brief"),
        ("the user decides", "you decide"),
        ("the user posts it", "you post it"),
        ("one the user started", "one you started"),
        ("only the user stops it", "only you stop it"),
        ("no user turn has run", "no turn of yours has run"),
        ("the user approved it", "you approved it"),
        ("when they approve it again", "when you approve it again"),
    ];
    if let Some(words) = crate::policy::card_words(text) {
        return words;
    }
    let said = |text: String, (from, to): (&str, &str)| text.replace(from, to);
    WORDS.into_iter().fold(text.to_string(), said)
}

/// A time as the user reads it, on this Mac's clock.
pub(crate) fn clock(ms: i64) -> String {
    let local = js::iso(marvin_base::tz::local_of_utc(ms));
    js::slice_to(&local, 16).replace('T', " ")
}

/// `${value}` for what a JSON field can hold.
pub(crate) fn show(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
        Value::Null => "null".into(),
        other => json::stringify(other),
    }
}

/// `at` is of this day, or of a later one: a clock that was set back begins no
/// new day, or each change of it would give the day's limits anew.
pub(crate) fn since_today(at: &str, today: &str) -> bool {
    js::date_parse(at).is_some() && at.get(..10) >= today.get(..10)
}

/// A number as `JSON.stringify` writes it: no `.0` on a whole one.
pub(crate) fn number(n: f64) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    if n.fract() == 0.0 && n.abs() < 9e15 {
        return Value::from(n as i64);
    }
    Value::from(n)
}

/// `path.resolve` of an absolute base and a relative path, without the disk.
pub(crate) fn normalise(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for part in path.components() {
        match part {
            std::path::Component::Normal(p) => out.push(p),
            std::path::Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// `rel` under `root`, if it stays there by its spelling.
pub(crate) fn inside(root: &str, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || Path::new(rel).is_absolute() {
        return None;
    }
    let root = normalise(Path::new(root));
    let abs = normalise(&root.join(rel));
    abs.starts_with(&root).then_some(abs)
}

pub(crate) fn private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| fsx::node_error(&e, "mkdir", dir))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

/// One line, on the disk before this returns.
pub(crate) fn append_line(path: &Path, value: &Value) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| fsx::node_error(&e, "open", path))?;
    file.write_all(format!("{}\n", json::stringify(value)).as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| fsx::node_error(&e, "write", path))
}

/// Whole or not at all, and never readable by others. A file that is there and
/// cannot be read is not written over.
pub(crate) fn write_private(
    path: &Path,
    value: &Value,
    readable: fn(&Value) -> bool,
) -> Result<(), String> {
    fsx::keep_unreadable(path, readable)?;
    replace_private(path, value)
}

/// The same, whatever is there.
pub(crate) fn replace_private(path: &Path, value: &Value) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let text = format!("{}\n", json::stringify_pretty(value));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            fsx::node_error(&e, "open", path)
        })
}

/// The lines of an append-only file that parse; a torn one is skipped.
pub(crate) fn read_lines(path: &Path) -> Vec<Value> {
    lines_of(&fsx::read_text(path).unwrap_or_default())
}

pub(crate) fn lines_of(text: &str) -> Vec<Value> {
    text.split('\n')
        .filter(|l| !js::trim(l).is_empty())
        .filter_map(json::parse)
        .collect()
}

/// `value[key]` as text, empty for anything else.
pub(crate) fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Each trigger of a wake once, in the order they came.
pub(crate) fn triggers<'a>(all: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out = Vec::new();
    for trigger in all {
        if !out.contains(&trigger) {
            out.push(trigger);
        }
    }
    out
}

/// The first `units` UTF-16 units with `…` when the text is longer.
pub(crate) fn ellipsis(text: &str, units: usize) -> String {
    if js::len(text) > units {
        format!("{}…", js::slice_to(text, units - 1))
    } else {
        text.to_string()
    }
}

/// Why a text is refused for its length: never cut, and both numbers said.
pub(crate) fn too_long(what: &str, text: &str, most: usize) -> Option<String> {
    let long = js::len(text);
    (long > most).then(|| format!("{what} is {long} characters long; the limit is {most}"))
}

/// The SHA-256 of a text the user approved, or of what was looked at.
pub(crate) fn digest(text: &str) -> String {
    sha256(text.as_bytes())
}

pub(crate) fn sha256(content: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(content);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::to_you;

    #[test]
    fn a_reason_speaks_to_the_user_without_codes() {
        for (reason, said) in [
            (
                "the notice names a human-only act (\"merge\", heuristic) and would reach every tab — the user posts it",
                "The notice names something that only you decide (\"merge\") and would reach every tab — you post it",
            ),
            (
                "the tab hit the chain cap; restarting it needs delegation \"answer-confirms\", this tab is at \"observe\" — the user decides",
                "The tab hit the chain cap, and you did not let the supervisor restart it — you decide",
            ),
            (
                "only weak grounds — file:README.md (the tab may have written it)",
                "What the supervisor cites does not settle this — file:README.md (the tab may have written it)",
            ),
            (
                "the running turn has started writing; cancelling it could leave a half-applied edit (ADR-0069)",
                "the running turn has started writing; cancelling it could leave a half-applied edit",
            ),
            (
                "the user wrote to you during this wake — the act waits for their decision",
                "you wrote while the supervisor was working — the act waits for your decision",
            ),
        ] {
            assert_eq!(to_you(reason), said);
        }
    }

    #[test]
    fn the_projects_own_words_stay() {
        for text in [
            "ADR-0012 §4 of the project names Postgres",
            "a shared-tree layout is what the brief asks for",
        ] {
            assert_eq!(to_you(text), text);
        }
    }
}
