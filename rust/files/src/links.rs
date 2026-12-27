//! What counts as inside a project, for a path that a link may lead elsewhere
//! (`project-context/src/links.ts`, `install-safety.ts`). A repository can
//! commit a link to any file of the machine that opens it.
//!
//! Inside is: the project folder; for a tab's worktree also the project it was
//! cut from; and, for paths under a `.marvin` that is itself a link (a user who
//! keeps the folder elsewhere), what that link leads to.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::js;

use crate::nodefs;

const NAMED: usize = 20;

/// `path.resolve` of the path, every link in the part that exists followed.
pub fn resolved_path(path: &Path) -> PathBuf {
    let full = marvin_base::paths::resolve(path);
    match fs::canonicalize(&full) {
        Ok(real) => real,
        Err(_) => match (full.parent(), full.file_name()) {
            (Some(parent), Some(name)) => resolved_path(parent).join(name),
            _ => full,
        },
    }
}

/// `root` or below it, both already resolved.
pub fn within(root: &Path, path: &Path) -> bool {
    path.starts_with(root)
}

/// The project a tab's worktree was cut from.
fn main_of(dir: &str) -> Option<&str> {
    let (parent, tab) = dir.rsplit_once('/')?;
    let main = parent.strip_suffix("/.marvin/worktrees")?;
    (!main.is_empty() && !tab.is_empty()).then_some(main)
}

/// The folders `path`, a path of the project at `work_dir`, has to stay in.
pub fn project_roots(work_dir: &str, path: &str) -> Vec<String> {
    let dir = nodefs::normalize(work_dir);
    let full = nodefs::normalize(path);
    let mut roots = vec![dir.clone()];
    roots.extend(main_of(&dir).map(str::to_string));
    let own: Vec<String> = roots
        .iter()
        .map(|root| nodefs::normalize(&format!("{root}/.marvin")))
        .filter(|own| within(Path::new(own), Path::new(&full)))
        .collect();
    roots.extend(own);
    roots
}

/// The check on every path read for one purpose, and the ones it refused.
pub struct LinkGuard {
    work_dir: String,
    refused: RefCell<HashSet<String>>,
}

impl LinkGuard {
    pub fn new(work_dir: &str) -> LinkGuard {
        LinkGuard {
            work_dir: nodefs::normalize(work_dir),
            refused: RefCell::default(),
        }
    }

    /// False, and remembered, when `path` leads out of the project. A path
    /// with nothing behind it is allowed: there is nothing to read.
    pub fn allows(&self, path: &str) -> bool {
        let Ok(real) = nodefs::realpath_sync(path) else {
            return true;
        };
        let inside = project_roots(&self.work_dir, path).iter().any(|root| {
            nodefs::realpath_sync(root).is_ok_and(|root| within(Path::new(&root), Path::new(&real)))
        });
        if !inside {
            let name = nodefs::relative(&self.work_dir, &nodefs::normalize(path));
            self.refused.borrow_mut().insert(name);
        }
        inside
    }

    /// One line for the context per path refused.
    pub fn notices(&self) -> Vec<String> {
        let mut all: Vec<String> = self.refused.borrow().iter().cloned().collect();
        all.sort_by(|a, b| js::cmp_utf16(a, b));
        let mut lines: Vec<String> = all
            .iter()
            .take(NAMED)
            .map(|p| format!("_{p} is a link out of the project and was not read._"))
            .collect();
        if all.len() > NAMED {
            let more = all.len() - NAMED;
            lines.push(format!(
                "_{more} more links out of the project were not read._"
            ));
        }
        lines
    }
}

/// True when writing or deleting at `path` would act outside `root`: a folder
/// on the way is a link that leaves it, or `path` is a link whose target is
/// outside it or not there.
pub fn leaves_tree(root: &Path, path: &Path) -> bool {
    let base = resolved_path(root);
    let parent = path.parent().unwrap_or(path);
    if !within(&base, &resolved_path(parent)) {
        return true;
    }
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return false;
    }
    fs::canonicalize(path).map_or(true, |real| !within(&base, &real))
}

/// [`leaves_tree`] for a path of the project at `work_dir`.
pub fn leaves_project(work_dir: &Path, path: &Path) -> bool {
    let (work, full) = (work_dir.to_string_lossy(), path.to_string_lossy());
    project_roots(&work, &full)
        .iter()
        .all(|root| leaves_tree(Path::new(root), path))
}
