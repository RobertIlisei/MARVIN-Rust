//! `GET /api/context` and `/api/honeycomb/config`.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_settings::{Ctx, auth, models, routes as settings};
use serde_json::Value;

use super::{TurnService, answer};
use crate::csrf;
use crate::files::{context, response};
use crate::routes::App;
use crate::settings::with_ctx;

/// Off the async threads, with the settings' view of the process.
async fn settings_route(
    service: Arc<TurnService>,
    work: impl FnOnce(&Ctx<'_>, &TurnService) -> settings::Reply + Send + 'static,
) -> Response<Body> {
    let handle = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || {
        with_ctx(&service.config, handle, |ctx| work(ctx, &service))
    });
    match done.await {
        Ok(settings::Reply::Json(status, value)) => answer(status, value),
        // No route here leaves anything to another engine.
        _ => response(Reply::thrown()),
    }
}

impl TurnService {
    /// `pollOpenRouterBalance`, on a blocking thread: the account's figures
    /// filed before the summary is made. A failed call files nothing.
    pub fn poll_open_router(&self, app: &App) {
        let handle = tokio::runtime::Handle::current();
        let key = with_ctx(&self.config, handle.clone(), |ctx| {
            auth::read_config(ctx).and_then(|c| c.api_key)
        });
        let Some(key) = key else { return };
        let Ok(client) = crate::settings::outbound()
            // The request carries the key; a redirect must not carry it on.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()
        else {
            return;
        };
        let get = async |path: &str| -> Option<Value> {
            let url = format!("{}/v1/{path}", self.openrouter);
            let token = js::trim(key.expose());
            let answer = client.get(url).bearer_auth(token).send().await.ok()?;
            let body = answer.error_for_status().ok()?.bytes().await.ok()?;
            serde_json::from_slice(&body).ok()
        };
        let (credits, account) =
            handle.block_on(async { tokio::join!(get("credits"), get("key")) });
        let data = DataDir(self.config.data_dir.clone());
        let _ = app.cost.apply_open_router_poll(
            &data,
            credits.as_ref(),
            account.as_ref(),
            js::now_ms(),
        );
    }
}

pub async fn get_context(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let handle = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || {
        with_ctx(&service.config, handle.clone(), |ctx| {
            let list = models::list_models_cached(ctx);
            let files = context(&service.config);
            let query = parts.uri.query().unwrap_or_default();
            handle.block_on(marvin_context::context(&files, &list, query))
        })
    });
    response(done.await.unwrap_or_else(|_| Reply::thrown()))
}

pub async fn get_honeycomb(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    settings_route(service, move |ctx, s| {
        let cwd = Query::of(parts.uri.query()).get("cwd").map(str::to_string);
        settings::get_honeycomb(ctx, &context(&s.config), cwd.as_deref())
    })
    .await
}

pub async fn post_honeycomb(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    settings_route(service, move |ctx, s| {
        settings::post_honeycomb(ctx, &context(&s.config), &body)
    })
    .await
}

pub async fn delete_honeycomb(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    settings_route(service, move |ctx, s| {
        let cwd = Query::of(parts.uri.query()).get("cwd").map(str::to_string);
        settings::delete_honeycomb(ctx, &context(&s.config), cwd.as_deref())
    })
    .await
}
