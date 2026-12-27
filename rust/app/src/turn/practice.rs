//! The routes of `marvin-practice-loop` and its nightly timer: practice runs,
//! the session and supervisor audits, skill discovery and the commit message.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_files::reply::Reply;
use marvin_practice_loop::model::{Claude, Host};
use marvin_practice_loop::run::RunOptions;
use marvin_practice_loop::{commit, routes, schedule};
use marvin_settings::Ctx;
use marvin_trees::checkpoints::Key;

use super::supervisor::{program_environment, token};
use super::{TurnService, projects};
use crate::csrf;
use crate::files::{context, response};
use crate::settings::with_ctx;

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

pub async fn get_audit(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    blocking(service, parts, body, |s, p, _| {
        routes::get_audit(&context(&s.config), p.uri.query())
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

change!(post_practice, |s, _, body| routes::post_practice(
    &s.practice,
    body
));
change!(post_findings, |s, p, body| routes::post_findings(
    &s.practice,
    p.uri.query(),
    body
));
change!(post_rules, |s, p, body| routes::post_rules(
    &s.practice,
    p.uri.query(),
    body
));
change!(post_fit, |s, _, body| routes::post_fit(&s.practice, body));
change!(post_run, |s, p, body| routes::post_run(
    &s.practice,
    p.uri.query(),
    body
));

/// A route that runs a model. It reads the settings through a borrowed
/// context, so the whole request runs on one blocking thread.
async fn model<W>(service: Arc<TurnService>, work: W) -> Response<Body>
where
    W: AsyncFnOnce(&TurnService, &Host<'_>) -> Reply + Send + 'static,
{
    let handle = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || {
        with_ctx(&service.config, handle.clone(), |ctx| {
            let env =
                match program_environment(ctx, &service.config, &service.runner.standing_token()) {
                    Ok(env) => env,
                    Err(e) => return Reply::error(500, &e),
                };
            let ctx = Ctx {
                env: &env.clone().into_iter().collect(),
                ..*ctx
            };
            let host = Host {
                ctx: &ctx,
                executable: service.program.clone().unwrap_or_default(),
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
            let folder = ledger
                .path(project)
                .and_then(|p| Some(p.parent()?.to_path_buf()));
            (
                ledger.read(project, None, None),
                s.supervisor.list_inbox(project),
                folder.unwrap_or_default(),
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
