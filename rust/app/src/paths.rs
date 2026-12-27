//! "Is this folder that folder, inside it, or around it?" Answered by file
//! identity (so links, letter case and macOS firmlinks do not matter) and by
//! name (so folders that do not exist yet are covered too).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// `.` and `..` removed without looking at the disk, as Node's `path.resolve`.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Every link followed, also dangling ones; missing parts are kept as written.
pub fn follow_links(path: &Path) -> PathBuf {
    let mut todo: VecDeque<OsString> = path
        .components()
        .map(|c| c.as_os_str().to_os_string())
        .collect();
    let mut out = PathBuf::new();
    let mut hops = 0;
    while let Some(part) = todo.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::CurDir) | None => {}
            Some(Component::ParentDir) => {
                out.pop();
            }
            _ => {
                out.push(&part);
                if hops < 64
                    && let Ok(target) = std::fs::read_link(&out)
                {
                    hops += 1;
                    out.pop();
                    for c in target.components().rev() {
                        todo.push_front(c.as_os_str().to_os_string());
                    }
                }
            }
        }
    }
    out
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

fn folded(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

fn resolved_within(path: &Path, parent: &Path) -> bool {
    if folded(path).starts_with(&folded(parent)) {
        return true;
    }
    identity(parent).is_some_and(|id| path.ancestors().any(|a| identity(a) == Some(id)))
}

fn readings(path: &Path) -> [PathBuf; 2] {
    // `a/link/..` means one thing to Node's resolve and another to the kernel.
    [follow_links(&lexical(path)), follow_links(path)]
}

/// `path` is `parent` or lies inside it.
pub fn within(path: &Path, parent: &Path) -> bool {
    let parent = follow_links(&lexical(parent));
    readings(path).iter().any(|p| resolved_within(p, &parent))
}

/// The two folders are the same, or one lies inside the other.
pub fn overlaps(a: &Path, b: &Path) -> bool {
    let b = follow_links(&lexical(b));
    readings(a)
        .iter()
        .any(|a| resolved_within(a, &b) || resolved_within(&b, a))
}
