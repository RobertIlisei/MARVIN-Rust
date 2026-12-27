//! `/api/graph/query` and `/api/graph/html`, without the web framework: the app
//! gives the query or the body and sends the [`Reply`]. Blocking. The app
//! applies its client guard to the POST first.

use std::path::Path;

use marvin_base::{fsx, js, json};
use marvin_files::ctx::Ctx;
use marvin_files::fs_sandbox::{SandboxError, check_fs_path};
use marvin_files::reply::Reply;
use serde_json::{Value, json};

use crate::Graph;
use crate::read::{self, Scope};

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

/// `GET /api/graph/html`: the project's `graph.html`, in a sandboxed frame.
pub fn html(ctx: &Ctx, query: &str) -> Reply {
    let Some(cwd) = params(query)("cwd").filter(|c| !c.is_empty()) else {
        return Reply::error(400, "cwd required");
    };
    let project = match check_fs_path(ctx, &cwd, &cwd, true, true) {
        Ok(Ok(found)) => found.absolute_path,
        Ok(Err(refused)) => return Reply::error(400, SandboxError::code(refused.error)),
        Err(_) => return Reply::thrown(),
    };
    let page = crate::path::join(&project, "graphify-out/graph.html");
    let page = match check_fs_path(ctx, &project, &page, true, false) {
        Ok(Ok(found)) => found.absolute_path,
        Ok(Err(_)) => {
            return Reply::json(
                404,
                &json!({
                    "error": "graph-html-missing",
                    "hint": "run `/graphify .` in this project to generate graphify-out/graph.html",
                }),
            );
        }
        Err(_) => return Reply::thrown(),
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
    match std::fs::read(&page) {
        Ok(bytes) => Reply::new(200, bytes)
            .header("content-type", "text/html; charset=utf-8")
            .header("cache-control", "private, max-age=60")
            .header("content-security-policy", "sandbox allow-scripts")
            .header("x-content-type-options", "nosniff")
            .header("x-frame-options", "SAMEORIGIN"),
        Err(e) => failed(e, "open"),
    }
}
