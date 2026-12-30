//! `git-env.ts` and `git-head.ts`: reads that take no lock, and what a checkout
//! is on, read from git's own files.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::fsx;
use crate::js;

pub const OPTIONAL_LOCKS: &str = "GIT_OPTIONAL_LOCKS";

/// What a child's environment gets so that background reads take no lock. A
/// value that is already set wins.
pub fn optional_locks(current: Option<&str>) -> &str {
    current.unwrap_or("0")
}

/// Set it on a child about to be started.
pub fn reads_take_no_lock(command: &mut std::process::Command) {
    let current = std::env::var(OPTIONAL_LOCKS).ok();
    command.env(OPTIONAL_LOCKS, optional_locks(current.as_deref()));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHead {
    /// Short branch name; nothing when HEAD is detached.
    pub branch: Option<String>,
    /// Changes exactly when the commit HEAD points at does.
    pub commit: String,
    pub common_dir: PathBuf,
    pub git_dir: PathBuf,
}

fn read(path: &Path) -> Option<String> {
    fsx::read_text(path).ok().map(|t| js::trim(&t).to_string())
}

fn stamp(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(m) => format!("{}:{}", js::number_to_string(fsx::mtime_ms(&m)), m.len()),
        Err(_) => "-".into(),
    }
}

/// The commit a ref names: its loose file, or a stamp of `packed-refs`.
pub fn ref_commit(common_dir: &Path, name: &str) -> String {
    read(&common_dir.join(name))
        .unwrap_or_else(|| format!("packed {}", stamp(&common_dir.join("packed-refs"))))
}

static GITDIR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"(?mR)^gitdir:{ws}*([^\r\n]+)$", ws = js::WS)).ok());
static REF: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"^ref:{ws}*({dot}+)$", ws = js::WS, dot = js::DOT)).ok());

fn resolve(base: &Path, named: &str) -> PathBuf {
    let named = Path::new(named);
    if named.is_absolute() {
        named.to_path_buf()
    } else {
        base.join(named)
    }
}

/// Nothing when these files do not answer: no checkout, or refs kept in another
/// format.
pub fn read_git_head(cwd: &Path) -> Option<GitHead> {
    let mut git_dir = cwd.join(".git");
    if fs::metadata(&git_dir).ok()?.is_file() {
        let text = fsx::read_text(&git_dir).ok()?;
        let named = GITDIR
            .as_ref()?
            .captures(&text)?
            .get(1)?
            .as_str()
            .to_string();
        git_dir = resolve(cwd, js::trim(&named));
    }
    let head = read(&git_dir.join("HEAD")).filter(|h| !h.is_empty())?;
    if head.contains("refs/heads/.invalid") {
        return None; // reftable
    }
    let common_dir = match read(&git_dir.join("commondir")) {
        Some(common) => resolve(&git_dir, &common),
        None => git_dir.clone(),
    };
    let named = REF
        .as_ref()?
        .captures(&head)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string());
    let (branch, commit) = match named {
        None => (None, head),
        Some(name) => {
            let short = name.strip_prefix("refs/heads/").unwrap_or(&name);
            (Some(short.to_string()), ref_commit(&common_dir, &name))
        }
    };
    Some(GitHead {
        branch,
        commit,
        common_dir,
        git_dir,
    })
}

/// The id of the commit a ref names, also when it is packed. Empty for a ref
/// that is not there.
pub fn ref_id(common_dir: &Path, name: &str) -> String {
    read(&common_dir.join(name)).unwrap_or_else(|| {
        let packed = fsx::read_text(&common_dir.join("packed-refs")).unwrap_or_default();
        let name = format!(" {name}");
        let line = packed.lines().find_map(|line| line.strip_suffix(&name));
        line.unwrap_or_default().to_string()
    })
}

/// What the checkout around `cwd` is on, with the id of its commit, empty on a
/// branch without one. Read from git's files, so it costs no process.
pub fn head_commit(cwd: &Path) -> Option<GitHead> {
    let top = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    let mut head = read_git_head(top)?;
    if let Some(branch) = &head.branch {
        head.commit = ref_id(&head.common_dir, &format!("refs/heads/{branch}"));
    }
    Some(head)
}

/// How many files the index lists (bytes 8 to 11 of its header), or -1.
pub fn index_entries(git_dir: &Path) -> i64 {
    let mut header = [0u8; 12];
    let read = File::open(git_dir.join("index")).and_then(|mut f| f.read_exact(&mut header));
    match read {
        Ok(()) => i64::from(u32::from_be_bytes([
            header[8], header[9], header[10], header[11],
        ])),
        Err(_) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // git-env.test.ts
    #[test]
    fn turns_gits_optional_locks_off() {
        assert_eq!(optional_locks(None), "0");
    }

    #[test]
    fn leaves_a_value_the_user_set() {
        assert_eq!(optional_locks(Some("1")), "1");
    }

    #[test]
    fn head_from_the_files() {
        let dir = tempfile::tempdir().expect("temp");
        let git = dir.path().join("real");
        fs::create_dir_all(git.join("refs/heads/a")).expect("dirs");
        fs::write(dir.path().join(".git"), "gitdir: real\n").expect("write");
        fs::write(git.join("HEAD"), "ref: refs/heads/a/b\n").expect("write");
        fs::write(git.join("refs/heads/a/b"), "abc\n").expect("write");
        fs::write(git.join("index"), b"DIRC\0\0\0\x02\0\0\0\x07").expect("write");
        let head = read_git_head(dir.path()).expect("head");
        assert_eq!(
            (head.branch.as_deref(), head.commit.as_str()),
            (Some("a/b"), "abc")
        );
        assert_eq!(index_entries(&head.git_dir), 7);
        let below = dir.path().join("src/deep");
        fs::create_dir_all(&below).expect("dirs");
        let at = |cwd: &Path| head_commit(cwd).map(|head| head.commit);
        assert_eq!(at(&below).as_deref(), Some("abc"));
        fs::remove_file(git.join("refs/heads/a/b")).expect("remove");
        assert_eq!(at(&below).as_deref(), Some(""));
        let packed = "# pack-refs\n12 refs/heads/x/a/b\n34 refs/heads/a/b\n^56\n";
        fs::write(git.join("packed-refs"), packed).expect("write");
        assert_eq!(at(&below).as_deref(), Some("34"));
        fs::write(git.join("HEAD"), "0123\n").expect("write");
        assert_eq!(read_git_head(dir.path()).and_then(|h| h.branch), None);
        assert_eq!(read_git_head(Path::new("/nonexistent")), None);
    }
}
