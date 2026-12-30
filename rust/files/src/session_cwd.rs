//! `session-cwd.ts`: a registered project folder, or a registered worktree of
//! one that git still lists. Never an arbitrary folder.

use marvin_base::spawn::Start as _;
use std::process::Stdio;

use marvin_base::{fsx, json};
use serde_json::Value;

use crate::ctx::Ctx;
use crate::nodefs;
use crate::projects::{self, Thrown};

#[derive(Debug, Clone, PartialEq)]
pub struct SessionCwd {
    pub work_dir: String,
    pub cwd: String,
    pub worktree: Option<Value>,
}

/// The status and text of a refusal.
pub type Refused = (u16, &'static str);

/// `canonical(p)`: `realpathSync`, or `p` itself.
fn canonical(path: &str) -> String {
    nodefs::realpath_sync(path).unwrap_or_else(|_| path.to_string())
}

/// `listWorktrees`: a record file inside the project, so any shape at all.
fn worktree_records(work_dir: &str) -> Vec<Value> {
    let file = std::path::Path::new(work_dir).join(".marvin/worktrees.json");
    fsx::read_text(&file)
        .ok()
        .and_then(|t| json::parse(&t))
        .and_then(|v| v.get("worktrees").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// The folders `git worktree list` names, canonical.
fn checkout_paths(ctx: &Ctx, work_dir: &str) -> Vec<String> {
    let output = marvin_base::spawn::command(
        "git",
        ctx.env
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str()),
    )
    .args(["worktree", "list", "--porcelain"])
    .env_clear()
    .envs(ctx.env.iter().map(|(k, v)| (k, v)))
    .current_dir(work_dir)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .start_output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .split('\n')
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(|l| canonical(marvin_base::js::trim(l)))
        .collect()
}

/// Blocking: it reads files and may run git.
pub fn validate_session_cwd(
    ctx: &Ctx,
    raw: Option<&str>,
) -> Result<Result<SessionCwd, Refused>, Thrown> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Ok(Err((400, "cwd is required")));
    };
    if !raw.starts_with('/') {
        return Ok(Err((400, "cwd must be an absolute path")));
    }
    let resolved = nodefs::normalize(raw);
    let listed = projects::list_projects(&ctx.data_dir)?;
    let mut work_dirs = Vec::with_capacity(listed.len());
    for record in &listed {
        let work_dir = projects::resolved_work_dir(ctx, record)?;
        if work_dir == resolved {
            return Ok(Ok(SessionCwd {
                work_dir: resolved.clone(),
                cwd: resolved,
                worktree: None,
            }));
        }
        work_dirs.push(work_dir);
    }
    let target = canonical(&resolved);
    for work_dir in work_dirs {
        // A session worktree always lives under its project.
        if !resolved.starts_with(&format!("{work_dir}/")) {
            continue;
        }
        let found = worktree_records(&work_dir).into_iter().find_map(|w| {
            let path = w.get("path")?.as_str()?.to_string();
            (canonical(&path) == target).then_some((w, path))
        });
        let Some((record, path)) = found else {
            continue;
        };
        if !checkout_paths(ctx, &work_dir).contains(&path) {
            return Ok(Err((
                409,
                "The folder of this tab's own working copy is gone.",
            )));
        }
        return Ok(Ok(SessionCwd {
            work_dir,
            cwd: path,
            worktree: Some(record),
        }));
    }
    Ok(Err((403, marvin_base::projects::NOT_OPENED)))
}
