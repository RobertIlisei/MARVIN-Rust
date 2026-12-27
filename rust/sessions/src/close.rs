//! `session-close.ts`, the decision half: what closing a tab does with its
//! worktree and what it answers. The git work is the caller's (`Trees`), and so
//! are the session's lock, the sweep, the follows and the announcement.

use marvin_base::js;
use marvin_base::paths::DataDir;
use serde_json::{Value, json};

use crate::meta;
use crate::transcript::Unreadable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    Merge,
    Keep,
    Discard,
}

impl CloseAction {
    pub fn as_str(self) -> &'static str {
        match self {
            CloseAction::Merge => "merge",
            CloseAction::Keep => "keep",
            CloseAction::Discard => "discard",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub slug: String,
    pub branch: String,
    pub path: String,
}

/// The worktree operations of `worktrees.ts` a close needs.
pub trait Trees {
    /// The registry's record bound to the session, else one recovered from the
    /// meta's tree.
    fn find(&mut self, session_id: &str, meta_tree: Option<&Value>) -> Option<Tree>;
    fn mark_closed(&mut self, session_id: &str);
    fn reopen(&mut self, session_id: &str);
    /// Takes MARVIN's own symlinks out of the tab's work.
    fn exclude_symlinks(&mut self, tree: &Tree);
    fn has_work(&mut self, tree: &Tree) -> bool;
    fn commit_work(&mut self, tree: &Tree) -> Result<(), String>;
    fn merge(&mut self, tree: &Tree) -> Result<String, String>;
    fn discard(&mut self, tree: &Tree) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy)]
pub struct Close<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    pub action: CloseAction,
    pub commit_first: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CloseResult {
    pub status: u16,
    pub body: Value,
}

fn answer(status: u16, body: Value) -> CloseResult {
    CloseResult { status, body }
}

/// Run under the session's lock. A status of 200 means the tab is closed: the
/// caller then drops its file snapshots, ends its follows and announces it.
pub fn close_session(
    data: &DataDir,
    close: Close,
    turn_live: bool,
    trees: &mut dyn Trees,
    now_ms: i64,
) -> Result<CloseResult, Unreadable> {
    let Close {
        project_id,
        session_id,
        action,
        commit_first,
    } = close;
    if turn_live {
        return Ok(answer(
            409,
            json!({"error": "a turn is running in this tab — stop it first", "code": "turn-live"}),
        ));
    }
    let record = meta::read_session_meta(data, project_id, session_id)?;
    let worktree = record
        .as_ref()
        .and_then(|m| m.get("tree"))
        .filter(|t| t.get("mode").and_then(Value::as_str) == Some("worktree"));
    let closed = [("closedAt", Some(Value::from(js::iso(now_ms))))];
    let Some(tree) = trees.find(session_id, worktree) else {
        if let Some(worktree) = worktree
            && action == CloseAction::Merge
        {
            let branch = worktree.get("branch").cloned().unwrap_or_default();
            let name = branch.as_str().unwrap_or_default();
            return Ok(answer(
                409,
                json!({
                    "error": format!("this tab's worktree ({name}) has no registry record and could not be recovered — nothing was merged"),
                    "code": "worktree-lost",
                    "branch": branch,
                }),
            ));
        }
        if record.is_some() {
            meta::update_session_meta(data, project_id, session_id, &closed, now_ms)?;
        }
        return Ok(answer(
            200,
            json!({"ok": true, "worktree": null, "message": "closed"}),
        ));
    };

    trees.mark_closed(session_id);
    let mut message = format!("kept {}", tree.branch);
    let commit = |trees: &mut dyn Trees| {
        trees.commit_work(&tree).map_err(|why| {
            trees.reopen(session_id);
            answer(
                409,
                json!({"error": format!("could not commit the worktree: {why}"), "code": "commit-failed", "branch": tree.branch}),
            )
        })
    };
    match action {
        CloseAction::Merge => {
            trees.exclude_symlinks(&tree);
            if trees.has_work(&tree) {
                if !commit_first {
                    trees.reopen(session_id);
                    return Ok(answer(
                        409,
                        json!({"error": "the worktree has uncommitted changes", "code": "worktree-dirty", "branch": tree.branch}),
                    ));
                }
                if let Err(refused) = commit(trees) {
                    return Ok(refused);
                }
            }
            match trees.merge(&tree) {
                Ok(merged) => message = merged,
                Err(why) => {
                    trees.reopen(session_id);
                    return Ok(answer(
                        409,
                        json!({"error": why, "code": "merge-failed", "branch": tree.branch}),
                    ));
                }
            }
        }
        CloseAction::Discard => match trees.discard(&tree) {
            Ok(discarded) => message = discarded,
            Err(why) => {
                // An open tab stays open with its tree; a kept one stays closed.
                if record
                    .as_ref()
                    .and_then(|m| m.get("closedAt"))
                    .is_none_or(Value::is_null)
                {
                    trees.reopen(session_id);
                }
                return Ok(answer(409, json!({"error": why, "code": "discard-failed"})));
            }
        },
        CloseAction::Keep if commit_first && trees.has_work(&tree) => {
            // The kept branch holds the work, so nothing kept is lost.
            trees.exclude_symlinks(&tree);
            if let Err(refused) = commit(trees) {
                return Ok(refused);
            }
            message = format!("kept {} with its changes committed", tree.branch);
        }
        CloseAction::Keep => {}
    }
    if record.is_some() {
        meta::update_session_meta(data, project_id, session_id, &closed, now_ms)?;
    }
    Ok(answer(
        200,
        json!({
            "ok": true,
            "worktree": {"slug": tree.slug, "branch": tree.branch, "action": action.as_str()},
            "message": message,
        }),
    ))
}
