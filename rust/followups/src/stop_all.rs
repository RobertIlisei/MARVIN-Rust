//! `stop-all.ts`: what a tab has running, and ending all of it. Wakeups first,
//! then jobs, then the turn: what creates work dies before what does it.

use serde_json::{Value, json};

use crate::jobs::Jobs;
use crate::wakeups::Wakeups;

/// The live turn, as stop-all sees it.
pub trait Turns: Send + Sync {
    /// The registry holds a turn of this tab, one that just ended included.
    fn holds_turn(&self, session: &str) -> bool;
    fn cancel(&self, session: &str) -> bool;
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Scope {
    pub turn_running: bool,
    /// (id, command)
    pub jobs: Vec<(String, String)>,
    /// (id, reason)
    pub wakeups: Vec<(String, String)>,
}

impl Scope {
    pub fn to_json(&self) -> Value {
        json!({
            "turnRunning": self.turn_running,
            "jobs": self.jobs.iter().map(|(id, command)| json!({ "id": id, "command": command })).collect::<Vec<_>>(),
            "wakeups": self.wakeups.iter().map(|(id, reason)| json!({ "id": id, "reason": reason })).collect::<Vec<_>>(),
        })
    }

    /// One line for a confirmation; none when there is nothing to stop.
    pub fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.turn_running {
            parts.push("the running turn".to_string());
        }
        let mut count = |n: usize, what: &str| {
            if n > 0 {
                parts.push(format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
            }
        };
        count(self.jobs.len(), "background job");
        count(self.wakeups.len(), "scheduled wakeup");
        let last = parts.pop()?;
        Some(if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        })
    }
}

pub fn preview(
    turns: &dyn Turns,
    jobs: &Jobs,
    wakeups: &Wakeups,
    session: &str,
    project: Option<&str>,
) -> Scope {
    // An empty id would name every tab's work.
    if session.is_empty() {
        return Scope::default();
    }
    Scope {
        turn_running: turns.holds_turn(session),
        jobs: jobs
            .list(Some(session))
            .into_iter()
            .map(|j| (j.id, j.command))
            .collect(),
        wakeups: wakeups
            .list(project, Some(session))
            .iter()
            .map(|w| {
                (
                    w.text("id").unwrap_or_default().to_string(),
                    w.text("reason").unwrap_or_default().to_string(),
                )
            })
            .collect(),
    }
}

pub fn stop_all(
    turns: &dyn Turns,
    jobs: &Jobs,
    wakeups: &Wakeups,
    session: &str,
    project: Option<&str>,
) -> Value {
    let scope = preview(turns, jobs, wakeups, session, project);
    let mut failed = Vec::new();
    let mut wakeups_cancelled = 0;
    for (id, _) in &scope.wakeups {
        if wakeups.cancel(id, project) {
            wakeups_cancelled += 1;
        } else {
            failed.push(format!("wakeup:{id}"));
        }
    }
    let mut jobs_cancelled = 0;
    for (id, _) in &scope.jobs {
        if jobs.cancel(id) {
            jobs_cancelled += 1;
        } else {
            failed.push(format!("job:{id}"));
        }
    }
    let turn_cancelled = !session.is_empty() && turns.cancel(session);
    json!({
        "turnCancelled": turn_cancelled,
        "jobsCancelled": jobs_cancelled,
        "wakeupsCancelled": wakeups_cancelled,
        "failed": failed,
    })
}
