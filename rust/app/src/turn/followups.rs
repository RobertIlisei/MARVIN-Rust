//! The routes `marvin-followups` answers. The client header is checked here, as
//! each of the original's route files does.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::supervisor::state::TOKEN_HEADER;
use marvin_sessions::posture::{ModelCost, lookup_in};
use marvin_settings::models;

use super::TurnService;
use crate::csrf;
use crate::files::{context, response};
use crate::user_key::hand;

fn token(parts: &request::Parts) -> Option<String> {
    parts
        .headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

fn query(parts: &request::Parts) -> Query {
    Query::of(parts.uri.query())
}

/// On its own task: a client that goes away does not stop the work half made.
async fn whole(work: impl Future<Output = Reply> + Send + 'static) -> Response<Body> {
    response(tokio::spawn(work).await.unwrap_or_else(|_| Reply::thrown()))
}

macro_rules! guarded {
    ($parts:ident) => {
        if let Some(refusal) = csrf::require_marvin_client(&$parts.headers) {
            return refusal;
        }
    };
}

/// A read, or a change, that answers at once.
macro_rules! read {
    ($name:ident, $method:ident) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            _: Bytes,
        ) -> Response<Body> {
            response(service.followups.$method(&query(&parts)))
        }
    };
}

macro_rules! change {
    ($name:ident, $method:ident) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            _: Bytes,
        ) -> Response<Body> {
            guarded!(parts);
            response(service.followups.$method(&query(&parts)))
        }
    };
}

read!(wakeups_get, wakeups_get);
read!(jobs_get, jobs_get);
read!(interrupted_get, interrupted_get);
read!(backlog_counts, backlog_counts);
change!(wakeups_delete, wakeups_delete);
change!(jobs_delete, jobs_delete);
change!(stop_all_get, stop_all_get);

pub async fn stop_all_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    response(service.followups.stop_all_post(&body))
}

pub async fn attention_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    response(service.followups.attention_post(&body))
}

pub async fn meta_put(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    whole(async move { service.followups.meta_put(&body).await }).await
}

pub async fn resume_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    whole(async move { service.followups.resume_post(hand(&parts), &body).await }).await
}

pub async fn sync_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    whole(async move { service.followups.sync_post(hand(&parts), &body).await }).await
}

pub async fn plans_put(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    response(service.followups.plans_put(&query(&parts), &body))
}

pub async fn posture_put(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    whole(async move {
        let surroundings = service.runner.surroundings.clone();
        let listed = tokio::task::spawn_blocking(move || {
            let mut list = Vec::new();
            surroundings.with(&mut |ctx| list = models::list_models_cached(ctx).models);
            list
        })
        .await
        .unwrap_or_default();
        let costs = listed
            .into_iter()
            .map(|m| {
                let cost = ModelCost {
                    tier: Some(m.tier.to_string()),
                    prompt: m.pricing.and_then(|p| p.get("prompt").cloned()),
                };
                (m.id, cost)
            })
            .collect();
        service
            .followups
            .posture_put(
                token(&parts).as_deref(),
                hand(&parts),
                &body,
                &lookup_in(costs),
            )
            .await
    })
    .await
}

pub async fn notices_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    guarded!(parts);
    response(
        service
            .followups
            .notices_post(token(&parts).as_deref(), &body),
    )
}

pub async fn notices_delete(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    guarded!(parts);
    response(
        service
            .followups
            .notices_delete(token(&parts).as_deref(), &query(&parts)),
    )
}

pub async fn watch_get(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    service.ensure_supervisor();
    whole(async move { service.followups.watch_get(&query(&parts)).await }).await
}

pub async fn audit_auto(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let ctx = context(&service.config);
    response(marvin_followups::routes::audit_auto(&ctx, &query(&parts)))
}
