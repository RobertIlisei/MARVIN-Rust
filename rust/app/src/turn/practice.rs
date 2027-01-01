//! The routes of `marvin-practice-loop` and its nightly timer: practice runs,
//! the session and supervisor audits, skill discovery and the commit message.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_files::reply::Reply;
use marvin_practice_loop::model::{Claude, Host};
use marvin_practice_loop::run::RunOptions;
use marvin_practice_loop::{choice, commit, routes, schedule};
use marvin_settings::Ctx;
use marvin_trees::checkpoints::Key;
use serde_json::json;

use super::supervisor::{program_environment, token};
use super::{TurnService, answer, projects};
use crate::csrf;
use crate::files::{context, response};
use crate::settings::with_ctx;
use crate::user_key::hand;

type Work = fn(&TurnService, &request::Parts, &[u8]) -> Reply;

/// Off the async threads: these read and write files.
async fn blocking(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
    work: Work,
) -> Response<Body> {
    let done = tokio::task::spawn_blocking(move || work(&service, &parts, &body));
    response(done.await.unwrap_or_else(|_| Reply::thrown()))
}

macro_rules! guarded {
    ($parts:expr) => {
        if let Some(refusal) = csrf::require_marvin_client(&$parts.headers) {
            return refusal;
        }
    };
}

pub async fn get_practice(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    blocking(service, parts, body, |s, p, _| {
        routes::get_practice(&s.practice, p.uri.query())
    })
    .await
}

/// The supervisor's folder of this project in the data folder.
fn supervisor_dir(service: &TurnService, project: &str) -> PathBuf {
    let ledger = service.followups.ledger.path(project);
    ledger
        .and_then(|p| Some(p.parent()?.to_path_buf()))
        .unwrap_or_default()
}

pub async fn get_audit(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    blocking(service, parts, body, |s, p, _| {
        let allowed = s.followups.supervisor.verify_token(token(p).as_deref());
        let folder = |project: &str| supervisor_dir(s, project);
        routes::get_audit(&context(&s.config), p.uri.query(), folder, allowed)
    })
    .await
}

macro_rules! change {
    ($name:ident, $work:expr) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            body: Bytes,
        ) -> Response<Body> {
            guarded!(parts);
            blocking(service, parts, body, $work).await
        }
    };
}

/// ADR-0158 rule 11: only the user's own hand changes a rule.
macro_rules! rule_change {
    ($name:ident, $work:expr) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            body: Bytes,
        ) -> Response<Body> {
            guarded!(parts);
            if let Err(why) = hand(&parts).own() {
                return answer(403, json!({"error": why, "code": "user-only"}));
            }
            blocking(service, parts, body, $work).await
        }
    };
}

// Turning the look back on, starting it and drafting a rule each run a model or
// write what the rules are made from.
rule_change!(post_practice, |s, _, body| routes::post_practice(
    &s.practice,
    body
));
rule_change!(post_findings, |s, p, body| routes::post_findings(
    &s.practice,
    p.uri.query(),
    body
));
rule_change!(post_set, |s, p, body| choice::post_set(
    &s.practice,
    p.uri.query(),
    body
));
rule_change!(post_rules, |s, p, body| routes::post_rules(
    &s.practice,
    p.uri.query(),
    body
));
rule_change!(post_fit, |s, _, body| routes::post_fit(&s.practice, body));
rule_change!(post_run, |s, p, body| routes::post_run(
    &s.practice,
    p.uri.query(),
    body
));

change!(post_line, |s, p, body| routes::post_line(
    &s.practice,
    p.uri.query(),
    body
));

/// Turns true when the request is given up: dropping the answer's future is
/// how a caller that went away shows.
struct Gone(Arc<AtomicBool>);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub async fn post_try(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    let gone = Arc::new(AtomicBool::new(false));
    let _held = Gone(gone.clone());
    let done = tokio::task::spawn_blocking(move || {
        let go_on = || !gone.load(Ordering::Relaxed);
        routes::post_try(&service.practice, parts.uri.query(), &body, &go_on)
    });
    response(done.await.unwrap_or_else(|_| Reply::thrown()))
}

/// A route that runs a model. It reads the settings through a borrowed
/// context, so the whole request runs on one blocking thread.
async fn model<W>(service: Arc<TurnService>, work: W) -> Response<Body>
where
    W: AsyncFnOnce(&TurnService, &Host<'_>) -> Reply + Send + 'static,
{
    let handle = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || {
        with_ctx(&service.config, handle.clone(), |ctx| {
            let claude = match service.config.claude.find() {
                Ok(claude) => claude,
                Err(e) => return Reply::error(503, &e.to_string()),
            };
            let token = service.runner.standing_token();
            let env = match program_environment(ctx, &service.config, &claude, &token) {
                Ok(env) => env,
                Err(e) => return Reply::error(500, &e),
            };
            let ctx = Ctx {
                env: &env.clone().into_iter().collect(),
                ..*ctx
            };
            let host = Host {
                ctx: &ctx,
                executable: claude.program,
                env,
                model: &Claude,
            };
            handle.block_on(work(&service, &host))
        })
    });
    response(done.await.unwrap_or_else(|_| Reply::thrown()))
}

pub async fn post_draft(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    if let Err(why) = hand(&parts).own() {
        return answer(403, json!({"error": why, "code": "user-only"}));
    }
    model(service, async move |s, host| {
        routes::post_draft(&s.practice, host, parts.uri.query(), &body).await
    })
    .await
}

pub async fn post_discover(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    model(service, async move |s, host| {
        routes::post_discover(host, &context(&s.config), &body).await
    })
    .await
}

pub async fn commit_message(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    model(service, async move |s, host| {
        commit::route(host, &context(&s.config), &body).await
    })
    .await
}

pub async fn post_audit(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    model(service, async move |s, host| {
        let changed = |project: &str, session: &str| {
            s.trees.list_changes(&Key {
                project_id: project.into(),
                session_id: session.into(),
            })
        };
        let supervisor = |project: &str| {
            let ledger = &s.followups.ledger;
            (
                ledger.read(project, None, None),
                s.supervisor.list_inbox(project),
                supervisor_dir(s, project),
            )
        };
        let around = routes::Surroundings {
            files: &context(&s.config),
            graph: &s.graph,
            changed: &changed,
            supervisor: &supervisor,
            token: s
                .followups
                .supervisor
                .verify_token(token(&parts).as_deref()),
        };
        routes::post_audit(&s.practice, host, &around, &body).await
    })
    .await
}

/// Once, and only where turns are allowed: a run may draft with a model.
pub fn nightly(service: &TurnService) -> impl Future<Output = ()> + use<> {
    let data = marvin_base::paths::DataDir(service.config.data_dir.clone());
    schedule::nightly(
        service.practice.clone(),
        move || projects(&data).into_iter().map(|p| p.0).collect(),
        |_| RunOptions {
            trigger: Some("schedule"),
            ..RunOptions::default()
        },
    )
}
