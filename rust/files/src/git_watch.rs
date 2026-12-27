//! `git-watch`: the commits made since the last look at a folder.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use marvin_base::{js, proc};
use serde::Serialize;

use crate::ctx::Ctx;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub email: String,
    pub subject: String,
    pub relative_date: String,
}

fn git(ctx: &Ctx, args: &[&str], timeout: u64, max_bytes: u64) -> Option<String> {
    let mut command = marvin_base::spawn::command(
        "git",
        ctx.env
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str()),
    );
    command
        .args(args)
        .env_clear()
        .envs(ctx.env.iter().map(|(k, v)| (k, v)));
    proc::output(command, Duration::from_millis(timeout), max_bytes).ok()
}

pub fn get_current_head(ctx: &Ctx, work_dir: &str) -> Option<String> {
    let args = ["-C", work_dir, "rev-parse", "HEAD"];
    git(ctx, &args, 4000, 1024 * 1024).map(|out| js::trim(&out).to_string())
}

fn list_commits_since(ctx: &Ctx, work_dir: &str, from: &str) -> Vec<Commit> {
    let range = format!("{from}..HEAD");
    let args = [
        "-C",
        work_dir,
        "log",
        &range,
        "--pretty=format:%H%x09%an%x09%ae%x09%ar%x09%s",
    ];
    let Some(out) = git(ctx, &args, 8000, 2 * 1024 * 1024) else {
        return Vec::new();
    };
    out.split('\n')
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            let [sha, author, email, date, subject @ ..] = parts.as_slice() else {
                return None;
            };
            if subject.is_empty() || [sha, author, email, date].iter().any(|p| p.is_empty()) {
                return None;
            }
            Some(Commit {
                sha: sha.to_string(),
                short_sha: js::slice_to(sha, 7),
                author: author.to_string(),
                email: email.to_string(),
                subject: subject.join("\t"),
                relative_date: date.to_string(),
            })
        })
        .collect()
}

/// The cursors, one per folder.
#[derive(Debug, Default)]
pub struct GitWatch(Mutex<HashMap<String, String>>);

impl GitWatch {
    fn cursors(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn anchor(&self, ctx: &Ctx, work_dir: &str) {
        if let Some(head) = get_current_head(ctx, work_dir).filter(|h| !h.is_empty()) {
            self.cursors().insert(work_dir.into(), head);
        }
    }

    /// The first call for a folder anchors at HEAD and returns nothing.
    pub fn detect_new_commits(&self, ctx: &Ctx, work_dir: &str) -> Vec<Commit> {
        let prior = self.cursors().get(work_dir).cloned();
        let commits = prior.map_or_else(Vec::new, |from| list_commits_since(ctx, work_dir, &from));
        self.anchor(ctx, work_dir);
        commits
    }

    pub fn reset_commit_cursor(&self, work_dir: &str) {
        self.cursors().remove(work_dir);
    }
}
