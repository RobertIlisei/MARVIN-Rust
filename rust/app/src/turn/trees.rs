//! `marvin-trees` in the engine: what it asks about tabs, the snapshot the
//! runner takes before a write, their routes and the sweep at start.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError, Weak};

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_base::js;
use marvin_claude::{ForkOptions, ListOptions, SessionPlace, fork_session, get_session_messages};
use marvin_followups::Followups;
use marvin_runner::design::Design;
use marvin_trees::lifecycle::flag;
use marvin_trees::setup::{expand_port_refs, port_env, read_setup_config};
use marvin_trees::worktrees::{list_worktrees, text};
use marvin_trees::{BoxFuture, Refused, Trees, routes};
use marvin_turns::engine::Engine;
use marvin_turns::telemetry;
use serde_json::Value;

use super::TurnService;
use crate::csrf;
use crate::files::{context, response};

const TOKEN_HEADER: &str = "x-marvin-supervisor-token";

/// What the trees ask of the rest of the engine.
pub struct World {
    pub engine: Arc<OnceLock<Weak<Engine>>>,
    pub design: Arc<Design>,
    /// Made after the trees, which it is made of.
    pub followups: Arc<OnceLock<Weak<Followups>>>,
    /// Where the program keeps its conversations.
    pub config_dir: PathBuf,
    pub allow_turns: bool,
}

impl World {
    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    fn followups(&self) -> Option<Arc<Followups>> {
        self.followups.get()?.upgrade()
    }

    fn place(&self) -> SessionPlace {
        SessionPlace {
            config_dir: Some(self.config_dir.clone()),
            dir: None,
        }
    }
}

impl marvin_trees::World for World {
    fn session_busy(&self, session: &str) -> bool {
        self.engine()
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()))
    }

    fn job_running(&self, session: &str) -> Option<String> {
        self.followups()?.job_running(session)
    }

    fn foreign_job_dirs(&self, session: &str) -> Vec<String> {
        self.followups()
            .map(|f| f.foreign_job_dirs(session))
            .unwrap_or_default()
    }

    fn wakeups(&self, project: &str, session: &str) -> Vec<marvin_trees::Wakeup> {
        self.followups()
            .map(|f| f.trees_wakeups(project, session))
            .unwrap_or_default()
    }

    fn cancel_wakeup(&self, project: &str, id: &str) -> bool {
        self.followups()
            .is_some_and(|f| f.wakeups.cancel(id, Some(project)))
    }

    fn is_supervisor_session(&self, _project: &str, session: &str) -> bool {
        self.followups()
            .is_some_and(|f| f.supervisor.is_supervisor_session(session))
    }

    fn verify_token(&self, token: Option<&str>) -> bool {
        self.followups()
            .is_some_and(|f| f.supervisor.verify_token(token))
    }

    fn forget_skill_runs(&self, _project: &str, _session: &str, cwd: &str) {
        self.design.forget_skill_runs(cwd);
    }

    /// The engine goes on from the id it remembers, not from the transcript.
    fn sdk_session_after_rewind(&self, project: &str, session: &str, sdk: Option<&str>) {
        if let Some(engine) = self.engine() {
            let ids = engine.sdk_ids.lock();
            let mut ids = ids.unwrap_or_else(PoisonError::into_inner);
            ids.set_after_rewind(project, session, sdk);
        }
    }

    fn resume_session<'a>(
        &'a self,
        project: &'a str,
        session: &'a str,
        prompt: &'a str,
        external: bool,
    ) -> BoxFuture<'a, Result<(), Refused>> {
        Box::pin(async move {
            let Some(followups) = self.followups().filter(|_| self.allow_turns) else {
                return Err(Refused {
                    status: 409,
                    code: "unavailable".into(),
                    error: "no turn can be started".into(),
                });
            };
            followups
                .resume_session(project, session, Some(prompt), external)
                .await
                .map_err(|(status, code, error)| Refused {
                    status,
                    code: code.into(),
                    error,
                })
        })
    }

    fn session_message_ids<'a>(
        &'a self,
        sdk_session: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Option<Vec<String>>> {
        let (id, place) = (sdk_session.to_string(), self.place());
        Box::pin(async move {
            let read = tokio::task::spawn_blocking(move || {
                let options = ListOptions {
                    place,
                    ..ListOptions::default()
                };
                get_session_messages(&id, &options)
            });
            let messages = read.await.unwrap_or_default();
            let ids: Vec<String> = messages
                .iter()
                .filter_map(|m| m["uuid"].as_str().map(str::to_string))
                .collect();
            (!ids.is_empty()).then_some(ids)
        })
    }

    fn fork_session<'a>(
        &'a self,
        sdk_session: &'a str,
        up_to: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        let id = sdk_session.to_string();
        let options = ForkOptions {
            place: self.place(),
            up_to_message_id: Some(up_to.into()),
            title: None,
        };
        Box::pin(async move {
            tokio::task::spawn_blocking(move || fork_session(&id, &options))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        })
    }
}

/// What the runner asks of the trees during a turn.
pub struct Registry(pub Trees);

impl marvin_runner::parts::Snapshots for Registry {
    fn pre_image(&self, project: &str, session: &str, cwd: &str, turn: &str, path: &str) {
        marvin_turns::trees::record_pre_image(&self.0, project, session, turn, cwd, path);
    }

    fn worktrees(&self, work_dir: &str) -> Vec<String> {
        list_worktrees(work_dir)
            .iter()
            .map(|w| text(w, "path").to_string())
            .collect()
    }

    fn removal_loses<'a>(&'a self, work_dir: &'a str, slug: &'a str) -> BoxFuture<'a, String> {
        Box::pin(self.0.removal_loses(work_dir, slug))
    }

    fn merge_is_the_users<'a>(
        &'a self,
        work_dir: &'a str,
        slug: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(self.0.merge_is_the_users(work_dir, slug, session))
    }

    fn shell_merge_is_the_users<'a>(
        &'a self,
        work_dir: &'a str,
        cwd: &'a str,
        command: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        let trees = &self.0;
        Box::pin(trees.shell_merge_is_the_users(work_dir, cwd, command, session))
    }

    fn bind_task(&self, work_dir: &str, worktree: &str, task_id: &str) {
        if let Err(e) = self.0.bind_task(work_dir, worktree, task_id) {
            telemetry::warn(&format!(
                "[marvin] the implementer's tree was not marked: {e}"
            ));
        }
    }

    fn finished<'a>(
        &'a self,
        work_dir: &'a str,
        task_id: &'a str,
    ) -> marvin_turns::host::BoxFuture<'a, Option<Value>> {
        Box::pin(async move {
            // A failed reconcile must never end the turn.
            let tree = self.0.mark_finished(work_dir, task_id, js::now_ms()).await;
            let tree = tree.ok().flatten()?;
            let empty = text(&tree, "state") == "empty" && !flag(&tree, "dirty");
            let cleaned = if empty {
                self.0
                    .sweep(work_dir, js::now_ms())
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let slug = text(&tree, "slug");
            let mut record = serde_json::Map::new();
            for key in [
                "slug",
                "branch",
                "state",
                "commits",
                "filesChanged",
                "base",
                "task",
            ] {
                if let Some(value) = tree.get(key) {
                    record.insert(key.into(), value.clone());
                }
            }
            let reclaimed = cleaned.iter().any(|c| c.slug == slug && c.deleted_branch);
            record.insert("reclaimed".into(), reclaimed.into());
            Some(Value::Object(record))
        })
    }

    fn tree_env(&self, work_dir: &str, worktree: &str) -> Vec<(String, String)> {
        let base = self.0.ensure_port_block(work_dir, worktree);
        let mut env = expand_port_refs(&read_setup_config(work_dir).env, base);
        env.extend(
            port_env(base)
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_string(), v?))),
        );
        env
    }
}

/// Closed `empty` and `merged` session trees leave the disk at start
/// (ADR-0111).
pub async fn sweep(trees: Trees, work_dirs: Vec<String>) {
    let mut swept = 0;
    for work_dir in work_dirs {
        // A checkout that is gone or not a repository has nothing to sweep.
        if let Ok(outcomes) = trees.sweep(&work_dir, js::now_ms()).await {
            swept += outcomes.iter().filter(|o| o.deleted_branch).count();
        }
    }
    if swept > 0 {
        telemetry::log(serde_json::json!(
            {"kind": "worktree.session.swept", "trigger": "boot", "swept": swept}
        ));
        crate::log(&format!(
            "reclaimed {swept} spent session worktree(s) at boot"
        ));
    }
}

pub async fn get_worktrees(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let ctx = context(&service.config);
    response(routes::get_worktrees(&service.trees, &ctx, parts.uri.query()).await)
}

pub async fn get_job(service: Arc<TurnService>, parts: request::Parts, _: Bytes) -> Response<Body> {
    let ctx = context(&service.config);
    response(routes::get_job(&service.trees, &ctx, parts.uri.query()))
}

pub async fn post_worktrees(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let ctx = context(&service.config);
    // On its own task: a client that goes away does not stop a git half way.
    let work =
        tokio::spawn(async move { routes::post_worktrees(&service.trees, &ctx, &body).await });
    response(
        work.await
            .unwrap_or_else(|_| marvin_files::reply::Reply::thrown()),
    )
}

pub async fn get_changes(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let ctx = context(&service.config);
    response(routes::get_changes(&service.trees, &ctx, parts.uri.query()).await)
}

pub async fn get_diff(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let ctx = context(&service.config);
    let work = tokio::task::spawn_blocking(move || {
        routes::get_diff(&service.trees, &ctx, parts.uri.query())
    });
    response(
        work.await
            .unwrap_or_else(|_| marvin_files::reply::Reply::thrown()),
    )
}

pub async fn post_resolve(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let ctx = context(&service.config);
    let work =
        tokio::task::spawn_blocking(move || routes::post_resolve(&service.trees, &ctx, &body));
    response(
        work.await
            .unwrap_or_else(|_| marvin_files::reply::Reply::thrown()),
    )
}

pub async fn post_rewind(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let work = tokio::spawn(async move {
        let token = parts
            .headers
            .get(TOKEN_HEADER)
            .and_then(|v| v.to_str().ok());
        routes::post_rewind(&service.trees, token, &body).await
    });
    response(
        work.await
            .unwrap_or_else(|_| marvin_files::reply::Reply::thrown()),
    )
}
