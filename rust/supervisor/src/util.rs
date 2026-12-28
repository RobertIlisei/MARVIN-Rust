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

/// `${value}` for what a JSON field can hold.
pub(crate) fn show(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
        Value::Null => "null".into(),
        other => json::stringify(other),
    }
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

/// Whole or not at all, and never readable by others.
pub(crate) fn write_private(
    path: &Path,
    value: &Value,
    readable: fn(&Value) -> bool,
) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let text = format!("{}\n", json::stringify_pretty(value));
    marvin_base::fsx::keep_unreadable(path, readable);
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
    fsx::read_text(path)
        .unwrap_or_default()
        .split('\n')
        .filter(|l| !js::trim(l).is_empty())
        .filter_map(json::parse)
        .collect()
}

/// `value[key]` as text, empty for anything else.
pub(crate) fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The first `units` UTF-16 units with `…` when the text is longer.
pub(crate) fn ellipsis(text: &str, units: usize) -> String {
    if js::len(text) > units {
        format!("{}…", js::slice_to(text, units - 1))
    } else {
        text.to_string()
    }
}
