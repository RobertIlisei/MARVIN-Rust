//! Policy for user-initiated git operations from the Source Control panel
//! (ADR-0012). Same shape as the other channels (auto / confirm / deny).

use serde::{Deserialize, Serialize};

use crate::argv_guards::{is_safe_ref, is_safe_remote};
use crate::js;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscardMode {
    /// Overwrites uncommitted edits.
    Working,
    /// Unstages.
    Staged,
    /// DELETES files git has never seen.
    Untracked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PushForce {
    None,
    WithLease,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PullStrategy {
    FfOnly,
    Rebase,
    Merge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StashAction {
    Push,
    Pop,
    Apply,
    Drop,
}

impl StashAction {
    fn name(self) -> &'static str {
        match self {
            StashAction::Push => "push",
            StashAction::Pop => "pop",
            StashAction::Apply => "apply",
            StashAction::Drop => "drop",
        }
    }
}

/// What git has begun in a checkout and not finished. A commit made meanwhile
/// ends it, or becomes a part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenOperation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    /// `git am`.
    Am,
}

impl OpenOperation {
    fn says(self) -> &'static str {
        match self {
            OpenOperation::Merge => {
                "a merge is open in this checkout; this commit concludes it with everything that is staged"
            }
            OpenOperation::Rebase => {
                "a rebase is open in this checkout; this commit becomes a part of it, and the rebase stays open"
            }
            OpenOperation::CherryPick => {
                "a cherry-pick is open in this checkout; this commit concludes it with everything that is staged"
            }
            OpenOperation::Revert => {
                "a revert is open in this checkout; this commit concludes it with everything that is staged"
            }
            OpenOperation::Am => {
                "patches are being applied in this checkout (git am); this commit goes between them, and git am stays open"
            }
        }
    }
}

/// Equality is the structural op check of the confirm registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum GitOp {
    Stage {
        paths: Vec<String>,
    },
    Unstage {
        paths: Vec<String>,
    },
    Discard {
        paths: Vec<String>,
        mode: DiscardMode,
    },
    Commit {
        message: String,
        amend: bool,
        has_pushed_head: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation: Option<OpenOperation>,
    },
    BranchCreate {
        name: String,
        from: String,
    },
    BranchSwitch {
        name: String,
        working_tree_clean: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detach: Option<bool>,
    },
    BranchDelete {
        name: String,
        merged: bool,
        is_current: bool,
    },
    Push {
        force: PushForce,
        branch: String,
        upstream_ahead: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        set_upstream: Option<bool>,
    },
    Pull {
        strategy: PullStrategy,
    },
    Fetch {
        remote: String,
    },
    Stash {
        action: StashAction,
        entry_count: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GitWriteClass {
    Auto,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GitWriteSeverity {
    Warn,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitWriteDecision {
    pub class: GitWriteClass,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<GitWriteSeverity>,
}

fn auto(reason: impl Into<String>) -> GitWriteDecision {
    GitWriteDecision {
        class: GitWriteClass::Auto,
        reason: reason.into(),
        severity: None,
    }
}

fn deny(reason: impl Into<String>) -> GitWriteDecision {
    GitWriteDecision {
        class: GitWriteClass::Deny,
        reason: reason.into(),
        severity: None,
    }
}

fn confirm(reason: impl Into<String>, severity: GitWriteSeverity) -> GitWriteDecision {
    GitWriteDecision {
        class: GitWriteClass::Confirm,
        reason: reason.into(),
        severity: Some(severity),
    }
}

/// Classify a user-initiated git op. Re-runs the ref / remote guards.
pub fn git_write_policy(op: &GitOp) -> GitWriteDecision {
    use GitWriteSeverity::{Danger, Warn};
    match op {
        GitOp::Stage { paths } => {
            if paths.is_empty() {
                return deny("stage: empty path list");
            }
            auto("stage adds to the index; reversible via unstage")
        }
        GitOp::Unstage { paths } => {
            if paths.is_empty() {
                return deny("unstage: empty path list");
            }
            auto("unstage removes from the index; working tree unchanged")
        }
        GitOp::Discard { paths, mode } => {
            if paths.is_empty() {
                return deny("discard: empty path list");
            }
            match mode {
                DiscardMode::Staged => {
                    auto("discard --staged moves changes back to the working tree; reversible")
                }
                // No reflog entry and no object: nothing to recover from.
                DiscardMode::Untracked => confirm(
                    format!(
                        "deleting {} untracked file(s) is permanent — git has no copy of them",
                        paths.len()
                    ),
                    Danger,
                ),
                DiscardMode::Working => confirm(
                    format!(
                        "discarding working-tree changes to {} file(s) is not recoverable without a reflog",
                        paths.len()
                    ),
                    Warn,
                ),
            }
        }
        GitOp::Commit {
            message,
            amend,
            has_pushed_head,
            operation,
        } => {
            if js::trim(message).is_empty() && !amend {
                return deny("commit: empty message");
            }
            let open = operation.map(OpenOperation::says);
            if *amend && *has_pushed_head {
                let rewrites =
                    "amending a commit that has already been pushed rewrites shared history";
                return confirm(
                    open.map_or(rewrites.to_string(), |open| {
                        format!("{rewrites}; and {open}")
                    }),
                    Danger,
                );
            }
            if let Some(open) = open {
                return confirm(open, Warn);
            }
            auto("commit is reversible via `git reset HEAD@{1}`")
        }
        GitOp::BranchCreate { name, from } => {
            if !is_safe_ref(name) {
                return deny(format!("branch-create: invalid branch name `{name}`"));
            }
            if !is_safe_ref(from) {
                return deny(format!("branch-create: invalid source ref `{from}`"));
            }
            auto("branch-create is reversible via branch-delete")
        }
        GitOp::BranchSwitch {
            name,
            working_tree_clean,
            detach,
        } => {
            if !is_safe_ref(name) {
                return deny(format!("branch-switch: invalid branch name `{name}`"));
            }
            let detach = detach.unwrap_or(false);
            if !working_tree_clean {
                // A confirm, not a deny (ADR-0012 amendment): git carries the
                // changes and refuses on its own when one would be lost.
                let extra = if detach {
                    " — and a detached checkout leaves HEAD off any branch"
                } else {
                    ""
                };
                return confirm(
                    format!(
                        "uncommitted changes will carry over to `{name}`; git refuses the switch itself if any would be overwritten{extra}"
                    ),
                    Warn,
                );
            }
            if detach {
                return confirm(
                    format!(
                        "checking out `{name}` detached leaves HEAD off any branch — new commits there are unreachable once you switch away"
                    ),
                    Warn,
                );
            }
            auto("branch-switch on a clean tree is reversible")
        }
        GitOp::BranchDelete {
            name,
            merged,
            is_current,
        } => {
            if !is_safe_ref(name) {
                return deny(format!("branch-delete: invalid branch name `{name}`"));
            }
            if *is_current {
                return deny("branch-delete: cannot delete the current branch");
            }
            if !merged {
                return confirm(
                    format!(
                        "branch `{name}` has unmerged commits that will be unreachable without a reflog"
                    ),
                    Danger,
                );
            }
            auto("branch-delete of a merged branch is safe")
        }
        GitOp::Push {
            force,
            branch,
            upstream_ahead,
            ..
        } => {
            if !is_safe_ref(branch) {
                return deny(format!("push: invalid branch name `{branch}`"));
            }
            match force {
                // Non-negotiable. Users who need this go to the terminal.
                PushForce::Plain => deny(
                    "push --force is not available from the panel; use the terminal if you truly need it",
                ),
                PushForce::WithLease => confirm(
                    "push --force-with-lease rewrites the remote branch if the lease matches",
                    Danger,
                ),
                PushForce::None if *upstream_ahead > 0 => confirm(
                    format!(
                        "upstream is ahead by {upstream_ahead} commit(s); a regular push will fail — pull first"
                    ),
                    Warn,
                ),
                PushForce::None => auto("push is a remote read/write; no local data loss"),
            }
        }
        GitOp::Pull { strategy } => match strategy {
            PullStrategy::FfOnly => {
                auto("pull --ff-only fails cleanly on divergence; safe default")
            }
            PullStrategy::Rebase => confirm(
                "pull --rebase rewrites local commits on top of upstream",
                Warn,
            ),
            PullStrategy::Merge => confirm(
                "pull --merge creates a merge commit; confirm the strategy",
                Warn,
            ),
        },
        GitOp::Fetch { remote } => {
            if !is_safe_remote(remote) {
                return deny(format!("fetch: invalid remote name `{remote}`"));
            }
            auto("fetch is read-only on local refs")
        }
        GitOp::Stash {
            action,
            entry_count,
        } => {
            if *action == StashAction::Push {
                return auto("stash push is reversible via stash pop");
            }
            if *entry_count == 0 {
                return deny(format!("stash {}: no stash entries", action.name()));
            }
            if *action == StashAction::Drop {
                return confirm(
                    "dropping a stash entry discards it; recovery needs a dangling-commit hunt",
                    Danger,
                );
            }
            auto(format!(
                "stash {} restores changes into the working tree",
                action.name()
            ))
        }
    }
}
