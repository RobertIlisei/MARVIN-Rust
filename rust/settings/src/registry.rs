//! `plugin-registry.ts`: `installed_plugins.json`, which the Claude Code
//! `/plugin` UI writes too. A file that cannot be read is never written over.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use marvin_base::{fsx, json};
use serde_json::{Map, Value, json};

use crate::{Ctx, Stored, njoin, parse_stored, safety, show};

pub fn path(ctx: &Ctx) -> std::path::PathBuf {
    njoin(ctx.home, &[".claude", "plugins", "installed_plugins.json"])
}

/// The file's object, or why it cannot be used. No file is an empty registry.
pub fn read(ctx: &Ctx) -> Result<Value, String> {
    let path = path(ctx);
    let empty = || json!({ "version": 2, "plugins": {} });
    let problem = || {
        format!(
            "{} can't be read, so MARVIN left it unchanged. Repair or remove the file, then try again.",
            show(&path)
        )
    };
    let text = match fsx::read_text(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(empty()),
        Err(_) => return Err(problem()),
    };
    match parse_stored(&text) {
        Stored::Read(Value::Object(file)) if file.get("plugins").is_none_or(Value::is_object) => {
            Ok(Value::Object(file))
        }
        Stored::Unholdable => Err(format!("{}: {}", show(&path), crate::UNHOLDABLE)),
        _ => Err(problem()),
    }
}

/// How often a change starts again because another program wrote in between.
const TRIES: usize = 20;

/// Change the registry as another program may be doing at the same time. The
/// file is read again right before the rename and right after it; whenever it
/// is not what this change was made from, the change is made again from what
/// is there. `edit` answers nothing when there is nothing left to do.
pub fn change(
    ctx: &Ctx,
    mut edit: impl FnMut(&Value) -> Result<Option<Value>, String>,
) -> Result<(), String> {
    change_between(ctx, &mut edit, &mut || ())
}

/// `between` runs after a change was made and before it is written: a test
/// lets the other program write there.
#[doc(hidden)]
pub fn change_between(
    ctx: &Ctx,
    edit: &mut dyn FnMut(&Value) -> Result<Option<Value>, String>,
    between: &mut dyn FnMut(),
) -> Result<(), String> {
    let path = path(ctx);
    for _ in 0..TRIES {
        let seen = fs::read(&path).ok();
        let file = read(ctx)?;
        let Some(next) = edit(&file)? else {
            return Ok(());
        };
        between();
        if fs::read(&path).ok() != seen {
            continue;
        }
        write_json_atomic(&path, &next)
            .map_err(|_| format!("{} can't be written; nothing was changed.", show(&path)))?;
        if read(ctx).is_ok_and(|now| now == next) {
            return Ok(());
        }
    }
    Err(format!(
        "{} is being changed by another program; try again.",
        show(&path)
    ))
}

/// `file.plugins`, empty when the file cannot be used.
pub fn plugins(ctx: &Ctx) -> Map<String, Value> {
    read(ctx)
        .ok()
        .and_then(|file| file.get("plugins").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// The entries of one key that are entries.
pub fn entries_of(value: Option<&Value>) -> Vec<&Value> {
    value
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|e| e.is_object()).collect())
        .unwrap_or_default()
}

/// Replace a JSON file by one rename, through a link if it is one.
pub fn write_json_atomic(target: &Path, value: &Value) -> io::Result<()> {
    let target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let mode = fs::metadata(&target)
        .ok()
        .map(|m| m.permissions().mode() & 0o777);
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = target.clone().into_os_string();
    tmp.push(format!(".{}.tmp", safety::unique()));
    let tmp = std::path::PathBuf::from(tmp);
    let text = format!("{}\n", json::stringify_pretty(value));
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode.unwrap_or(0o666))
        .open(&tmp)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, &target));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}
