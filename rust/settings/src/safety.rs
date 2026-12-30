//! `install-safety.ts`: every install destination, every recursive delete, the
//! check of a package before it is copied, and the swap that puts it in place.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use marvin_base::{js, json, paths};
use serde_json::Value;

use crate::copy;

pub const MAX_FILES: usize = 20_000;
pub const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// Why an install did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Worded for the person who asked.
    Refused(String),
    /// Something of that name is there already, and it stays.
    Exists(String),
    /// A file operation failed, with Node's error code where there is one.
    Failed(Option<&'static str>),
}

impl Failure {
    /// `installFailure`.
    pub fn message(&self) -> String {
        match self {
            Failure::Refused(message) | Failure::Exists(message) => message.clone(),
            Failure::Failed(code) => {
                let code = code.map(|c| format!(" ({c})")).unwrap_or_default();
                format!("The install failed{code}. Nothing was replaced.")
            }
        }
    }
}

pub fn code_of(error: &io::Error) -> Option<&'static str> {
    Some(match error.raw_os_error()? {
        1 => "EPERM",
        2 => "ENOENT",
        13 => "EACCES",
        17 => "EEXIST",
        20 => "ENOTDIR",
        21 => "EISDIR",
        28 => "ENOSPC",
        30 => "EROFS",
        62 => "ELOOP",
        63 => "ENAMETOOLONG",
        66 => "ENOTEMPTY",
        _ => return None,
    })
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure::Failed(code_of(&e))
    }
}

impl From<copy::CopyFailed> for Failure {
    fn from(e: copy::CopyFailed) -> Self {
        Failure::Failed(e.0)
    }
}

pub use marvin_files::links::{resolved_path, within};

pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

/// One folder name from a name a package declares, or a refusal.
fn folder_name(what: &str, raw: &Value) -> Result<String, Failure> {
    let text = raw.as_str().map(js::trim).unwrap_or_default();
    let mut name = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            name.push(c);
        } else {
            name.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    let name = name.trim_matches('-');
    if name.is_empty() || text.starts_with('.') || name.starts_with('.') {
        let shown = match raw {
            Value::Null => Value::from(""),
            other => other.clone(),
        };
        return Err(Failure::Refused(format!(
            "Not installed: the {what} {} cannot be used as a folder name.",
            json::stringify(&shown)
        )));
    }
    Ok(name.to_string())
}

/// Where an install goes: one direct child of the folder before it, for each
/// name, with no link between `root` and the destination.
pub fn destination(
    root: &Path,
    names: &[(&str, &Value)],
    project: Option<&Path>,
) -> Result<PathBuf, Failure> {
    if project.is_some_and(|p| !within(&resolved_path(p), &resolved_path(root))) {
        return Err(Failure::Refused(
            "Not installed: the project's skills folder leads outside the project.".into(),
        ));
    }
    let mut dest = root.to_path_buf();
    for (i, (what, name)) in names.iter().enumerate() {
        dest.push(folder_name(what, name)?);
        if i + 1 < names.len() && is_link(&dest) {
            return Err(Failure::Refused(format!(
                "Not installed: {} is a link to somewhere else.",
                dest.display()
            )));
        }
    }
    Ok(dest)
}

const INSTALL_ROOTS: [&str; 3] = [".claude/skills", ".marvin/skills", ".claude/plugins/cache"];

/// Delete `target`, strictly below the install folder `root`. A link loses the
/// link, never what it points to.
pub fn remove_installed(root: &Path, target: &Path) -> Result<(), Failure> {
    let (base, full) = (paths::resolve(root), paths::resolve(target));
    let allowed = INSTALL_ROOTS.iter().any(|r| base.ends_with(r))
        && full != base
        && within(&base, &full)
        && full
            .parent()
            .is_some_and(|p| within(&resolved_path(&base), &resolved_path(p)));
    if !allowed {
        return Err(Failure::Refused(format!(
            "Refused to delete {}: it is not inside {}.",
            full.display(),
            base.display()
        )));
    }
    let gone = match fs::symlink_metadata(&full) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&full),
        Ok(_) => fs::remove_file(&full),
        Err(e) => Err(e),
    };
    match gone {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// `dir` is reached from `clone` by real folders only.
pub fn stays_inside(clone: &Path, dir: &Path) -> bool {
    let (base, full) = (paths::resolve(clone), paths::resolve(dir));
    let Ok(rel) = full.strip_prefix(&base) else {
        return false;
    };
    match (fs::canonicalize(&full), fs::canonicalize(&base)) {
        (Ok(real), Ok(base)) => real == paths::resolve(&base.join(rel)),
        // It does not exist, which the caller reports.
        _ => true,
    }
}

fn refuse<T>(why: String) -> Result<T, Failure> {
    Err(Failure::Refused(format!("Not installed: {why}.")))
}

struct Walk {
    base: PathBuf,
    files: usize,
    bytes: u64,
    max_files: usize,
    max_bytes: u64,
    /// Links to folders: where each sits, where it leads, its shown name.
    folders: Vec<(PathBuf, PathBuf, String)>,
}

impl Walk {
    fn folder(&mut self, folder: &Path) -> Result<(), Failure> {
        let mut names: Vec<std::ffi::OsString> = fs::read_dir(folder)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        names.sort();
        for name in names {
            let path = folder.join(&name);
            let shown = crate::relative(&self.base, &path);
            let meta = fs::symlink_metadata(&path)?;
            self.files += 1;
            if self.files > self.max_files {
                return refuse(format!("it holds more than {} files", self.max_files));
            }
            if meta.is_symlink() {
                self.link(folder, &path, shown)?;
            } else if meta.is_dir() {
                self.folder(&path)?;
            } else if meta.is_file() {
                self.bytes += meta.len();
                if self.bytes > self.max_bytes {
                    let mb = js::number_to_string((self.max_bytes as f64 / 1_048_576.0).round());
                    return refuse(format!("it is larger than {mb} MB"));
                }
            } else {
                return refuse(format!("{shown} is not a file or a folder"));
            }
        }
        Ok(())
    }

    fn link(&mut self, folder: &Path, path: &Path, shown: String) -> Result<(), Failure> {
        let outside = || refuse(format!("the link {shown} points outside the package"));
        let target = fs::read_link(path)?;
        if target.is_absolute() {
            return outside();
        }
        match fs::canonicalize(path) {
            Ok(real) => {
                if !within(&self.base, &real) {
                    return outside();
                }
                if fs::symlink_metadata(&real)?.is_dir() {
                    self.folders.push((path.to_path_buf(), real, shown));
                }
            }
            Err(e) if e.raw_os_error() == Some(62) => {
                return refuse(format!("the link {shown} points to itself"));
            }
            Err(_) => {
                if !within(&self.base, &paths::resolve(&folder.join(&target))) {
                    return outside();
                }
            }
        }
        Ok(())
    }
}

/// Refuse a package before any of it is copied.
pub fn check_package_within(dir: &Path, max_files: usize, max_bytes: u64) -> Result<(), Failure> {
    if fs::symlink_metadata(dir)?.is_symlink() {
        return refuse("the folder to install is itself a link".into());
    }
    let mut walk = Walk {
        base: fs::canonicalize(dir)?,
        files: 0,
        bytes: 0,
        max_files,
        max_bytes,
        folders: Vec::new(),
    };
    let base = walk.base.clone();
    walk.folder(&base)?;
    // A linked folder that holds a linked folder can be walked for ever.
    for (_, to, name) in &walk.folders {
        if walk.folders.iter().any(|(at, ..)| within(to, at)) {
            return refuse(format!("the link {name} leads back to itself"));
        }
    }
    Ok(())
}

pub fn check_package(dir: &Path) -> Result<(), Failure> {
    check_package_within(dir, MAX_FILES, MAX_BYTES)
}

/// A name no other install uses.
pub fn unique() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = nanos ^ (u64::from(std::process::id()) << 32) ^ n.rotate_left(17);
    format!("{:012x}", mixed & 0xffff_ffff_ffff)
}

/// Two entries of one volume change places in one step. `false` when the
/// volume cannot do that; nothing has moved then.
pub fn exchange(a: &Path, b: &Path) -> io::Result<bool> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(true),
        Err(rustix::io::Errno::NOTSUP | rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

/// A copy that has taken its place; the old one still exists.
#[must_use]
pub struct Swapped {
    root: PathBuf,
    dest: PathBuf,
    old: Option<PathBuf>,
}

impl Swapped {
    /// The new copy stays.
    pub fn commit(self) -> Result<(), Failure> {
        match &self.old {
            Some(old) => remove_installed(&self.root, old),
            None => Ok(()),
        }
    }

    /// The old copy comes back.
    pub fn rollback(self) -> Result<(), Failure> {
        remove_installed(&self.root, &self.dest)?;
        if let Some(old) = &self.old {
            fs::rename(old, &self.dest)?;
        }
        Ok(())
    }
}

/// Put a copy of `source` at `dest`: made beside it and renamed into place, so
/// a failure leaves what was there.
pub fn swap_in(
    root: &Path,
    source: &Path,
    dest: &Path,
    finish: impl FnOnce(&Path) -> Result<(), Failure>,
) -> Result<Swapped, Failure> {
    check_package(source)?;
    let parent = dest.parent().ok_or(Failure::Failed(None))?;
    fs::create_dir_all(parent)?;
    let id = unique();
    let fresh = parent.join(format!(".installing-{id}"));
    let old = parent.join(format!(".replaced-{id}"));
    let mut had = false;
    let place = || -> Result<(), Failure> {
        copy::cp_sync(source, &fresh)?;
        finish(&fresh)?;
        match fs::symlink_metadata(dest) {
            Ok(_) if exchange(&fresh, dest)? => {
                // From here on the new copy is in place. The old one gets its
                // own name, so that a failure below puts it back.
                fs::rename(&fresh, &old).inspect_err(|_| {
                    let _ = exchange(&fresh, dest);
                })?;
                had = true;
                return Ok(());
            }
            Ok(_) => {
                fs::rename(dest, &old)?;
                had = true;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        fs::rename(&fresh, dest)?;
        Ok(())
    };
    if let Err(failure) = place() {
        if had {
            fs::rename(&old, dest)?;
        }
        remove_installed(root, &fresh)?;
        return Err(failure);
    }
    Ok(Swapped {
        root: root.to_path_buf(),
        dest: dest.to_path_buf(),
        old: had.then_some(old),
    })
}
