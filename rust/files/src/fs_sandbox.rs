//! "Does this path stay inside the project?" (`fs-sandbox.ts`, ADR-0008).

use std::fs;
use std::io;

use crate::ctx::Ctx;
use crate::nodefs;
use crate::projects::Thrown;
use crate::reply::Reply;
use crate::session_cwd::validate_session_cwd;
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxError {
    CwdNotAbsolute,
    CwdNotRegistered,
    PathContainsNull,
    PathTooLong,
    PathEscapesCwd,
    SymlinkRejected,
    SymlinkEscapesCwd,
    NotFound,
    ParentNotFound,
    IsDirectory,
    NotADirectory,
    NotRegularFile,
    IoError,
}

impl SandboxError {
    pub const ALL: [SandboxError; 13] = [
        SandboxError::CwdNotAbsolute,
        SandboxError::CwdNotRegistered,
        SandboxError::PathContainsNull,
        SandboxError::PathTooLong,
        SandboxError::PathEscapesCwd,
        SandboxError::SymlinkRejected,
        SandboxError::SymlinkEscapesCwd,
        SandboxError::NotFound,
        SandboxError::ParentNotFound,
        SandboxError::IsDirectory,
        SandboxError::NotADirectory,
        SandboxError::NotRegularFile,
        SandboxError::IoError,
    ];

    pub fn code(self) -> &'static str {
        match self {
            SandboxError::CwdNotAbsolute => "cwd-not-absolute",
            SandboxError::CwdNotRegistered => "cwd-not-registered",
            SandboxError::PathContainsNull => "path-contains-null",
            SandboxError::PathTooLong => "path-too-long",
            SandboxError::PathEscapesCwd => "path-escapes-cwd",
            SandboxError::SymlinkRejected => "symlink-rejected",
            SandboxError::SymlinkEscapesCwd => "symlink-escapes-cwd",
            SandboxError::NotFound => "not-found",
            SandboxError::ParentNotFound => "parent-not-found",
            SandboxError::IsDirectory => "is-directory",
            SandboxError::NotADirectory => "not-a-directory",
            SandboxError::NotRegularFile => "not-regular-file",
            SandboxError::IoError => "io-error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOk {
    /// Safe to pass to the file system without further checks.
    pub absolute_path: String,
    pub real_path: Option<String>,
    pub is_directory: bool,
    pub exists: bool,
    /// Set only by [`check_view_path`]: shown, never written.
    pub outside_project: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckErr {
    pub error: SandboxError,
    pub detail: String,
}

/// The outer `Err` is where the original threw.
pub type Checked = Result<Result<CheckOk, CheckErr>, Thrown>;

const MAX_PATH_BYTES: usize = 1024;

fn refuse(error: SandboxError, detail: impl Into<String>) -> Checked {
    Ok(Err(CheckErr {
        error,
        detail: detail.into(),
    }))
}

fn io_error(what: &str, e: &io::Error, syscall: &str, path: &str) -> Checked {
    refuse(
        SandboxError::IoError,
        format!("{what} failed: {}", nodefs::thrown(e, syscall, &[path])),
    )
}

/// `true` when `child` equals `parent` or is strictly inside it.
fn is_inside(parent: &str, child: &str) -> bool {
    if parent == child {
        return true;
    }
    let rel = nodefs::relative(parent, child);
    !rel.is_empty() && rel != ".." && !rel.starts_with("../") && !rel.starts_with('/')
}

fn is_strictly_inside(parent: &str, child: &str) -> bool {
    parent != child && is_inside(parent, child)
}

/// `realpath`, or the input when it cannot be had.
fn safe_realpath(path: &str) -> String {
    nodefs::realpath(path).unwrap_or_else(|_| path.to_string())
}

/// Blocking.
pub fn check_fs_path(
    ctx: &Ctx,
    cwd: &str,
    target: &str,
    must_exist: bool,
    allow_directory: bool,
) -> Checked {
    if !cwd.starts_with('/') {
        return refuse(
            SandboxError::CwdNotAbsolute,
            format!("cwd must be absolute: {cwd}"),
        );
    }
    // The registered-project check makes the sandbox boundary a project the
    // user opened, not a path the caller supplied.
    if let Err((_, why)) = validate_session_cwd(ctx, Some(cwd))? {
        return refuse(SandboxError::CwdNotRegistered, format!("{why} ({cwd})"));
    }
    if target.contains('\0') {
        return refuse(SandboxError::PathContainsNull, "target contains NUL byte");
    }
    if target.len() > MAX_PATH_BYTES {
        return refuse(
            SandboxError::PathTooLong,
            format!("target exceeds {MAX_PATH_BYTES} bytes"),
        );
    }

    let root = nodefs::normalize(cwd);
    let resolved = nodefs::resolve(&root, target);
    if !is_inside(&root, &resolved) {
        return refuse(
            SandboxError::PathEscapesCwd,
            format!("{resolved} is not inside {root}"),
        );
    }

    // `lstat` sees a link at the target without following it.
    let meta = match fs::symlink_metadata(&resolved) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if must_exist {
                return refuse(SandboxError::NotFound, resolved);
            }
            return check_non_existent(&root, &resolved);
        }
        Err(e) => return io_error("lstat", &e, "lstat", &resolved),
    };
    if meta.file_type().is_symlink() {
        return refuse(
            SandboxError::SymlinkRejected,
            format!("{resolved} is a symlink"),
        );
    }

    // An ancestor may still be a link that leaves the folder.
    let real = match nodefs::realpath(&resolved) {
        Ok(real) => real,
        Err(e) => return io_error("realpath", &e, "realpath", &resolved),
    };
    let real_root = safe_realpath(&root);
    if !is_inside(&real_root, &real) {
        return refuse(
            SandboxError::SymlinkEscapesCwd,
            format!("{real} (realpath of {resolved}) escapes {real_root}"),
        );
    }

    let is_directory = meta.is_dir();
    if is_directory && !allow_directory {
        return refuse(
            SandboxError::IsDirectory,
            format!("{resolved} is a directory"),
        );
    }
    if !is_directory && !meta.is_file() {
        // Sockets, devices and the like.
        return refuse(
            SandboxError::NotADirectory,
            format!("{resolved} is not a regular file"),
        );
    }
    Ok(Ok(CheckOk {
        absolute_path: resolved,
        real_path: Some(real),
        is_directory,
        exists: true,
        outside_project: false,
    }))
}

/// For `must_exist: false`: the first ancestor that exists must be inside.
fn check_non_existent(root: &str, resolved: &str) -> Checked {
    let mut cursor = nodefs::dirname(resolved).to_string();
    let real_root = safe_realpath(root);
    while cursor != nodefs::dirname(&cursor) {
        match nodefs::realpath(&cursor) {
            Ok(ancestor) => {
                if !is_inside(&real_root, &ancestor) {
                    return refuse(
                        SandboxError::SymlinkEscapesCwd,
                        format!("ancestor {ancestor} (realpath of {cursor}) escapes {real_root}"),
                    );
                }
                return Ok(Ok(CheckOk {
                    absolute_path: resolved.to_string(),
                    real_path: None,
                    is_directory: false,
                    exists: false,
                    outside_project: false,
                }));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                cursor = nodefs::dirname(&cursor).to_string();
            }
            Err(e) => return io_error("realpath on ancestor", &e, "realpath", &cursor),
        }
    }
    refuse(
        SandboxError::ParentNotFound,
        format!("no extant ancestor for {resolved}"),
    )
}

/// The read-only counterpart for showing a file: also a regular file under a
/// system temp folder. Never for a write. `temp_roots` overrides the machine's.
pub fn check_view_path(
    ctx: &Ctx,
    cwd: &str,
    target: &str,
    temp_roots: Option<&[String]>,
) -> Checked {
    let in_project = check_fs_path(ctx, cwd, target, true, false)?;
    match &in_project {
        Err(e) if e.error == SandboxError::PathEscapesCwd => {}
        _ => return Ok(in_project),
    }
    // Only an absolute target may reach outside the project.
    if !target.starts_with('/') {
        return Ok(in_project);
    }
    let roots = match temp_roots {
        Some(roots) => roots.to_vec(),
        None => viewable_temp_roots(ctx),
    };
    let abs = nodefs::normalize(target);
    // Lexical gate first, before any I/O on the target.
    let lexical: Vec<String> = roots
        .iter()
        .cloned()
        .chain(roots.iter().map(|r| safe_realpath(r)))
        .collect();
    if !lexical.iter().any(|r| is_strictly_inside(r, &abs)) {
        return Ok(in_project);
    }
    let meta = match fs::symlink_metadata(&abs) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return refuse(SandboxError::NotFound, abs);
        }
        Err(e) => return io_error("lstat", &e, "lstat", &abs),
    };
    if meta.file_type().is_symlink() {
        return refuse(SandboxError::SymlinkRejected, format!("{abs} is a symlink"));
    }
    let real = match nodefs::realpath(&abs) {
        Ok(real) => real,
        Err(e) => return io_error("realpath", &e, "realpath", &abs),
    };
    if !roots
        .iter()
        .any(|r| is_strictly_inside(&safe_realpath(r), &real))
    {
        return refuse(
            SandboxError::SymlinkEscapesCwd,
            format!("{real} (realpath of {abs}) leaves the temp roots"),
        );
    }
    if !meta.is_file() {
        let error = if meta.is_dir() {
            SandboxError::IsDirectory
        } else {
            SandboxError::NotRegularFile
        };
        return refuse(error, format!("{abs} is not a regular file"));
    }
    Ok(Ok(CheckOk {
        absolute_path: real.clone(),
        real_path: Some(real),
        is_directory: false,
        exists: true,
        outside_project: true,
    }))
}

/// The system temp folders, both spellings. Never `/`, never the home folder.
pub fn viewable_temp_roots(ctx: &Ctx) -> Vec<String> {
    let candidates = [
        Some("/tmp".to_string()),
        Some(ctx.tmpdir()),
        ctx.var("TMPDIR").map(str::to_string),
    ];
    let home = safe_realpath(&ctx.home);
    let mut out: Vec<String> = Vec::new();
    for c in candidates.into_iter().flatten() {
        if !c.starts_with('/') {
            continue;
        }
        let raw = nodefs::normalize(&c);
        let real = safe_realpath(&raw);
        if real == "/" || real == home {
            continue;
        }
        for r in [raw, real] {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

/// The code for whoever asked, and `reason`, the sentence for the user.
pub fn refused(status: u16, error: SandboxError, target: &str) -> Reply {
    let reason = describe(error, target);
    Reply::json(status, &json!({"error": error.code(), "reason": reason}))
}

/// One sentence per refusal, for the user.
pub fn describe(error: SandboxError, target: &str) -> String {
    match error {
        SandboxError::PathEscapesCwd | SandboxError::SymlinkEscapesCwd => {
            format!("This file is outside the project, so MARVIN does not open it: {target}")
        }
        SandboxError::SymlinkRejected => {
            format!("This path is a symbolic link, which MARVIN does not follow: {target}")
        }
        SandboxError::NotFound | SandboxError::ParentNotFound => {
            format!("This file or folder does not exist (any more): {target}")
        }
        SandboxError::IsDirectory => format!("This is a folder, not a file: {target}"),
        SandboxError::NotADirectory | SandboxError::NotRegularFile => format!(
            "This is not a regular file (a pipe, socket or device) and cannot be shown: {target}"
        ),
        SandboxError::CwdNotRegistered => marvin_base::projects::NOT_OPENED.into(),
        SandboxError::CwdNotAbsolute => {
            "The project folder was not given as an absolute path.".into()
        }
        SandboxError::PathContainsNull => "The file path contains an invalid character.".into(),
        SandboxError::PathTooLong => "The file path is too long.".into(),
        SandboxError::IoError => format!("The file could not be read: {target}"),
    }
}
