//! `practice-draft.ts`: a model drafts a rule's message, when the user asks.
//! It sees aggregates, never a transcript, has no tools, and stores nothing.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{js, json};
use regex::Regex;
use serde_json::{Value, json};

use crate::model::{Host, cost};
use crate::{Store, number, round, text, texts};

/// The auditor's list plus the reading tools.
pub fn disallowed_tools() -> Vec<String> {
    let mut tools = crate::audit::disallowed_tools();
    tools.extend(["Read", "Grep", "Glob", "LSP"].map(String::from));
    tools
}

const CLAUDE_MD_CAP: usize = 6 * 1024;
const INSTRUCTIONS_MAX: u64 = 1024 * 1024;

/// The head of a project file, unless a link leads out of the project.
pub(crate) fn project_head(work_dir: &Path, path: &Path, units: usize) -> String {
    use std::io::Read as _;
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= INSTRUCTIONS_MAX);
    if !small || marvin_files::links::leaves_project(work_dir, path) {
        return String::new();
    }
    let mut bytes = Vec::new();
    // A UTF-16 unit is at most three bytes.
    let cap = units as u64 * 3 + 4;
    if std::fs::File::open(path)
        .and_then(|f| f.take(cap).read_to_end(&mut bytes))
        .is_err()
    {
        return String::new();
    }
    js::slice_to(&String::from_utf8_lossy(&bytes), units)
}

pub(crate) fn work_dir(store: &Store, project_id: &str) -> Option<PathBuf> {
    marvin_files::projects::get_project(&store.data, &Value::from(project_id))
        .ok()
        .flatten()
        .and_then(|p| p["workDir"].as_str().map(PathBuf::from))
}

/// Nothing for an unknown finding or a success kind.
pub fn packet(store: &Store, project_id: &str, finding_id: &str) -> Option<Value> {
    let ledger = store.ledger(project_id);
    let f = ledger["findings"]
        .get(finding_id)
        .filter(|f| f.is_object())?;
    let kind = text(f, "kind");
    if texts::get().polarity[kind] != "failure" {
        return None;
    }
    let rules = store.rules();
    let rule = rules
        .iter()
        .find(|r| text(r, "fingerprint") == finding_id && text(r, "status") == "active");
    // Latest first; equal times come out in reverse, as the original sorts them.
    let mut sessions: Vec<&Value> = crate::run::entries(f).collect();
    sessions.reverse();
    sessions.sort_by(|a, b| js::cmp_utf16(text(b, "lastAt"), text(a, "lastAt")));
    let details: Vec<&Value> = sessions.iter().take(3).map(|s| &s["detail"]).collect();
    let head = work_dir(store, project_id)
        .map(|dir| project_head(&dir, &dir.join("CLAUDE.md"), CLAUDE_MD_CAP))
        .unwrap_or_default();
    let current = rule
        .map(|r| r["message"].clone())
        .filter(|m| !m.is_null())
        .unwrap_or_else(|| texts::get().templates[kind]["message"].clone());
    let mut packet = json!({
        "findingId": finding_id,
        "kind": kind,
        "unit": texts::get().units[kind],
        "distinctSessions": f["distinctSessions"],
        "rate": f["rate"],
        "costTotal": f["costTotal"],
        "value": f["value"],
        "details": details,
    });
    packet["currentMessage"] = current;
    packet["claudeMdHead"] = head.into();
    Some(packet)
}

fn shown(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else {
        js::number_to_string(x)
    }
}

pub fn render(p: &Value) -> String {
    let rate = match p["rate"].as_f64() {
        None => "no paired success".to_string(),
        Some(rate) => format!("{}% of the time", shown(round(rate * 100.0))),
    };
    let mut lines = vec![
        format!(
            "Finding: {} (kind {})",
            text(p, "findingId"),
            text(p, "kind")
        ),
        format!(
            "Seen in {} distinct sessions; {rate}; total cost {} {}; value {}.",
            json::stringify(&p["distinctSessions"]),
            shown(round(number(p.get("costTotal")))),
            text(p, "unit"),
            crate::extract::fixed2(number(p.get("value")))
        ),
        "Latest occurrences:".into(),
    ];
    let details = p["details"].as_array().into_iter().flatten();
    lines.extend(details.map(|d| format!("- {}", d.as_str().unwrap_or_default())));
    lines.push(match text(p, "currentMessage") {
        "" => "No current message (report-only kind).".into(),
        message => format!("Current message:\n{message}"),
    });
    let head = text(p, "claudeMdHead");
    if !head.is_empty() {
        lines.extend(
            [
                "",
                "Project instructions (head of CLAUDE.md):",
                "```",
                head,
                "```",
            ]
            .map(String::from),
        );
    }
    lines.join("\n")
}

/// Tolerant parse of the two-line answer.
pub fn parse(answer: &str) -> Option<(String, String)> {
    static SHAPE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i-u:Message:){ws}*((?s:.*?))(?:\n{ws}*(?i-u:Rationale:){ws}*((?s:.*)))?$",
            ws = js::WS
        ))
        .ok()
    });
    let m = SHAPE.as_ref()?.captures(js::trim(answer))?;
    let message = js::trim(m.get(1).map_or("", |g| g.as_str()));
    if message.is_empty() {
        return None;
    }
    let rationale = js::trim(m.get(2).map_or("", |g| g.as_str()));
    Some((js::slice_to(message, 1200), js::slice_to(rationale, 400)))
}

pub async fn draft(
    store: &Store,
    host: &Host<'_>,
    project_id: &str,
    finding_id: &str,
    model: Option<&str>,
) -> Value {
    let Some(packet) = packet(store, project_id, finding_id) else {
        return json!({ "ok": false, "error": "unknown finding, or a success kind (nothing to draft)" });
    };
    let cwd = work_dir(store, project_id).unwrap_or_else(|| store.data.0.clone());
    let picked = model
        .map(str::to_string)
        .or_else(|| host.role("practiceDraft"));
    let mut options = host.options(cwd, host.provider_id(picked));
    options.tools = Some(Vec::new());
    options.disallowed_tools = disallowed_tools();
    options.strict_mcp_config = true;
    options.system_prompt = marvin_claude::SystemPrompt::Text(texts::get().draft_prompt.clone());
    options.max_turns = Some(2);
    let answered = match host.model.ask(render(&packet), options).await {
        Ok(a) => a,
        Err(e) => {
            return json!({ "ok": false, "error": format!("draft session error: {e}"), "packet": packet });
        }
    };
    let Some((message, rationale)) = parse(&answered.last_text()) else {
        return json!({ "ok": false, "error": "the model did not return a Message: / Rationale: pair", "packet": packet });
    };
    let mut out = json!({ "ok": true, "message": message, "rationale": rationale });
    if let Some(cost) = cost(answered.total_cost_usd) {
        out["costUsd"] = cost;
    }
    out["packet"] = packet;
    out
}
