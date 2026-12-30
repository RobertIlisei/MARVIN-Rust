//! ADR-0156 rule 2: one line of a rule in the project's own instructions. This
//! only says what the file would look like. The app shows it, and the user's
//! click saves it through the editor's write route.

use std::fs;
use std::path::Path;

use marvin_base::{fsx, js};
use serde_json::{Value, json};

const FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
const START: &str = "<!-- marvin:practice:start -->";
const END: &str = "<!-- marvin:practice:end -->";
const HEADING: &str = "## Working rules";
const LINE_MAX: usize = 600;
const FILE_MAX: u64 = 1024 * 1024;

struct File {
    text: String,
    mtime: Option<f64>,
}

/// The file inside the project; none is an empty one.
fn read(dir: &Path, name: &str) -> Result<File, String> {
    let path = dir.join(name);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(File {
            text: String::new(),
            mtime: None,
        });
    }
    if marvin_files::links::leaves_project(dir, &path) {
        return Err(format!("{name} leads out of the project"));
    }
    let meta = fs::metadata(&path).map_err(|e| format!("{name} cannot be read: {e}"))?;
    if !meta.is_file() || meta.len() > FILE_MAX {
        return Err(format!("{name} is no file, or larger than one megabyte"));
    }
    let bytes = fs::read(&path).map_err(|e| format!("{name} cannot be read: {e}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{name} is not UTF-8 text"))?;
    Ok(File {
        text,
        mtime: Some(fsx::mtime_ms(&meta)),
    })
}

/// A rule's text as one line that cannot end the section early.
fn one_line(text: &str) -> Result<String, String> {
    let flat = text.replace("<!--", " ").replace("-->", " ");
    let flat = js::trim(&js::collapse_ws(&flat)).to_string();
    let line = flat
        .strip_prefix("practice rule: ")
        .unwrap_or(&flat)
        .to_string();
    if line.is_empty() {
        return Err("write the rule as a sentence".into());
    }
    if js::len(&line) > LINE_MAX {
        return Err(format!(
            "too long for a line in the project (at most {LINE_MAX} characters)"
        ));
    }
    Ok(line)
}

/// What makes two lines the same.
fn key(line: &str) -> String {
    let line = js::trim(line);
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line);
    js::trim(&js::collapse_ws(line))
        .trim_end_matches('.')
        .to_lowercase()
}

/// Where the section's markers stand, in lines.
fn section(lines: &[&str]) -> Option<(usize, usize)> {
    let from = lines.iter().position(|l| js::trim(l) == START)?;
    let to = lines
        .iter()
        .skip(from)
        .position(|l| js::trim(l) == END)
        .map(|n| from + n)?;
    Some((from, to))
}

fn is_there(text: &str, line: &str) -> bool {
    let key_of_line = key(line);
    text.lines().any(|l| key(l) == key_of_line)
}

fn with_line(text: &str, line: &str) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    let item = format!("- {line}");
    if let Some((_, to)) = section(&lines) {
        lines.insert(to, &item);
    } else {
        if lines.last().is_some_and(|l| !js::trim(l).is_empty()) {
            lines.push("");
        }
        lines.extend([START, HEADING, "", &item, END]);
    }
    lines.join(eol) + eol
}

/// Only a line of our own section is taken out; the last one takes the section
/// with it.
fn without_line(text: &str, line: &str) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().collect();
    let Some((from, to)) = section(&lines) else {
        return text.to_string();
    };
    let gone = key(line);
    let at = (from..to).find(|i| lines.get(*i).is_some_and(|l| key(l) == gone));
    let Some(at) = at else {
        return text.to_string();
    };
    lines.remove(at);
    let to = to - 1;
    let empty = lines
        .iter()
        .take(to)
        .skip(from + 1)
        .all(|l| js::trim(l).is_empty() || js::trim(l) == HEADING);
    if empty {
        let before = lines
            .iter()
            .take(from)
            .rposition(|l| !js::trim(l).is_empty())
            .map_or(0, |i| i + 1);
        lines.drain(before..=to);
    }
    if lines.is_empty() {
        return String::new();
    }
    lines.join(eol) + eol
}

/// The file that already has our section, else the one that is there.
fn pick(dir: &Path) -> &'static str {
    let marked = |name: &&str| read(dir, name).is_ok_and(|f| f.text.contains(START));
    FILES
        .into_iter()
        .find(|n| marked(n))
        .or_else(|| FILES.into_iter().find(|n| dir.join(n).is_file()))
        .unwrap_or(FILES[0])
}

/// The file as it is and as it would be. `Err` says why there is none.
pub fn preview(dir: &Path, text: &str, file: Option<&str>, remove: bool) -> Result<Value, String> {
    let line = one_line(text)?;
    let name = match file {
        None => pick(dir),
        Some(asked) => FILES
            .into_iter()
            .find(|n| *n == asked)
            .ok_or("choose AGENTS.md or CLAUDE.md")?,
    };
    let now = read(dir, name)?;
    let already = is_there(&now.text, &line);
    let after = match (remove, already) {
        (true, _) => without_line(&now.text, &line),
        (false, true) => now.text.clone(),
        (false, false) => with_line(&now.text, &line),
    };
    Ok(json!({
        "file": name,
        "path": dir.join(name).to_string_lossy(),
        "exists": now.mtime.is_some(),
        "mtime": now.mtime,
        "line": line,
        "already": already,
        "before": now.text,
        "after": after,
    }))
}

/// The file whose section holds the line of a rule.
pub fn holds(dir: &Path, text: &str) -> Option<&'static str> {
    let line = one_line(text).ok()?;
    let wanted = key(&line);
    FILES.into_iter().find(|name| {
        read(dir, name).is_ok_and(|f| {
            let lines: Vec<&str> = f.text.lines().collect();
            section(&lines).is_some_and(|(from, to)| {
                (from..to).any(|i| lines.get(i).is_some_and(|l| key(l) == wanted))
            })
        })
    })
}
