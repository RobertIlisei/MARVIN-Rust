//! Closing a tab and changing its record: the two routes that touch its tree.

use marvin_base::{js, json};
use marvin_files::reply::{Reply, Step, stop};
use marvin_files::routes::{body_of, trimmed};
use marvin_sessions::close::{self, Close, CloseAction, Tree};
use marvin_sessions::meta;
use marvin_trees::Trees;
use marvin_trees::rewind::Tab;
use marvin_trees::seen::Seen;
use marvin_trees::setup::{Prepared, read_setup_config};
use marvin_trees::worktrees::{Record, symlink_exclude_pattern};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use crate::Followups;
use crate::routes::safe_ids;
use crate::warn;

const MAX_TITLE: usize = 200;

fn text(record: &Record, key: &str) -> String {
    record
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn tree_of(record: &Record) -> Tree {
    Tree {
        slug: text(record, "slug"),
        branch: text(record, "branch"),
        path: text(record, "path"),
    }
}

/// The worktree operations of a close. Runs on a blocking thread.
struct Closing {
    trees: Trees,
    work_dir: String,
    now_ms: i64,
    /// What the card of this close was made on.
    seen: Option<Seen>,
    runtime: Handle,
}

impl close::Trees for Closing {
    fn find(&mut self, session_id: &str, meta_tree: Option<&Value>) -> Option<Tree> {
        if let Some(found) = self.trees.find_session_worktree(&self.work_dir, session_id) {
            return Some(tree_of(&found));
        }
        let tree = meta_tree?.as_object()?;
        let recovered = self.runtime.block_on(self.trees.recover_session_worktree(
            &self.work_dir,
            session_id,
            tree,
        ));
        match recovered {
            Ok(found) => found.as_ref().map(tree_of),
            Err(why) => {
                warn(&format!("[worktrees] {why}"));
                None
            }
        }
    }

    fn mark_closed(&mut self, session_id: &str) {
        if let Err(why) = self
            .trees
            .mark_session_closed(&self.work_dir, session_id, self.now_ms)
        {
            warn(&format!("[worktrees] {why}"));
        }
    }

    fn reopen(&mut self, session_id: &str) {
        if let Err(why) = self.trees.reopen_session_record(&self.work_dir, session_id) {
            warn(&format!("[worktrees] {why}"));
        }
    }

    fn exclude_symlinks(&mut self, tree: &Tree) {
        let linked = read_setup_config(&self.work_dir).symlink_directories;
        let patterns: Vec<String> = linked.iter().map(|d| symlink_exclude_pattern(d)).collect();
        self.runtime.block_on(async {
            self.trees
                .exclude_from_status(&self.work_dir, &patterns)
                .await;
            self.trees.unstage_symlinked_dirs(&tree.path, &linked).await;
        });
    }

    fn has_work(&mut self, tree: &Tree) -> bool {
        self.runtime
            .block_on(self.trees.worktree_has_work(&tree.path))
    }

    fn commit_work(&mut self, tree: &Tree) -> Result<(), String> {
        let (ok, message) = self.runtime.block_on(
            self.trees
                .commit_work_in_progress(&tree.path, &tree.slug, None),
        );
        if ok { Ok(()) } else { Err(message) }
    }

    fn merge(&mut self, tree: &Tree) -> Result<String, String> {
        let seen = self.seen.as_ref();
        let out = self
            .runtime
            .block_on(self.trees.merge_as_seen(&self.work_dir, &tree.slug, seen));
        if out.ok {
            Ok(out.message)
        } else {
            Err(out.message)
        }
    }

    fn discard(&mut self, tree: &Tree) -> Result<String, String> {
        let seen = self.seen.as_ref();
        let out =
            self.runtime
                .block_on(self.trees.discard_as_seen(&self.work_dir, &tree.slug, seen));
        match out {
            Ok((true, message)) => Ok(message),
            Ok((false, message)) | Err(message) => Err(message),
        }
    }
}

fn switching_live() -> Reply {
    Reply::json(
        409,
        &json!({"error": "a turn is running in this tab — stop it before switching trees",
                "code": "turn-live"}),
    )
}

fn setup_patch(made: &Prepared) -> Value {
    let mut out = json!({
        "symlinked": made.setup.symlinked,
        "copied": made.setup.copied,
        "skipped": made.setup.skipped.len(),
        "detected": made.detected,
    });
    if !made.sparse_exclude.is_empty() {
        out["sparseExclude"] = made.sparse_exclude.clone().into();
    }
    if !made.setup.not_applied.is_empty() {
        out["notApplied"] = made.setup.not_applied.clone().into();
    }
    if made.setup.git_unanswered {
        out["gitUnanswered"] = true.into();
    }
    out
}

fn worktree_tree(record: &Record) -> Value {
    let mut out = Map::new();
    out.insert("mode".into(), "worktree".into());
    for key in ["slug", "path", "branch", "base"] {
        if let Some(v) = record.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    if let Some(v) = record
        .get("baseRef")
        .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
    {
        out.insert("baseRef".into(), v.clone());
    }
    Value::Object(out)
}

fn shared_tree(lane: Option<Vec<String>>) -> Value {
    match lane {
        Some(lane) if !lane.is_empty() => json!({"mode": "shared", "lane": lane}),
        _ => json!({"mode": "shared"}),
    }
}

impl Followups {
    /// `POST /api/sessions/close`.
    pub async fn close_post(&self, body: &[u8]) -> Reply {
        let step: Step<_> = (|| {
            let body = body_of(body, "invalid JSON body")?;
            let project = trimmed(body.get("projectId"))?.unwrap_or_default();
            let session = trimmed(body.get("marvinSessionId"))?.unwrap_or_default();
            let action = match body.get("worktree") {
                None | Some(Value::Null) => Some("keep"),
                Some(v) => v.as_str(),
            };
            safe_ids(
                &project,
                &session,
                "projectId and marvinSessionId are required",
            )?;
            let action = match action {
                Some("merge") => CloseAction::Merge,
                Some("keep") => CloseAction::Keep,
                Some("discard") => CloseAction::Discard,
                _ => return stop(Reply::error(400, "worktree must be merge | keep | discard")),
            };
            let work_dir = self.work_dir(&project)?;
            let commit_first = json::truthy(body.get("commitFirst"));
            let seen = match body.get("seen").filter(|s| !s.is_null()) {
                None => None,
                Some(raw) => match Seen::read(raw) {
                    Some(seen) => Some(seen),
                    None => return stop(Reply::error(400, "seen cannot be read")),
                },
            };
            Ok((project, session, action, commit_first, seen, work_dir))
        })();
        let (project, session, action, commit_first, seen, work_dir) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        let Some(engine) = self.engine() else {
            return Reply::thrown();
        };
        let _held = engine.hold_session(&session).await;
        let now_ms = self.clock.now_ms();
        let turn_live = self.turn_live(&session);
        let mut closing = Closing {
            trees: self.trees.clone(),
            work_dir: work_dir.clone(),
            now_ms,
            seen,
            runtime: Handle::current(),
        };
        let data = self.data.clone();
        let (p, s) = (project.clone(), session.clone());
        let closed = tokio::task::spawn_blocking(move || {
            let request = Close {
                project_id: &p,
                session_id: &s,
                action,
                commit_first,
            };
            close::close_session(&data, request, turn_live, &mut closing, now_ms)
        })
        .await;
        let Ok(Ok(result)) = closed else {
            return Reply::thrown();
        };
        if result.status != 200 {
            return Reply::json(result.status, &result.body);
        }
        // A tab with no tree has nothing to sweep.
        if !result.body["worktree"].is_null() {
            let trees = self.trees.clone();
            tokio::spawn(async move {
                if let Err(why) = trees.sweep(&work_dir, now_ms).await {
                    warn(&format!("[worktrees] sweep after a close: {why}"));
                }
            });
        }
        self.announce(
            "session.closed",
            json!({"marvinSessionId": session, "projectId": project}),
        );
        let tab = Tab {
            project_id: project,
            session_id: session,
        };
        self.trees.drop_session_rewind(&tab).await;
        Reply::ok(&result.body)
    }

    /// `PUT /api/sessions/meta`.
    pub async fn meta_put(&self, body: &[u8]) -> Reply {
        let step: Step<_> = (|| {
            let body = body_of(body, "invalid JSON body")?;
            let project = trimmed(body.get("projectId"))?.unwrap_or_default();
            let session = trimmed(body.get("sessionId"))?.unwrap_or_default();
            safe_ids(&project, &session, "projectId and sessionId are required")?;
            let work_dir = self.work_dir(&project)?;
            Ok((body, project, session, work_dir))
        })();
        let (body, project, session, work_dir) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        let Some(engine) = self.engine() else {
            return Reply::thrown();
        };
        let _held = engine.hold_session(&session).await;
        match self.update_meta(&body, &project, &session, &work_dir).await {
            Ok(reply) => reply,
            Err(reply) => *reply,
        }
    }

    async fn update_meta(
        &self,
        body: &Value,
        project: &str,
        session: &str,
        work_dir: &str,
    ) -> Step<Reply> {
        let Ok(found) = meta::read_session_meta(&self.data, project, session) else {
            return stop(Reply::thrown());
        };
        let Some(record) = found else {
            return stop(Reply::error(404, "no meta for that session yet"));
        };
        let mut patch: Vec<(&str, Option<Value>)> = Vec::new();
        if let Some(title) = body.get("title").and_then(Value::as_str) {
            let title = js::slice_to(js::trim(title), MAX_TITLE);
            patch.push(("title", (!title.is_empty()).then(|| title.into())));
        }
        let mode = record
            .get("tree")
            .and_then(|t| t.get("mode"))
            .and_then(Value::as_str)
            .unwrap_or("shared")
            .to_string();
        let closed = json::truthy(record.get("closedAt"));
        if body.get("reopen") == Some(&Value::Bool(true)) && closed {
            patch.push(("closedAt", None));
            if mode == "worktree" {
                let _ = self.trees.reopen_session_record(work_dir, session);
            }
        }

        // Whatever is asked that is not the tab's mode switches it, and only
        // "shared" leaves the worktree.
        let wanted = body.get("tree").filter(|t| json::truthy(Some(t)));
        let mut new_tree = None;
        if let Some(wanted) = wanted.filter(|w| w.as_str() != Some(mode.as_str())) {
            if self.turn_live(session) {
                return stop(switching_live());
            }
            if wanted.as_str() == Some("shared") {
                self.leave_tree(body, work_dir, session).await?;
                let lane = body.get("lane").and_then(meta::normalise_lane);
                new_tree = Some(shared_tree(lane));
            } else {
                // Named from the record's title, not from one in this request.
                let title = record
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let kept = self.trees.find_session_worktree(work_dir, session);
                let rec = match kept {
                    Some(kept) => match self.trees.reopen_session_record(work_dir, session) {
                        Ok(open) => open.unwrap_or(kept),
                        Err(why) => return stop(not_created(&why)),
                    },
                    None => {
                        let made = self
                            .trees
                            .create_prepared_session_worktree(
                                work_dir,
                                session,
                                title.as_deref(),
                                false,
                            )
                            .await;
                        let made = match made {
                            Ok(made) => made,
                            Err(why) => return stop(not_created(&why)),
                        };
                        if self.turn_live(session) {
                            self.trees
                                .discard_fresh_session_worktree(work_dir, &made.record)
                                .await;
                            return stop(switching_live());
                        }
                        patch.push(("setup", Some(setup_patch(&made))));
                        made.record
                    }
                };
                new_tree = Some(worktree_tree(&rec));
            }
        } else if let Some(lane) = body.get("lane")
            && mode == "shared"
        {
            let Some(lane) = meta::normalise_lane(lane) else {
                return stop(Reply::error(400, "invalid lane"));
            };
            new_tree = Some(shared_tree(Some(lane)));
        }
        let switched = new_tree.is_some();
        if let Some(tree) = new_tree {
            patch.push(("tree", Some(tree)));
        }

        let next =
            meta::update_session_meta(&self.data, project, session, &patch, self.clock.now_ms());
        let Ok(Some(next)) = next else {
            return stop(Reply::error(
                500,
                "The tab's record could not be written, so nothing was changed.",
            ));
        };
        if switched {
            self.announce(
                "session.tree",
                json!({"marvinSessionId": session, "projectId": project,
                       "tree": next.get("tree")}),
            );
        }
        Ok(Reply::ok(&json!({"meta": next})))
    }

    /// Before a tab moves to the shared checkout: its tree is kept, merged or
    /// discarded, as asked.
    async fn leave_tree(&self, body: &Value, work_dir: &str, session: &str) -> Step<()> {
        let Some(rec) = self.trees.find_session_worktree(work_dir, session) else {
            return Ok(());
        };
        let _ = self
            .trees
            .mark_session_closed(work_dir, session, self.clock.now_ms());
        let slug = text(&rec, "slug");
        match body.get("worktreeAction").and_then(Value::as_str) {
            Some("merge") => {
                let out = self.trees.merge_worktree(work_dir, &slug).await;
                if !out.ok {
                    let _ = self.trees.reopen_session_record(work_dir, session);
                    return stop(Reply::json(
                        409,
                        &json!({"error": out.message, "code": "merge-failed"}),
                    ));
                }
            }
            Some("discard") => {
                let out = self.trees.discard_worktree(work_dir, &slug).await;
                if let Ok((false, message)) | Err(message) = out {
                    let _ = self.trees.reopen_session_record(work_dir, session);
                    return stop(Reply::json(
                        409,
                        &json!({"error": message, "code": "discard-failed"}),
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn not_created(reason: &str) -> Reply {
    Reply::json(
        409,
        &json!({"error": format!("worktree could not be created: {reason}"),
                "code": "worktree-failed", "reason": reason}),
    )
}
