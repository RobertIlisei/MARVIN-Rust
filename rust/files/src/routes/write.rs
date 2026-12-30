//! `/api/files/write/*`. The CSRF check comes first, in the front door; the
//! tokens of the whole family live in one [`FsConfirms`].

use marvin_base::spawn::Start as _;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;

use marvin_base::{fsx, js};
use marvin_policy::fs_write_policy::{
    FsWriteClass, FsWriteDecision, FsWriteOp, FsWriteSeverity, WRITE_SIZE_MAX_BYTES,
    fs_write_policy,
};
use serde_json::{Map, Value, json};

use crate::canonicalize_op::canonicalize_op;
use crate::ctx::Ctx;
use crate::fs_sandbox::{self, CheckOk, SandboxError};
use crate::fs_write_confirm_registry::{FsConfirms, StoredOp};
use crate::multipart::{PartValue, form_data};
use crate::nodefs;
use crate::reply::{Reply, Step, stop};
use crate::routes::body_of;

const PER_FILE_MAX: usize = 10 * 1024 * 1024;
const BATCH_MAX: usize = 50 * 1024 * 1024;
const COUNT_MAX: usize = 50;

fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

fn text<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key).and_then(Value::as_str)
}

fn filled<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    text(body, key).filter(|s| !s.is_empty())
}

/// The project folder, or the refusal every write route gives.
fn project_root(ctx: &Ctx, cwd: &str) -> Step<String> {
    match fs_sandbox::check_fs_path(ctx, cwd, cwd, true, true)? {
        Ok(check) => Ok(check.absolute_path),
        Err(e) => stop(fs_sandbox::refused(400, e.error, cwd)),
    }
}

fn taken(target: &str) -> Reply {
    let reason = format!("There is a file or folder with this name already: {target}");
    Reply::json(409, &json!({"error": "exists", "reason": reason}))
}

/// A path that must pass, with the refusal's field named.
fn named(ctx: &Ctx, cwd: &str, target: &str, must_exist: bool, field: &str) -> Step<CheckOk> {
    match fs_sandbox::check_fs_path(ctx, cwd, target, must_exist, true)? {
        Ok(check) => Ok(check),
        Err(e) => {
            let error = format!("{field}: {}", e.error.code());
            let reason = fs_sandbox::describe(e.error, target);
            stop(Reply::json(400, &json!({"error": error, "reason": reason})))
        }
    }
}

/// `Number(value)`.
fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js::number(s),
        Value::Array(_) => js::number(&to_text(value)),
        Value::Object(_) => f64::NAN,
    }
}

/// `String(value)`.
fn to_text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    to_text(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// The policy on an op whose size is whatever the client said.
fn decide(op: &StoredOp, cwd: &str) -> FsWriteDecision {
    let (policy_op, size) = match op.clone() {
        StoredOp::CreateFile { path, bytes } => {
            (FsWriteOp::CreateFile { path, bytes: 0 }, Some(bytes))
        }
        StoredOp::WriteFile { path, bytes, .. } => (
            FsWriteOp::WriteFile {
                path,
                bytes: 0,
                overwrite: true,
            },
            Some(bytes),
        ),
        StoredOp::CreateDir { path } => (FsWriteOp::CreateDir { path }, None),
        StoredOp::Rename { from, to } => (FsWriteOp::Rename { from, to }, None),
        StoredOp::Move { from, to } => (FsWriteOp::Move { from, to }, None),
        StoredOp::DeleteTrash { paths } => (FsWriteOp::DeleteTrash { paths }, None),
        StoredOp::DeletePermanent { paths } => (FsWriteOp::DeletePermanent { paths }, None),
    };
    let decision = fs_write_policy(&policy_op, cwd);
    match size {
        Some(size)
            if decision.class != FsWriteClass::Deny
                && to_number(&size) > WRITE_SIZE_MAX_BYTES as f64 =>
        {
            FsWriteDecision {
                class: FsWriteClass::Deny,
                reason: format!(
                    "write exceeds {WRITE_SIZE_MAX_BYTES}-byte cap ({} bytes)",
                    to_text(&size)
                ),
                severity: None,
            }
        }
        _ => decision,
    }
}

fn severity(decision: &FsWriteDecision) -> FsWriteSeverity {
    decision.severity.unwrap_or(FsWriteSeverity::Warn)
}

/// Deny, or spend the token a `confirm` needs.
fn gate(confirms: &FsConfirms, op: &StoredOp, cwd: &str, token: Option<&str>) -> Step<()> {
    let decision = decide(op, cwd);
    match decision.class {
        FsWriteClass::Deny => stop(Reply::json(
            403,
            &json!({ "error": "policy-deny", "reason": decision.reason }),
        )),
        FsWriteClass::Auto => Ok(()),
        FsWriteClass::Confirm => match confirms.consume(token, op, cwd) {
            Ok(()) => Ok(()),
            Err(why) => stop(Reply::json(
                409,
                &json!({
                    "error": "needs-confirm",
                    "reason": decision.reason,
                    "severity": severity(&decision),
                    "tokenError": why,
                }),
            )),
        },
    }
}

pub fn confirm(ctx: &Ctx, confirms: &FsConfirms, body: &[u8]) -> Reply {
    answer(confirm_step(ctx, confirms, body))
}

fn confirm_step(ctx: &Ctx, confirms: &FsConfirms, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let Some(cwd) = filled(&body, "cwd") else {
        return Ok(Reply::error(400, "cwd required"));
    };
    let cwd = project_root(ctx, cwd)?;
    let Some(op) = body.get("op").filter(|op| text(op, "kind").is_some()) else {
        return Ok(Reply::error(400, "op required"));
    };
    let op = match canonicalize_op(ctx, op, &cwd)? {
        Ok(op) => op,
        Err(message) => return Ok(Reply::error(400, &message)),
    };
    let decision = decide(&op, &cwd);
    Ok(match decision.class {
        FsWriteClass::Deny => Reply::json(
            403,
            &json!({ "error": "policy-deny", "reason": decision.reason }),
        ),
        FsWriteClass::Auto => Reply::ok(&json!({
            "needsConfirm": false,
            "reason": decision.reason,
        })),
        FsWriteClass::Confirm => {
            let Some(minted) = confirms.mint(op, &cwd) else {
                return Ok(Reply::thrown());
            };
            Reply::ok(&json!({
                "needsConfirm": true,
                "reason": decision.reason,
                "severity": severity(&decision),
                "token": minted.token,
                "expiresIn": minted.expires_in,
            }))
        }
    })
}

/// `fs.writeFile` with the flag `w` or `wx`.
fn write_file(path: &str, data: &[u8], exclusive: bool) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).mode(0o666);
    if exclusive {
        options.create_new(true);
    } else {
        options.create(true).truncate(true);
    }
    options.open(path)?.write_all(data)
}

fn io_error(detail: String) -> Reply {
    Reply::json(500, &json!({ "error": "io-error", "detail": detail }))
}

pub fn create(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Reply {
    answer(create_step(ctx, confirms, token, body))
}

fn create_step(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let kind = text(&body, "kind").filter(|k| matches!(*k, "file" | "dir"));
    let content = text(&body, "content").unwrap_or_default();
    let overwrite = body.get("overwrite") == Some(&Value::Bool(true));
    let (Some(cwd), Some(target), Some(kind)) = (filled(&body, "cwd"), filled(&body, "path"), kind)
    else {
        return Ok(Reply::error(400, "cwd, path, kind required"));
    };
    let root = project_root(ctx, cwd)?;
    let check = match fs_sandbox::check_fs_path(ctx, &root, target, false, true)? {
        Ok(check) => check,
        Err(e) => {
            let status = match e.error {
                SandboxError::ParentNotFound => 404,
                SandboxError::IoError => 500,
                _ => 400,
            };
            return Ok(fs_sandbox::refused(status, e.error, target));
        }
    };
    let path = check.absolute_path;
    let is_file = kind == "file";
    let op = if is_file {
        StoredOp::CreateFile {
            path: path.clone(),
            bytes: content.len().into(),
        }
    } else {
        StoredOp::CreateDir { path: path.clone() }
    };
    gate(confirms, &op, &root, token)?;
    let done = if is_file {
        write_file(&path, content.as_bytes(), !overwrite).map_err(|e| (e, "open"))
    } else {
        fs::create_dir(&path).map_err(|e| (e, "mkdir"))
    };
    Ok(match done {
        Ok(()) => Reply::ok(&json!({ "ok": true, "path": path })),
        Err((e, syscall)) => match nodefs::code(&e) {
            Some("EEXIST") => taken(target),
            Some("ENOENT") => fs_sandbox::refused(404, SandboxError::ParentNotFound, target),
            _ => io_error(nodefs::thrown(&e, syscall, &[&path])),
        },
    })
}

/// The sandbox resolves the first ancestor that exists, so a dangling link on
/// the way down reads as "not there yet". Nothing is created through one.
fn has_dangling_link(root: &str, target: &str) -> bool {
    let mut cursor = root.to_string();
    for part in nodefs::relative(root, target).split('/') {
        cursor = nodefs::resolve(&cursor, part);
        let Ok(entry) = fs::symlink_metadata(&cursor) else {
            return false;
        };
        if entry.file_type().is_symlink() && nodefs::realpath(&cursor).is_err() {
            return true;
        }
    }
    false
}

/// `fs.mkdir(dir, { recursive: true })`; the path in the error is the one that
/// could not be made.
fn make_dirs(dir: &str) -> Result<(), (io::Error, String)> {
    match fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound && dir != "/" => {
            make_dirs(nodefs::dirname(dir))?;
            make_dirs(dir)
        }
        Err(_) if fs::metadata(dir).is_ok_and(|m| m.is_dir()) => Ok(()),
        Err(e) => Err((e, dir.to_string())),
    }
}

pub fn save(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Reply {
    answer(save_step(ctx, confirms, token, body))
}

fn save_step(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let content = text(&body, "content");
    let expected = body.get("expectedMtime").and_then(Value::as_f64);
    let recreate = body.get("recreate") == Some(&Value::Bool(true));
    let (Some(cwd), Some(target), Some(content)) =
        (filled(&body, "cwd"), filled(&body, "path"), content)
    else {
        return Ok(Reply::error(400, "cwd, path, content required"));
    };
    let root = project_root(ctx, cwd)?;
    let check = match fs_sandbox::check_fs_path(ctx, &root, target, !recreate, false)? {
        Ok(check) => check,
        Err(e) if e.error == SandboxError::IoError => {
            return Ok(io_error(e.detail));
        }
        Err(e) => {
            let status = if e.error == SandboxError::NotFound {
                404
            } else {
                400
            };
            return Ok(fs_sandbox::refused(status, e.error, target));
        }
    };
    let path = check.absolute_path;
    let missing = !check.exists;
    if missing && has_dangling_link(&root, &path) {
        return Ok(fs_sandbox::refused(
            400,
            SandboxError::SymlinkRejected,
            target,
        ));
    }
    let bytes = Value::from(content.len());
    let op = if missing {
        StoredOp::CreateFile {
            path: path.clone(),
            bytes,
        }
    } else {
        StoredOp::WriteFile {
            path: path.clone(),
            bytes,
            overwrite: true.into(),
        }
    };
    gate(confirms, &op, &root, token)?;

    let failed = |e: io::Error, syscall: &str, at: &str| {
        let mut body = Map::new();
        body.insert("error".into(), "io-error".into());
        if let Some(code) = nodefs::code(&e) {
            body.insert("code".into(), code.into());
        }
        body.insert("detail".into(), nodefs::thrown(&e, syscall, &[at]).into());
        Reply::json(500, &Value::Object(body))
    };
    if missing {
        if let Err((e, at)) = make_dirs(nodefs::dirname(&path)) {
            return Ok(failed(e, "mkdir", &at));
        }
        // Checked again: what the folders resolve to now is what gets written.
        if let Err(e) = fs_sandbox::check_fs_path(ctx, &root, target, false, false)? {
            return Ok(fs_sandbox::refused(400, e.error, target));
        }
        // Exclusive: fails rather than overwrite, and does not follow a link.
        if let Err(e) = write_file(&path, content.as_bytes(), true) {
            return Ok(failed(e, "open", &path));
        }
    } else {
        let stat = match fs::metadata(&path) {
            Ok(stat) => stat,
            Err(e) => return Ok(failed(e, "stat", &path)),
        };
        let mtime = fsx::mtime_ms(&stat);
        // A recreate that names no version must not replace a file that is back.
        let stale = match expected {
            None => recreate,
            Some(expected) => mtime != expected,
        };
        if stale {
            let body = json!({ "error": "stale", "currentMtime": mtime, "size": stat.len() });
            return Ok(Reply::json(409, &body));
        }
        if let Err(e) = write_file(&path, content.as_bytes(), false) {
            return Ok(failed(e, "open", &path));
        }
    }
    Ok(match fs::metadata(&path) {
        Ok(after) => Reply::ok(&json!({
            "ok": true,
            "path": path,
            "mtime": fsx::mtime_ms(&after),
            "size": after.len(),
        })),
        Err(e) => failed(e, "stat", &path),
    })
}

pub fn rename(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Reply {
    answer(rename_step(ctx, confirms, token, body))
}

fn rename_step(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let (Some(cwd), Some(from), Some(to)) = (
        filled(&body, "cwd"),
        filled(&body, "from"),
        filled(&body, "to"),
    ) else {
        return Ok(Reply::error(400, "cwd, from, to required"));
    };
    let root = project_root(ctx, cwd)?;
    let from = named(ctx, &root, from, true, "from")?.absolute_path;
    let to = named(ctx, &root, to, false, "to")?;
    let exists = to.exists;
    let to = to.absolute_path;
    let op = StoredOp::Rename {
        from: from.clone(),
        to: to.clone(),
    };
    gate(confirms, &op, &root, token)?;
    // Only the case-only rename just confirmed may land on what is there.
    if exists && !(from.to_lowercase() == to.to_lowercase() && from != to) {
        return Ok(taken(&to));
    }
    Ok(match fs::rename(&from, &to) {
        Ok(()) => Reply::ok(&json!({ "ok": true, "from": from, "to": to })),
        Err(e) => io_error(nodefs::thrown(&e, "rename", &[&from, &to])),
    })
}

/// A non-empty list of anything, then "every element is a string".
fn list<'a>(body: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    body.get(key)
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
}

fn strings(values: &[Value]) -> Option<Vec<&str>> {
    values.iter().map(Value::as_str).collect()
}

pub fn move_into(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Reply {
    answer(move_step(ctx, confirms, token, body))
}

fn move_step(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let (Some(cwd), Some(from), Some(to)) = (
        filled(&body, "cwd"),
        list(&body, "from"),
        filled(&body, "to"),
    ) else {
        return Ok(Reply::error(400, "cwd, non-empty from[], to required"));
    };
    let Some(from) = strings(from) else {
        return Ok(Reply::error(400, "from must be string[]"));
    };
    let root = project_root(ctx, cwd)?;
    let to = named(ctx, &root, to, true, "to")?;
    if !to.is_directory {
        return Ok(Reply::error(400, "to must be a directory"));
    }
    let to = to.absolute_path;
    let mut sources = Vec::with_capacity(from.len());
    for source in from {
        let field = format!("from[{source}]");
        sources.push(named(ctx, &root, source, true, &field)?.absolute_path);
    }
    let op = StoredOp::Move {
        from: sources.clone(),
        to: to.clone(),
    };
    gate(confirms, &op, &root, token)?;

    let dest = |source: &str| nodefs::join(&to, nodefs::basename(source));
    // Every collision before anything moves.
    let collisions: Vec<String> = sources
        .iter()
        .map(|s| dest(s))
        .filter(|d| fs::symlink_metadata(d).is_ok())
        .collect();
    if !collisions.is_empty() {
        let body = json!({ "error": "collisions", "collisions": collisions });
        return Ok(Reply::json(409, &body));
    }
    let mut moved = Vec::new();
    for source in &sources {
        let target = dest(source);
        if let Err(e) = fs::rename(source, &target) {
            let detail = nodefs::thrown(&e, "rename", &[source, &target]);
            let body = json!({ "error": "io-error", "detail": detail, "partial": moved });
            return Ok(Reply::json(500, &body));
        }
        moved.push(json!({ "from": source, "to": target }));
    }
    Ok(Reply::ok(&json!({ "ok": true, "moved": moved })))
}

/// `fs.rm(path, { recursive: true, force: false })`: every entry is tried, the
/// first failure is the answer, and links are removed, never followed.
fn remove_all(path: &str) -> Result<(), String> {
    let failed = |e: &io::Error, syscall: &str| nodefs::thrown(e, syscall, &[path]);
    let meta = fs::symlink_metadata(path).map_err(|e| failed(&e, "lstat"))?;
    if !meta.is_dir() {
        return fs::remove_file(path).map_err(|e| failed(&e, "unlink"));
    }
    if fs::remove_dir(path).is_ok() {
        return Ok(());
    }
    let mut first = None;
    for name in fsx::read_dir_names(path.as_ref()).map_err(|e| failed(&e, "scandir"))? {
        if let Err(e) = remove_all(&nodefs::join(path, &name)) {
            first.get_or_insert(e);
        }
    }
    match first {
        Some(e) => Err(e),
        None => fs::remove_dir(path).map_err(|e| failed(&e, "rmdir")),
    }
}

/// The `trash` package on macOS. Unlike it, a path is taken literally: the
/// package reads `[`, `*` and `{` as a pattern and can trash another file.
fn trash(ctx: &Ctx, paths: &[String]) -> Result<(), String> {
    let inside = |a: &str, b: &str| a != b && a.starts_with(&format!("{b}/"));
    let mut wanted = Vec::new();
    for path in paths {
        if paths.iter().any(|other| inside(path, other)) {
            continue;
        }
        match fs::symlink_metadata(path) {
            Ok(_) => wanted.push(path.as_str()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(nodefs::thrown(&e, "lstat", &[path])),
        }
    }
    for chunk in wanted.chunks(1000) {
        let output = marvin_base::spawn::command(
            &ctx.trash,
            ctx.env
                .iter()
                .rev()
                .find(|(k, _)| k == "PATH")
                .map(|(_, v)| v.as_str()),
        )
        .args(chunk)
        .env_clear()
        .envs(ctx.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .start_output();
        let why = match output {
            Ok(out) if out.status.success() => continue,
            Ok(out) => String::from_utf8_lossy(&out.stderr).into_owned(),
            Err(e) => e.to_string(),
        };
        return Err(format!(
            "Error: Command failed: {} {}\n{why}",
            ctx.trash,
            chunk.join(" ")
        ));
    }
    Ok(())
}

pub fn delete(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Reply {
    answer(delete_step(ctx, confirms, token, body))
}

fn delete_step(ctx: &Ctx, confirms: &FsConfirms, token: Option<&str>, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let mode = text(&body, "mode").filter(|m| matches!(*m, "trash" | "permanent"));
    let (Some(cwd), Some(paths), Some(mode)) = (filled(&body, "cwd"), list(&body, "paths"), mode)
    else {
        return Ok(Reply::error(400, "cwd, non-empty paths[], mode required"));
    };
    let Some(paths) = strings(paths) else {
        return Ok(Reply::error(400, "paths must be string[]"));
    };
    let root = project_root(ctx, cwd)?;
    let mut absolute = Vec::with_capacity(paths.len());
    for path in paths {
        let field = format!("paths[{path}]");
        absolute.push(named(ctx, &root, path, true, &field)?.absolute_path);
    }
    let op = if mode == "trash" {
        StoredOp::DeleteTrash {
            paths: absolute.clone(),
        }
    } else {
        StoredOp::DeletePermanent {
            paths: absolute.clone(),
        }
    };
    gate(confirms, &op, &root, token)?;
    let done = if mode == "trash" {
        trash(ctx, &absolute)
    } else {
        absolute.iter().try_for_each(|p| remove_all(p))
    };
    Ok(match done {
        Ok(()) => Reply::ok(&json!({ "ok": true, "deleted": absolute, "mode": mode })),
        Err(detail) => io_error(detail),
    })
}

/// No confirm: the drop gesture is the user's yes, so what would need one is
/// skipped.
pub fn upload(ctx: &Ctx, content_type: Option<&str>, body: &[u8]) -> Reply {
    answer(upload_step(ctx, content_type, body))
}

fn upload_step(ctx: &Ctx, content_type: Option<&str>, body: &[u8]) -> Step<Reply> {
    let Ok(form) = form_data(content_type, body) else {
        return Ok(Reply::error(400, "invalid multipart body"));
    };
    let field = |name: &str| match form.iter().find(|p| p.name == name) {
        Some(part) => match &part.value {
            PartValue::Text(text) => Some(text.as_str()),
            PartValue::File { .. } => None,
        },
        None => None,
    };
    let (Some(cwd), Some(dest)) = (field("cwd"), field("destDir")) else {
        return Ok(Reply::error(
            400,
            "cwd and destDir required (as form fields)",
        ));
    };
    let root = project_root(ctx, cwd)?;
    let dest = match fs_sandbox::check_fs_path(ctx, &root, dest, true, true)? {
        Ok(check) if check.is_directory => check.absolute_path,
        Ok(_) => return Ok(Reply::error(400, "destDir: not a directory")),
        Err(e) => return Ok(fs_sandbox::refused(400, e.error, dest)),
    };
    let files: Vec<(&str, &[u8])> = form
        .iter()
        .filter(|p| p.name == "file")
        .filter_map(|p| match &p.value {
            PartValue::File { name, data } => Some((name.as_str(), data.as_slice())),
            PartValue::Text(_) => None,
        })
        .collect();
    if files.is_empty() {
        return Ok(Reply::error(400, "no files provided"));
    }
    if files.len() > COUNT_MAX {
        return Ok(Reply::error(
            413,
            &format!("too many files (cap {COUNT_MAX})"),
        ));
    }

    let (mut uploaded, mut skipped) = (Vec::new(), Vec::new());
    let mut batch = 0;
    for (name, data) in files {
        let mut skip = |name: &str, reason: String| {
            skipped.push(json!({ "name": name, "reason": reason }));
        };
        if data.len() > PER_FILE_MAX {
            skip(name, format!("exceeds per-file cap ({PER_FILE_MAX} bytes)"));
            continue;
        }
        if batch + data.len() > BATCH_MAX {
            skip(name, format!("batch total exceeds {BATCH_MAX} bytes"));
            continue;
        }
        let base = nodefs::basename(name);
        if base.is_empty() {
            skip(name, "invalid filename".into());
            continue;
        }
        let target = nodefs::join(&dest, base);
        let path = match fs_sandbox::check_fs_path(ctx, &root, &target, false, false)? {
            Ok(check) => check.absolute_path,
            Err(e) => {
                skip(base, e.error.code().into());
                continue;
            }
        };
        let op = StoredOp::CreateFile {
            path: path.clone(),
            bytes: data.len().into(),
        };
        let decision = decide(&op, &root);
        match decision.class {
            FsWriteClass::Deny => {
                skip(base, format!("policy-deny: {}", decision.reason));
                continue;
            }
            FsWriteClass::Confirm => {
                skip(
                    base,
                    format!("requires explicit confirm: {}", decision.reason),
                );
                continue;
            }
            FsWriteClass::Auto => {}
        }
        match write_file(&path, data, true) {
            Ok(()) => {
                uploaded.push(json!({ "name": base, "path": path, "bytes": data.len() }));
                batch += data.len();
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                skip(base, "file already exists".into());
            }
            Err(e) => {
                let detail = nodefs::thrown(&e, "open", &[&path]);
                skip(base, format!("io-error: {detail}"));
            }
        }
    }
    Ok(Reply::ok(&json!({
        "ok": true,
        "uploaded": uploaded,
        "skipped": skipped,
        "destDir": dest,
    })))
}
