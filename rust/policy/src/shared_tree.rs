//! Which shell commands are unsafe when two MARVIN sessions share one working
//! tree: those that change what HEAD points at, or rewrite tracked files across
//! the whole tree. Ordinary edits are deliberately not here.

use crate::js::{self, js_re};
use crate::work;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SharedTreeRisk {
    /// Moves HEAD — every other session's files change underneath it.
    MovesHead,
    /// Rewrites commits the other session may be building on.
    RewritesHistory,
    /// Replaces tracked file contents wholesale.
    RewritesWorktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SharedTreeVerdict {
    pub risk: SharedTreeRisk,
    /// The git subcommand that matched, for the confirm card.
    pub verb: &'static str,
}

/// Would this command change the tree out from under another session?
pub fn classify_shared_tree_risk(command: &str) -> Option<SharedTreeVerdict> {
    work::classifying(|| {
        first_risk(command).or_else(|| {
            work::out_of_work().then_some(SharedTreeVerdict {
                risk: SharedTreeRisk::MovesHead,
                verb: "a command with too many parts to read",
            })
        })
    })
}

fn first_risk(command: &str) -> Option<SharedTreeVerdict> {
    use SharedTreeRisk::{MovesHead, RewritesHistory, RewritesWorktree};
    let cmd = js::trim(command);
    if !cmd.contains("git") {
        return None;
    }
    // Read-only forms that share a prefix with a mutating one, checked first.
    let read_only: [&regex::Regex; 5] = [
        js_re!(r"\bgit\s+stash\s+(list|show)\b"),
        js_re!(r"\bgit\s+worktree\s+list\b"),
        js_re!(r"\bgit\s+branch\s+(-l\b|--list\b|-a\b|--all\b|-v\b|--verbose\b|-r\b|--remotes\b)"),
        js_re!(r"\bgit\s+bisect\s+(log|view|visualize)\b"),
        js_re!(r"\bgit\s+\S+\s+(--help|-h)\b"),
    ];
    if read_only.iter().any(|re| re.is_match(cmd)) {
        return None;
    }
    let rules: [(&regex::Regex, SharedTreeRisk, &str); 14] = [
        (js_re!(r"\bgit\s+checkout\b"), MovesHead, "git checkout"),
        (js_re!(r"\bgit\s+switch\b"), MovesHead, "git switch"),
        (js_re!(r"\bgit\s+reset\b"), MovesHead, "git reset"),
        (js_re!(r"\bgit\s+pull\b"), MovesHead, "git pull"),
        (js_re!(r"\bgit\s+bisect\b"), MovesHead, "git bisect"),
        (js_re!(r"\bgit\s+rebase\b"), RewritesHistory, "git rebase"),
        (js_re!(r"\bgit\s+merge\b"), RewritesHistory, "git merge"),
        (
            js_re!(r"\bgit\s+cherry-pick\b"),
            RewritesHistory,
            "git cherry-pick",
        ),
        (
            js_re!(r"\bgit\s+commit\s+.*--amend\b"),
            RewritesHistory,
            "git commit --amend",
        ),
        (
            js_re!(r"\bgit\s+filter-branch\b"),
            RewritesHistory,
            "git filter-branch",
        ),
        (js_re!(r"\bgit\s+stash\b"), RewritesWorktree, "git stash"),
        (
            js_re!(r"\bgit\s+restore\b"),
            RewritesWorktree,
            "git restore",
        ),
        (js_re!(r"\bgit\s+am\b"), RewritesWorktree, "git am"),
        (js_re!(r"\bgit\s+apply\b"), RewritesWorktree, "git apply"),
    ];
    rules
        .iter()
        .find(|(re, _, _)| re.is_match(cmd))
        .map(|&(_, risk, verb)| SharedTreeVerdict { risk, verb })
}

/// One-line explanation of a risk class, for the confirm card.
pub fn describe_shared_tree_risk(risk: SharedTreeRisk) -> &'static str {
    match risk {
        SharedTreeRisk::MovesHead => {
            "moves HEAD, so every file in the shared tree changes underneath the other session"
        }
        SharedTreeRisk::RewritesHistory => {
            "rewrites commits the other session may already be building on"
        }
        SharedTreeRisk::RewritesWorktree => {
            "replaces tracked file contents the other session may be editing"
        }
    }
}
