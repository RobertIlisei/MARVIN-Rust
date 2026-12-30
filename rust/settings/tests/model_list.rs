//! The model list with a server that never answers: nobody waits for it.

#![allow(clippy::unwrap_used)]

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::Fixture;
use marvin_settings::auth::Secret;
use marvin_settings::models::{
    SignIn, context_window_for, list_models, list_models_cached, refresh_models,
};
use marvin_settings::roles::effort_options;
use marvin_settings::routes::get_auth;
use marvin_settings::{Ctx, Http, HttpError};
use serde_json::{Value, json};

/// Asks the local server, whatever the address says. While `answer` is empty
/// the server says nothing and the request runs out of time.
struct Stalls {
    server: SocketAddr,
    answer: Mutex<Option<(u16, Value)>>,
    asked: AtomicUsize,
    running: AtomicUsize,
    fixture: &'static Fixture,
}

impl Http for &'static Stalls {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let mut server = TcpStream::connect(self.server).map_err(|_| HttpError::Failed)?;
        server
            .write_all(b"GET /v1/models HTTP/1.1\r\n\r\n")
            .unwrap();
        if let Some((status, body)) = self.answer.lock().unwrap().clone() {
            return Ok((status, body.to_string().into_bytes()));
        }
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let _ = server.read(&mut [0; 16]);
        Err(HttpError::Timeout)
    }

    fn refresh_elsewhere(&self, ctx: &Ctx, asked: SignIn) -> bool {
        let (http, env) = (*self, ctx.env.clone());
        http.running.fetch_add(1, Ordering::SeqCst);
        thread::spawn(move || {
            let ctx = Ctx {
                env: &env,
                http: &http,
                ..http.fixture.ctx()
            };
            refresh_models(&ctx, asked);
            http.running.fetch_sub(1, Ordering::SeqCst);
        });
        true
    }
}

/// A server that takes a connection and never says a word.
fn server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    thread::spawn(move || listener.incoming().collect::<Vec<_>>());
    at
}

fn stalls(key: &str) -> &'static &'static Stalls {
    let at = server();
    let mut fixture = Fixture::new();
    fixture.set("ANTHROPIC_API_KEY", key);
    let http = Stalls {
        server: at,
        answer: Mutex::new(None),
        asked: AtomicUsize::new(0),
        running: AtomicUsize::new(0),
        fixture: Box::leak(Box::new(fixture)),
    };
    let http: &'static Stalls = Box::leak(Box::new(http));
    Box::leak(Box::new(http))
}

fn ctx(http: &'static &'static Stalls) -> Ctx<'static> {
    Ctx {
        http,
        ..http.fixture.ctx()
    }
}

fn settled(http: &Stalls) {
    let until = Instant::now() + Duration::from_secs(30);
    while http.running.load(Ordering::SeqCst) > 0 {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(20));
    }
}

/// A read that must not wait; the ids it names.
fn at_once(ctx: &Ctx) -> Vec<String> {
    let asked = Instant::now();
    let list = list_models_cached(ctx);
    assert!(asked.elapsed() < Duration::from_secs(1));
    list.models.into_iter().map(|m| m.id).collect()
}

fn one_model() -> (u16, Value) {
    (
        200,
        json!({ "data": [{ "id": "claude-opus-9", "created_at": "2030-01-01T00:00:00Z" }] }),
    )
}

#[test]
fn nobody_waits_for_a_server_that_hangs_and_one_asks() {
    let http = stalls("sk-ant-invented");
    thread::scope(|tabs| {
        for _ in 0..7 {
            tabs.spawn(|| assert!(!at_once(&ctx(http)).is_empty()));
        }
    });
    settled(http);
    assert_eq!(
        http.asked.load(Ordering::SeqCst),
        1,
        "one refresh for seven tabs"
    );
    at_once(&ctx(http));
    settled(http);
    assert_eq!(
        http.asked.load(Ordering::SeqCst),
        1,
        "the failure is remembered"
    );
    get_auth(&ctx(http));
    at_once(&ctx(http));
    settled(http);
    assert_eq!(
        http.asked.load(Ordering::SeqCst),
        2,
        "the settings were opened"
    );
}

#[test]
fn another_key_never_gets_the_old_list_and_asks_at_once() {
    let http = stalls("sk-ant-first");
    *http.answer.lock().unwrap() = Some(one_model());
    // The picker always asks, and feeds the cache.
    assert_eq!(list_models(&ctx(http)).source, "anthropic-api");
    assert_eq!(at_once(&ctx(http)), ["claude-opus-9"]);
    assert_eq!(http.asked.load(Ordering::SeqCst), 1);

    *http.answer.lock().unwrap() = None;
    let mut env = http.fixture.env.clone();
    env.insert("ANTHROPIC_API_KEY".into(), "sk-ant-second".into());
    let other = Ctx {
        env: &env,
        ..ctx(http)
    };
    // Only the stored list, which names no sign-in and is not live.
    assert!(list_models_cached(&other).models.iter().all(|m| !m.live));
    settled(http);
    assert_eq!(http.asked.load(Ordering::SeqCst), 2);
    assert_eq!(at_once(&ctx(http)), ["claude-opus-9"]);
}

#[test]
fn a_refused_keychain_token_is_read_again() {
    let http = stalls("");
    let keychain = |token: &str| {
        *http.fixture.keychain.0.lock().unwrap() =
            Some(json!({ "claudeAiOauth": { "accessToken": token } }).to_string());
    };
    keychain("sk-ant-oat-old");
    *http.answer.lock().unwrap() = Some((401, json!({})));
    list_models(&ctx(http));
    keychain("sk-ant-oat-new");
    let token = marvin_settings::auth::read_host_token(&ctx(http), 0).unwrap();
    assert_eq!(token.expose(), "sk-ant-oat-new");
}

fn ids(list: &marvin_settings::models::ModelList) -> Vec<&str> {
    list.models.iter().map(|m| m.id.as_str()).collect()
}

/// A start of its own over the same data folder: nothing held in memory.
fn after_a_start(http: &'static &'static Stalls) -> marvin_settings::models::ModelList {
    let cache = marvin_settings::Cache::default();
    list_models_cached(&Ctx {
        cache: &cache,
        ..http.fixture.ctx()
    })
}

#[test]
fn the_last_live_list_is_kept_without_the_sign_in_and_used_after_a_start() {
    let http = stalls("sk-ant-invented-key");
    let file = http.fixture.data.join("model-list.json");
    *http.answer.lock().unwrap() = Some(one_model());
    list_models(&ctx(http));
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(kept.starts_with("{\n  \"version\": 1,\n  \"fetchedAt\": "));
    assert!(!kept.contains("invented") && !kept.contains("live"));
    *http.answer.lock().unwrap() = None;
    list_models(&ctx(http));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), kept);
    let list = after_a_start(http);
    assert_eq!(ids(&list), ["claude-opus-9"]);
    assert!(!list.models[0].live);
}

#[test]
fn a_stored_list_that_does_not_fit_is_not_used() {
    let http = stalls("sk-ant-invented");
    let file = http.fixture.data.join("model-list.json");
    let stored = |id: &str| {
        json!({"version": 1, "fetchedAt": "2026-01-01T00:00:00.000Z",
            "models": [{"id": id, "displayName": "x", "tier": "opus", "createdAt": null}]})
        .to_string()
    };
    // The other provider's: left where it is.
    common::write(&file, &stored("vendor/claude-opus-9"));
    assert!(ids(&after_a_start(http)).contains(&"claude-opus-5-6"));
    assert!(file.exists());
    for damaged in [
        "{not json".to_string(),
        stored("--dangerously"),
        "{}".into(),
    ] {
        common::write(&file, &damaged);
        assert!(ids(&after_a_start(http)).contains(&"claude-opus-5-6"));
        assert!(!file.exists(), "{damaged}");
    }
    let aside = std::fs::read_dir(&http.fixture.data)
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy()
                .starts_with("model-list.json.damaged-")
        })
        .count();
    assert!(aside >= 1);
}

/// The window and the levels are the provider's word where it gives them.
#[test]
fn a_listed_model_has_the_window_and_the_levels_of_the_list() {
    let http = stalls("sk-ant-facts");
    let level = |on: bool| json!({"supported": on});
    let model = |id: &str, window: u64| {
        json!({"type": "model", "id": id, "display_name": id,
               "created_at": "2027-01-01T00:00:00Z", "max_input_tokens": window,
               "capabilities": {"effort": {
                   "supported": true, "low": level(true), "medium": level(true),
                   "high": level(true), "xhigh": null, "max": level(true)}}})
    };
    let answer = json!({"has_more": false, "data": [
        model("claude-invented-9", 750_000),
        model("claude-opus-4-6", 1_000_000),
    ]});
    *http.answer.lock().unwrap() = Some((200, answer));
    let list = list_models(&ctx(http));
    assert_eq!(list.error, None);
    let window = |id: &str| context_window_for(&list, id);
    assert_eq!(window("claude-invented-9"), 750_000.0);
    // The program uses the long window of this one only when asked by name.
    assert_eq!(window("claude-opus-4-6"), 200_000.0);
    assert_eq!(window("claude-opus-4-6[1m]"), 1_000_000.0);
    assert_eq!(
        effort_options(Some("claude-invented-9")),
        ["low", "medium", "high", "max"]
    );
    // What the app's menus offer is what a turn can run with.
    let sent = list.to_json();
    assert!(sent["models"].as_array().unwrap().len() == 2);
    for model in sent["models"].as_array().unwrap() {
        let runs = effort_options(model["id"].as_str());
        assert_eq!(model["efforts"], json!(runs), "{model}");
    }
}
