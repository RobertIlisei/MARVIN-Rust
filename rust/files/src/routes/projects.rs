//! `/api/projects*`.

use marvin_base::json::truthy;
use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::projects::{self, Thrown};
use crate::reply::{Reply, Step};
use crate::routes::{Query, body_of, trimmed};

impl From<Thrown> for Box<Reply> {
    fn from(_: Thrown) -> Self {
        Box::new(Reply::thrown())
    }
}

fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

/// A registry this reader cannot hold is left to the original, which would
/// otherwise see it replaced by an empty one.
fn when_readable(ctx: &Ctx, work: impl FnOnce() -> Step<Reply>) -> Option<Reply> {
    (!projects::unreadable(&ctx.data_dir)).then(|| answer(work()))
}

pub fn list(ctx: &Ctx) -> Option<Reply> {
    when_readable(ctx, || {
        let body = json!({
            "projects": projects::list_projects(&ctx.data_dir)?,
            "active": projects::active_project_id(&ctx.data_dir),
        });
        Ok(Reply::ok(&body).header("cache-control", "no-store"))
    })
}

pub fn add(ctx: &Ctx, body: &[u8]) -> Option<Reply> {
    when_readable(ctx, || {
        let body = body_of(body, "Invalid JSON body")?;
        let Some(raw) = trimmed(body.get("workDir"))?.filter(|r| !r.is_empty()) else {
            return Ok(Reply::error(400, "workDir is required"));
        };
        let check = projects::verify_work_dir(ctx, &raw);
        if !check.ok {
            let error = check
                .error
                .clone()
                .unwrap_or_else(|| "Invalid workDir".into());
            return Ok(Reply::json(
                400,
                &json!({ "error": error, "verify": check }),
            ));
        }
        let project = projects::add_project(&ctx.data_dir, body.get("name"), &check.absolute_path)?;
        if truthy(body.get("setActive")) {
            let id = project.get("id").cloned().unwrap_or(Value::Null);
            projects::set_active_project_id(&ctx.data_dir, &id)?;
        }
        Ok(Reply::ok(&json!({ "project": project })))
    })
}

pub fn remove(ctx: &Ctx, query: &Query) -> Option<Reply> {
    when_readable(ctx, || {
        let Some(id) = query.get("id").filter(|i| !i.is_empty()) else {
            return Ok(Reply::error(400, "id is required"));
        };
        let removed = projects::remove_project(&ctx.data_dir, id)?;
        Ok(Reply::ok(&json!({ "removed": removed })))
    })
}

pub fn verify(ctx: &Ctx, query: &Query) -> Reply {
    match query.get("path").filter(|p| !p.is_empty()) {
        None => Reply::error(400, "path query is required"),
        Some(raw) => Reply::ok(&json!(projects::verify_work_dir(ctx, raw))),
    }
}

fn with_project(ctx: &Ctx, id: &Value) -> Step<Value> {
    let project = if truthy(Some(id)) {
        projects::get_project(&ctx.data_dir, id)?.unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(json!({ "id": id, "project": project }))
}

pub fn active(ctx: &Ctx) -> Option<Reply> {
    when_readable(ctx, || {
        let id = projects::active_project_id(&ctx.data_dir);
        let body = with_project(ctx, &id)?;
        Ok(Reply::ok(&body).header("cache-control", "no-store"))
    })
}

pub fn set_active(ctx: &Ctx, body: &[u8]) -> Option<Reply> {
    when_readable(ctx, || {
        let body = body_of(body, "Invalid JSON body")?;
        let id = body.get("id").cloned().unwrap_or(Value::Null);
        if !id.is_null() && projects::get_project(&ctx.data_dir, &id)?.is_none() {
            return Ok(Reply::error(404, "Unknown project id"));
        }
        projects::set_active_project_id(&ctx.data_dir, &id)?;
        Ok(Reply::ok(&with_project(ctx, &id)?))
    })
}
