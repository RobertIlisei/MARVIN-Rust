//! The session, cost and notice reads, over `marvin-sessions`. Each answers
//! from files the original writes too. Whatever this reader cannot be sure of
//! (a file only JavaScript reads, an error the original would word, a balance
//! it polls, a token it holds) goes to the original.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, Response, StatusCode, header, request};
use bytes::Bytes;
use marvin_base::paths::DataDir;
use marvin_base::paths::is_safe_project_dir;
use marvin_base::projects::{NO_CONVERSATION, UNKNOWN_PROJECT};
use marvin_base::{js, json};
use marvin_files::reply::WENT_WRONG;
use marvin_sessions::cost::{Filter, open_router_poll_due};
use marvin_sessions::transcript::{self, Line, ToolCounts, Unreadable};
use marvin_sessions::{jsonx, listing, meta};
use serde_json::{Value, json};

use crate::routes::{Answer, App, Behind, NEXT_VARY};

/// The fixed names under `/api/sessions/`, which are routes and not ids.
const NAMED: [&str; 12] = [
    "meta",
    "posture",
    "attention",
    "interrupted",
    "watch",
    "close",
    "continue",
    "plans",
    "resume",
    "sync",
    "rewind",
    "stop-all",
];

/// The `[sessionId]` of a path this reader takes: one plain segment, which the
/// original sees exactly as it is written.
pub fn session_of(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/api/sessions/")?;
    let plain = meta::is_safe_id(id) && !id.ends_with(".rsc") && !NAMED.contains(&id);
    plain.then_some(id)
}

/// `NextResponse.json` with `Cache-Control: no-store`, the body already text.
fn answer(status: StatusCode, body: String, no_store: bool) -> Response<Body> {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::VARY, HeaderValue::from_static(NEXT_VARY));
    if no_store {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

fn fresh(value: &Value) -> Response<Body> {
    answer(StatusCode::OK, json::stringify(value), true)
}

fn refusal(status: StatusCode, message: &str) -> Response<Body> {
    answer(status, json::stringify(&json!({ "error": message })), false)
}

fn unreadable(why: &Unreadable) -> Response<Body> {
    refusal(StatusCode::INTERNAL_SERVER_ERROR, &why.to_string())
}

fn query(parts: &request::Parts, key: &str) -> Option<String> {
    let raw = parts.uri.query().unwrap_or_default();
    form_urlencoded::parse(raw.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

/// `searchParams.get(key)?.trim()`, when anything is left.
fn trimmed(parts: &request::Parts, key: &str) -> Option<String> {
    query(parts, key)
        .map(|v| js::trim(&v).to_string())
        .filter(|v| !v.is_empty())
}

/// Files off the async threads. `None` from `work` is the original's answer.
fn serve(
    app: Arc<App>,
    parts: request::Parts,
    body: Bytes,
    route: &'static str,
    work: impl FnOnce(&App, &request::Parts) -> Option<Response<Body>> + Send + 'static,
) -> Answer {
    Box::pin(async move {
        let shared = app.clone();
        let done = tokio::task::spawn_blocking(move || (work(&shared, &parts), parts)).await;
        match done {
            Ok((Some(response), _)) => response,
            Ok((None, parts)) => app.original(route, parts, body).await,
            Err(_) => refusal(StatusCode::INTERNAL_SERVER_ERROR, WENT_WRONG),
        }
    })
}

fn data(app: &App) -> DataDir {
    DataDir(app.config.data_dir.clone())
}

const NO_PROJECT: &str = "projectId is required";

pub fn list(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    serve(app, parts, body, "SESSIONS", |app, parts| {
        let Some(project) = trimmed(parts, "projectId") else {
            return Some(refusal(StatusCode::BAD_REQUEST, NO_PROJECT));
        };
        if !is_safe_project_dir(&project) {
            return Some(refusal(StatusCode::BAD_REQUEST, "invalid projectId"));
        }
        let all = match listing::list_session_summaries(&data(app), &project) {
            Ok(all) => all,
            Err(why) => return Some(unreadable(&why)),
        };
        let rows: Vec<String> = all.iter().map(|s| s.to_json()).collect();
        let body = format!(
            "{{\"projectId\":{},\"sessions\":[{}]}}",
            jsonx::quote(&project),
            rows.join(",")
        );
        Some(answer(StatusCode::OK, body, true))
    })
}

/// `tail ? Math.max(1, parseInt(tail, 10)) : undefined`, when it is finite.
fn tail_of(raw: Option<&str>) -> Option<f64> {
    let text = js::trim(raw.filter(|s| !s.is_empty())?);
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text.strip_prefix('+').unwrap_or(text)),
    };
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    let n = sign * js::number(&digits);
    (!digits.is_empty() && n.is_finite()).then(|| n.max(1.0))
}

fn record(
    project: &str,
    session: &str,
    turns: &[Line],
    truncated: bool,
    total: usize,
    counts: ToolCounts,
) -> Option<Response<Body>> {
    let counts = serde_json::to_value(counts).ok()?;
    let size: usize = turns.iter().map(|t| t.json.len() + 1).sum();
    let mut body = String::with_capacity(size + 512);
    body.push_str("{\"sessionId\":");
    body.push_str(&jsonx::quote(session));
    body.push_str(",\"projectId\":");
    body.push_str(&jsonx::quote(project));
    body.push_str(",\"turns\":[");
    for (i, turn) in turns.iter().enumerate() {
        if i > 0 {
            body.push(',');
        }
        body.push_str(&turn.json);
    }
    body.push_str(&format!(
        "],\"truncated\":{truncated},\"totalTurns\":{total},\"toolCounts\":{}}}",
        json::stringify(&counts)
    ));
    Some(answer(StatusCode::OK, body, true))
}

fn not_found() -> Response<Body> {
    refusal(StatusCode::NOT_FOUND, NO_CONVERSATION)
}

fn detail_of(
    data: &DataDir,
    project: &str,
    session: &str,
    tail: Option<f64>,
) -> Result<Option<Response<Body>>, Unreadable> {
    if let Some(tail) = tail {
        return Ok(
            match transcript::load_session_tail(data, project, session, tail)? {
                Some(t) => record(
                    project,
                    session,
                    &t.turns,
                    t.truncated,
                    t.total_turns,
                    t.tool_counts,
                ),
                None => Some(not_found()),
            },
        );
    }
    let Some(turns) = transcript::load_session(data, project, session)? else {
        return Ok(Some(not_found()));
    };
    let turns = transcript::apply_rewinds(turns)?;
    let counts = transcript::session_tool_counts(data, project, session)?;
    Ok(record(project, session, &turns, false, turns.len(), counts))
}

pub fn detail(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    serve(app, parts, body, "SESSION", |app, parts| {
        let session = session_of(parts.uri.path())?;
        let Some(project) = trimmed(parts, "projectId") else {
            return Some(refusal(StatusCode::BAD_REQUEST, NO_PROJECT));
        };
        if !is_safe_project_dir(&project) {
            return Some(not_found());
        }
        let tail = tail_of(query(parts, "tail").as_deref());
        detail_of(&data(app), &project, session, tail).unwrap_or_else(|why| Some(unreadable(&why)))
    })
}

pub fn session_meta(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    serve(app, parts, body, "SESSION_META", |app, parts| {
        let ids = trimmed(parts, "projectId")
            .zip(trimmed(parts, "sessionId"))
            .filter(|(p, s)| is_safe_project_dir(p) && meta::is_safe_id(s));
        let Some((project, session)) = ids else {
            return Some(refusal(
                StatusCode::BAD_REQUEST,
                "projectId and sessionId are required",
            ));
        };
        let record = match meta::read_session_meta(&data(app), &project, &session) {
            Ok(record) => record,
            Err(why) => return Some(unreadable(&why)),
        };
        Some(fresh(&json!({ "meta": record })))
    })
}

pub fn cost(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    serve(app, parts, body, "COST", |app, parts| {
        let data = data(app);
        // The original asks OpenRouter first and files what it hears.
        if open_router_poll_due(&data) {
            let Behind::Rust(service) = &app.behind else {
                return None;
            };
            service.poll_open_router(app);
        }
        let project = trimmed(parts, "projectId");
        let session = trimmed(parts, "marvinSessionId");
        let filter = Filter {
            project_id: project.as_deref(),
            session_id: session.as_deref(),
        };
        let summary = match app.cost.summarize(&data, filter, js::now_ms()) {
            Ok(summary) => summary,
            Err(why) => return Some(unreadable(&why)),
        };
        Some(fresh(&summary))
    })
}

const TOKEN_HEADER: &str = "x-marvin-supervisor-token";

/// The token the original wrote at its start. It keeps the one it verifies
/// against in memory, so only a match is answered here.
fn holds_token(data: &DataDir, parts: &request::Parts) -> bool {
    let presented = parts
        .headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok());
    let held = std::fs::read_to_string(data.0.join("supervisor/token")).ok();
    let (Some(presented), Some(held)) = (presented, held) else {
        return false;
    };
    let (presented, held) = (js::trim(presented).as_bytes(), js::trim(&held).as_bytes());
    let differ = presented
        .iter()
        .zip(held)
        .fold(0, |all, (a, b)| all | (a ^ b));
    !held.is_empty() && presented.len() == held.len() && differ == 0
}

pub fn notices(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    serve(app, parts, body, "NOTICES", |app, parts| {
        let data = data(app);
        if !holds_token(&data, parts) {
            return matches!(app.behind, Behind::Rust(_)).then(|| {
                let why = "notice routes need the per-boot capability token (ADR-0131)";
                refusal(StatusCode::FORBIDDEN, why)
            });
        }
        let project = trimmed(parts, "projectId").unwrap_or_default();
        let found = match marvin_files::projects::get_project(&data, &Value::from(project)) {
            Ok(found) => found,
            Err(why) => return Some(refusal(StatusCode::INTERNAL_SERVER_ERROR, &why.0)),
        };
        let work_dir = found
            .as_ref()
            .and_then(|p| p.get("workDir"))
            .and_then(Value::as_str)
            .filter(|w| !w.is_empty());
        let Some(work_dir) = work_dir else {
            return Some(refusal(StatusCode::NOT_FOUND, UNKNOWN_PROJECT));
        };
        let live = marvin_files::notices::read_notices(work_dir, js::now_ms());
        let live = serde_json::to_value(live).ok()?;
        Some(fresh(&json!({ "notices": live })))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_segment_is_a_session() {
        assert_eq!(session_of("/api/sessions/ab-12_c.d"), Some("ab-12_c.d"));
        for path in [
            "/api/sessions",
            "/api/sessions/",
            "/api/sessions/watch",
            "/api/sessions/plans",
            "/api/sessions/a/rewind",
            "/api/sessions/a%2Fb",
            "/api/sessions/..",
            "/api/sessions/x.rsc",
            "/api/sessionsx/a",
        ] {
            assert_eq!(session_of(path), None, "{path}");
        }
    }

    #[test]
    fn tail_reads_as_parse_int_does() {
        for (raw, want) in [
            ("5", Some(5.0)),
            (" 7abc", Some(7.0)),
            ("0", Some(1.0)),
            ("-3", Some(1.0)),
            ("+2.9", Some(2.0)),
            ("abc", None),
            ("", None),
        ] {
            assert_eq!(tail_of(Some(raw)), want, "{raw}");
        }
        assert_eq!(tail_of(None), None);
        assert_eq!(tail_of(Some(&"9".repeat(400))), None);
    }
}
