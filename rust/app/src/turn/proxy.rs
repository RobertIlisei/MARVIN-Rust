//! `POST /api/proxy/openrouter/*`: the program's requests, sent on to
//! OpenRouter with the key in the header it wants. The key is never logged.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Response, StatusCode, header, request};
use bytes::Bytes;
use marvin_runner::proxy;
use marvin_settings::auth::PROXY_TOKEN_HEADER;
use serde_json::{Value, json};

use super::{TurnService, answer};
use crate::csrf;

/// How long the upstream may say nothing: before its first byte and between
/// two. Node's `fetch` allows the same; a stream that keeps talking has no
/// limit.
const SILENCE: Duration = Duration::from_secs(300);
const CONNECT: Duration = Duration::from_secs(10);

static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| client(SILENCE));

fn client(silence: Duration) -> Option<reqwest::Client> {
    crate::settings::outbound()
        // The request carries the key; a redirect must not carry it on.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT)
        .read_timeout(silence)
        .build()
        .ok()
}

fn failed(message: &str) -> Response<Body> {
    answer(500, json!({"error": message}))
}

fn text(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name)?.to_str().ok().map(Into::into)
}

fn plain(status: u16, body: Value) -> Response<Body> {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}

/// Whether the request names this engine: one `Host`, loopback and our port.
/// The original has no such check; a name of someone else's that resolves to
/// loopback reaches it.
fn names_this_engine(headers: &HeaderMap, port: u16) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    let (Some(host), None) = (hosts.next(), hosts.next()) else {
        return false;
    };
    host.to_str().is_ok_and(|host| {
        ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|name| host.eq_ignore_ascii_case(&format!("{name}:{port}")))
    })
}

pub async fn post(service: Arc<TurnService>, parts: request::Parts, body: Bytes) -> Response<Body> {
    if !names_this_engine(&parts.headers, service.config.port) {
        return plain(
            403,
            json!({"error": "proxy-host", "detail": "the Host header is not this loopback address"}),
        );
    }
    if let Some(refusal) = csrf::require_loopback_client(&parts.headers) {
        return refusal;
    }
    let presented = text(&parts.headers, PROXY_TOKEN_HEADER);
    if !service.runner.proxy_admits(presented.as_deref()) {
        return plain(
            403,
            json!({"error": "proxy-token", "detail": "missing or invalid proxy token"}),
        );
    }
    let path = proxy::upstream_path(parts.uri.path());
    let text_body = String::from_utf8_lossy(&body);
    if let Some(tokens) = proxy::counted(&path, &text_body) {
        return plain(200, json!({"input_tokens": tokens}));
    }
    let Some(client) = CLIENT.as_ref() else {
        return failed("Proxy request failed");
    };
    let url = format!("{}/{path}", service.openrouter);
    let mut headers = HeaderMap::new();
    for (name, value) in &parts.headers {
        if proxy::forwarded(name.as_str()) && name != header::CONTENT_LENGTH {
            headers.append(name.clone(), value.clone());
        }
    }
    let key = text(&parts.headers, "x-api-key").unwrap_or_default();
    let Ok(mut bearer) = HeaderValue::from_str(&proxy::bearer(&key)) else {
        return failed("Proxy request failed");
    };
    bearer.set_sensitive(true);
    headers.insert(header::AUTHORIZATION, bearer);
    headers.insert(
        HeaderName::from_static("http-referer"),
        HeaderValue::from_static("https://github.com/RobertIlisei/MARVIN-Rust"),
    );
    headers.insert(
        HeaderName::from_static("x-title"),
        HeaderValue::from_static("MARVIN"),
    );
    crate::log(&format!(
        "[PROXY] Sending request to {url} with method POST and body length {}",
        marvin_base::js::len(&text_body)
    ));
    let request = client.post(&url).headers(headers).body(body);
    send_on(request, SILENCE).await
}

async fn send_on(request: reqwest::RequestBuilder, silence: Duration) -> Response<Body> {
    let response = match tokio::time::timeout(silence, request.send()).await {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => return failed(&e.without_url().to_string()),
        Err(_) => return failed("the upstream did not answer"),
    };
    crate::log(&format!(
        "[PROXY] OpenRouter returned status: {}",
        response.status().as_u16()
    ));
    let status = response.status().as_u16();
    // The body goes on as it came, so what says how it is packed goes with it.
    let mut kept = response.headers().clone();
    kept.remove(header::TRANSFER_ENCODING);
    kept.remove(header::CONNECTION);
    let mut out = Response::new(Body::from_stream(response.bytes_stream()));
    *out.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    *out.headers_mut() = kept;
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

    use std::io::{Read, Write};
    use std::net::TcpListener;

    use axum::body::to_bytes;

    use super::*;

    const SHORT: Duration = Duration::from_millis(600);

    /// An upstream that writes `parts`, a pause before each, then says nothing.
    fn upstream(parts: Vec<(u64, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut caller, _) = listener.accept().unwrap();
            let _ = caller.read(&mut [0; 4096]);
            for (pause, part) in parts {
                std::thread::sleep(Duration::from_millis(pause));
                if caller.write_all(&part).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        });
        url
    }

    async fn answered(parts: Vec<(u64, Vec<u8>)>) -> Response<Body> {
        let url = upstream(parts);
        let request = client(SHORT).unwrap().post(url).body("x");
        tokio::time::timeout(Duration::from_secs(4), send_on(request, SHORT))
            .await
            .unwrap()
    }

    fn part(pause: u64, text: &str) -> (u64, Vec<u8>) {
        (pause, text.as_bytes().to_vec())
    }

    const CHUNKED: &str = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";

    #[tokio::test]
    async fn a_packed_body_stays_marked_as_packed() {
        let head = "HTTP/1.1 200 OK\r\ncontent-encoding: gzip\r\ncontent-length: 3\r\n\r\nabc";
        let response = answered(vec![part(0, head)]).await;
        assert_eq!(response.headers()["content-encoding"], "gzip");
        let body = to_bytes(response.into_body(), 100).await.unwrap();
        assert_eq!(&body[..], b"abc");
    }

    #[tokio::test]
    async fn a_silent_upstream_is_given_up_on() {
        assert_eq!(answered(Vec::new()).await.status(), 500);
        let response = answered(vec![part(0, CHUNKED), part(0, "1\r\na\r\n")]).await;
        let body =
            tokio::time::timeout(Duration::from_secs(4), to_bytes(response.into_body(), 100))
                .await
                .expect("the stalled stream has to end");
        assert!(body.is_err());
    }

    #[tokio::test]
    async fn a_long_stream_that_keeps_talking_lives() {
        let mut parts = vec![part(0, CHUNKED)];
        parts.extend((0..5).map(|_| part(200, "1\r\na\r\n")));
        parts.push(part(0, "0\r\n\r\n"));
        let response = answered(parts).await;
        let body = to_bytes(response.into_body(), 100).await.unwrap();
        assert_eq!(&body[..], b"aaaaa");
    }
}
