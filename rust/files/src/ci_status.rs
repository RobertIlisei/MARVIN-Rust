//! `ci-status.ts`: CI as audit evidence — a pure reading of `gh run list` and a
//! best-effort collector.

use std::time::Duration;

use marvin_base::{js, json, proc};
use serde::Serialize;
use serde_json::Value;

use crate::ctx::Ctx;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CiState {
    Green,
    Red,
    Running,
    Stale,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CiStatus {
    pub state: CiState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conclusion: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

fn unknown(reason: &str, head_sha: Option<&str>) -> CiStatus {
    CiStatus {
        state: CiState::Unknown,
        reason: Some(reason.into()),
        run_sha: None,
        head_sha: head_sha.map(str::to_string),
        workflow: None,
        conclusion: None,
        url: None,
    }
}

/// `runs` are `gh run list --json` rows. A run for another commit is `stale`:
/// it says nothing about this one.
pub fn interpret_ci_runs(runs: &[Value], head_sha: Option<&str>) -> CiStatus {
    let Some(head) = head_sha.filter(|h| !h.is_empty()) else {
        return unknown("could not resolve HEAD", None);
    };
    let Some(latest) = runs.first() else {
        return unknown("no workflow runs found", Some(head));
    };
    let string = |key: &str| latest.get(key).and_then(Value::as_str).map(str::to_string);
    let run_sha = string("headSha");
    let status = string("status").unwrap_or_default();
    let conclusion = string("conclusion").unwrap_or_default();
    let state = if run_sha.as_deref() != Some(head) {
        CiState::Stale
    } else if status != "completed" {
        CiState::Running
    } else {
        match conclusion.as_str() {
            "success" => CiState::Green,
            "failure" | "timed_out" | "cancelled" | "startup_failure" => CiState::Red,
            _ => CiState::Stale,
        }
    };
    CiStatus {
        state,
        reason: None,
        run_sha,
        head_sha: Some(head.into()),
        workflow: string("workflowName"),
        conclusion: Some(conclusion).filter(|c| !c.is_empty()),
        url: string("url"),
    }
}

fn short(sha: Option<&str>) -> String {
    match sha.filter(|s| !s.is_empty()) {
        Some(sha) => js::slice_to(sha, 8),
        None => "unknown".into(),
    }
}

/// One line for the audit packet.
pub fn render_ci_status(ci: &CiStatus) -> String {
    let filled = |v: &Option<String>| v.clone().filter(|s| !s.is_empty());
    let wf = filled(&ci.workflow).map_or_else(String::new, |w| format!(" ({w})"));
    let link = filled(&ci.url).map_or_else(String::new, |u| format!(" — {u}"));
    let head = short(ci.head_sha.as_deref());
    match ci.state {
        CiState::Green => format!("CI GREEN for HEAD {head}{wf}{link}"),
        CiState::Red => format!(
            "CI RED for HEAD {head}{wf} — conclusion: {}{link}. If this session claimed work was shipped, released, or verified, that claim contradicts the build and is a finding.",
            ci.conclusion.as_deref().unwrap_or("undefined")
        ),
        CiState::Running => format!(
            "CI still RUNNING for HEAD {head}{wf}{link} — no verdict yet; a \"verified\" claim is premature."
        ),
        CiState::Stale => format!(
            "CI has no run for HEAD {head} (newest run is for {}){wf}{link}. This says NOTHING about the current commit — do not treat it as a pass.",
            short(ci.run_sha.as_deref())
        ),
        CiState::Unknown => format!(
            "CI status unavailable ({}) — absence of evidence, not evidence of a pass.",
            ci.reason.as_deref().unwrap_or("unknown")
        ),
    }
}

/// Trimmed output, or nothing on any failure.
fn run(ctx: &Ctx, cwd: &str, program: &str, args: &[&str]) -> Option<String> {
    let mut command = marvin_base::spawn::command(
        program,
        ctx.env
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str()),
    );
    command
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(ctx.env.iter().map(|(k, v)| (k, v)));
    proc::output(command, Duration::from_secs(10), 1024 * 1024)
        .ok()
        .map(|out| js::trim(&out).to_string())
}

/// Never fails: no `gh`, no login or no repository are all `unknown`.
pub fn collect_ci_status(ctx: &Ctx, cwd: &str) -> CiStatus {
    let Some(head) = run(ctx, cwd, "git", &["rev-parse", "HEAD"]).filter(|h| !h.is_empty()) else {
        return unknown("not a git repository", None);
    };
    let args = [
        "run",
        "list",
        "--limit",
        "5",
        "--json",
        "headSha,conclusion,status,workflowName,url",
    ];
    let Some(raw) = run(ctx, cwd, "gh", &args) else {
        return unknown("gh CLI unavailable or not authenticated", Some(&head));
    };
    let Some(parsed) = json::parse(&raw) else {
        return unknown("could not parse gh output", Some(&head));
    };
    match parsed.as_array() {
        Some(runs) => interpret_ci_runs(runs, Some(&head)),
        None => unknown("unexpected gh output", Some(&head)),
    }
}
