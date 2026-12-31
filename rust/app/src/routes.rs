//! The route table: what Rust answers. Everything else goes to the original.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::uri::Authority;
use axum::http::{Method, Request, Response, StatusCode, header, request};
use axum::{Router, routing::any};
use bytes::Bytes;
use serde_json::{Value, json};

use crate::child::Engine;
use crate::config::Config;
use crate::files;
use crate::graph;
use crate::guard::{self, Refusal};
use crate::health::{self, HealthState};
use crate::notes;
use crate::proxy::{self, HttpClient};
use crate::sessions;
use crate::settings;
use crate::turn::{self, TurnService};
use crate::turns;
use crate::user_key::{self, UserKey};

/// Request bodies are read whole so the guard can see them; the original does
/// the same before it looks at one.
const BODY_LIMIT: usize = 1 << 30;

pub type Answer = Pin<Box<dyn Future<Output = Response<Body>> + Send>>;

pub struct Route {
    pub name: &'static str,
    /// `MARVIN_RUST_ROUTE_<SWITCH>=original` switches it off. Routes that share
    /// confirm tokens or other state share a switch, so they move together.
    pub switch: &'static str,
    pub method: Method,
    pub path: &'static str,
    pub handler: fn(Arc<App>, request::Parts, Bytes) -> Answer,
}

const fn route(
    name: &'static str,
    method: Method,
    path: &'static str,
    handler: fn(Arc<App>, request::Parts, Bytes) -> Answer,
) -> Route {
    Route {
        name,
        switch: name,
        method,
        path,
        handler,
    }
}

/// A route of a family: its switch is the family's.
const fn member(
    family: &'static str,
    name: &'static str,
    method: Method,
    path: &'static str,
    handler: fn(Arc<App>, request::Parts, Bytes) -> Answer,
) -> Route {
    Route {
        name,
        switch: family,
        method,
        path,
        handler,
    }
}

/// The write routes of the file tree: one set of confirm tokens. Saving also
/// tells a running turn what the user typed (ADR-0144), so whoever runs the
/// turns keeps them all.
pub const FILES_WRITE: &str = "FILES_WRITE";
/// The git routes that change something: one set of confirm tokens.
pub const GIT_WRITE: &str = "GIT_WRITE";

/// The one route with a segment that varies.
const SESSION_PATH: &str = "/api/sessions/[sessionId]";

impl Route {
    fn takes(&self, path: &str) -> bool {
        if self.path == SESSION_PATH {
            sessions::session_of(path).is_some()
        } else {
            self.path == path
        }
    }
}

/// A ported route is one line here.
pub const ROUTES: &[Route] = &[
    route("HEALTH", Method::GET, "/api/health", health::route),
    route("SESSIONS", Method::GET, "/api/sessions", sessions::list),
    route("SESSION", Method::GET, SESSION_PATH, sessions::detail),
    route(
        "SESSION_META",
        Method::GET,
        "/api/sessions/meta",
        sessions::session_meta,
    ),
    route("COST", Method::GET, "/api/cost", sessions::cost),
    route("NOTICES", Method::GET, "/api/notices", sessions::notices),
    route("BACKLOG", Method::GET, "/api/backlog", notes::get_backlog),
    route(
        "BACKLOG_ADD",
        Method::POST,
        "/api/backlog",
        notes::post_backlog,
    ),
    route(
        "BACKLOG_CHANGE",
        Method::PATCH,
        "/api/backlog",
        notes::patch_backlog,
    ),
    route(
        "BACKLOG_GROOM",
        Method::GET,
        "/api/backlog/groom",
        notes::get_groom,
    ),
    route(
        "BACKLOG_PROMOTE",
        Method::POST,
        "/api/backlog/promote-issue",
        notes::promote_issue,
    ),
    route("MODELS", Method::GET, "/api/models", settings::models),
    route(
        "MODEL_ROLES",
        Method::GET,
        "/api/models/roles",
        settings::roles,
    ),
    route(
        "MODEL_ROLES_SET",
        Method::PUT,
        "/api/models/roles",
        settings::set_roles,
    ),
    route(
        "MODEL_ROLES_CHANGE",
        Method::PATCH,
        "/api/models/roles",
        settings::change_role,
    ),
    route(
        "AUTH_CONFIG",
        Method::GET,
        "/api/auth/config",
        settings::auth,
    ),
    route(
        "AUTH_CONFIG_SAVE",
        Method::POST,
        "/api/auth/config",
        settings::save_auth,
    ),
    route(
        "AUTH_CONFIG_DELETE",
        Method::DELETE,
        "/api/auth/config",
        settings::delete_auth,
    ),
    route(
        "HONEYCOMB_TEST",
        Method::POST,
        "/api/honeycomb/test",
        settings::honeycomb_test,
    ),
    route("SKILLS", Method::GET, "/api/skills", settings::skills),
    route(
        "SKILLS_CONTENT",
        Method::GET,
        "/api/skills/content",
        settings::skill_content,
    ),
    route(
        "SKILLS_PARK",
        Method::POST,
        "/api/skills/park",
        settings::park,
    ),
    route(
        "SKILLS_UNPARK",
        Method::DELETE,
        "/api/skills/park",
        settings::unpark,
    ),
    route(
        "SKILLS_SCAFFOLD",
        Method::POST,
        "/api/skills/scaffold",
        settings::scaffold,
    ),
    route(
        "SKILLS_ADD",
        Method::POST,
        "/api/skills/add",
        settings::add_skill,
    ),
    route(
        "SKILLS_ENABLE",
        Method::POST,
        "/api/skills/enable",
        settings::enable_skills,
    ),
    route("PLUGINS", Method::GET, "/api/plugins", settings::plugins),
    route(
        "PLUGINS_SET",
        Method::POST,
        "/api/plugins",
        settings::set_plugins,
    ),
    route(
        "PLUGINS_INSTALL",
        Method::POST,
        "/api/plugins/install",
        settings::install_plugin,
    ),
    route(
        "LIBRARY",
        Method::GET,
        "/api/library/updates",
        settings::library_state,
    ),
    route(
        "LIBRARY_CHECK",
        Method::POST,
        "/api/library/check",
        settings::library_check,
    ),
    route(
        "LIBRARY_PREVIEW",
        Method::POST,
        "/api/library/preview",
        settings::library_preview,
    ),
    route(
        "LIBRARY_APPLY",
        Method::POST,
        "/api/library/apply",
        settings::library_apply,
    ),
    route(
        "LIBRARY_BACK",
        Method::POST,
        "/api/library/back",
        settings::library_back,
    ),
    route(
        "LIBRARY_REMOVE",
        Method::POST,
        "/api/library/remove",
        settings::library_remove,
    ),
    route(
        "LIBRARY_SOURCE",
        Method::POST,
        "/api/library/source",
        settings::library_source,
    ),
    route(
        "LIBRARY_PREFS",
        Method::POST,
        "/api/library/prefs",
        settings::library_prefs,
    ),
    route(
        "GRAPH_QUERY",
        Method::GET,
        "/api/graph/query",
        graph::query_get,
    ),
    route(
        "GRAPH_QUERY_POST",
        Method::POST,
        "/api/graph/query",
        graph::query_post,
    ),
    route("GRAPH_HTML", Method::GET, "/api/graph/html", graph::html),
    route("COMMANDS", Method::GET, "/api/commands", settings::commands),
    route(
        "SESSION_PLANS",
        Method::GET,
        "/api/sessions/plans",
        notes::get_plans,
    ),
    route(
        "PROJECTS",
        Method::GET,
        "/api/projects",
        files::projects_list,
    ),
    route(
        "PROJECTS_ADD",
        Method::POST,
        "/api/projects",
        files::projects_add,
    ),
    route(
        "PROJECTS_REMOVE",
        Method::DELETE,
        "/api/projects",
        files::projects_remove,
    ),
    route(
        "PROJECTS_VERIFY",
        Method::GET,
        "/api/projects/verify",
        files::projects_verify,
    ),
    route(
        "PROJECTS_ACTIVE",
        Method::GET,
        "/api/projects/active",
        files::projects_active,
    ),
    route(
        "PROJECTS_SET_ACTIVE",
        Method::PUT,
        "/api/projects/active",
        files::projects_set_active,
    ),
    route(
        "FILES_TREE",
        Method::GET,
        "/api/files/tree",
        files::files_tree,
    ),
    route(
        "FILES_CONTENT",
        Method::GET,
        "/api/files/content",
        files::files_content,
    ),
    route("FILES_RAW", Method::GET, "/api/files/raw", files::files_raw),
    route(
        "FILES_SEARCH",
        Method::GET,
        "/api/files/search",
        files::files_search,
    ),
    route(
        "FILES_STATUS",
        Method::GET,
        "/api/files/status",
        files::files_status,
    ),
    route(
        "FILES_REVEAL",
        Method::POST,
        "/api/files/reveal",
        files::files_reveal,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_CONFIRM",
        Method::POST,
        "/api/files/write/confirm",
        files::write_confirm,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_CREATE",
        Method::POST,
        "/api/files/write/create",
        files::write_create,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_SAVE",
        Method::POST,
        "/api/files/write/save",
        files::write_save,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_RENAME",
        Method::POST,
        "/api/files/write/rename",
        files::write_rename,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_MOVE",
        Method::POST,
        "/api/files/write/move",
        files::write_move,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_DELETE",
        Method::POST,
        "/api/files/write/delete",
        files::write_delete,
    ),
    member(
        FILES_WRITE,
        "FILES_WRITE_UPLOAD",
        Method::POST,
        "/api/files/write/upload",
        files::write_upload,
    ),
    route(
        "GIT_STATUS",
        Method::GET,
        "/api/git/status",
        files::git_status,
    ),
    route("GIT_DIFF", Method::GET, "/api/git/diff", files::git_diff),
    route("GIT_LOG", Method::GET, "/api/git/log", files::git_log),
    route("GIT_GRAPH", Method::GET, "/api/git/graph", files::git_graph),
    route(
        "GIT_BRANCHES",
        Method::GET,
        "/api/git/branch",
        files::git_branches,
    ),
    route("GIT_REPOS", Method::GET, "/api/git/repos", files::git_repos),
    route(
        "GIT_STASH_LIST",
        Method::GET,
        "/api/git/stash",
        files::git_stash_list,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_CONFIRM",
        Method::POST,
        "/api/git/confirm",
        files::write_git_confirm,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_COMMIT",
        Method::POST,
        "/api/git/commit",
        files::write_git_commit,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_STAGE",
        Method::POST,
        "/api/git/stage",
        files::write_git_stage,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_UNSTAGE",
        Method::POST,
        "/api/git/unstage",
        files::write_git_unstage,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_DISCARD",
        Method::POST,
        "/api/git/discard",
        files::write_git_discard,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_BRANCH_CREATE",
        Method::POST,
        "/api/git/branch/create",
        files::write_git_branch_create,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_BRANCH_SWITCH",
        Method::POST,
        "/api/git/branch/switch",
        files::write_git_branch_switch,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_BRANCH_DELETE",
        Method::POST,
        "/api/git/branch/delete",
        files::write_git_branch_delete,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_PUSH",
        Method::POST,
        "/api/git/push",
        files::write_git_push,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_PULL",
        Method::POST,
        "/api/git/pull",
        files::write_git_pull,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_FETCH",
        Method::POST,
        "/api/git/fetch",
        files::write_git_fetch,
    ),
    member(
        GIT_WRITE,
        "GIT_WRITE_STASH",
        Method::POST,
        "/api/git/stash",
        files::write_git_stash,
    ),
];

/// With no original behind, what a handler cannot read is answered as the
/// original answers it: a body that is not JSON with the route's 400, anything
/// else it would have thrown on with a 500.
fn gave_up(parts: &request::Parts, body: &[u8]) -> Response<Body> {
    let text = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    let unread = parts.method != Method::GET
        && !body.is_empty()
        && serde_json::from_slice::<serde_json::Value>(text).is_err();
    if !unread {
        return crate::files::response(marvin_files::reply::Reply::thrown());
    }
    let message = match parts.uri.path() {
        "/api/auth/config" | "/api/backlog" | "/api/backlog/promote-issue" | "/api/skills/park" => {
            "invalid json"
        }
        "/api/projects" | "/api/projects/active" | "/api/skills/scaffold" => "Invalid JSON body",
        _ => "invalid JSON body",
    };
    next_json(
        StatusCode::BAD_REQUEST,
        &serde_json::json!({ "error": message }),
    )
}

/// What Next adds to every route's answer.
pub const NEXT_VARY: &str = "rsc, next-router-state-tree, next-router-prefetch, \
    next-router-segment-prefetch, Accept-Encoding";

/// Who answers what is not in the table: the original, or the turn engine
/// here (RUST-011).
pub enum Behind {
    Original(Engine),
    Rust(Arc<TurnService>),
}

pub struct App {
    pub config: Config,
    pub behind: Behind,
    /// None: this engine cannot tell the user from another program.
    user_key: Option<UserKey>,
    pub health: HealthState,
    /// Confirm tokens of the git routes.
    pub git_confirms: marvin_policy::git_write_confirm_registry::ConfirmRegistry,
    /// Confirm tokens of the file-tree write routes.
    pub fs_confirms: marvin_files::fs_write_confirm_registry::FsConfirms,
    /// File-tree walks in progress.
    pub walks: marvin_files::routes::read::Walks,
    /// Graph reads and the refresh gate.
    pub graph: Arc<marvin_graph::Graph>,
    /// The cost ledger, parsed once until it changes.
    /// The engine's own when it runs here: one parse of the ledger, not two.
    pub cost: Arc<marvin_sessions::cost::CostFile>,
    client: HttpClient,
    /// Indexes into `ROUTES` that are switched back to the original.
    off: Vec<bool>,
    by_rust: Vec<AtomicU64>,
    by_original: AtomicU64,
    refused: AtomicU64,
}

impl App {
    /// The path in a successful save's answer, noted for the running turns.
    pub(crate) fn note_user_write(&self, reply: &[u8]) {
        let Behind::Rust(service) = &self.behind else {
            return;
        };
        let saved = serde_json::from_slice::<serde_json::Value>(reply).ok();
        if let Some(path) = saved.as_ref().and_then(|v| v["path"].as_str()) {
            service.trees.note_user_write(path);
        }
    }

    pub fn new(config: Config, behind: Behind, user_key: Option<UserKey>) -> Self {
        let off = ROUTES
            .iter()
            .map(|r| {
                !config.rust_turns
                    && (std::env::var(format!("MARVIN_RUST_ROUTE_{}", r.switch))
                        .is_ok_and(|v| v == "original")
                        || (config.allow_turns && r.switch == FILES_WRITE))
            })
            .collect();
        let cost = match &behind {
            Behind::Rust(service) => service.engine.cost.clone(),
            Behind::Original(_) => Arc::default(),
        };
        if let Behind::Rust(service) = &behind {
            service.supervisor.set_keyed(user_key.is_some());
        }
        Self {
            graph: match &behind {
                Behind::Rust(service) => service.graph.clone(),
                Behind::Original(_) => graph::engine(&config),
            },
            config,
            behind,
            user_key,
            health: HealthState::default(),
            git_confirms: Default::default(),
            fs_confirms: Default::default(),
            walks: Default::default(),
            cost,
            client: proxy::client(),
            off,
            by_rust: ROUTES.iter().map(|_| AtomicU64::new(0)).collect(),
            by_original: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }

    fn status(&self) -> Value {
        let routes: BTreeMap<&str, Value> = ROUTES
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let by = if self.off[i] { "original" } else { "rust" };
                let count = self.by_rust[i].load(Ordering::Relaxed);
                (
                    r.name,
                    json!({ "path": r.path, "answeredBy": by, "count": count }),
                )
            })
            .collect();
        let rust: u64 = self.by_rust.iter().map(|c| c.load(Ordering::Relaxed)).sum();
        json!({
            "rust": rust,
            "original": self.by_original.load(Ordering::Relaxed),
            "refused": self.refused.load(Ordering::Relaxed),
            "routes": routes,
            "turns": if self.config.rust_turns { "rust" } else { "original" },
            "engine": self.child().map(|child| json!({
                "pid": child.pid(),
                "port": self.config.original_port,
                "ended": child.ended(),
            })),
        })
    }
}

impl App {
    pub fn child(&self) -> Option<&Engine> {
        match &self.behind {
            Behind::Original(child) => Some(child),
            Behind::Rust(_) => None,
        }
    }

    /// Pass the request to the original, unchanged.
    async fn forward(&self, parts: request::Parts, body: Bytes) -> Response<Body> {
        let child = match &self.behind {
            Behind::Original(child) => child,
            Behind::Rust(_) => {
                return no_such_address(parts.uri.path());
            }
        };
        if let Some(status) = child.ended() {
            return error(
                StatusCode::BAD_GATEWAY,
                &format!("The original engine is not running ({status}). Restart MARVIN Rust."),
                "marvin-rust-original-down",
            );
        }
        self.by_original.fetch_add(1, Ordering::Relaxed);
        match proxy::forward(&self.client, self.config.original_port, parts, body).await {
            Ok(response) => response,
            Err(e) => error(
                StatusCode::BAD_GATEWAY,
                &format!("The original engine did not answer: {e}"),
                "marvin-rust-original-unreachable",
            ),
        }
    }

    /// A ported route's handler leaving this request to the original.
    pub async fn original(
        &self,
        route: &str,
        parts: request::Parts,
        body: Bytes,
    ) -> Response<Body> {
        if let Some(i) = ROUTES
            .iter()
            .position(|r| r.name == route && r.takes(parts.uri.path()))
        {
            self.by_rust[i].fetch_sub(1, Ordering::Relaxed);
        }
        if matches!(self.behind, Behind::Rust(_)) {
            return gave_up(&parts, &body);
        }
        self.forward(parts, body).await
    }
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().fallback(any(handle)).with_state(app)
}

/// A route answer as `NextResponse.json` sends it.
pub fn next_json(status: StatusCode, value: &Value) -> Response<Body> {
    let mut response = json_response(status, value);
    response
        .headers_mut()
        .insert(header::VARY, header::HeaderValue::from_static(NEXT_VARY));
    response
}

pub fn json_response(status: StatusCode, value: &Value) -> Response<Body> {
    let mut response = Response::new(Body::from(value.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

pub(crate) fn error(status: StatusCode, message: &str, code: &str) -> Response<Body> {
    json_response(status, &json!({ "error": message, "code": code }))
}

fn no_such_address(path: &str) -> Response<Body> {
    let instead = match path.trim_end_matches('/') {
        "/api/skills/update" | "/api/plugins/update" => {
            " POST /api/library/check looks for new versions of skills and plugins, and \
             POST /api/library/apply installs one. Both need the user's own hand in the app."
        }
        _ => "",
    };
    error(
        StatusCode::NOT_FOUND,
        &format!("MARVIN has nothing at {path}.{instead}"),
        "no-such-address",
    )
}

/// Loopback peer and a loopback name. A page whose own name was made to lead to
/// this machine is of one origin with the engine, so its browser would let it
/// read every answer. The name it asks for is what tells it apart.
fn is_local(peer: SocketAddr, parts: &request::Parts) -> bool {
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok()?.parse::<Authority>().ok());
    peer.ip().is_loopback()
        && host.is_some_and(|h| {
            ["127.0.0.1", "localhost", "[::1]"]
                .iter()
                .any(|own| h.host().eq_ignore_ascii_case(own))
        })
}

async fn handle(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request<Body>,
) -> Response<Body> {
    let (mut parts, body) = request.into_parts();
    let hand = user_key::take(app.user_key.as_ref(), &mut parts.headers);
    parts.extensions.insert(hand);
    if !is_local(peer, &parts) {
        return error(
            StatusCode::FORBIDDEN,
            "Only from this machine",
            "loopback-only",
        );
    }
    if parts.uri.path() == "/api/_rust/status" {
        return json_response(StatusCode::OK, &app.status());
    }
    let Ok(body) = axum::body::to_bytes(body, BODY_LIMIT).await else {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request body is too large or was cut off",
            "body-unreadable",
        );
    };

    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let verdict = app
        .config
        .guard
        .check(parts.uri.path(), parts.uri.query(), content_type, &body)
        .await;
    if let Err(refusal) = verdict {
        app.refused.fetch_add(1, Ordering::Relaxed);
        return match refusal {
            Refusal::Protected => error(
                StatusCode::FORBIDDEN,
                guard::REFUSAL,
                "marvin-rust-protected-project",
            ),
            Refusal::Foreign => error(
                StatusCode::FORBIDDEN,
                guard::FOREIGN,
                "marvin-rust-foreign-project",
            ),
            Refusal::Unreadable => error(
                StatusCode::FORBIDDEN,
                guard::UNREADABLE,
                "marvin-rust-list-unreadable",
            ),
            Refusal::BadMultipart => json_response(
                StatusCode::BAD_REQUEST,
                &json!({ "error": "invalid multipart body" }),
            ),
        };
    }

    if app.config.app
        && !app.config.replaces
        && turns::is_shared_write(&parts.method, parts.uri.path())
    {
        app.refused.fetch_add(1, Ordering::Relaxed);
        return error(
            StatusCode::FORBIDDEN,
            turns::SHARED_REFUSAL,
            "marvin-rust-manage-in-marvin",
        );
    }
    if parts.method == axum::http::Method::POST {
        app.config.guard.claim(parts.uri.path(), &body);
    }

    if !app.config.allow_turns && turns::is_turn_request(&parts.method, parts.uri.path()) {
        app.refused.fetch_add(1, Ordering::Relaxed);
        return error(
            StatusCode::FORBIDDEN,
            turns::REFUSAL,
            "marvin-rust-turns-off",
        );
    }

    let ported = ROUTES
        .iter()
        .position(|r| r.method == parts.method && r.takes(parts.uri.path()));
    if let Some(i) = ported.filter(|i| !app.off[*i]) {
        app.by_rust[i].fetch_add(1, Ordering::Relaxed);
        return (ROUTES[i].handler)(app.clone(), parts, body).await;
    }
    if let Behind::Rust(service) = &app.behind
        && let Some(handler) = turn::route(&parts.method, parts.uri.path())
    {
        return handler(service.clone(), parts, body).await;
    }

    // With no original to ask, a path that is here under another method is
    // answered as the original answers it: 405 and nothing.
    if matches!(app.behind, Behind::Rust(_))
        && (ROUTES.iter().any(|r| r.takes(parts.uri.path())) || turn::serves(parts.uri.path()))
    {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::METHOD_NOT_ALLOWED;
        return response;
    }

    if turns::is_the_users(&parts.method, parts.uri.path())
        && let Err(why) = user_key::hand(&parts).own_if_keyed()
    {
        return error(StatusCode::FORBIDDEN, why, "user-only");
    }
    app.forward(parts, body).await
}
