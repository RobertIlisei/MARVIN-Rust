//! The data folder and what lives in it (`paths.ts`). Here the folder is
//! handed in by whoever knows it, never taken from a home directory.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir(pub PathBuf);

impl DataDir {
    pub fn projects(&self) -> PathBuf {
        self.0.join("projects.json")
    }
    /// Nothing for an id that may not name a folder, so that no caller can
    /// build a path that leaves the data folder.
    pub fn sessions_dir(&self, project_id: &str) -> Option<PathBuf> {
        is_safe_project_dir(project_id).then(|| self.0.join("sessions").join(project_id))
    }
    /// The transcript. A new one needs a safe id; a file that is already there
    /// under another name (copied by hand, a sync conflict) is listed, so it
    /// stays readable.
    pub fn session_file(&self, project_id: &str, session_id: &str) -> Option<PathBuf> {
        if session_id.contains(['/', '\0']) {
            return None;
        }
        let file = self
            .sessions_dir(project_id)?
            .join(format!("{session_id}.jsonl"));
        (is_safe_id(session_id) || file.exists()).then_some(file)
    }
    pub fn session_meta_file(&self, project_id: &str, session_id: &str) -> Option<PathBuf> {
        let dir = self.sessions_dir(project_id)?;
        is_safe_id(session_id).then(|| dir.join(format!("{session_id}.meta.json")))
    }
}

/// `/^[A-Za-z0-9._-]+$/` without `..`.
fn safe_name(id: &str) -> bool {
    !id.is_empty()
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The id rule of every per-session store: 1..128 of `[A-Za-z0-9._-]`, no `..`.
pub fn is_safe_id(id: &str) -> bool {
    id.len() <= 128 && safe_name(id)
}

/// A project id as a folder name. It is the slug of the project's path, so a
/// deeply nested project is longer than 128; the file system's limit applies.
pub fn is_safe_project_dir(id: &str) -> bool {
    id != "." && id.len() <= 255 && safe_name(id)
}

/// `path.resolve` for an absolute path: `.` and `..` removed, nothing followed.
pub fn resolve(path: &Path) -> PathBuf {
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

/// `resolve(path)` of a path that may be relative.
pub fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return resolve(path);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    resolve(&cwd.join(path))
}
