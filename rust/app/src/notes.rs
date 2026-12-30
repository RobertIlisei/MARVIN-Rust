//! The backlog and plan-state routes, over `marvin-notes`. A request whose body
//! has a shape the original would answer by accident (wrong types, JSON this
//! reader refuses) goes to the original.

use marvin_base::spawn::Start as _;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderValue, Response, StatusCode, header, request};
use bytes::Bytes;
use marvin_base::paths::DataDir;
use marvin_base::{js, projects};
use marvin_notes::backlog::groom::{Options, groom_backlog};
use marvin_notes::backlog::{self, BacklogItem, Claim, ClaimRefusal, Fail, KINDS, Status};
use marvin_notes::plans::state::read_plan_state;
use marvin_notes::tools::backlog::reference_exists;
use serde_json::{Map, Value, json};

use crate::csrf;
use crate::routes::{Answer, App, Behind, next_json};

const MAX_BODY_BYTES: usize = 16 * 1024;
const RESOLVED_PAGE: f64 = 100.0;

fn failure(status: u16, message: &str) -> Response<Body> {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    next_json(status, &json!({ "error": message }))
}

fn bad(message: &str) -> Response<Body> {
    failure(400, message)
}

fn ok(value: Value) -> Response<Body> {
    next_json(StatusCode::OK, &value)
}

fn no_store(mut response: Response<Body>) -> Response<Body> {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// What a throw in the original comes out as.
fn thrown() -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    response
}

/// Files and git, off the async threads.
async fn blocking(work: impl FnOnce() -> Response<Body> + Send + 'static) -> Response<Body> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| thrown())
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
    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// A body that is an object whose known fields have the types the pane sends.
/// `None`: let the original answer.
fn object(body: &[u8], texts: &[&str], flags: &[&str]) -> Option<Map<String, Value>> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    let Value::Object(map) = serde_json::from_str(&String::from_utf8_lossy(body)).ok()? else {
        return None;
    };
    let fits = texts
        .iter()
        .all(|k| map.get(*k).is_none_or(Value::is_string))
        && flags
            .iter()
            .all(|k| map.get(*k).is_none_or(Value::is_boolean));
    fits.then_some(map)
}

fn text<'a>(body: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    body.get(key).and_then(Value::as_str)
}

fn owned(body: &Map<String, Value>, key: &str) -> Option<String> {
    text(body, key).map(str::to_string)
}

fn validate(data: &DataDir, raw: Option<&str>) -> Result<String, Response<Body>> {
    projects::validate_project_cwd(data, raw).map_err(|(status, message)| failure(status, &message))
}

/// A row as the pane reads it: `severity` still `med` for medium.
fn wire(item: &BacklogItem) -> Value {
    let mut value = item.to_json();
    if let Some(map) = value.as_object_mut() {
        map.insert("severity".into(), item.severity.legacy().into());
    }
    value
}

fn wire_all(items: &[BacklogItem]) -> Vec<Value> {
    items.iter().map(wire).collect()
}

/// A whole number prints without a fraction, as JavaScript prints it.
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

pub fn get_backlog(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let data = DataDir(app.config.data_dir.clone());
        let query = Query::of(&parts);
        let work_dir = match validate(&data, query.get("workDir")) {
            Ok(dir) => dir,
            Err(refusal) => return refusal,
        };
        let status = query.get("status").map(|s| js::trim(s).to_string());
        if let Some(closed @ ("resolved" | "done" | "dismissed")) = status.as_deref() {
            let num = |key: &str, fallback: f64| {
                // `Number(null)` is 0.
                let n = query.get(key).map_or(0.0, js::number);
                if n.is_finite() && n.fract() == 0.0 && n >= 0.0 {
                    n
                } else {
                    fallback
                }
            };
            let limit = Some(num("limit", RESOLVED_PAGE))
                .filter(|n| *n != 0.0)
                .unwrap_or(RESOLVED_PAGE);
            let offset = num("offset", 0.0);
            let only = Status::parse(closed);
            return blocking(move || {
                let page =
                    backlog::list_resolved(Path::new(&work_dir), only, Some(limit), Some(offset));
                no_store(ok(json!({
                    "workDir": work_dir,
                    "items": wire_all(&page.items),
                    "total": page.total,
                    "offset": number(page.offset),
                    "hasMore": page.has_more,
                })))
            })
            .await;
        }
        let only = status.as_deref().and_then(Status::parse);
        // What git proves fixed is closed, after the answer's back is turned.
        let (derive_data, derive_dir) = (data.clone(), work_dir.clone());
        tokio::task::spawn_blocking(move || {
            backlog::derive::derive_backlog_from_git(&derive_data, &derive_dir, false, None)
        });
        blocking(move || {
            let overview = backlog::backlog_overview(Path::new(&work_dir));
            let items: Vec<Value> = overview
                .open
                .iter()
                .filter(|i| only.is_none_or(|s| i.status == s))
                .map(wire)
                .collect();
            no_store(ok(json!({
                "workDir": work_dir,
                "items": items,
                "counts": overview.counts.to_json(),
                "resolved": {
                    "done": overview.done,
                    "dismissed": overview.dismissed,
                    "total": overview.done + overview.dismissed,
                },
            })))
        })
        .await
    })
}

/// The client's severity under either name: absent, a severity, or not one.
fn severity_of(body: &Map<String, Value>) -> Option<Option<backlog::Severity>> {
    text(body, "severity")
        .or_else(|| text(body, "priority"))
        .map(backlog::lenient_severity)
}

const BAD_SEVERITY: &str = "severity (priority) must be one of low, medium, high";

pub fn post_backlog(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
            return refusal;
        }
        let declared = parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .map_or(0.0, js::number);
        if declared > MAX_BODY_BYTES as f64 {
            return failure(413, "body too large");
        }
        let texts = ["workDir", "title", "body", "priority", "severity"];
        let Some(fields) = object(&body, &texts, &[]) else {
            return app.original("BACKLOG_ADD", parts, body).await;
        };
        let data = DataDir(app.config.data_dir.clone());
        blocking(move || {
            let work_dir = match validate(&data, text(&fields, "workDir")) {
                Ok(dir) => dir,
                Err(refusal) => return refusal,
            };
            let title = text(&fields, "title").unwrap_or_default();
            if js::trim(title).is_empty() {
                return bad("title is required");
            }
            let severity = match severity_of(&fields) {
                Some(None) => return bad(BAD_SEVERITY),
                found => found.flatten(),
            };
            let input = backlog::AddInput {
                title: title.to_string(),
                body: owned(&fields, "body").filter(|b| !b.is_empty()),
                severity: severity.map(|s| Value::from(s.as_str())),
                ..backlog::AddInput::default()
            };
            match backlog::add_backlog_item(Path::new(&work_dir), &input) {
                Ok(added) => ok(json!({
                    "ok": true,
                    "item": wire(&added.item),
                    "created": added.created,
                    "related": wire_all(&added.related),
                })),
                Err(Fail::Refused(error)) => bad(&error),
                Err(Fail::Thrown(_)) => thrown(),
            }
        })
        .await
    })
}

fn missing(result: Result<BacklogItem, Fail>) -> Result<BacklogItem, Response<Body>> {
    result.map_err(|fail| match fail {
        Fail::Refused(error) => failure(404, &error),
        Fail::Thrown(_) => thrown(),
    })
}

fn item_answer(item: &BacklogItem) -> Response<Body> {
    ok(json!({ "ok": true, "item": wire(item) }))
}

fn patch(work_dir: &Path, fields: &Map<String, Value>) -> Response<Body> {
    let id = text(fields, "id").unwrap_or_default();
    if js::trim(id).is_empty() {
        return bad("id is required");
    }
    let status = text(fields, "status");
    let severity = severity_of(fields);
    let edited = severity.is_some()
        || ["body", "kind", "blocked", "blockedOn"]
            .iter()
            .any(|k| fields.contains_key(*k));
    if status.is_none() && !edited {
        return bad(
            "nothing to change \u{2014} send status, severity, body, kind, blocked and/or blockedOn",
        );
    }
    let parsed = status.map(Status::parse);
    if parsed == Some(None) {
        return bad("status must be one of provisional, open, doing, done, dismissed");
    }
    if severity == Some(None) {
        return bad(BAD_SEVERITY);
    }
    if text(fields, "kind").is_some_and(|k| !KINDS.contains(&k)) {
        return bad(&format!("kind must be one of {}", KINDS.join(", ")));
    }
    if text(fields, "body").is_some_and(|b| js::len(b) > MAX_BODY_BYTES) {
        return failure(413, "body too large");
    }
    let status = parsed.flatten();
    if edited {
        let update = backlog::UpdateFields {
            severity: severity.flatten().map(|s| Value::from(s.as_str())),
            body: owned(fields, "body"),
            kind: owned(fields, "kind"),
            blocked: fields.get("blocked").and_then(Value::as_bool),
            blocked_on: owned(fields, "blockedOn"),
            ..backlog::UpdateFields::default()
        };
        let updated = backlog::update_backlog_item(work_dir, id, &update, js::now_ms());
        match missing(updated) {
            Ok(item) if status.is_none() => return item_answer(&item),
            Ok(_) => {}
            Err(refusal) => return refusal,
        }
    }
    let Some(status) = status else {
        // INFALLIBLE: without a status the edit above has answered.
        return thrown();
    };
    let session = text(fields, "sessionId").map(js::trim).unwrap_or_default();
    if status == Status::Doing && !session.is_empty() {
        let claim = Claim {
            session_id: session.to_string(),
            branch: text(fields, "branch")
                .map(js::trim)
                .filter(|b| !b.is_empty())
                .map(str::to_string),
        };
        return match backlog::claim_backlog_item(work_dir, id, &claim, &js::now_iso()) {
            Ok((item, already_held)) => ok(json!({
                "ok": true,
                "item": wire(&item),
                "alreadyHeld": already_held,
            })),
            Err(ClaimRefusal::Held {
                error,
                holder,
                holder_session_id,
            }) => next_json(
                StatusCode::CONFLICT,
                &json!({
                    "error": error,
                    "code": "held",
                    "holder": holder,
                    "holderSessionId": holder_session_id,
                }),
            ),
            Err(ClaimRefusal::Other(fail)) => match missing(Err(fail)) {
                Ok(item) => item_answer(&item),
                Err(refusal) => refusal,
            },
        };
    }
    let note = text(fields, "note");
    match missing(backlog::set_backlog_status(
        work_dir, id, status, note, None,
    )) {
        Ok(item) => item_answer(&item),
        Err(refusal) => refusal,
    }
}

pub fn patch_backlog(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
            return refusal;
        }
        let texts = [
            "workDir",
            "id",
            "status",
            "note",
            "sessionId",
            "branch",
            "priority",
            "severity",
            "body",
            "kind",
            "blockedOn",
        ];
        let Some(fields) = object(&body, &texts, &["blocked"]) else {
            return app.original("BACKLOG_CHANGE", parts, body).await;
        };
        let data = DataDir(app.config.data_dir.clone());
        blocking(move || match validate(&data, text(&fields, "workDir")) {
            Ok(dir) => patch(Path::new(&dir), &fields),
            Err(refusal) => refusal,
        })
        .await
    })
}

/// A positive whole number, or nothing: junk is ignored.
fn positive(raw: Option<&str>) -> Option<f64> {
    let n = js::number(raw.filter(|r| !r.is_empty())?);
    (n.is_finite() && n.fract() == 0.0 && n > 0.0).then_some(n)
}

pub fn get_groom(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let data = DataDir(app.config.data_dir.clone());
        let query = Query::of(&parts);
        let work_dir = match validate(&data, query.get("workDir")) {
            Ok(dir) => dir,
            Err(refusal) => return refusal,
        };
        let stale_days = positive(query.get("staleDays"));
        let max_findings = positive(query.get("maxFindings")).map(|n| n as usize);
        blocking(move || {
            let root = Path::new(&work_dir);
            let items = backlog::list_backlog(root, None);
            let exists = |reference: &str| reference_exists(root, reference);
            let report = groom_backlog(
                &items,
                &Options {
                    stale_days,
                    max_findings,
                    file_exists: Some(&exists),
                    ..Options::at(js::now_ms())
                },
            );
            let findings: Vec<Value> = report
                .findings
                .iter()
                .map(|f| {
                    let related: Vec<&str> = f.related.iter().map(|r| r.id.as_str()).collect();
                    json!({
                        "kind": f.kind.as_str(),
                        "id": f.item.id,
                        "title": f.item.title,
                        "severity": f.item.severity.legacy(),
                        "status": f.item.status.as_str(),
                        "relatedIds": related,
                        "detail": f.detail,
                        "suggestion": f.suggestion,
                    })
                })
                .collect();
            ok(json!({
                "workDir": work_dir,
                "scanned": report.scanned,
                "live": report.live,
                "truncated": report.truncated,
                "findings": findings,
            }))
        })
        .await
    })
}

fn has_origin(work_dir: &str) -> bool {
    marvin_base::spawn::command("git", None)
        .args(["-C", work_dir, "remote", "get-url", "origin"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .start_output()
        .is_ok_and(|out| out.status.success())
}

/// The refusals are answered here; what runs `gh` is left to the original when
/// there is one behind the door.
pub fn promote_issue(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    Box::pin(async move {
        if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
            return refusal;
        }
        let Some(fields) = object(&body, &["workDir", "id"], &[]) else {
            return app.original("BACKLOG_PROMOTE", parts, body).await;
        };
        let data = DataDir(app.config.data_dir.clone());
        let checked = tokio::task::spawn_blocking(move || {
            let work_dir = validate(&data, text(&fields, "workDir"))?;
            let id = text(&fields, "id").unwrap_or_default();
            if js::trim(id).is_empty() {
                return Err(bad("id is required"));
            }
            let Some(item) = backlog::get_backlog_item(Path::new(&work_dir), id) else {
                return Err(failure(404, &format!("no backlog item \"{id}\"")));
            };
            if !has_origin(&work_dir) {
                return Err(failure(
                    409,
                    "no `origin` remote \u{2014} GitHub export needs a remote repo.",
                ));
            }
            Ok((work_dir, item))
        })
        .await;
        match checked {
            Ok(Ok((work_dir, item))) if matches!(app.behind, Behind::Rust(_)) => {
                let path = app.config.search_path.clone();
                blocking(move || export(&work_dir, &item, &path)).await
            }
            Ok(Ok(_)) => app.original("BACKLOG_PROMOTE", parts, body).await,
            Ok(Err(refusal)) => refusal,
            Err(_) => thrown(),
        }
    })
}

/// The item filed as an issue of the project's remote; it stays open.
fn export(work_dir: &str, item: &BacklogItem, search_path: &str) -> Response<Body> {
    let detail = if item.body.is_empty() {
        "(no detail)"
    } else {
        &item.body
    };
    let text = format!(
        "{detail}\n\n\u{2014} parked in MARVIN backlog (`{}`, {})",
        item.id,
        item.severity.as_str()
    );
    let ran = marvin_policy::exec::command_on("gh", Some(search_path))
        .args(["issue", "create", "--title", &item.title, "--body", &text])
        .current_dir(work_dir)
        .stdin(std::process::Stdio::null())
        .as_std_mut()
        .start_output();
    let failed = |why: String| failure(502, &format!("gh issue create failed: {why}"));
    let out = match ran {
        Ok(out) if out.status.success() => out,
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stderr);
            return failed(format!("Command failed: gh issue create\n{said}"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return failed("spawn gh ENOENT".into());
        }
        Err(e) => return failed(e.to_string()),
    };
    let said = String::from_utf8_lossy(&out.stdout);
    let url = js::trim(&said).rsplit('\n').next().unwrap_or_default();
    let note = format!("exported \u{2192} {url}");
    match backlog::append_backlog_note(Path::new(work_dir), &item.id, &note) {
        Ok(_) => ok(json!({ "ok": true, "url": url })),
        Err(_) => thrown(),
    }
}

pub fn get_plans(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let data = DataDir(app.config.data_dir.clone());
        let query = Query::of(&parts);
        let id = |key: &str| js::trim(query.get(key).unwrap_or_default()).to_string();
        let (project, session) = (id("projectId"), id("sessionId"));
        if project.is_empty() || session.is_empty() {
            return bad("projectId and sessionId are required");
        }
        blocking(move || match read_plan_state(&data, &project, &session) {
            Ok(state) => ok(json!({ "state": state })),
            Err(error) => bad(&error),
        })
        .await
    })
}

#[cfg(test)]
mod export_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A stand-in `gh` on a path of its own: the real one is never run.
    fn gh(dir: &Path, script: &str) -> String {
        let file = dir.join("gh");
        std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir.display().to_string()
    }

    #[test]
    fn an_exported_item_stays_open_with_the_issue_noted() {
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let input = backlog::AddInput {
            title: "export me".into(),
            ..backlog::AddInput::default()
        };
        backlog::add_backlog_item(&work, &input).unwrap();
        let item = backlog::list_backlog(&work, None).remove(0);
        let work_dir = work.display().to_string();

        let refused = gh(temp.path(), "echo no >&2; exit 1");
        assert_eq!(export(&work_dir, &item, &refused).status(), 502);

        let filed = gh(temp.path(), "echo https://example.invalid/issues/7");
        assert_eq!(export(&work_dir, &item, &filed).status(), 200);
        let after = backlog::get_backlog_item(&work, &item.id).unwrap();
        assert!(
            after.body.contains("https://example.invalid/issues/7"),
            "{}",
            after.body
        );
        assert_eq!(after.status, item.status);
    }
}
