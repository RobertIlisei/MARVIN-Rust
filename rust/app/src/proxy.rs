//! Hands a request to the original engine and streams the answer back.

use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, Request, Response, Uri, header, request};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

pub type HttpClient = Client<HttpConnector, Full<Bytes>>;

/// No pooling: the connection is local, and a reused one that Node has just
/// closed would fail a request that must not be sent twice.
pub fn client() -> HttpClient {
    Client::builder(TokioExecutor::new())
        .pool_max_idle_per_host(0)
        .build_http()
}

/// Headers that belong to one connection, not to the message.
fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "expect",
    ] {
        headers.remove(name);
    }
}

/// The body of the answer is passed on chunk by chunk. When the client goes
/// away it is dropped, which closes the connection to the original.
pub async fn forward(
    client: &HttpClient,
    port: u16,
    mut parts: request::Parts,
    body: Bytes,
) -> Result<Response<Body>, String> {
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    parts.uri = format!("http://127.0.0.1:{port}{path}")
        .parse::<Uri>()
        .map_err(|e| e.to_string())?;
    strip_hop_by_hop(&mut parts.headers);
    let response = client
        .request(Request::from_parts(parts, Full::new(body)))
        .await
        .map_err(|e| e.to_string())?;
    let (mut head, incoming) = response.into_parts();
    strip_hop_by_hop(&mut head.headers);
    Ok(Response::from_parts(head, Body::new(incoming)))
}

/// The child's `/api/health` as JSON, if it answers 200 in time.
pub async fn child_health(port: u16) -> Option<serde_json::Value> {
    let ask = async {
        let request = Request::get(format!("http://127.0.0.1:{port}/api/health"))
            .body(Full::new(Bytes::new()))
            .ok()?;
        let response = client().request(request).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = response.into_body().collect().await.ok()?.to_bytes();
        serde_json::from_slice(&bytes).ok()
    };
    tokio::time::timeout(Duration::from_secs(10), ask)
        .await
        .ok()
        .flatten()
}
