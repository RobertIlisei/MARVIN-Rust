//! The turn core's view of `marvin-trees`: what the chat route does about a
//! tab's tree, and the snapshot around a turn.

use std::path::{Path, PathBuf};

use marvin_base::js;
use marvin_trees::Trees;
use marvin_trees::checkpoints::Key;
use marvin_trees::rewind::{BEFORE_DEADLINE, Tab, user_has_hooks};
use marvin_trees::rewind_git::Limits;
use marvin_trees::worktrees::text;
use serde_json::{Value, json};

use crate::host::{BoxFuture, NewTree};

/// The user's `settings.json`.
fn user_settings() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".claude")))?;
    Some(dir.join("settings.json"))
}

/// Which tree a tab gets.
enum Want<'a> {
    New,
    /// A new one in place of a closed tab's: that branch is merged or gone.
    Fresh,
    /// The closed tab's own branch, whose checkout is gone.
    Own(&'a Value),
}

/// A prepared tree for the tab, and the telemetry of the chat route.
async fn cut(
    trees: &Trees,
    work_dir: &str,
    session: &str,
    title: Option<&str>,
    want: Want<'_>,
) -> Result<NewTree, String> {
    let replace = matches!(want, Want::Fresh);
    let made = if let Want::Own(tree) = want {
        trees
            .check_out_prepared_again(work_dir, session, tree)
            .await?
    } else {
        trees
            .create_prepared_session_worktree(work_dir, session, title, replace)
            .await?
    };
    let record = &made.record;
    let report = &made.setup;
    let mut tree = json!({"mode": "worktree"});
    for key in ["slug", "path", "branch", "base"] {
        tree[key] = text(record, key).into();
    }
    if !text(record, "baseRef").is_empty() {
        tree["baseRef"] = text(record, "baseRef").into();
    }
    let mut setup = json!({"symlinked": report.symlinked, "copied": report.copied,
        "skipped": report.skipped.len(), "detected": made.detected});
    if !made.sparse_exclude.is_empty() {
        setup["sparseExclude"] = made.sparse_exclude.clone().into();
    }
    if !report.not_applied.is_empty() {
        setup["notApplied"] = report.not_applied.clone().into();
    }
    if report.git_unanswered {
        setup["gitUnanswered"] = true.into();
    }
    let mut event = json!({"kind": "worktree.session.created", "marvinSessionId": session,
        "slug": text(record, "slug"), "branch": text(record, "branch")});
    if replace {
        event["kind"] = "worktree.session.recut".into();
    } else {
        event["detected"] = made.detected.into();
        event["symlinked"] = report.symlinked.len().into();
        event["copied"] = report.copied.len().into();
        event["skipped"] = report.skipped.len().into();
        event["sparse"] = made.sparse_exclude.len().into();
    }
    trees.world().telemetry(event);
    Ok(NewTree {
        cwd: text(record, "path").to_string(),
        tree,
        setup: (!replace).then_some(setup),
        fresh: replace,
    })
}

impl crate::host::Trees for Trees {
    fn create<'a>(
        &'a self,
        work_dir: &'a str,
        session: &'a str,
        title: Option<&'a str>,
    ) -> BoxFuture<'a, Result<NewTree, String>> {
        Box::pin(cut(self, work_dir, session, title, Want::New))
    }

    fn reopen<'a>(
        &'a self,
        work_dir: &'a str,
        session: &'a str,
        tree: &'a Value,
        title: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Option<NewTree>, String>> {
        Box::pin(async move {
            let all = self.reconcile(work_dir, js::now_ms()).await?;
            let record = all
                .iter()
                .find(|w| text(w, "kind") == "session" && text(w, "sessionId") == session);
            let merged = record.is_some_and(|w| text(w, "state") == "merged");
            let present = tree["path"].as_str().is_some_and(|p| Path::new(p).exists());
            // The registry follows a branch that was renamed.
            let branch = record.map_or_else(
                || tree["branch"].as_str().unwrap_or_default(),
                |w| text(w, "branch"),
            );
            if merged || (!present && !self.has_branch(work_dir, branch).await?) {
                let fresh = cut(self, work_dir, session, title, Want::Fresh).await?;
                return Ok(Some(fresh));
            }
            let again = if present {
                None
            } else {
                Some(cut(self, work_dir, session, title, Want::Own(tree)).await?)
            };
            self.reopen_session_record(work_dir, session)?;
            Ok(again)
        })
    }

    fn port_base(&self, work_dir: &str, tree_path: &str) -> Option<u64> {
        self.ensure_port_block(work_dir, tree_path)
    }

    fn name_branch<'a>(
        &'a self,
        work_dir: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Option<(String, String)>> {
        Box::pin(self.name_session_branch(work_dir, session))
    }

    fn begin_capture<'a>(
        &'a self,
        project: &'a str,
        session: &'a str,
        turn: &'a str,
        cwd: &'a str,
    ) -> BoxFuture<'a, Option<Value>> {
        Box::pin(async move {
            let tab = Tab {
                project_id: project.into(),
                session_id: session.into(),
            };
            // The user's own hooks can write without any call the gate holds:
            // then, and only then, the turn waits here, and no longer than it
            // used to.
            let hooked = user_settings().is_some_and(|path| user_has_hooks(&path));
            let mut limits = Limits::default();
            if hooked {
                limits.deadline = BEFORE_DEADLINE;
            }
            let id = self.begin_turn_capture(&tab, turn, cwd, limits).await;
            if let (true, Some(id)) = (hooked, id) {
                self.await_before_snapshot(id, std::future::pending()).await;
            }
            id.map(Value::from)
        })
    }

    fn is_rewinding(&self, session: &str) -> bool {
        Trees::is_rewinding(self, session)
    }

    fn await_capture<'a>(
        &'a self,
        capture: Value,
        stopped: BoxFuture<'a, ()>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(id) = capture.as_u64() {
                self.await_before_snapshot(id, stopped).await;
            }
        })
    }

    fn end_capture(&self, capture: Value) {
        if let Some(id) = capture.as_u64() {
            // The closing snapshot runs on; nothing waits for it.
            drop(self.end_turn_capture(id));
        }
    }

    fn turn_over(&self, project: &str, session: &str) {
        self.forget_unchanged(&Key {
            project_id: project.into(),
            session_id: session.into(),
        });
    }
}

/// The `onPreWrite` of the runner: the file as it was before the first write.
pub fn record_pre_image(
    trees: &Trees,
    project: &str,
    session: &str,
    turn: &str,
    cwd: &str,
    path: &str,
) {
    let key = Key {
        project_id: project.into(),
        session_id: session.into(),
    };
    // A checkpoint that cannot be taken never fails a write.
    let _ = trees.record_pre_image(&key, cwd, turn, path);
}
