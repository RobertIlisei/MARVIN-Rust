//! Paths, and the only ways a folder is removed here.

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::js;
use marvin_files::nodefs;

pub const TRASH_PREFIX: &str = ".trash-";
/// A checkout that is looked at once more before it goes: work may be in it.
pub const LOOK_PREFIX: &str = ".look-";
/// A checkout that was not removed and whose own name was taken meanwhile.
pub const KEPT_PREFIX: &str = ".kept-";

/// `realpathSync`, or the path resolved when it does not exist. An empty path
/// stays empty and so matches no folder.
pub fn canonical(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    match fs::canonicalize(path) {
        Ok(real) => real.to_string_lossy().into_owned(),
        Err(_) => {
            let cwd = std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "/".into());
            nodefs::resolve(&cwd, path)
        }
    }
}

pub fn join(dir: &str, name: &str) -> String {
    nodefs::join(dir, name)
}

pub fn basename(path: &str) -> &str {
    nodefs::basename(path)
}

pub fn dirname(path: &str) -> &str {
    nodefs::dirname(path)
}

pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

pub fn is_link(path: &str) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

pub fn worktrees_dir(work_dir: &str) -> String {
    join(&join(work_dir, ".marvin"), "worktrees")
}

/// `.marvin` or `.marvin/worktrees` when it is a link. A repository can carry
/// either as one, and then nothing is removed by folder name behind it.
pub fn linked_folder(work_dir: &str) -> Option<&'static str> {
    if is_link(&join(work_dir, ".marvin")) {
        Some(".marvin")
    } else {
        is_link(&worktrees_dir(work_dir)).then_some(".marvin/worktrees")
    }
}

/// `realpathSync` of the longest part that exists, with the rest appended.
fn resolved(path: &str) -> String {
    let full = canonical(path);
    if Path::new(&full).exists() {
        return full;
    }
    let parent = dirname(&full);
    if parent == full {
        return full;
    }
    join(&resolved(parent), basename(&full))
}

/// Writing or deleting at `path` would act outside `root`: a folder on the way
/// is a link that leaves it, or `path` is a link whose target is outside it or
/// not there.
pub fn leaves_tree(root: &str, path: &str) -> bool {
    let base = resolved(root);
    if !Path::new(&resolved(dirname(path))).starts_with(&base) {
        return true;
    }
    is_link(path) && !fs::canonicalize(path).is_ok_and(|real| real.starts_with(&base))
}

/// A plain folder name: not `.`, not `..`, no separator.
pub fn is_plain_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

/// `path` names an entry directly inside the project's worktrees folder and
/// is not a link: the only kind of checkout that is ever removed.
pub fn owned_checkout(work_dir: &str, path: &str) -> bool {
    let raw = path.trim_end_matches('/');
    let Some((parent, name)) = raw.rsplit_once('/') else {
        return false;
    };
    path.starts_with('/')
        && is_plain_name(name)
        && canonical(parent) == canonical(&worktrees_dir(work_dir))
        && !is_link(raw)
}

/// A folder that is there and is not MARVIN's to delete.
pub fn foreign_checkout(work_dir: &str, path: &str) -> bool {
    exists(path) && !owned_checkout(work_dir, path)
}

pub fn outside_refusal(path: &str) -> String {
    format!(
        "{path} is outside .marvin/worktrees, so MARVIN does not delete it. Remove it yourself with `git worktree remove`."
    )
}

/// Renames a folder aside, in the same folder. A rename never follows a link.
pub fn set_aside(path: &str) -> Option<String> {
    let aside = join(
        dirname(path),
        &format!(
            "{TRASH_PREFIX}{}-{}-{}",
            basename(path),
            std::process::id(),
            js::now_ms()
        ),
    );
    fs::rename(path, &aside).ok()?;
    Some(aside)
}

/// Renames a checkout for its last look: `.look-<process>-<its name>`, which
/// [`put_back`] can read after a crash.
pub fn set_aside_to_look(path: &str) -> Option<String> {
    let name = format!("{LOOK_PREFIX}{}-{}", std::process::id(), basename(path));
    let aside = join(dirname(path), &name);
    (!exists(&aside)).then_some(())?;
    fs::rename(path, &aside).ok()?;
    Some(aside)
}

/// The last look ended well: from here on the folder may be deleted.
pub fn discard_looked_at(aside: &str, path: &str) {
    let trash = format!(
        "{TRASH_PREFIX}{}-{}-{}",
        basename(path),
        std::process::id(),
        js::now_ms()
    );
    let trash = join(dirname(path), &trash);
    if fs::rename(aside, &trash).is_ok() {
        delete_in_background(trash);
    }
}

/// Folders whose last look was cut off get their own name back, or one that
/// nothing deletes. The caller sees to it that no look runs in this process.
pub fn put_back(dir: &str) {
    for name in marvin_base::fsx::read_dir_names(dir.as_ref()).unwrap_or_default() {
        let parts = name
            .strip_prefix(LOOK_PREFIX)
            .and_then(|n| n.split_once('-'));
        let Some((pid, own)) = parts else { continue };
        let Ok(pid) = pid.parse::<i32>() else {
            continue;
        };
        let other = pid != std::process::id() as i32 && pid > 1;
        let signal = || nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None);
        if !is_plain_name(own) || (other && signal() != Err(nix::errno::Errno::ESRCH)) {
            continue;
        }
        let (aside, path) = (join(dir, &name), join(dir, own));
        if exists(&path) || fs::rename(&aside, &path).is_err() {
            keep(&aside, &path);
        }
    }
}

/// Gives a folder set aside for `path` a name nothing deletes, and says where
/// it is now.
pub fn keep(aside: &str, path: &str) -> String {
    let kept = join(
        dirname(path),
        &format!("{KEPT_PREFIX}{}-{}", basename(path), js::now_ms()),
    );
    match fs::rename(aside, &kept) {
        Ok(()) => kept,
        Err(_) => aside.to_string(),
    }
}

/// Removes what was set aside without making anyone wait. `remove_dir_all`
/// removes a link itself and never what it points to.
pub fn delete_in_background(aside: String) {
    let path = PathBuf::from(aside);
    if !basename(&path.to_string_lossy()).starts_with(TRASH_PREFIX) {
        return;
    }
    // A thread that cannot start leaves the folder for the next sweep.
    let _ = std::thread::Builder::new()
        .name("marvin-trash".into())
        .spawn(move || {
            let _ = fs::remove_dir_all(path);
        });
}

pub fn discard_directory(path: &str) {
    if let Some(aside) = set_aside(path) {
        delete_in_background(aside);
    }
}

/// What a file of the user's repository may hold before it is not read.
pub const MAX_PROJECT_FILE: u64 = 1024 * 1024;

pub fn read_small(path: &str, max: u64) -> Option<String> {
    marvin_base::fsx::read_small(Path::new(path), max)
}
