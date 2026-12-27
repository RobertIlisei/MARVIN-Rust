//! `wait-stretch.ts`: where a session's unbroken wait began, kept on its meta.

use marvin_base::js;
use marvin_base::paths::DataDir;
use serde_json::{Value, json};

use crate::meta::{self, Meta, TurnStart};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitStretch {
    pub since: String,
    /// Restart recovery re-queued the wait.
    pub restart: bool,
}

impl WaitStretch {
    fn to_json(&self) -> Value {
        if self.restart {
            json!({"since": self.since, "cause": "restart"})
        } else {
            json!({"since": self.since})
        }
    }
}

pub fn is_file_edit_tool_call(tool: &str) -> bool {
    matches!(tool, "Edit" | "Write" | "NotebookEdit" | "MultiEdit")
}

/// The stretch on a meta, validated: a bad `since` is no stretch.
pub fn read_wait_stretch(meta: &Meta) -> Option<WaitStretch> {
    let raw = meta.get("waitStretch")?;
    let since = raw.get("since")?.as_str()?;
    js::date_parse(since)?;
    Some(WaitStretch {
        since: since.to_string(),
        restart: raw.get("cause").and_then(Value::as_str) == Some("restart"),
    })
}

fn not_after(a: &str, b: &str) -> bool {
    matches!((js::date_parse(a), js::date_parse(b)), (Some(a), Some(b)) if a <= b)
}

fn earlier<'a>(a: &'a str, b: &'a str) -> &'a str {
    if not_after(a, b) { a } else { b }
}

/// What a row reports as `waitingSince`.
pub fn waiting_since_of<'a>(stretch: Option<&'a WaitStretch>, since: &'a str) -> &'a str {
    match stretch {
        Some(stretch) if not_after(&stretch.since, since) => &stretch.since,
        _ => since,
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    Start {
        start: TurnStart,
        /// The session has a job or own wakeup right now.
        pending: bool,
    },
    End {
        files_edited: bool,
        /// The earliest start among the session's pending waits.
        wait_start: Option<&'a str>,
    },
}

/// The transition. `None` is no stretch.
pub fn next_wait_stretch(prev: Option<&WaitStretch>, event: Event) -> Option<WaitStretch> {
    match event {
        Event::Start { start, pending } => {
            let someone = start.human || start.by_supervisor;
            prev.filter(|_| !(someone && !pending)).cloned()
        }
        Event::End {
            files_edited,
            wait_start,
        } => {
            let wait_start = wait_start?;
            Some(match prev.filter(|_| !files_edited) {
                None => WaitStretch {
                    since: wait_start.to_string(),
                    restart: false,
                },
                Some(prev) => WaitStretch {
                    since: earlier(&prev.since, wait_start).to_string(),
                    restart: prev.restart,
                },
            })
        }
    }
}

/// Settles the meta at a turn boundary. The clock is bookkeeping: a turn never
/// fails on it.
pub fn settle(data: &DataDir, project_id: &str, session_id: &str, event: Event, now_ms: i64) {
    meta::with_meta_lock(project_id, session_id, || {
        let Ok(Some(meta)) = meta::read_session_meta(data, project_id, session_id) else {
            return;
        };
        let prev = read_wait_stretch(&meta);
        let next = next_wait_stretch(prev.as_ref(), event).map(|s| s.to_json());
        let same = next.as_ref().map(marvin_base::json::stringify)
            == meta.get("waitStretch").map(marvin_base::json::stringify);
        if !same {
            let _ = meta::update_held(
                data,
                project_id,
                session_id,
                &[("waitStretch", next)],
                now_ms,
            );
        }
    });
}

/// Boot recovery re-queued a wait: continue its stretch and mark it.
pub fn mark_restart_rearmed(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    since: &str,
    now_ms: i64,
) {
    meta::with_meta_lock(project_id, session_id, || {
        let Ok(Some(meta)) = meta::read_session_meta(data, project_id, session_id) else {
            return;
        };
        let since = match read_wait_stretch(&meta) {
            Some(prev) => earlier(&prev.since, since).to_string(),
            None => since.to_string(),
        };
        let stretch = WaitStretch {
            since,
            restart: true,
        };
        let _ = meta::update_held(
            data,
            project_id,
            session_id,
            &[("waitStretch", Some(stretch.to_json()))],
            now_ms,
        );
    });
}
