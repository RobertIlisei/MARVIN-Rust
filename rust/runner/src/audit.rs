//! `auto-audit.ts`: one line per allowed Edit, Write or Bash call. It never
//! fails the call.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use marvin_base::js;
use serde_json::{Value, json};

const ROTATE_AT_BYTES: u64 = 5 * 1024 * 1024;
const KEEP_ARCHIVES: usize = 4;

/// `String(x ?? "")`.
fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(value) => string(value),
    }
}

/// `String(value)`.
fn string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
        other => marvin_base::json::stringify(other),
    }
}

fn rotate(dir: &Path, active: &Path) {
    if fs::metadata(active).is_ok_and(|m| m.len() < ROTATE_AT_BYTES) || !active.exists() {
        return;
    }
    let stamp = js::now_iso().replace([':', '.'], "-");
    if fs::rename(active, dir.join(format!("auto-audit.{stamp}.jsonl"))).is_err() {
        return;
    }
    let mut archives: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            n.starts_with("auto-audit.") && n.ends_with(".jsonl") && n != "auto-audit.jsonl"
        })
        .collect();
    archives.sort();
    let overflow = archives.len().saturating_sub(KEEP_ARCHIVES);
    for name in archives.iter().take(overflow) {
        let _ = fs::remove_file(dir.join(name));
    }
}

pub fn append(
    work_dir: &Path,
    tool: &str,
    reason: &str,
    input: &Value,
    turn_id: &str,
    tool_use_id: &str,
) {
    let descriptor = match tool {
        "Bash" => text(input.get("command")),
        "Edit" | "Write" => text(
            input
                .get("file_path")
                .filter(|v| !v.is_null())
                .or_else(|| input.get("path")),
        ),
        _ => return,
    };
    let dir = work_dir.join(".marvin");
    if !dir.exists() {
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let active = dir.join("auto-audit.jsonl");
    rotate(&dir, &active);
    let entry = json!({
        "at": js::now_iso(),
        "tool": tool,
        "reason": reason,
        "descriptor": js::slice_to(&descriptor, 200),
        "turnId": turn_id,
        "toolUseId": tool_use_id,
    });
    let _ = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&active)
        .and_then(|mut file| {
            file.write_all(format!("{entry}\n").as_bytes())?;
            file.sync_all()
        });
}
