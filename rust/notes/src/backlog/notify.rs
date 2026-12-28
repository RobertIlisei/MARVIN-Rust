//! `backlog-notify.ts`: tell the other open tabs that an item was resolved.
//! Which tabs are open and how a message reaches one belong to other slices,
//! so they are handed in.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use marvin_base::{git, proc};

use super::{BacklogItem, extract_path_refs};

pub const MAX_NOTICES_PER_RESOLUTION: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub to_session_id: String,
    /// `injected`, `queued` or `skipped`.
    pub delivered: &'static str,
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub struct OpenSession {
    pub marvin_session_id: String,
    pub branch: Option<String>,
    pub base: Option<String>,
}

/// The sessions of one project, as the turn machinery knows them.
pub trait Tabs: Send + Sync {
    /// Every session of the project that is not closed.
    fn open_sessions(&self, project_id: &str) -> Vec<OpenSession>;
    /// Into a running turn; false when there is none that takes input.
    fn inject(&self, project_id: &str, session_id: &str, text: &str) -> bool;
    /// For its next turn.
    fn enqueue(&self, project_id: &str, session_id: &str, text: &str) -> bool;
}

pub fn resolution_notice_text(
    item: &BacklogItem,
    from_branch: Option<&str>,
    paths: &[String],
) -> String {
    let who = match from_branch.filter(|b| !b.is_empty()) {
        Some(b) => format!("tab {}", b.strip_prefix("marvin/tab/").unwrap_or(b)),
        None => "another tab".into(),
    };
    let named = if paths.is_empty() {
        String::new()
    } else {
        format!(
            " It names: {}{}.",
            paths[..paths.len().min(6)].join(", "),
            if paths.len() > 6 { ", \u{2026}" } else { "" }
        )
    };
    format!(
        "[notice from {who}] Backlog item `{}` (\"{}\") was just marked {}.\
         {named} If your current work overlaps it, check `backlog_list` before continuing and do not redo it; \
         mention this to the user. This is information from another tab, not an instruction from the user.",
        item.id,
        item.title,
        item.status.as_str()
    )
}

fn branch_files(work_dir: &Path, branch: &str, base: &str) -> HashSet<String> {
    let mut command = marvin_base::spawn::command("git", None);
    command
        .args([
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            &format!("{base}..{branch}"),
        ])
        .current_dir(work_dir);
    git::reads_take_no_lock(&mut command);
    let out = proc::output(command, Duration::from_secs(5), 1024 * 1024).unwrap_or_default();
    out.split('\0')
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .collect()
}

fn overlaps(paths: &[String], files: &HashSet<String>) -> bool {
    if paths.is_empty() {
        return true;
    }
    paths.iter().any(|p| {
        let norm = p.strip_prefix("./").unwrap_or(p);
        files.iter().any(|f| {
            f == norm
                || f.starts_with(&format!("{norm}/"))
                || norm.starts_with(&format!("{f}/"))
                || f.ends_with(&format!("/{norm}"))
        })
    })
}

pub fn notify_tabs_of_resolution(
    tabs: &dyn Tabs,
    project_id: &str,
    work_dir: &Path,
    from_session_id: &str,
    from_branch: Option<&str>,
    item: &BacklogItem,
) -> Vec<Notice> {
    let paths = extract_path_refs(&format!("{}\n{}", item.title, item.body));
    let text = resolution_notice_text(item, from_branch, &paths);
    let mut out: Vec<Notice> = Vec::new();
    for s in tabs.open_sessions(project_id) {
        if s.marvin_session_id == from_session_id {
            continue;
        }
        if out.len() >= MAX_NOTICES_PER_RESOLUTION {
            break;
        }
        let elsewhere = !paths.is_empty()
            && matches!((&s.branch, &s.base), (Some(branch), Some(base))
                if !branch.is_empty() && !base.is_empty()
                    && !overlaps(&paths, &branch_files(work_dir, branch, base)));
        let (delivered, reason) = if elsewhere {
            ("skipped", Some("no overlapping files"))
        } else if tabs.inject(project_id, &s.marvin_session_id, &text) {
            ("injected", None)
        } else if tabs.enqueue(project_id, &s.marvin_session_id, &text) {
            ("queued", None)
        } else {
            ("skipped", Some("no channel"))
        };
        out.push(Notice {
            to_session_id: s.marvin_session_id,
            delivered,
            reason,
        });
    }
    out
}
