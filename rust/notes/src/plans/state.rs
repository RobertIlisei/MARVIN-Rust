//! `plan-state.ts`: `<data>/sessions/<projectId>/<sessionId>.plans.json`.
//! The content is the client's; the ids and the size are checked.

use std::fs;
use std::path::PathBuf;

use marvin_base::paths::DataDir;
pub use marvin_base::paths::is_safe_id;
use marvin_base::{fsx, json};
use serde_json::Value;

use crate::backlog::index::unique_suffix;

pub const PLAN_STATE_MAX_BYTES: usize = 256 * 1024;
const BAD_ID: &str = "invalid projectId or sessionId";

/// Nothing unless both ids are safe.
pub fn plan_state_path(data: &DataDir, project_id: &str, session_id: &str) -> Option<PathBuf> {
    let dir = data.sessions_dir(project_id)?;
    (is_safe_id(project_id) && is_safe_id(session_id))
        .then(|| dir.join(format!("{session_id}.plans.json")))
}

/// The stored state, or null when there is none or it cannot be read: a
/// damaged file must not stop a client from loading.
pub fn read_plan_state(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
) -> Result<Value, String> {
    let Some(path) = plan_state_path(data, project_id, session_id) else {
        return Err(BAD_ID.into());
    };
    Ok(fsx::read_text(&path)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or(Value::Null))
}

pub fn write_plan_state(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    state: &Value,
) -> Result<(), String> {
    let (Some(path), Some(dir)) = (
        plan_state_path(data, project_id, session_id),
        data.sessions_dir(project_id),
    ) else {
        return Err(BAD_ID.into());
    };
    if state.is_null() {
        return Err("state must be a JSON object".into());
    }
    let serialized = json::stringify(state);
    marvin_base::fsx::keep_unreadable(&path, Value::is_object);
    if serialized.len() > PLAN_STATE_MAX_BYTES {
        return Err(format!("state exceeds {PLAN_STATE_MAX_BYTES} bytes"));
    }
    fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
    // The original writes `<path>.tmp`; a name of our own cannot collide with
    // its write of the same session.
    let mut tmp = path.clone().into_os_string();
    tmp.push(format!(".{}.tmp", unique_suffix()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, serialized).map_err(|e| fsx::node_error(&e, "open", &tmp))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        fsx::node_error(&e, "rename", &tmp)
    })
}
