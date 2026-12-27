//! MARVIN Rust, the separate app: a project's `.marvin/` belongs to whoever
//! marked it. The normal MARVIN writes no mark, so a `.marvin/` without ours is
//! the normal MARVIN's, and two engines must not write the same one. The app's
//! `ProjectOwnership.swift` applies the same rule.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::paths;

/// Inside `.marvin/`.
pub const MARKER: &str = "marvin-rust-owner";
const NOTE: &str = "This .marvin folder belongs to MARVIN Rust. The normal MARVIN and MARVIN Rust \
    must not both use it.\n";

/// Is `.marvin/` in this folder someone else's?
fn unmarked(folder: &Path) -> bool {
    let own = folder.join(".marvin");
    own.symlink_metadata().is_ok() && !own.join(MARKER).is_file()
}

/// The checkout a tab worktree under `.marvin/worktrees/` hangs off: it is
/// judged there, since a tracked `.marvin/` inside the worktree has no mark.
fn outside_tab_trees(real: PathBuf) -> PathBuf {
    let parts: Vec<_> = real.components().collect();
    let at = parts
        .windows(2)
        .position(|w| w[0].as_os_str() == ".marvin" && w[1].as_os_str() == "worktrees");
    match at {
        Some(at) => parts.iter().take(at).collect(),
        None => real,
    }
}

/// The main checkout of the linked git worktree `real` lies in, if it does.
fn main_checkout(real: &Path) -> Option<PathBuf> {
    let top = real
        .ancestors()
        .find(|a| a.join(".git").symlink_metadata().is_ok())?;
    let pointer = std::fs::read_to_string(top.join(".git")).ok()?;
    let git_dir = top.join(pointer.strip_prefix("gitdir:")?.trim());
    let common = std::fs::read_to_string(git_dir.join("commondir")).ok()?;
    let common = paths::follow_links(&git_dir.join(common.trim()));
    (common.file_name()? == ".git").then(|| common.parent().map(Path::to_path_buf))?
}

fn first_unmarked(real: &Path, home: &Path) -> Option<PathBuf> {
    real.ancestors()
        .take_while(|a| *a != home && a.parent().is_some())
        .find(|a| unmarked(a))
        .map(Path::to_path_buf)
}

/// The folder whose `.marvin/` is not ours and which work on `path` would
/// reach: `path` itself, a folder above it, or the repository it is a worktree
/// of. Links are followed first. The home folder is the normal MARVIN's: its
/// `.marvin/` is that app's data.
pub fn foreign(path: &Path, home: &Path) -> Option<PathBuf> {
    let home = paths::follow_links(home);
    let real = paths::follow_links(&paths::lexical(path));
    if real == home || real.starts_with(home.join(".marvin")) {
        return Some(home);
    }
    let real = outside_tab_trees(real);
    first_unmarked(&real, &home)
        .or_else(|| first_unmarked(&outside_tab_trees(main_checkout(&real)?), &home))
}

/// Mark a folder that has no `.marvin/` yet, and the repository it is a
/// worktree of. A `.marvin/` that is already there is never marked here.
pub fn claim(folder: &Path) -> std::io::Result<()> {
    let real = paths::follow_links(&paths::lexical(folder));
    if !real.is_dir() {
        return Ok(());
    }
    for root in [main_checkout(&real), Some(real)].into_iter().flatten() {
        let own = root.join(".marvin");
        match std::fs::create_dir(&own) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        std::fs::write(own.join(MARKER), NOTE)?;
        keep_out_of_git(&root)?;
    }
    Ok(())
}

fn keep_out_of_git(root: &Path) -> std::io::Result<()> {
    let info = root.join(".git/info");
    if !root.join(".git").is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(&info)?;
    let mut exclude = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(info.join("exclude"))?;
    write!(exclude, "\n/.marvin/{MARKER}\n")
}
