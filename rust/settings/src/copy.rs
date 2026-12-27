//! The two copies of Node the original uses, as measured on Node 22:
//! `cpSync` (installs) and `fs.promises.cp` with a filter (plugin staging).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use marvin_base::paths;

/// What the original throws; the routes answer it with an empty 500.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyFailed(pub Option<&'static str>);

fn fail(e: std::io::Error) -> CopyFailed {
    CopyFailed(crate::safety::code_of(&e))
}

fn parent_of(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("/"))
}

/// `resolve(dirname(link), readlink(link))`.
fn target_of(link: &Path) -> Result<PathBuf, CopyFailed> {
    let target = fs::read_link(link).map_err(fail)?;
    Ok(if target.is_absolute() {
        target
    } else {
        parent_of(link).join(target)
    })
}

fn put_link(target: &Path, dest: &Path) -> Result<(), CopyFailed> {
    std::os::unix::fs::symlink(target, dest).map_err(fail)
}

fn put_file(source: &Path, dest: &Path) -> Result<(), CopyFailed> {
    if fs::symlink_metadata(dest).is_ok() {
        fs::remove_file(dest).map_err(fail)?;
    }
    fs::copy(source, dest).map(|_| ()).map_err(fail)
}

/// The names in the order the folder gives them, which is the order Node
/// copies in: it decides what a copy that fails half way has left behind.
fn names_as_found(folder: &Path) -> Result<Vec<std::ffi::OsString>, CopyFailed> {
    fs::read_dir(folder)
        .map_err(fail)?
        .map(|e| e.map(|e| e.file_name()).map_err(fail))
        .collect()
}

/// `cpSync(source, dest, { recursive: true, verbatimSymlinks: true })`: links
/// are copied as written, pipes and sockets are left out, new folders get the
/// default mode, files keep theirs.
pub fn cp_sync(source: &Path, dest: &Path) -> Result<(), CopyFailed> {
    let meta = fs::symlink_metadata(source).map_err(fail)?;
    if dest.starts_with(source) {
        return Err(CopyFailed(None));
    }
    if meta.is_symlink() {
        return put_link(&fs::read_link(source).map_err(fail)?, dest);
    }
    if meta.is_file() {
        return put_file(source, dest);
    }
    if !meta.is_dir() {
        return Err(CopyFailed(None));
    }
    copy_dir(source, dest)
}

fn copy_dir(source: &Path, dest: &Path) -> Result<(), CopyFailed> {
    fs::create_dir_all(dest).map_err(fail)?;
    for name in names_as_found(source)? {
        let (from, to) = (source.join(&name), dest.join(&name));
        let meta = fs::symlink_metadata(&from).map_err(fail)?;
        if meta.is_symlink() {
            put_link(&fs::read_link(&from).map_err(fail)?, &to)?;
        } else if meta.is_dir() {
            copy_dir(&from, &to)?;
        } else if meta.is_file() {
            put_file(&from, &to)?;
        }
    }
    Ok(())
}

/// `fs.promises.cp` with a filter on the names: links keep their target read
/// as text, a pipe or socket is an error, folders keep their mode.
pub fn cp_filtered(source: &Path, dest: &Path, skip: &[&str]) -> Result<(), CopyFailed> {
    let meta = fs::symlink_metadata(source).map_err(fail)?;
    if dest.starts_with(source) {
        return Err(CopyFailed(None));
    }
    if meta.is_symlink() {
        return put_link(&paths::resolve(&target_of(source)?), dest);
    }
    if meta.is_file() {
        return put_file(source, dest);
    }
    if !meta.is_dir() {
        return Err(CopyFailed(None));
    }
    let fresh = fs::symlink_metadata(dest).is_err();
    fs::create_dir_all(dest).map_err(fail)?;
    for name in names_as_found(source)? {
        if !skip.iter().any(|s| name == *s) {
            cp_filtered(&source.join(&name), &dest.join(&name), skip)?;
        }
    }
    if fresh {
        let mode = meta.permissions().mode() & 0o7777;
        fs::set_permissions(dest, fs::Permissions::from_mode(mode)).map_err(fail)?;
    }
    Ok(())
}
