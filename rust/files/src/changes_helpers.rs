//! `changes-helpers.ts`: the identity every `/api/changes/*` route starts from
//! (ADR-0034). Those routes are not ported; this is what they will need.

use marvin_base::{js, projects::slugify_work_dir};

use crate::ctx::Ctx;
use crate::reply::{Reply, Step, stop};
use crate::session_cwd::validate_session_cwd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangesKey {
    pub project_id: String,
    pub marvin_session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub key: ChangesKey,
    pub cwd: String,
}

fn trimmed(value: Option<&str>) -> Option<&str> {
    value.map(js::trim).filter(|v| !v.is_empty())
}

pub fn resolve_changes_key(
    ctx: &Ctx,
    cwd: Option<&str>,
    marvin_session_id: Option<&str>,
    project_id: Option<&str>,
) -> Step<Resolved> {
    let (Some(cwd), Some(session)) = (trimmed(cwd), trimmed(marvin_session_id)) else {
        return stop(Reply::error(400, "cwd and marvinSessionId are required"));
    };
    let check = match validate_session_cwd(ctx, Some(cwd)) {
        Ok(Ok(check)) => check,
        Ok(Err((_, error))) => return stop(Reply::error(400, error)),
        Err(_) => return stop(Reply::thrown()),
    };
    // The key stays the project's, never the worktree's (ADR-0107).
    let project_id =
        trimmed(project_id).map_or_else(|| slugify_work_dir(&check.work_dir), str::to_string);
    Ok(Resolved {
        key: ChangesKey {
            project_id,
            marvin_session_id: session.into(),
        },
        cwd: check.cwd,
    })
}
