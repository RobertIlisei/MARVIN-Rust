//! `integration.ts`: what merging the finished branches would do, and the turn
//! that brings a tab's branch up to date.

use std::time::Duration;

use marvin_base::js;
use marvin_sessions::meta;
use serde_json::{Value, json};

use crate::git::{GitFail, Opts};
use crate::lifecycle::count;
use crate::merge::skip_reason;
use crate::worktrees::text;
use crate::{Refused, Trees};

const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRun {
    pub verdict: &'static str,
    pub conflicts: Vec<String>,
}

fn verdict(verdict: &'static str) -> DryRun {
    DryRun {
        verdict,
        conflicts: Vec::new(),
    }
}

/// The NUL-ended output of `merge-tree --write-tree --name-only -z`: the tree,
/// one field per conflicted path, an empty field, then the messages.
fn read_merge_tree(out: &str) -> DryRun {
    let mut fields = out.split('\0');
    let tree = fields.next().unwrap_or("");
    let is_tree = tree.len() == 40 && tree.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !is_tree {
        return verdict("unknown");
    }
    DryRun {
        verdict: "conflict",
        conflicts: fields
            .take_while(|f| !f.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

pub fn sync_prompt(branch: &str, target: &str, target_head: &str, conflicts: &[String]) -> String {
    let files = if conflicts.is_empty() {
        "The dry run reports no conflicts, but the branch is behind the target.".to_string()
    } else {
        format!(
            "The dry run reports conflicts in: {}{}.",
            conflicts
                .iter()
                .take(20)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            if conflicts.len() > 20 { ", …" } else { "" }
        )
    };
    format!(
        "[sync with target] Bring your branch `{branch}` up to date with `{target}` ({}) in THIS worktree so it can be integrated cleanly. {files} Run `git merge {target}`; resolve every conflict preserving both the target's intent and this branch's, run the tests relevant to the files you touched, then commit the merge. Do not rebase, do not push, do not open a merge request. Finish with a short list of the files you resolved and how.",
        js::slice_to(target_head, 7)
    )
}

impl Trees {
    /// The exit status and output of a read.
    async fn integration_git(&self, cwd: &str, args: &[&str]) -> (i32, String) {
        let mut all = marvin_policy::read_git::READ_GIT_ARGS.to_vec();
        all.extend_from_slice(args);
        let env = [("GIT_OPTIONAL_LOCKS", "0")];
        let opts = Opts {
            env: &env,
            timeout: Some(TIMEOUT),
            ..Opts::default()
        };
        match self.git().raw(cwd, &all, opts).await {
            Ok(out) => (0, String::from_utf8_lossy(&out.stdout).into_owned()),
            Err(GitFail { stdout, code, .. }) => (code.unwrap_or(128), stdout),
        }
    }

    pub async fn dry_run_merge(&self, work_dir: &str, target: &str, branch: &str) -> DryRun {
        for name in [target, branch] {
            let commit = format!("{name}^{{commit}}");
            if self
                .integration_git(work_dir, &["rev-parse", "--verify", "--quiet", &commit])
                .await
                .0
                != 0
            {
                return verdict("unknown");
            }
        }
        let args = [
            "merge-tree",
            "--write-tree",
            "--name-only",
            "-z",
            target,
            branch,
        ];
        match self.integration_git(work_dir, &args).await {
            (0, _) => verdict("clean"),
            (1, out) => read_merge_tree(&out),
            _ => verdict("unknown"),
        }
    }

    async fn said(&self, cwd: &str, args: &[&str]) -> String {
        js::trim(&self.integration_git(cwd, args).await.1).to_string()
    }

    async fn head_branch(&self, work_dir: &str) -> (String, String) {
        let target = self
            .said(work_dir, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await;
        let target = if target.is_empty() {
            "HEAD".to_string()
        } else {
            target
        };
        (target, self.said(work_dir, &["rev-parse", "HEAD"]).await)
    }

    pub async fn preview_integration(
        &self,
        work_dir: &str,
        slugs: Option<&[String]>,
        include_open: bool,
    ) -> Result<Value, String> {
        let (target, target_head) = self.head_branch(work_dir).await;
        let available = self
            .integration_git(work_dir, &["merge-tree", "--write-tree", "HEAD", "HEAD"])
            .await
            .0
            == 0;
        let mut rows: Vec<(String, Value)> = Vec::new();
        for w in self.reconcile(work_dir, js::now_ms()).await? {
            let (slug, branch, state) = (text(&w, "slug"), text(&w, "branch"), text(&w, "state"));
            if text(&w, "kind") != "session" && slugs.is_none() {
                continue;
            }
            match slugs {
                Some(wanted) if !wanted.iter().any(|s| s == slug) => continue,
                None if state != "ready" && !(include_open && state == "session") => continue,
                _ => {}
            }
            let range = format!("{branch}..HEAD");
            let behind = js::number(&self.said(work_dir, &["rev-list", "--count", &range]).await);
            let behind = if behind.is_finite() { behind as u64 } else { 0 };
            let commits = count(&w, "commits");
            let integrable = state == "ready" || state == "session";
            let dry = if available && integrable && commits > 0 {
                self.dry_run_merge(work_dir, &target, branch).await
            } else {
                verdict("unknown")
            };
            let mut row = json!({"slug": slug, "branch": branch});
            for key in ["sessionId", "task", "state", "commits"] {
                if let Some(v) = w.get(key) {
                    row[key] = v.clone();
                }
            }
            row["added"] = w.get("added").cloned().unwrap_or(0.into());
            row["removed"] = w.get("removed").cloned().unwrap_or(0.into());
            row["behind"] = behind.into();
            row["verdict"] = if commits == 0 { "clean" } else { dry.verdict }.into();
            row["conflicts"] = dry.conflicts.into();
            if let Some(reason) = skip_reason(&w) {
                row["skipReason"] = reason.into();
            }
            rows.push((branch.to_string(), row));
        }
        rows.sort_by(|a, b| js::locale_compare(&a.0, &b.0));
        let rows: Vec<Value> = rows.into_iter().map(|(_, row)| row).collect();
        Ok(
            json!({"target": target, "targetHead": target_head, "previewAvailable": available, "rows": rows}),
        )
    }

    /// Sends a tab the turn that merges the target into its branch.
    pub async fn sync_with_target(
        &self,
        project: &str,
        session: &str,
        work_dir: &str,
    ) -> Result<Value, Refused> {
        let refuse = |status: u16, code: &str, error: &str| Refused {
            status,
            code: code.into(),
            error: error.into(),
        };
        if self.world().session_busy(session) {
            return Err(refuse(
                409,
                "turn-live",
                "a turn is already running in this tab — wait for it or stop it first",
            ));
        }
        let record = meta::read_session_meta(self.data(), project, session)
            .map_err(|e| refuse(500, "unreadable", &e.to_string()))?;
        let tree = record
            .as_ref()
            .and_then(|m| m.get("tree"))
            .filter(|t| t["mode"] == "worktree");
        let (Some(record), Some(tree)) = (record.as_ref(), tree) else {
            return Err(refuse(
                409,
                "not-isolated",
                "this tab has no worktree to sync",
            ));
        };
        if !meta::resolve_session_cwd(record).1 {
            return Err(refuse(
                409,
                "worktree-missing",
                "the tab's worktree is missing",
            ));
        }
        let branch = self
            .find_session_worktree(work_dir, session)
            .and_then(|w| w.get("branch").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| tree["branch"].as_str().unwrap_or("").to_string());
        let (target, target_head) = self.head_branch(work_dir).await;
        if branch == target {
            return Err(refuse(
                409,
                "same-branch",
                "the tab is on the target branch already",
            ));
        }
        let dry = self.dry_run_merge(work_dir, &target, &branch).await;
        let prompt = sync_prompt(&branch, &target, &target_head, &dry.conflicts);
        self.world()
            .resume_session(project, session, &prompt)
            .await?;
        Ok(json!({"ok": true, "turnDispatched": true, "branch": branch, "target": target}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_as_git_has_them() {
        let tree = "0".repeat(40);
        let out = format!("{tree}\0 a \"b\".txt\0é\0\01\0x\0Auto-merging\n\0");
        assert_eq!(read_merge_tree(&out).conflicts, [" a \"b\".txt", "é"]);
        assert_eq!(read_merge_tree("fatal\0x\0").verdict, "unknown");
    }
}
