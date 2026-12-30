//! The routes of worktrees, changes and rewind as plain functions. The front
//! door has checked the host, the body size and the client header.

use marvin_base::{js, json, paths::is_safe_id, paths::is_safe_project_dir};
use marvin_files::changes_helpers::{Resolved, resolve_changes_key};
use marvin_files::ctx::Ctx;
use marvin_files::fs_sandbox::check_fs_path;
use marvin_files::reply::{Reply, Step, stop};
use marvin_files::routes::{Query, body_of, trimmed};
use serde_json::{Value, json};

use crate::checkpoints::Key;
use crate::merge_request::MergeRequestInput;
use crate::rewind::{Scope, Stop, Tab};
use crate::worktrees::{Prepare, text};
use crate::{BoxFuture, Trees};

const MAX_REWIND_BODY: usize = 8 * 1024;

fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

/// The project folder a request names, checked.
fn resolve_cwd(ctx: &Ctx, cwd: Option<&Value>) -> Step<String> {
    if !json::truthy(cwd) {
        return stop(Reply::error(400, "cwd required"));
    }
    let Some(cwd) = cwd.and_then(Value::as_str) else {
        return stop(Reply::thrown());
    };
    match check_fs_path(ctx, cwd, cwd, true, true) {
        Ok(Ok(check)) if check.is_directory => Ok(check.absolute_path),
        Ok(Ok(_)) => stop(Reply::error(400, marvin_base::projects::NOT_A_FOLDER)),
        Ok(Err(e)) => stop(marvin_files::fs_sandbox::refused(400, e.error, cwd)),
        Err(why) => Err(why.into()),
    }
}

fn query_cwd(ctx: &Ctx, query: Option<&str>) -> Step<String> {
    let query = Query::of(query);
    resolve_cwd(ctx, query.get("cwd").map(Value::from).as_ref())
}

fn status(ok: bool) -> u16 {
    if ok { 200 } else { 409 }
}

/// A value inside a template string.
fn shown(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| json::stringify(value), str::to_string)
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    let items = value?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

fn worktrees_job(trees: &Trees, cwd: &str) -> Value {
    trees.integration_job(cwd).unwrap_or(Value::Null)
}

/// `GET /api/worktrees`.
pub async fn get_worktrees(trees: &Trees, ctx: &Ctx, query: Option<&str>) -> Reply {
    let cwd = match query_cwd(ctx, query) {
        Ok(cwd) => cwd,
        Err(reply) => return *reply,
    };
    match trees.reconcile(&cwd, js::now_ms()).await {
        Ok(worktrees) => {
            Reply::ok(&json!({"worktrees": worktrees, "job": worktrees_job(trees, &cwd)}))
        }
        Err(error) => Reply::error(500, &error),
    }
}

/// `GET /api/worktrees/job`.
pub fn get_job(trees: &Trees, ctx: &Ctx, query: Option<&str>) -> Reply {
    answer(query_cwd(ctx, query).map(|cwd| Reply::ok(&json!({"job": worktrees_job(trees, &cwd)}))))
}

/// `POST /api/worktrees`.
pub async fn post_worktrees(trees: &Trees, ctx: &Ctx, body: &[u8]) -> Reply {
    let body = match body_of(body, "invalid JSON body") {
        Ok(body) => body,
        Err(reply) => return *reply,
    };
    let cwd = match resolve_cwd(ctx, body.get("cwd").filter(|v| !v.is_null())) {
        Ok(cwd) => cwd,
        Err(reply) => return *reply,
    };
    worktrees_action(trees, &cwd, &body)
        .await
        .unwrap_or_else(|error| Reply::error(500, &error))
}

async fn worktrees_action(trees: &Trees, cwd: &str, body: &Value) -> Result<Reply, String> {
    let action = body.get("action").and_then(Value::as_str);
    let slug = body
        .get("slug")
        .filter(|v| json::truthy(Some(v)))
        .map(shown);
    Ok(match action {
        Some("preview") => {
            let slugs = strings(body.get("slugs"));
            Reply::ok(
                &trees
                    .preview_integration(cwd, slugs.as_deref(), true)
                    .await?,
            )
        }
        Some("sweep") => {
            let swept: Vec<Value> = trees
                .sweep(cwd, js::now_ms())
                .await?
                .iter()
                .map(|s| s.value())
                .collect();
            Reply::ok(&json!({"swept": swept}))
        }
        Some("drop") => {
            let Some(slug) = slug else {
                return Ok(Reply::error(400, "slug required"));
            };
            let out = trees.remove_worktree(cwd, &slug, false).await?;
            match (out.refused, out.removed) {
                (Some(refused), _) => Reply::json(409, &json!({"ok": false, "message": refused})),
                (None, Some(record)) => Reply::ok(&json!({"ok": true, "message": format!(
                    "Removed checkout {}; branch {} kept.", text(&record, "path"), text(&record, "branch"))})),
                (None, None) => Reply::json(
                    404,
                    &json!({"ok": false, "message": format!("No worktree named {slug}.")}),
                ),
            }
        }
        Some("merge") => {
            let Some(slug) = slug else {
                return Ok(Reply::error(400, "slug required"));
            };
            let out = trees.merge_worktree(cwd, &slug).await;
            Reply::json(status(out.ok), &out.value())
        }
        Some("merge-all") => {
            let out = trees.merge_all(cwd).await?;
            Reply::json(status(out.stopped.is_none()), &out.value())
        }
        Some("prepare-mr") => prepare_mr(trees, cwd, body).await?,
        _ => {
            let named = body.get("action").filter(|v| !v.is_null()).map(shown);
            Reply::error(
                400,
                &format!("unknown action {}", named.as_deref().unwrap_or("(none)")),
            )
        }
    })
}

async fn prepare_mr(trees: &Trees, cwd: &str, body: &Value) -> Result<Reply, String> {
    let slugs = strings(body.get("slugs")).unwrap_or_default();
    if slugs.is_empty() {
        return Ok(Reply::error(400, "slugs required"));
    }
    let target = body
        .get("target")
        .and_then(Value::as_str)
        .map(js::trim)
        .unwrap_or("");
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/-".contains(c);
    if !target.is_empty() && !(target.len() <= 120 && target.chars().all(plain)) {
        return Ok(Reply::error(400, "invalid target"));
    }
    let cut = |key: &str, max: usize| {
        body.get(key)
            .and_then(Value::as_str)
            .map(|s| js::slice_to(s, max))
    };
    let prepare: Prepare<'_> = Box::new(move |path: String| -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let config = trees.read_or_detect_setup(cwd).await.0;
            trees.prepare_setup(cwd, &path, &config).await.map(drop)
        })
    });
    let input = MergeRequestInput {
        slugs,
        name: cut("name", 120),
        message: cut("message", 8000),
        push: body.get("push") == Some(&Value::Bool(true)),
        open_merge_request: body.get("openMergeRequest") == Some(&Value::Bool(true)),
        target: (!target.is_empty()).then(|| target.to_string()),
        seen: None,
        prepare: Some(prepare),
    };
    let out = trees.prepare_merge_request(cwd, input).await?;
    Ok(Reply::json(status(out.ok), &out.value()))
}

/// `resolveChangesKey`.
fn changes_key(
    ctx: &Ctx,
    cwd: Option<&str>,
    session: Option<&str>,
    project: Option<&str>,
) -> Step<(Key, String)> {
    let Resolved { key, cwd } = resolve_changes_key(ctx, cwd, session, project)?;
    let session = &key.marvin_session_id;
    let one_segment =
        !matches!(session.as_str(), "" | "." | "..") && !session.contains(['/', '\0']);
    if !is_safe_project_dir(&key.project_id) || !one_segment {
        return stop(Reply::error(400, "invalid projectId or marvinSessionId"));
    }
    Ok((
        Key {
            project_id: key.project_id,
            session_id: key.marvin_session_id,
        },
        cwd,
    ))
}

fn key_from_query(ctx: &Ctx, query: &Query) -> Step<(Key, String)> {
    changes_key(
        ctx,
        query.get("cwd"),
        query.get("marvinSessionId"),
        query.get("projectId"),
    )
}

/// `GET /api/changes`.
pub async fn get_changes(trees: &Trees, ctx: &Ctx, query: Option<&str>) -> Reply {
    let (key, cwd) = match key_from_query(ctx, &Query::of(query)) {
        Ok(found) => found,
        Err(reply) => return *reply,
    };
    trees.reconcile_committed(&key, &cwd).await;
    Reply::ok(&json!({"files": trees.list_changes(&key)}))
}

/// `GET /api/changes/diff`.
pub fn get_diff(trees: &Trees, ctx: &Ctx, query: Option<&str>) -> Reply {
    let query = Query::of(query);
    answer(key_from_query(ctx, &query).map(|(key, _)| {
        match query.get("path").map(js::trim).filter(|p| !p.is_empty()) {
            None => Reply::error(400, "path is required"),
            Some(path) => trees.diff_file(&key, path).map_or_else(
                || Reply::error(404, "no pending change for that path"),
                |diff| Reply::ok(&diff),
            ),
        }
    }))
}

/// `POST /api/changes/resolve`.
pub fn post_resolve(trees: &Trees, ctx: &Ctx, body: &[u8]) -> Reply {
    answer(resolve(trees, ctx, body))
}

fn resolve(trees: &Trees, ctx: &Ctx, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "Invalid JSON body")?;
    let field = |key: &str| trimmed(body.get(key));
    let (cwd, session, project) = (
        field("cwd")?,
        field("marvinSessionId")?,
        field("projectId")?,
    );
    let (key, _) = changes_key(ctx, cwd.as_deref(), session.as_deref(), project.as_deref())?;
    let action = body.get("action").and_then(Value::as_str);
    let Some(action @ ("accept" | "reject")) = action else {
        return Ok(Reply::error(400, "action must be \"accept\" or \"reject\""));
    };
    let accept = action == "accept";
    let path = field("path")?.filter(|p| !p.is_empty());
    let hunk = match body.get("hunkIndex") {
        None => None,
        Some(v) => match v.as_f64().filter(|n| n.fract() == 0.0 && *n >= 0.0) {
            Some(n) if path.is_some() => Some(n as u64),
            _ => {
                return Ok(Reply::error(
                    400,
                    "hunkIndex requires a path and a non-negative integer",
                ));
            }
        },
    };
    let (ok, scope) = match (&path, hunk) {
        (Some(path), Some(i)) => {
            let ok = if accept {
                trees.accept_hunk(&key, path, i)
            } else {
                trees.reject_hunk(&key, path, i)
            };
            (ok, format!("{path}#{i}"))
        }
        (Some(path), None) => {
            let ok = if accept {
                trees.accept_file(&key, path)
            } else {
                trees.reject_file(&key, path)
            };
            (ok, path.clone())
        }
        _ => {
            let n = if accept {
                trees.accept_all(&key)
            } else {
                trees.reject_all(&key)
            };
            (true, format!("all ({n} files)"))
        }
    };
    Ok(if ok {
        Reply::ok(&json!({"ok": true, "action": action, "scope": scope}))
    } else {
        Reply::error(
            409,
            &format!("nothing {action}ed for {scope} — refresh the change list"),
        )
    })
}

fn rewound(result: Result<Value, Stop>) -> Reply {
    match result {
        Ok(value) => Reply::ok(&value).header("cache-control", "no-store"),
        Err(Stop::Refused(r)) => Reply::json(409, &json!({"error": r.error, "code": r.code})),
        Err(Stop::Failed(_)) => Reply::thrown(),
    }
}

/// `POST /api/sessions/rewind`; `token` is the supervisor token header.
pub async fn post_rewind(trees: &Trees, token: Option<&str>, body: &[u8]) -> Reply {
    if !trees.world().verify_token(token) {
        return Reply::error(403, "rewind needs the per-boot capability token (ADR-0144)");
    }
    let raw = String::from_utf8_lossy(body);
    if js::len(&raw) > MAX_REWIND_BODY {
        return Reply::error(413, "body too large");
    }
    let body = match json::parse(&raw) {
        None => return Reply::error(400, "invalid JSON body"),
        Some(Value::Null) => return Reply::thrown(),
        Some(body) => body,
    };
    let field = |key: &str, safe: fn(&str) -> bool| {
        body.get(key)
            .and_then(Value::as_str)
            .filter(|v| safe(v))
            .unwrap_or("")
            .to_string()
    };
    let tab = Tab {
        project_id: field("projectId", is_safe_project_dir),
        session_id: field("marvinSessionId", is_safe_id),
    };
    if tab.project_id.is_empty() || tab.session_id.is_empty() {
        return Reply::error(400, "projectId and marvinSessionId are required");
    }
    let action = body.get("action").and_then(Value::as_str);
    match action {
        Some("undo") => return rewound(trees.undo_rewind(&tab).await),
        Some("drop") => {
            trees.drop_session_rewind(&tab).await;
            return Reply::ok(&json!({"ok": true}));
        }
        _ => {}
    }
    let turn = field("turnId", is_safe_id);
    if turn.is_empty() {
        return Reply::error(400, "turnId is required");
    }
    match action {
        Some("preview") => rewound(trees.preview_rewind(&tab, &turn).await),
        Some("apply") => {
            let Some(scope) = body
                .get("scope")
                .and_then(Value::as_str)
                .and_then(Scope::parse)
            else {
                return Reply::error(400, "scope must be \"both\", \"conversation\" or \"files\"");
            };
            let expect = body.get("expect").and_then(Value::as_str);
            rewound(trees.apply_rewind(&tab, &turn, scope, expect).await)
        }
        _ => Reply::error(
            400,
            "action must be \"preview\", \"apply\", \"undo\" or \"drop\"",
        ),
    }
}
