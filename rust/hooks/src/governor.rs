//! Caps what a Bash result costs before the model reads it
//! (`output-governor.ts`). The full output goes to a file.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use marvin_base::{js, paths::is_safe_id};
use serde_json::{Value, json};

use crate::state::Effect;
use crate::texts;
use crate::util::fill;

const MAX_UNITS: usize = 6000;
const HEAD_UNITS: usize = 2500;
const TAIL_UNITS: usize = 2500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Governed {
    pub text: String,
    pub elided: bool,
    pub elided_chars: usize,
    pub elided_lines: usize,
}

/// The head and the tail of a long output. Lengths are in UTF-16 units.
pub fn govern_text(text: &str, saved_to: Option<&str>) -> Governed {
    if js::len(text) <= MAX_UNITS {
        return Governed {
            text: text.to_string(),
            elided: false,
            elided_chars: 0,
            elided_lines: 0,
        };
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let newline = u16::from(b'\n');
    let head_end = units
        .get(..=HEAD_UNITS)
        .and_then(|head| head.iter().rposition(|u| *u == newline))
        .filter(|i| *i > 0)
        .unwrap_or(HEAD_UNITS);
    let tail_from = units.len() - TAIL_UNITS;
    let tail_start = units
        .iter()
        .skip(tail_from)
        .position(|u| *u == newline)
        .map(|i| i + tail_from)
        .filter(|i| *i > head_end)
        .unwrap_or(tail_from)
        + 1;
    let part =
        |from: usize, to: usize| String::from_utf16_lossy(units.get(from..to).unwrap_or_default());
    let middle = units.get(head_end..tail_start).unwrap_or_default();
    let lines = middle.iter().filter(|u| **u == newline).count();
    let place = match saved_to {
        Some(path) => fill(texts::GOV_SAVED, &[path]),
        None => texts::GOV_UNSAVED.to_string(),
    };
    let marker = fill(
        texts::GOV_MARKER,
        &[&lines.to_string(), &middle.len().to_string(), &place],
    );
    Governed {
        text: format!(
            "{}{marker}{}",
            part(0, head_end),
            part(tail_start, units.len())
        ),
        elided: true,
        elided_chars: middle.len(),
        elided_lines: lines,
    }
}

fn save(data_dir: &Path, session: &str, id: &str, stdout: &str, stderr: &str) -> Option<String> {
    // Neither id may name a place outside the folder.
    if !is_safe_id(session) || !is_safe_id(id) {
        return None;
    }
    let dir = data_dir.join("tool-output").join(session);
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{id}.txt"));
    let body = if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("=== stdout ===\n{stdout}\n\n=== stderr ===\n{stderr}\n")
    };
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .ok()?
        .write_all(body.as_bytes())
        .ok()?;
    path.to_str().map(str::to_string)
}

/// The `PostToolUse` output that replaces a long Bash result.
pub(crate) fn govern(
    data_dir: &Path,
    session: &str,
    turn_id: &str,
    event: &Value,
    effects: &mut Vec<Effect>,
) -> Option<Value> {
    if event.get("tool_name").and_then(Value::as_str) != Some("Bash") {
        return None;
    }
    let response = event.get("tool_response").filter(|r| r.is_object())?;
    let text = |key| {
        response
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let (stdout, stderr) = (text("stdout"), text("stderr"));
    if js::len(stdout) <= MAX_UNITS && js::len(stderr) <= MAX_UNITS {
        return None;
    }
    let id = event.get("tool_use_id").and_then(Value::as_str);
    let id = id.map_or_else(random_id, str::to_string);
    let saved = save(data_dir, session, &id, stdout, stderr);
    let out = govern_text(stdout, saved.as_deref());
    let err = govern_text(stderr, saved.as_deref());
    effects.push(Effect::Telemetry(
        json!({"kind": "output.governed", "turnId": turn_id,
        "toolUseId": id, "stdoutChars": js::len(stdout), "stderrChars": js::len(stderr),
        "elidedChars": out.elided_chars + err.elided_chars, "savedTo": saved}),
    ));
    let mut replaced = response.clone();
    let map = replaced.as_object_mut()?;
    map.insert("stdout".into(), out.text.into());
    map.insert("stderr".into(), err.text.into());
    Some(
        json!({"hookSpecificOutput": {"hookEventName": "PostToolUse",
        "updatedToolOutput": replaced}}),
    )
}

/// A name for a result the event gave no id.
fn random_id() -> String {
    use std::hash::{BuildHasher as _, RandomState};
    let part = || RandomState::new().hash_one(0u8);
    format!("{:016x}{:016x}", part(), part())
}
