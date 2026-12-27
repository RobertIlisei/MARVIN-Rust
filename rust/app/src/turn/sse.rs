//! Server-sent events, framed as the original frames them. A reader that goes
//! away only drops its subscription: the turn goes on.

use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Response, header};
use bytes::Bytes;
use marvin_base::json;
use marvin_turns::registry::{Feed, Subscription};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::routes::NEXT_VARY;

const HEARTBEAT: Duration = Duration::from_secs(25);

pub fn frame(name: &str, data: &Value) -> Bytes {
    format!("event: {name}\ndata: {}\n\n", json::stringify(data)).into()
}

pub fn response(body: Body) -> Response<Body> {
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/event-stream"),
        (header::CACHE_CONTROL, "no-store, no-transform"),
        (header::CONNECTION, "keep-alive"),
        (header::VARY, NEXT_VARY),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn terminal(name: &str) -> bool {
    matches!(name, "turn.completed" | "turn.error")
}

/// What is already known, then the turn's events up to its end.
pub fn replayed(first: Vec<Bytes>, events: Option<Subscription>) -> Response<Body> {
    let state = (first.into_iter(), events);
    let stream = futures_util::stream::unfold(state, |(mut first, mut events)| async move {
        if let Some(chunk) = first.next() {
            return Some((Ok::<_, Infallible>(chunk), (first, events)));
        }
        let event = events.as_mut()?.recv().await?;
        if terminal(event.name) {
            events = None;
        }
        Some((Ok(frame(event.name, &event.data)), (first, events)))
    });
    response(Body::from_stream(stream))
}

pub fn turn(events: Subscription) -> Response<Body> {
    replayed(Vec::new(), Some(events))
}

/// A stream that stays open: the chunks of a channel, with a ping between.
/// `keep` lives as long as the reader does.
pub fn open<K: Send + 'static>(chunks: mpsc::UnboundedReceiver<Bytes>, keep: K) -> Response<Body> {
    let mut ping = tokio::time::interval(HEARTBEAT);
    ping.reset();
    let state = (chunks, ping, keep);
    let stream = futures_util::stream::unfold(state, |(mut chunks, mut ping, keep)| async move {
        let chunk = tokio::select! {
            chunk = chunks.recv() => chunk?,
            _ = ping.tick() => Bytes::from_static(b": ping\n\n"),
        };
        Some((Ok::<_, Infallible>(chunk), (chunks, ping, keep)))
    });
    response(Body::from_stream(stream))
}

/// The project's feed into a channel, until nobody reads it.
pub fn pump(mut feed: Feed, out: mpsc::UnboundedSender<Bytes>) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                event = feed.recv() => match event {
                    Some(event) => {
                        if out.send(frame(event.name, &event.data)).is_err() {
                            return;
                        }
                    }
                    None => return,
                },
                () = out.closed() => return,
            }
        }
    });
}
