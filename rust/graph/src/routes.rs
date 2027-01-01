//! `/api/graph/query` and `/api/graph/html`, without the web framework: the app
//! gives the query or the body and sends the [`Reply`]. The queries block. The app
//! applies its client guard to the POST first.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use marvin_base::projects::slugify_work_dir;
use marvin_base::{fsx, js, json};
use marvin_files::ctx::Ctx;
use marvin_files::fs_sandbox::{check_fs_path, refused};
use marvin_files::reply::Reply;
use serde_json::{Value, json};

use crate::exec::{self, Run};
use crate::graphify::{VIZ_LIMIT, var};
use crate::read::{self, Scope};
use crate::{Graph, lock};

const MAX_HTML_BYTES: u64 = 32 * 1024 * 1024;

fn params(query: &str) -> impl Fn(&str) -> Option<String> {
    let all: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    move |key| all.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

fn scope_of(raw: Option<&str>) -> Scope {
    if raw == Some("knowledge") {
        Scope::Knowledge
    } else {
        Scope::Code
    }
}

fn answer(graph: &Graph, cwd: &str, q: Option<&str>, limit: f64, scope: Scope) -> Reply {
    let path = read::graph_path(cwd, scope);
    let Ok(summary) = read::summarize(&graph.memo, &graph.env, &path) else {
        return Reply::thrown();
    };
    let Some(q) = q.filter(|q| !q.is_empty()) else {
        return Reply::ok(&json!({"scope": scope.name(), "summary": summary.to_json()}));
    };
    let limit = if limit.is_finite() { limit } else { 20.0 };
    let hits = match read::load(&graph.memo, &graph.env, &path) {
        Some(doc) => match read::rank(&doc, q, limit) {
            Ok(hits) => hits,
            Err(_) => return Reply::thrown(),
        },
        None => Vec::new(),
    };
    let hits: Vec<Value> = hits.iter().map(read::SearchHit::to_json).collect();
    Reply::ok(&json!({
        "scope": scope.name(),
        "summary": summary.to_json(),
        "query": q,
        "hits": hits,
    }))
}

/// `GET /api/graph/query`, `query` as it stands in the URL.
pub fn query_get(graph: &Graph, query: &str) -> Reply {
    let get = params(query);
    let cwd = get("cwd").map(|c| js::trim(&c).to_string());
    let q = get("q").map(|q| js::trim(&q).to_string());
    let limit = get("limit").map_or(20.0, |l| js::number(&l));
    let scope = scope_of(get("scope").as_deref());
    match cwd.filter(|c| !c.is_empty()) {
        Some(cwd) => answer(graph, &cwd, q.as_deref(), limit, scope),
        None => Reply::error(400, "cwd is required"),
    }
}

/// `value?.trim()`: `Err` where the original threw.
fn trimmed(value: Option<&Value>) -> Result<Option<&str>, ()> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(js::trim(s))),
        Some(_) => Err(()),
    }
}

/// `Number(value)`.
fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js::number(s),
        Value::Array(a) => match a.as_slice() {
            [] => 0.0,
            [one @ (Value::Number(_) | Value::String(_))] => to_number(one),
            [Value::Null] => 0.0,
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `POST /api/graph/query`.
pub fn query_post(graph: &Graph, body: &[u8]) -> Reply {
    let Some(body) = json::parse(&String::from_utf8_lossy(body)) else {
        return Reply::error(400, "Invalid JSON body");
    };
    if body.is_null() {
        return Reply::thrown();
    }
    let cwd = match trimmed(body.get("cwd")) {
        Ok(Some(cwd)) if !cwd.is_empty() => cwd,
        Ok(_) => return Reply::error(400, "cwd is required"),
        Err(()) => return Reply::thrown(),
    };
    let Ok(q) = trimmed(body.get("q")) else {
        return Reply::thrown();
    };
    let limit = body
        .get("limit")
        .filter(|l| !l.is_null())
        .map_or(20.0, to_number);
    let scope = scope_of(body.get("scope").and_then(Value::as_str));
    answer(graph, cwd, q, limit, scope)
}

/// How long an answer waits for a page that is being made. The app gives up on
/// an answer after 10 seconds.
const PAGE_WAIT: Duration = Duration::from_secs(5);

fn changed_at(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// `graphify-out/<name>` of a project, when it stands there.
fn output(ctx: &Ctx, project: &str, name: &str) -> Option<String> {
    let path = crate::path::join(project, &format!("graphify-out/{name}"));
    let found = check_fs_path(ctx, project, &path, true, false).ok()?.ok()?;
    Some(found.absolute_path)
}

impl Graph {
    /// Has graphify draw `graph` into `dir`. A page in the project's own
    /// `graphify-out/` would make graphify's next update a full one.
    async fn draw(&self, graph: &str, dir: &str) -> Result<(), String> {
        let link = crate::path::join(dir, "graph.json");
        if std::fs::read_link(&link).ok().as_deref() != Some(Path::new(graph)) {
            let _ = std::fs::remove_file(&link);
            std::fs::create_dir_all(dir)
                .and_then(|()| std::os::unix::fs::symlink(graph, &link))
                .map_err(|e| e.to_string())?;
        }
        let mut args: Vec<String> = ["export", "html", "--graph", &link]
            .map(String::from)
            .into();
        let folder = Path::new(graph).parent().unwrap_or(Path::new("/"));
        let labels = folder.join(".graphify_labels.json");
        if labels.is_file() {
            args.extend(["--labels".into(), labels.display().to_string()]);
        }
        if let Some(limit) = var(&self.env, VIZ_LIMIT)
            .and_then(|v| js::trim(v).parse::<u32>().ok())
            .filter(|n| *n > 0)
        {
            args.extend(["--node-limit".into(), limit.to_string()]);
        }
        let (bin, env) = (self.graphify_bin().await, self.graphify_env());
        let run = exec::run(Run {
            cwd: Some(dir),
            timeout: Duration::from_secs(300),
            ..Run::new(&bin, &args, &env)
        });
        run.await.map(|_| ()).map_err(|f| f.message)
    }

    /// The page of the project's graph as it is now. `None`: it is still being
    /// made, or cannot be.
    async fn page(self: &Arc<Self>, graph: &str, dir: String) -> (Option<String>, bool) {
        let page = crate::path::join(&dir, "graph.html");
        let fresh = || changed_at(&page) > changed_at(graph);
        if fresh() {
            return (Some(page), false);
        }
        if lock(&self.drawing).insert(dir.clone()) {
            let (this, graph, dir) = (self.clone(), graph.to_string(), dir.clone());
            tokio::spawn(async move {
                if let Err(why) = this.draw(&graph, &dir).await {
                    eprintln!(
                        "[graph-page] the page was not made: {}",
                        js::slice_to(&why, 300)
                    );
                }
                lock(&this.drawing).remove(&dir);
            });
        }
        let started = Instant::now();
        while lock(&self.drawing).contains(&dir) {
            if started.elapsed() > PAGE_WAIT {
                return (None, true);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        (fresh().then_some(page), false)
    }
}

/// Asks again by itself; the app shows it in a frame that may run scripts.
const WAITING: &str = "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"3\"><body style=\"font: 14px system-ui; color: #888; padding: 2em\">The picture of the graph is being made.";

fn shown(body: Vec<u8>, cached: &str) -> Reply {
    Reply::new(200, body)
        .header("content-type", "text/html; charset=utf-8")
        .header("cache-control", cached)
        .header("content-security-policy", "sandbox allow-scripts")
        .header("x-content-type-options", "nosniff")
        .header("x-frame-options", "SAMEORIGIN")
}

/// `GET /api/graph/html`: a page of the project's graph, in a sandboxed frame.
/// It is made here when there is none, or when the graph is newer.
pub async fn html(graph: &Arc<Graph>, ctx: &Ctx, query: &str) -> Reply {
    let Some(cwd) = params(query)("cwd").filter(|c| !c.is_empty()) else {
        return Reply::error(400, "cwd required");
    };
    let project = match check_fs_path(ctx, &cwd, &cwd, true, true) {
        Ok(Ok(found)) => found.absolute_path,
        Ok(Err(no)) => return refused(400, no.error, &cwd),
        Err(why) => return *Box::<Reply>::from(why),
    };
    let own = output(ctx, &project, "graph.html");
    let mut page = own.clone();
    let mut working = false;
    if let Some(source) = output(ctx, &project, "graph.json")
        && own.as_deref().and_then(changed_at) < changed_at(&source)
    {
        let pages = ctx.data_dir.0.join("graph-pages");
        let dir = pages.join(slugify_work_dir(&project)).display().to_string();
        let older = crate::path::join(&dir, "graph.html");
        let made;
        (made, working) = graph.page(&source, dir).await;
        // An older picture is better than none.
        let older = Some(older).filter(|p| Path::new(p).is_file());
        page = made.or(older).or(own);
    }
    let Some(page) = page else {
        if working {
            return shown(WAITING.into(), "no-store");
        }
        return Reply::json(
            404,
            &json!({
                "error": "graph-html-missing",
                "hint": "run `/graphify .` in this project to generate graphify-out/graph.html",
            }),
        );
    };
    let failed = |e: std::io::Error, syscall: &str| {
        let detail = format!("Error: {}", fsx::node_error(&e, syscall, Path::new(&page)));
        Reply::json(500, &json!({"error": "io-error", "detail": detail}))
    };
    let size = match std::fs::metadata(&page) {
        Ok(meta) => meta.len(),
        Err(e) => return failed(e, "stat"),
    };
    if size > MAX_HTML_BYTES {
        return Reply::json(
            413,
            &json!({"error": "html-too-large", "size": size, "cap": MAX_HTML_BYTES}),
        );
    }
    let path = page.clone();
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => shown(bytes, "private, max-age=60"),
        Ok(Err(e)) => failed(e, "open"),
        Err(_) => Reply::thrown(),
    }
}
