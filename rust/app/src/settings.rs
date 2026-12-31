//! Models, sign-in, Honeycomb, skills, plugins and slash commands, over
//! `marvin-settings`. A body this reader refuses goes to the original, which
//! answers it as it always did; so does a change the original holds in memory.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderValue, Response, StatusCode, header, request};
use bytes::Bytes;
use marvin_base::js;
use marvin_files::reply::WENT_WRONG;
use marvin_settings::auth::Secret;
use marvin_settings::models::SignIn;
use marvin_settings::routes::{self as settings, Reply};
use marvin_settings::{Cache, Ctx, Http, HttpError, SystemKeychain};
use serde_json::Value;

use crate::config::Config;
use crate::csrf;
use crate::routes::{Answer, App, Behind, next_json};
use crate::user_key;

/// What the original keeps in module variables.
static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);
/// The original writes these files from one thread; so does the port.
static WRITES: Mutex<()> = Mutex::new(());
/// Where the engine's own requests to the internet start. As the original's
/// `fetch`: the proxy variables count only with `NODE_USE_ENV_PROXY=1`, and
/// `NODE_EXTRA_CA_CERTS` adds to the built-in roots.
pub(crate) fn outbound() -> reqwest::ClientBuilder {
    let mut builder = reqwest::Client::builder();
    if std::env::var("NODE_USE_ENV_PROXY").as_deref() != Ok("1") {
        builder = builder.no_proxy();
    }
    let extra = std::env::var_os("NODE_EXTRA_CA_CERTS").and_then(|p| std::fs::read(p).ok());
    let extra = extra.and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok());
    for certificate in extra.into_iter().flatten() {
        builder = builder.add_root_certificate(certificate);
    }
    builder
}

fn client(redirects: reqwest::redirect::Policy) -> Option<reqwest::Client> {
    outbound().redirect(redirects).build().ok()
}

static CLIENT: LazyLock<Option<reqwest::Client>> =
    LazyLock::new(|| client(reqwest::redirect::Policy::limited(20)));
/// For a request with a header that may hold a key: a redirect would carry it
/// to another host.
static DIRECT: LazyLock<Option<reqwest::Client>> =
    LazyLock::new(|| client(reqwest::redirect::Policy::none()));

/// The headers known to hold no key. Every other one counts as a key.
const PLAIN_HEADERS: [&str; 4] = ["accept", "anthropic-version", "content-type", "user-agent"];

struct Net {
    handle: tokio::runtime::Handle,
    search_path: String,
}

impl Http for Net {
    fn get(
        &self,
        url: &str,
        headers: &[(&'static str, Secret)],
        timeout_ms: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        let failed = |e: reqwest::Error| {
            if e.is_timeout() {
                HttpError::Timeout
            } else {
                HttpError::Failed
            }
        };
        let keyed = headers
            .iter()
            .any(|(name, _)| !PLAIN_HEADERS.contains(&name.to_ascii_lowercase().as_str()));
        let client = if keyed { &DIRECT } else { &CLIENT };
        let client = client.as_ref().ok_or(HttpError::Failed)?;
        let mut request = client.get(url).timeout(Duration::from_millis(timeout_ms));
        for (name, value) in headers {
            let mut value = HeaderValue::from_str(value.expose()).map_err(|_| HttpError::Failed)?;
            value.set_sensitive(true);
            request = request.header(*name, value);
        }
        // A model route reads the settings from inside its own async run.
        tokio::task::block_in_place(|| {
            self.handle.block_on(async {
                let response = request.send().await.map_err(failed)?;
                let status = response.status().as_u16();
                let body = response.bytes().await.map_err(failed)?;
                Ok((status, body.to_vec()))
            })
        })
    }

    fn refresh_elsewhere(&self, ctx: &Ctx, asked: SignIn) -> bool {
        let (data_dir, home, cwd, env, macos) = (
            ctx.data_dir.to_path_buf(),
            ctx.home.to_path_buf(),
            ctx.cwd.to_path_buf(),
            ctx.env.clone(),
            ctx.macos,
        );
        let (handle, search_path) = (self.handle.clone(), self.search_path.clone());
        // Not a thread of the runtime: a stop does not wait for the network.
        std::thread::Builder::new()
            .spawn(move || {
                let keychain = SystemKeychain {
                    search_path: search_path.clone(),
                };
                let http = Net {
                    handle,
                    search_path,
                };
                let ctx = Ctx {
                    data_dir: &data_dir,
                    home: &home,
                    cwd: &cwd,
                    env: &env,
                    macos,
                    keychain: &keychain,
                    http: &http,
                    cache: &CACHE,
                };
                marvin_settings::models::refresh_models(&ctx, asked);
            })
            .is_ok()
    }
}

fn thrown() -> Response<Body> {
    next_json(
        StatusCode::INTERNAL_SERVER_ERROR,
        &serde_json::json!({ "error": WENT_WRONG }),
    )
}

/// `marvin-settings`' view of this process. Blocking: it may ask the network.
pub fn with_ctx<T>(
    config: &Config,
    handle: tokio::runtime::Handle,
    work: impl FnOnce(&Ctx) -> T,
) -> T {
    let env = crate::child::environment(config).into_iter().collect();
    let keychain = SystemKeychain {
        search_path: config.search_path.clone(),
    };
    let http = Net {
        handle,
        search_path: config.search_path.clone(),
    };
    work(&Ctx {
        data_dir: &config.data_dir,
        home: &config.home,
        cwd: config
            .server_js
            .parent()
            .unwrap_or(std::path::Path::new("/")),
        env: &env,
        macos: cfg!(target_os = "macos"),
        keychain: &keychain,
        http: &http,
        cache: &CACHE,
    })
}

/// Run one operation off the async threads, with the original's process as it
/// is seen from there. `None` where the original has to answer.
async fn operate(
    app: Arc<App>,
    writes: bool,
    work: impl FnOnce(&Ctx) -> Reply + Send + 'static,
) -> Option<Response<Body>> {
    let handle = tokio::runtime::Handle::current();
    let reply = tokio::task::spawn_blocking(move || {
        with_ctx(&app.config, handle, |ctx| {
            let _one = writes.then(|| WRITES.lock().unwrap_or_else(PoisonError::into_inner));
            work(ctx)
        })
    })
    .await;
    match reply {
        Ok(Reply::Json(status, value)) => Some(next_json(
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            &value,
        )),
        Ok(Reply::Forward) => None,
        Ok(Reply::Thrown) | Err(_) => Some(thrown()),
    }
}

async fn read(app: Arc<App>, work: impl FnOnce(&Ctx) -> Reply + Send + 'static) -> Response<Body> {
    // A read never forwards.
    operate(app, false, work).await.unwrap_or_else(thrown)
}

fn no_store(mut response: Response<Body>) -> Response<Body> {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

struct Query(Vec<(String, String)>);

impl Query {
    fn of(parts: &request::Parts) -> Self {
        let raw = parts.uri.query().unwrap_or_default();
        Query(
            form_urlencoded::parse(raw.as_bytes())
                .into_owned()
                .collect(),
        )
    }
    /// `searchParams.get`: the first one.
    fn get(&self, key: &str) -> Option<String> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
}

/// `req.json()`, for the bodies this reader takes.
fn json_body(body: &[u8]) -> Option<Value> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    serde_json::from_slice(body).ok()
}

/// A mutating route with a JSON body: the guard, the size cap, the body.
/// `route` is its switch, for the requests the original has to answer.
async fn change(
    app: Arc<App>,
    route: &'static str,
    cap: Option<f64>,
    parts: request::Parts,
    body: Bytes,
    work: impl FnOnce(&Ctx, &Value) -> Reply + Send + 'static,
) -> Response<Body> {
    if let Some(refused) = csrf::require_marvin_client(&parts.headers) {
        return refused;
    }
    if let Some(cap) = cap {
        let length = parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .map_or(0.0, js::number);
        if length > cap {
            return next_json(
                StatusCode::PAYLOAD_TOO_LARGE,
                &serde_json::json!({ "error": "body too large" }),
            );
        }
    }
    let Some(value) = json_body(&body) else {
        return app.original(route, parts, body).await;
    };
    match operate(app.clone(), true, move |ctx| work(ctx, &value)).await {
        Some(response) => response,
        None => app.original(route, parts, body).await,
    }
}

/// Refused unless it is the user's own hand: what installs something new for
/// every tab or decides what may, whose account a turn uses, which models read
/// the project's text, and which plugins a project runs.
fn only_the_user(parts: &request::Parts) -> Option<Response<Body>> {
    let refused = user_key::hand(parts).own_if_keyed().err()?;
    Some(crate::routes::error(
        StatusCode::FORBIDDEN,
        refused,
        "user-only",
    ))
}

/// A route of `/api/library/`. It keeps its own locks, because it may be
/// waiting for a repository while another route writes.
async fn library(
    app: Arc<App>,
    parts: request::Parts,
    body: Bytes,
    work: impl FnOnce(&Ctx, &Value) -> Reply + Send + 'static,
) -> Response<Body> {
    if let Some(refused) = csrf::require_marvin_client(&parts.headers) {
        return refused;
    }
    if let Some(refused) = only_the_user(&parts) {
        return refused;
    }
    #[allow(clippy::cast_precision_loss)]
    if body.len() as f64 > settings::LIBRARY_MAX_BYTES {
        return next_json(
            StatusCode::PAYLOAD_TOO_LARGE,
            &serde_json::json!({ "error": "body too large" }),
        );
    }
    let Some(value) = json_body(&body).filter(Value::is_object) else {
        return next_json(
            StatusCode::BAD_REQUEST,
            &serde_json::json!({ "error": "the body is not a JSON object" }),
        );
    };
    read(app, move |ctx| work(ctx, &value)).await
}

pub fn library_state(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let dir = Query::of(&parts).get("workDir");
        no_store(read(app, move |ctx| settings::get_library(ctx, dir.as_deref())).await)
    })
}

pub fn library_check(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::check_library))
}

pub fn library_preview(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::preview_library))
}

pub fn library_apply(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::apply_library))
}

pub fn library_back(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::library_back))
}

pub fn library_remove(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::library_remove))
}

pub fn library_source(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(library(app, parts, body, settings::library_source))
}

pub fn library_prefs(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    let owned = user_key::hand(&parts).own().is_ok();
    Box::pin(library(app, parts, body, move |ctx, value| {
        settings::library_prefs(ctx, value, owned)
    }))
}

/// How often it is asked whether a check is due, and how long after the start
/// for the first time: a start has better things to do.
const LOOK_EVERY: Duration = Duration::from_secs(15 * 60);
const LOOK_FIRST: Duration = Duration::from_secs(60);

/// The quiet daily look for updates of skills and plugins (ADR-0154).
pub async fn look_for_updates(config: Arc<Config>) {
    let handle = tokio::runtime::Handle::current();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + LOOK_FIRST, LOOK_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let (config, handle) = (Arc::clone(&config), handle.clone());
        let done = tokio::task::spawn_blocking(move || {
            with_ctx(&config, handle, |ctx| {
                marvin_settings::library::is_due(ctx, js::now_ms())
                    .then(|| marvin_settings::library::daily(ctx))
            })
        })
        .await;
        if let Ok(Some(Err(no))) = done {
            crate::log(&format!(
                "the look for updates did not finish: {}",
                no.message
            ));
        }
    }
}

/// A mutating route without a body.
async fn remove(
    app: Arc<App>,
    parts: request::Parts,
    work: impl FnOnce(&Ctx) -> Reply + Send + 'static,
) -> Response<Body> {
    if let Some(refused) = csrf::require_marvin_client(&parts.headers) {
        return refused;
    }
    operate(app, true, work).await.unwrap_or_else(thrown)
}

pub fn models(app: Arc<App>, _: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move { no_store(read(app, settings::get_models).await) })
}

pub fn roles(app: Arc<App>, _: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move { no_store(read(app, settings::get_roles).await) })
}

pub fn set_roles(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let here = matches!(app.behind, Behind::Rust(_));
        let hand = crate::user_key::hand(&parts);
        let before = crate::turn::supervisor_role(&app).await;
        let response = change(
            app.clone(),
            "MODEL_ROLES_SET",
            None,
            parts,
            body,
            move |ctx, body| settings::put_roles_as(ctx, body, here),
        )
        .await;
        crate::turn::tell_supervisor(&app, before, hand).await;
        response
    })
}

pub fn change_role(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let here = matches!(app.behind, Behind::Rust(_));
        let hand = crate::user_key::hand(&parts);
        let before = crate::turn::supervisor_role(&app).await;
        let response = change(
            app.clone(),
            "MODEL_ROLES_CHANGE",
            None,
            parts,
            body,
            move |ctx, body| settings::patch_roles_as(ctx, body, here),
        )
        .await;
        crate::turn::tell_supervisor(&app, before, hand).await;
        response
    })
}

pub fn auth(app: Arc<App>, _: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move { read(app, settings::get_auth).await })
}

pub fn save_auth(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let cap = Some(settings::AUTH_MAX_BYTES);
        change(
            app,
            "AUTH_CONFIG_SAVE",
            cap,
            parts,
            body,
            settings::post_auth,
        )
        .await
    })
}

pub fn delete_auth(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        remove(app, parts, settings::delete_auth).await
    })
}

pub fn honeycomb_test(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        let sandbox = crate::files::context(&app.config);
        change(
            app,
            "HONEYCOMB_TEST",
            None,
            parts,
            body,
            move |ctx, value| settings::honeycomb_test(ctx, &sandbox, value),
        )
        .await
    })
}

pub fn skills(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let dir = Query::of(&parts).get("workDir");
        read(app, move |ctx| settings::get_skills(ctx, dir.as_deref())).await
    })
}

pub fn skill_content(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let query = Query::of(&parts);
        let (path, dir) = (query.get("path"), query.get("workDir"));
        read(app, move |ctx| {
            settings::get_content(ctx, path.as_deref(), dir.as_deref())
        })
        .await
    })
}

pub fn park(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        let cap = Some(settings::PARK_MAX_BYTES);
        change(app, "SKILLS_PARK", cap, parts, body, settings::park).await
    })
}

pub fn unpark(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let dir = Query::of(&parts).get("workDir");
        remove(app, parts, move |ctx| settings::unpark(ctx, dir.as_deref())).await
    })
}

pub fn scaffold(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        change(
            app,
            "SKILLS_SCAFFOLD",
            None,
            parts,
            body,
            settings::scaffold,
        )
        .await
    })
}

pub fn add_skill(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let cap = Some(settings::INSTALL_MAX_BYTES);
        change(app, "SKILLS_ADD", cap, parts, body, settings::add_skill).await
    })
}

pub fn enable_skills(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        let cap = Some(settings::ENABLE_MAX_BYTES);
        change(
            app,
            "SKILLS_ENABLE",
            cap,
            parts,
            body,
            settings::enable_skills,
        )
        .await
    })
}

pub fn plugins(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let dir = Query::of(&parts).get("workDir");
        read(app, move |ctx| settings::get_plugins(ctx, dir.as_deref())).await
    })
}

pub fn set_plugins(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let cap = Some(settings::PLUGINS_MAX_BYTES);
        change(app, "PLUGINS_SET", cap, parts, body, settings::post_plugins).await
    })
}

pub fn install_plugin(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refused) = only_the_user(&parts) {
            return refused;
        }
        let cap = Some(settings::INSTALL_MAX_BYTES);
        change(
            app,
            "PLUGINS_INSTALL",
            cap,
            parts,
            body,
            settings::install_plugin,
        )
        .await
    })
}

pub fn commands(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let query = Query::of(&parts);
        let (project_id, work_dir, q) =
            (query.get("projectId"), query.get("workDir"), query.get("q"));
        read(app, move |ctx| {
            settings::commands(
                ctx,
                &settings::CommandsQuery {
                    project_id: project_id.as_deref(),
                    work_dir: work_dir.as_deref(),
                    q: q.as_deref(),
                },
            )
        })
        .await
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Answers every request with `answer` and counts them.
    fn serve(answer: String, seen: Arc<AtomicUsize>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        port
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_header_that_may_hold_a_key_never_follows_a_redirect() {
        let reached = Arc::new(AtomicUsize::new(0));
        let ok = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";
        let other = serve(ok.into(), reached.clone());
        let moved = format!(
            "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{other}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        let first = serve(moved, Arc::default());
        let net = Net {
            handle: tokio::runtime::Handle::current(),
            search_path: String::new(),
        };
        let get = |names: &[&'static str]| {
            let headers: Vec<_> = names.iter().map(|n| (*n, Secret::new("v"))).collect();
            let url = format!("http://127.0.0.1:{first}/");
            net.get(&url, &headers, 5000).unwrap().0
        };
        for name in [
            "x-api-key",
            "Authorization",
            "X-Honeycomb-Team",
            "x-any-new-header",
        ] {
            assert_eq!(get(&["anthropic-version", name]), 302, "{name}");
        }
        assert_eq!(reached.load(Ordering::SeqCst), 0);
        assert_eq!(get(&[]), 200);
        assert_eq!(get(&["anthropic-version"]), 200);
        assert_eq!(reached.load(Ordering::SeqCst), 2);
    }
}
