//! `session-watch.ts`, what of a row is decided from stored or handed-in facts.
//! The snapshot itself reads the running turns, confirms, jobs and worktrees,
//! and stays with whoever runs them.

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use marvin_notes::plans::state::read_plan_state;
use serde_json::{Value, json};

use crate::wait_stretch::WaitStretch;

const RECENT_WINDOW_MS: i64 = 7 * 24 * 3600 * 1000;
pub const BUSY_MS: i64 = 30_000;
pub const IDLE_MS: i64 = 5 * 60_000;

#[derive(Debug, Clone, Default)]
pub struct StateFacts<'a> {
    pub live: bool,
    pub pending: usize,
    pub last_outcome: Option<&'a str>,
    pub last_started_at: Option<&'a str>,
    /// A turn ended on something only the user can answer.
    pub attention: bool,
    /// The session has its own job or wakeup pending.
    pub waiting: bool,
    pub scope_met: bool,
}

/// The one derivation the UI trusts.
pub fn derive_session_state(facts: &StateFacts, now_ms: i64) -> &'static str {
    if facts.live {
        return if facts.pending > 0 {
            "awaiting-you"
        } else {
            "working"
        };
    }
    if facts.attention {
        return "awaiting-you";
    }
    if facts.last_outcome == Some("interrupted") {
        // A months-old cut-off is history, not a call to action.
        let stale = facts
            .last_started_at
            .and_then(js::date_parse)
            .is_some_and(|at| now_ms - at > RECENT_WINDOW_MS);
        if !stale {
            return "interrupted";
        }
    }
    match () {
        () if facts.last_outcome == Some("error") => "failed",
        () if facts.waiting => "waiting",
        () if facts.scope_met => "done",
        () => "idle",
    }
}

#[derive(Debug, Clone, Default)]
pub struct Job<'a> {
    pub reason: &'a str,
    pub command: &'a str,
    pub started_at: &'a str,
}

#[derive(Debug, Clone, Default)]
pub struct Wakeup<'a> {
    pub reason: &'a str,
    pub created_at: &'a str,
    /// Recovery re-queued it after a restart.
    pub restart: bool,
}

/// When the wait began: the start of what it waits for, or the end of the last
/// turn when that came later. Before that the tab was working.
fn waiting_since<'a>(since: &'a str, turn_ended: Option<&'a str>) -> &'a str {
    turn_ended
        .filter(|ended| js::date_parse(ended) > js::date_parse(since))
        .unwrap_or(since)
}

/// The row's `waitingOn`: the job before a wakeup, `jobs` counting both.
pub fn watch_waiting_on(
    job: Option<&Job>,
    wakeup: Option<&Wakeup>,
    count: usize,
    turn_ended: Option<&str>,
    stretch: Option<&WaitStretch>,
) -> Option<Value> {
    let (kind, label, since) = match (job, wakeup) {
        (Some(job), _) => {
            let label = if job.reason.is_empty() {
                js::slice_to(job.command, 60)
            } else {
                job.reason.to_string()
            };
            ("job", label, job.started_at)
        }
        (None, Some(wakeup)) => ("wakeup", wakeup.reason.to_string(), wakeup.created_at),
        (None, None) => return None,
    };
    let restart = wakeup.is_some_and(|w| w.restart) || stretch.is_some_and(|s| s.restart);
    let mut row = json!({
        "kind": kind,
        "label": label,
        "since": since,
        "waitingSince": waiting_since(since, turn_ended),
        "jobs": count.max(1),
    });
    if restart {
        row["cause"] = "restart".into();
    }
    Some(row)
}

/// How many waits are the session's own, and the earliest start. `starts` holds
/// jobs and the wakeups not authored by the supervisor.
pub fn own_waits<'a>(starts: impl IntoIterator<Item = &'a str>) -> (usize, Option<&'a str>) {
    let mut dated: Vec<(i64, &str)> = starts
        .into_iter()
        .filter_map(|s| Some((js::date_parse(s)?, s)))
        .collect();
    dated.sort_by_key(|(at, _)| *at);
    (dated.len(), dated.first().map(|(_, s)| *s))
}

/// The row's `plan`, from the persisted spine.
pub fn plan_progress(data: &DataDir, project_id: &str, session_id: &str) -> Option<Value> {
    let state = read_plan_state(data, project_id, session_id).ok()?;
    let plans = state.get("plans")?.as_array()?;
    let active = state.get("activePlanId").and_then(Value::as_str);
    let plan = plans
        .iter()
        .find(|p| active.is_some() && p.get("id").and_then(Value::as_str) == active)
        .or_else(|| plans.first())?;
    let steps = plan.get("steps")?.as_array()?;
    if steps.is_empty() {
        return None;
    }
    let count = |status: &str| {
        steps
            .iter()
            .filter(|s| s.get("status").and_then(Value::as_str) == Some(status))
            .count()
    };
    let (done, superseded) = (count("completed"), count("superseded"));
    let mut progress = json!({
        "done": done,
        "total": steps.len(),
        "open": steps.len() - done - superseded,
        "lastTodoAt": state.get("lastTodoAt").filter(|v| v.is_string()),
        "seeded": json::truthy(plan.get("seeded")),
    });
    if let Some(by) = plan.get("seededBy").filter(|by| by.is_string()) {
        progress["seededBy"] = by.clone();
    }
    Some(progress)
}

/// Which of the named skills ran.
pub fn skill_progress(
    required: &[String],
    run: &[String],
    first: &[String],
    strict: bool,
) -> Value {
    let (used, missing): (Vec<&String>, Vec<&String>) =
        required.iter().partition(|n| run.contains(n));
    json!({"required": required, "used": used, "missing": missing, "first": first, "strict": strict})
}

/// The added and removed lines and the files of `git diff --numstat`. A binary
/// file (`-`) counts as a file only.
pub fn parse_numstat(numstat: &str) -> (u64, u64, u64) {
    let count = |s: Option<&str>| {
        let digits: String = js::trim(s.unwrap_or_default())
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse::<u64>().unwrap_or(0)
    };
    let (mut added, mut removed, mut files) = (0, 0, 0);
    for line in numstat.split('\n').filter(|l| !js::trim(l).is_empty()) {
        let mut parts = line.split('\t');
        files += 1;
        added += count(parts.next());
        removed += count(parts.next());
    }
    (added, removed, files)
}

/// Whether git is asked about a tree again: five minutes on, or half a minute
/// after it may have been written.
pub fn out_of_date(asked_at: i64, now: i64, written_at: i64) -> bool {
    let age = now - asked_at;
    age >= IDLE_MS || (age >= BUSY_MS && written_at + BUSY_MS >= asked_at)
}
