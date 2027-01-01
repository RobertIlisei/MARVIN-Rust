//! The two graph routes, over `marvin-graph`. Reading a graph blocks, so it
//! stays off the async threads. Nothing here starts a refresh.

use std::sync::Arc;

use axum::http::request;
use bytes::Bytes;
use marvin_files::reply::Reply;
use marvin_graph::{Graph, routes};

use crate::config::Config;
use crate::csrf;
use crate::files;
use crate::routes::{Answer, App};

/// One per engine: its memo, gate and caches are shared by every request.
pub fn engine(config: &Config) -> Arc<Graph> {
    let ctx = files::context(config);
    Arc::new(Graph::new(ctx.env, ctx.home, ctx.server_dir))
}

fn answer(work: impl FnOnce() -> Reply + Send + 'static) -> Answer {
    Box::pin(async move {
        let reply = tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|_| Reply::thrown());
        files::response(reply)
    })
}

pub fn query_get(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    answer(move || routes::query_get(&app.graph, parts.uri.query().unwrap_or_default()))
}

pub fn query_post(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return Box::pin(async { refusal });
    }
    answer(move || routes::query_post(&app.graph, &body))
}

pub fn html(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let ctx = files::context(&app.config);
        let query = parts.uri.query().unwrap_or_default();
        files::response(routes::html(&app.graph, &ctx, query).await)
    })
}
