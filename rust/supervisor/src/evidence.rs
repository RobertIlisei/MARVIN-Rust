//! Whether a file of the main checkout is evidence: only when it says what the
//! commit there says, and said before the tab started. A tab can write any
//! other file, and can get its own work committed there.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use marvin_base::{proc, sha1, spawn};
use sha2::{Digest, Sha256};

use crate::policy::Tab;

const GIT_LIMIT: Duration = Duration::from_secs(5);
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MARVIN_DIR: &str = ".marvin";

const OUTSIDE: &str = "a link leads out of the project";
const MARVIN: &str = "in .marvin, where the tabs write";
const NO_COMMIT: &str = "not committed in the main checkout";
const CHANGED: &str = "changed since the main checkout's commit";
const SINCE: &str = "changed since this tab started, or not known to be older";
const UNREADABLE: &str = "too large or unreadable, so not compared with the commit";

/// `GIT_DIR` and its like would answer for another repository.
static GIT_VARS: LazyLock<Vec<String>> = LazyLock::new(|| {
    std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.starts_with("GIT_"))
        .collect()
});

/// What git reads in the main checkout, or nothing.
pub(crate) fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut run = spawn::command("git", None);
    for name in GIT_VARS.iter() {
        run.env_remove(name);
    }
    run.current_dir(root)
        // `git replace` can show another content under the same id.
        .args(["--no-replace-objects", "--literal-pathspecs"])
        .args(args);
    let said = proc::output(run, GIT_LIMIT, 1024).ok()?;
    Some(said.trim().to_string()).filter(|said| !said.is_empty())
}

/// The id git gave the content of `rel` in this commit.
fn id_at(root: &Path, commit: &str, rel: &str) -> Option<String> {
    let name = format!("{commit}:./{rel}");
    git(root, &["rev-parse", "--verify", "-q", &name])
}

/// The commit held this content before the tab could have put it there: at the
/// commit its worktree was cut from, and last touched before the tab started,
/// which also holds for a worktree cut anew when a tab is opened again.
fn before_tab(root: &Path, rel: &str, id: &str, tab: &Tab) -> bool {
    if tab.root.is_some() {
        // A branch's name would move with what the tab gets merged.
        let same = tab
            .base
            .filter(|b| matches!(b.len(), 40 | 64) && b.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|base| id_at(root, base, rel))
            .is_some_and(|then| then == id);
        if !same {
            return false;
        }
    }
    let last = ["log", "-1", "--no-show-signature", "--format=%ct", "HEAD"];
    let last = git(root, &[&last[..], &["--", rel]].concat());
    // Git's whole second lies before the start.
    last.and_then(|at| at.parse::<i64>().ok())
        .zip(tab.started_at)
        .is_some_and(|(at, started)| at < started.div_euclid(1000))
}

/// The id git gives this content. Worked out here and not asked of git, whose
/// index flags and filters are settings a tab can change.
fn content_id(content: &[u8], sha256: bool) -> String {
    let mut blob = format!("blob {}\0", content.len()).into_bytes();
    blob.extend_from_slice(content);
    if sha256 {
        format!("{:x}", Sha256::digest(&blob))
    } else {
        sha1::hex(&blob)
    }
}

/// Nothing when `file`, followed through links, is in the main checkout, holds
/// what its commit holds, and did so before the tab. Otherwise why it proves
/// nothing. At most three calls of git.
pub(crate) fn not_committed(root: &str, file: &Path, tab: Option<&Tab>) -> Option<&'static str> {
    let (Ok(root), Ok(real)) = (std::fs::canonicalize(root), std::fs::canonicalize(file)) else {
        return Some(UNREADABLE);
    };
    let Ok(rel) = real.strip_prefix(&root) else {
        return Some(OUTSIDE);
    };
    let Some((rel, id)) = rel
        .to_str()
        .and_then(|rel| Some((rel, id_at(&root, "HEAD", rel)?)))
    else {
        return Some(NO_COMMIT);
    };
    if !std::fs::metadata(&real).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES) {
        return Some(UNREADABLE);
    }
    let Ok(content) = std::fs::read(&real) else {
        return Some(UNREADABLE);
    };
    if content_id(&content, id.len() == 64) != id {
        return Some(CHANGED);
    }
    tab.is_some_and(|tab| !before_tab(&root, rel, &id, tab))
        .then_some(SINCE)
}

/// As [`not_committed`], for a file a ground names by its path. `.marvin` holds
/// the tabs' worktrees, plans, facts and backlog.
pub(crate) fn not_evidence(root: &str, file: &Path, tab: Option<&Tab>) -> Option<&'static str> {
    let in_marvin = |root: &Path, file: &Path| {
        file.strip_prefix(root)
            .ok()
            .and_then(|rel| rel.components().next())
            .is_some_and(|first| first.as_os_str().eq_ignore_ascii_case(MARVIN_DIR))
    };
    let real = std::fs::canonicalize(root)
        .ok()
        .zip(std::fs::canonicalize(file).ok());
    if in_marvin(Path::new(root), file) || real.is_some_and(|(root, file)| in_marvin(&root, &file))
    {
        return Some(MARVIN);
    }
    not_committed(root, file, tab)
}
