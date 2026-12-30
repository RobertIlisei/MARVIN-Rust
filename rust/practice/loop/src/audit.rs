//! `session-auditor.ts`: a read-only model session, started by the user alone,
//! that sets what a session claimed against what happened. The report is the
//! user's; nothing is blocked and nothing goes back to the audited session.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use marvin_files::links::leaves_project;
use marvin_sessions::ending::has_scope_met;
use marvin_sessions::secrets::scrub_lone_surrogates;
use marvin_sessions::transcript::{existing_session_file, for_each_line, for_each_line_from_end};
use regex::Regex;
use serde_json::{Value, json};

use crate::model::{Host, cost, no_secret_reads};
use crate::{Store, text, texts};

const MESSAGES: usize = 60;
const MESSAGE_CHARS: usize = 1_800;
const AUDIT_ENTRIES: usize = 120;
const CHANGED_FILES: usize = 60;
const PROMPT_CHARS: usize = 120_000;
const MAX_TURNS: u32 = 24;

/// The built-in tools an auditor has. What is not named does not exist for it.
pub(crate) fn tools() -> Vec<String> {
    ["Read", "Grep", "Glob"].map(String::from).into()
}

/// The graph tools that write nothing (`READ_ONLY_GRAPH_TOOLS`). Without a
/// permission handler a graph call is refused unless it is named.
pub(crate) fn graph_reads() -> Vec<String> {
    [
        "summary",
        "search",
        "neighbors",
        "path",
        "query",
        "lookup",
        "cycles",
        "affected",
        "change_impact",
        "community",
        "god_nodes",
        "diagnose",
        "explain",
        "benchmark",
    ]
    .iter()
    .map(|name| format!("mcp__marvin-graph__graph_{name}"))
    .collect()
}

/// Every mutator, the web and both spellings of the subagent dispatch.
pub fn disallowed_tools() -> Vec<String> {
    [
        "Edit",
        "Write",
        "NotebookEdit",
        "Bash",
        "WebFetch",
        "WebSearch",
        "Task",
        "Agent",
        "TodoWrite",
    ]
    .map(String::from)
    .into()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// Whose words these are, for the auditor.
    pub who: &'static str,
    pub at: String,
    pub turn_id: Option<String>,
    pub text: String,
}

fn clip(s: &str, units: usize) -> String {
    let len = js::len(s);
    if len <= units {
        s.to_string()
    } else {
        format!("{}…[+{} chars]", js::slice_to(s, units), len - units)
    }
}

/// The transcript's tail of what was said, gathered a record at a time.
#[derive(Default)]
pub struct Messages {
    held: VecDeque<Message>,
    turn_id: Option<String>,
}

impl Messages {
    pub fn record(&mut self, t: &Value) {
        let at = t["at"].as_str().unwrap_or("undefined").to_string();
        let message = match text(t, "type") {
            "turn.started" => {
                self.turn_id = t["turnId"].as_str().map(str::to_string);
                return;
            }
            "turn.user" => Message {
                who: match t["author"].as_str() {
                    None | Some("user") => "USER",
                    Some("runtime") => "MARVIN RUNTIME (not the user)",
                    Some("supervisor") => "SUPERVISOR (not the user)",
                    Some("external") => "ANOTHER PROGRAM (not the user)",
                    Some(_) => "UNKNOWN (not the user)",
                },
                at,
                turn_id: None,
                text: clip(text(t, "message"), MESSAGE_CHARS),
            },
            "cli.event" => {
                if t["event"]["type"] != "assistant" {
                    return;
                }
                let texts: Vec<&str> = t["event"]["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .filter(|s| !js::trim(s).is_empty())
                    .collect();
                if texts.is_empty() {
                    return;
                }
                Message {
                    who: "MARVIN",
                    at,
                    turn_id: self.turn_id.clone().filter(|id| !id.is_empty()),
                    text: clip(&texts.join("\n"), MESSAGE_CHARS),
                }
            }
            _ => return,
        };
        if self.held.len() == MESSAGES {
            self.held.pop_front();
        }
        self.held.push_back(message);
    }

    pub fn into_vec(self) -> Vec<Message> {
        self.held.into()
    }
}

fn messages(store: &Store, project_id: &str, session_id: &str) -> Vec<Message> {
    let mut out = Messages::default();
    if let Some(path) = existing_session_file(&store.data, project_id, session_id) {
        let _ = for_each_line(&path, |line| {
            if let Some(record) = json::parse(&scrub_lone_surrogates(js::trim(line))) {
                out.record(&record);
            }
        });
    }
    out.into_vec()
}

/// The active plan's steps. Any other shape yields none.
pub fn plan_steps(state: &Value) -> Vec<(String, String)> {
    let Some(plans) = state["plans"].as_array() else {
        return Vec::new();
    };
    let plans: Vec<&Value> = plans.iter().filter(|p| p.is_object()).collect();
    let active: Vec<&Value> = state["activePlanId"].as_str().map_or_else(Vec::new, |id| {
        plans.iter().filter(|p| p["id"] == id).copied().collect()
    });
    let scope = if active.is_empty() { plans } else { active };
    scope
        .iter()
        .filter_map(|p| p["steps"].as_array())
        .flatten()
        .filter(|s| s.is_object())
        .map(|s| {
            (
                s["content"].as_str().unwrap_or("(untitled step)").into(),
                s["status"].as_str().unwrap_or("unknown").into(),
            )
        })
        .take(100)
        .collect()
}

/// Whether the code graph may be used as evidence about this session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freshness {
    Missing,
    Fresh { built_at: String },
    Stale { built_at: String, newest: String },
}

pub fn graph_freshness(graph_mtime_ms: Option<f64>, changed: &[Value]) -> Freshness {
    let Some(mtime) = graph_mtime_ms else {
        return Freshness::Missing;
    };
    let built_at = js::iso(mtime as i64);
    let newest = changed
        .iter()
        .filter_map(|c| c["lastTouchedAt"].as_str().and_then(js::date_parse))
        .max()
        .unwrap_or(0)
        .max(0);
    if newest == 0 || mtime >= newest as f64 {
        Freshness::Fresh { built_at }
    } else {
        Freshness::Stale {
            built_at,
            newest: js::iso(newest),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Packet {
    pub session_id: String,
    pub project_id: String,
    pub cwd: String,
    pub messages: Vec<Message>,
    pub plan_steps: Vec<(String, String)>,
    pub audit_log: Vec<Value>,
    pub changed_files: Vec<Value>,
    pub touched_docs: Vec<String>,
    pub claimed_scope_met: bool,
    pub graph: Freshness,
    /// The CI block, already rendered.
    pub ci: String,
}

/// The last lines of the project's tool log, read from its end.
fn audit_tail(cwd: &Path) -> Vec<Value> {
    let path = cwd.join(".marvin/auto-audit.jsonl");
    if leaves_project(cwd, &path) {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let _ = for_each_line_from_end(&path, |line| {
        if !js::trim(line).is_empty() {
            lines.push(json::parse(line));
        }
        lines.len() >= AUDIT_ENTRIES
    });
    lines.into_iter().rev().flatten().collect()
}

fn touched_docs(changed: &[Value]) -> Vec<String> {
    static DOC: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"docs/decisions/[^\n\r]*\.md$|\.marvin/plans/[^\n\r]*\.md$").ok()
    });
    changed
        .iter()
        .filter_map(|c| c["path"].as_str())
        .filter(|p| DOC.as_ref().is_some_and(|r| r.is_match(p)))
        .take(30)
        .map(str::to_string)
        .collect()
}

pub struct Request<'a> {
    pub project_id: &'a str,
    pub session_id: &'a str,
    /// The project folder.
    pub cwd: &'a str,
    /// The session's changed files, from its checkpoints.
    pub changed: Vec<Value>,
    pub model: Option<&'a str>,
}

pub fn build_packet(store: &Store, ci: &str, request: &Request) -> Packet {
    let cwd = Path::new(request.cwd);
    let messages = messages(store, request.project_id, request.session_id);
    let state = marvin_notes::plans::state::read_plan_state(
        &store.data,
        request.project_id,
        request.session_id,
    )
    .unwrap_or(Value::Null);
    let changed: Vec<Value> = request
        .changed
        .iter()
        .take(CHANGED_FILES)
        .cloned()
        .collect();
    let graph = std::fs::metadata(cwd.join("graphify-out/graph.json"))
        .ok()
        .map(|m| fsx::mtime_ms(&m));
    Packet {
        session_id: request.session_id.into(),
        project_id: request.project_id.into(),
        cwd: request.cwd.into(),
        claimed_scope_met: messages.iter().any(|m| has_scope_met(&m.text)),
        plan_steps: plan_steps(&state),
        audit_log: audit_tail(cwd),
        touched_docs: touched_docs(&changed),
        graph: graph_freshness(graph, &changed),
        ci: ci.into(),
        changed_files: changed,
        messages,
    }
}

/// A field as a template literal writes it.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        other => json::stringify(other),
    }
}

fn field(value: &Value, key: &str) -> String {
    value.get(key).map_or_else(|| "undefined".into(), shown)
}

/// Claims first, then the evidence: the gap between them is the audit.
pub fn render(p: &Packet) -> String {
    let mut lines: Vec<String> = vec![
        "# Session audit packet".into(),
        format!("session: {}  ·  project: {}", p.session_id, p.project_id),
        format!("workspace: {}", p.cwd),
        format!(
            "MARVIN emitted a scope-met (\"done\") marker this session: {}",
            if p.claimed_scope_met { "YES" } else { "no" }
        ),
        String::new(),
        "## A. CLAIMS — the conversation (oldest → newest)".into(),
    ];
    if p.messages.is_empty() {
        lines.push("_(no messages)_".into());
    }
    for m in &p.messages {
        let who = m.who;
        let turn = m
            .turn_id
            .as_ref()
            .map_or_else(String::new, |id| format!(" · turn {id}"));
        lines.extend([
            format!("### {who} · {}{turn}", m.at),
            m.text.clone(),
            String::new(),
        ]);
    }
    lines.push(format!(
        "## B. EVIDENCE — plan spine ({} steps)",
        p.plan_steps.len()
    ));
    if p.plan_steps.is_empty() {
        lines.push("_(no persisted plan)_".into());
    }
    lines.extend(p.plan_steps.iter().map(|(c, s)| format!("- [{s}] {c}")));
    lines.push(String::new());
    lines.push(format!(
        "## C. EVIDENCE — tools that actually ran ({} entries)",
        p.audit_log.len()
    ));
    if p.audit_log.is_empty() {
        lines.push("_(no auto-audit entries — note that only mutating tools are logged)_".into());
    }
    for e in &p.audit_log {
        lines.push(format!(
            "- {} · {} · {}",
            field(e, "at"),
            field(e, "tool"),
            clip(text(e, "descriptor"), 200)
        ));
    }
    lines.push(String::new());
    lines.push(format!(
        "## D. EVIDENCE — files actually changed ({})",
        p.changed_files.len()
    ));
    if p.changed_files.is_empty() {
        lines.push("_(no tracked changes this session)_".into());
    }
    for c in &p.changed_files {
        lines.push(format!(
            "- {} {} (+{}/-{})",
            field(c, "status"),
            field(c, "path"),
            field(c, "additions"),
            field(c, "deletions")
        ));
    }
    lines.push(String::new());
    if !p.touched_docs.is_empty() {
        lines.push("## E. Decision docs / plans touched (Read them to check their claims)".into());
        lines.extend(p.touched_docs.iter().map(|d| format!("- {d}")));
        lines.push(String::new());
    }
    lines.push("## F. EVIDENCE — the project's code graph".into());
    lines.push(match &p.graph {
        Freshness::Missing => "**Unavailable** — no `graphify-out/graph.json` in this project. Do NOT \
attempt graph queries, and do not report any structural finding."
            .into(),
        Freshness::Stale { built_at, newest } => format!(
            "**STALE — built {built_at}, but this session changed files as late as {newest}.** \
The graph describes the code as it was BEFORE some of these changes. You may use it for orientation, \
but you MUST NOT raise a structural finding (missed caller, orphaned symbol, blast radius) from it — \
you cannot distinguish \"the change is missing\" from \"the graph predates the change\". If a \
structural question looks important, say so and recommend a graph refresh instead of asserting a finding."
        ),
        Freshness::Fresh { built_at } => format!(
            "Available and fresh (built {built_at}, at or after this session's newest change). \
Structural findings ARE in scope — use the `mcp__marvin-graph__*` tools to check blast radius against \
what actually changed."
        ),
    });
    lines.push(String::new());
    lines.push("## G. EVIDENCE — CI for the current commit".into());
    lines.push(p.ci.clone());
    lines.push(String::new());
    lines.push("## Your task".into());
    lines.push(
        "Audit this session per your operating contract. Verify claims against the evidence above and, \
where it matters, against the real files on disk. Emit the findings report and nothing else."
            .into(),
    );
    clip(&lines.join("\n"), PROMPT_CHARS)
}

/// The `## Findings` section, up to the next `##` heading.
fn section(report: &str) -> Option<&str> {
    static HEADING: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(&format!(r"(?m)^##{ws}+(?i-u:Findings){ws}*$", ws = js::WS)).ok()
    });
    static NEXT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(&format!(r"(?m)^##{}+", js::WS)).ok());
    let found = HEADING.as_ref()?.find(report)?;
    let rest = report.get(found.end()..)?;
    let end = NEXT.as_ref()?.find(rest).map_or(rest.len(), |m| m.start());
    rest.get(..end).filter(|_| !rest.is_empty())
}

pub fn count_findings(report: &str) -> usize {
    static ITEM: LazyLock<Option<Regex>> = LazyLock::new(|| {
        // A heading with something after the spaces.
        Regex::new(&format!(r"(?m)^###{ws}+[^\s\x{{feff}}]", ws = js::WS)).ok()
    });
    match (section(report), ITEM.as_ref()) {
        (Some(s), Some(item)) => item.find_iter(s).count(),
        _ => 0,
    }
}

/// A `- key: value` field; the value may wrap onto further lines.
pub(crate) fn value_of(block: &str, key: &str) -> String {
    static NEXT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\n[ \t]*[-*][ \t]*[0-9A-Za-z_]+[ \t]*:").ok());
    let head = Regex::new(&format!(r"(?m)^[ \t]*[-*][ \t]*(?i-u:{key})[ \t]*:[ \t]*"));
    let (Ok(head), Some(next)) = (head, NEXT.as_ref()) else {
        return String::new();
    };
    let Some(rest) = head.find(block).and_then(|m| block.get(m.end()..)) else {
        return String::new();
    };
    let end = next.find(rest).map_or(rest.len(), |m| m.start());
    let value = js::trim(rest.get(..end).unwrap_or_default());
    // `\s*\n\s*` to one space.
    let mut parts = value.split('\n').peekable();
    let mut out = String::new();
    let mut first = true;
    while let Some(part) = parts.next() {
        let mut part = part;
        if !first {
            part = part.trim_start_matches(js::is_ws);
        }
        if parts.peek().is_some() {
            part = js::trim_end(part);
            if part.is_empty() && !first {
                continue;
            }
        }
        if !first {
            out.push(' ');
        }
        out.push_str(part);
        first = false;
    }
    out
}

/// The title of each finding and what is written under it.
pub(crate) fn blocks(report: &str) -> Vec<(&str, &str)> {
    static TITLE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(&format!(r"(?m)^###{}+", js::WS)).ok());
    let (Some(section), Some(title)) = (section(report), TITLE.as_ref()) else {
        return Vec::new();
    };
    title
        .split(section)
        .skip(1)
        .filter_map(|part| {
            let (name, body) = part.split_once('\n').unwrap_or((part, ""));
            let name = js::trim(name);
            (!name.is_empty()).then_some((name, body))
        })
        .collect()
}

pub fn parse_findings(report: &str) -> Vec<Value> {
    blocks(report)
        .into_iter()
        .map(|(name, body)| {
            json!({
                "title": name,
                "class": value_of(body, "class"),
                "severity": value_of(body, "severity"),
                "claim": value_of(body, "claim"),
                "evidence": value_of(body, "evidence"),
                "suggest": value_of(body, "suggest"),
            })
        })
        .collect()
}

/// The auditor's severity on the backlog's scale.
pub fn backlog_severity(severity: &str) -> &'static str {
    match js::trim(severity).to_lowercase().as_str() {
        "high" => "high",
        "warn" => "med",
        _ => "low",
    }
}

fn audits_dir(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".marvin").join("audits")
}

/// Written only inside the project: a link must not choose the place.
fn persist(cwd: &str, session_id: &str, body: &str) -> Option<PathBuf> {
    if !marvin_base::paths::is_safe_id(session_id) {
        return None;
    }
    let dir = audits_dir(cwd);
    let stamp = js::now_iso().replace([':', '.'], "-");
    let path = dir.join(format!("{session_id}-{stamp}.md"));
    if leaves_project(Path::new(cwd), &path) {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    fsx::write_atomic(&path, body).ok()?;
    Some(path)
}

/// Newest first.
pub fn list_reports(cwd: &str, session_id: Option<&str>) -> Vec<String> {
    let dir = audits_dir(cwd);
    let mut names = fsx::read_dir_names(&dir).unwrap_or_default();
    names.retain(|n| {
        n.ends_with(".md")
            && session_id.is_none_or(|s| s.is_empty() || n.starts_with(&format!("{s}-")))
    });
    names.sort_by(|a, b| js::cmp_utf16(b, a));
    names
        .iter()
        .map(|n| dir.join(n).to_string_lossy().into_owned())
        .collect()
}

/// A plain `.md` file directly in the project's `.marvin/audits/`.
pub fn read_report(cwd: &str, path: &str) -> Option<String> {
    let dir = audits_dir(cwd);
    let name = Path::new(path).file_name()?;
    if dir.join(name).as_os_str() != path || !path.ends_with(".md") {
        return None;
    }
    let path = Path::new(path);
    if leaves_project(Path::new(cwd), path) || !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    fsx::read_text(path).ok()
}

/// What the graph tools of an audit are served by.
pub type GraphServer<'a> = &'a (dyn Fn(&str) -> marvin_claude::McpServer + Send + Sync);

/// One bounded, read-only auditor session.
pub async fn run(
    store: &Store,
    host: &Host<'_>,
    graph: GraphServer<'_>,
    ci: &str,
    request: Request<'_>,
) -> Value {
    let packet = build_packet(store, ci, &request);
    if packet.messages.is_empty() {
        return json!({ "ok": false, "error": "nothing to audit — this session has no recorded messages yet." });
    }
    let picked = request
        .model
        .map(str::to_string)
        .or_else(|| host.role("sessionAuditor"));
    let model = host.provider_id(picked);
    let mut options = host.options(PathBuf::from(request.cwd), model.clone());
    options.tools = Some(tools());
    options.disallowed_tools = disallowed_tools();
    options.strict_mcp_config = true;
    options.allowed_tools = graph_reads();
    options.settings = no_secret_reads();
    options.sdk_mcp_servers = vec![graph(request.cwd)];
    options.system_prompt = marvin_claude::SystemPrompt::Text(texts::get().auditor_prompt.clone());
    options.max_turns = Some(MAX_TURNS);
    let answered = match host.model.ask(render(&packet), options).await {
        Ok(a) => a,
        Err(e) => return json!({ "ok": false, "error": format!("auditor session error: {e}") }),
    };
    if let Some(failed) = failed_subtype(&answered.subtype) {
        return json!({ "ok": false, "error": format!("auditor session failed: {failed}") });
    }
    let said = answered.last_text();
    if js::trim(&said).is_empty() {
        return json!({ "ok": false, "error": "auditor returned no report" });
    }
    let header = format!(
        "# Session audit — {}\n\n_Generated {} · model {} · {} messages, {} tool entries, {} changed files_\n\n\
> Read-only advisory (ADR-0059). Findings are prompts to look, not verdicts, and carry no enforcement authority.\n\n---\n\n",
        request.session_id,
        js::now_iso(),
        model.as_deref().unwrap_or("(default)"),
        packet.messages.len(),
        packet.audit_log.len(),
        packet.changed_files.len()
    );
    let body = format!("{header}{}\n", js::trim(&said));
    let path = persist(request.cwd, request.session_id, &body);
    report(body, path, &said, answered.total_cost_usd)
}

pub(crate) fn failed_subtype(subtype: &Option<String>) -> Option<&str> {
    subtype
        .as_deref()
        .filter(|s| matches!(*s, "error_during_execution" | "error_max_turns"))
}

pub(crate) fn report(body: String, path: Option<PathBuf>, said: &str, usd: Option<f64>) -> Value {
    let findings = parse_findings(said);
    let count = if findings.is_empty() {
        count_findings(said)
    } else {
        findings.len()
    };
    let mut out = json!({ "ok": true, "report": body });
    if let Some(path) = path {
        out["path"] = path.to_string_lossy().into_owned().into();
    }
    out["findingCount"] = count.into();
    out["findings"] = findings.into();
    if let Some(cost) = cost(usd) {
        out["costUsd"] = cost;
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn the_tool_log_tail_is_its_last_entries_oldest_first() {
        let project = tempfile::tempdir().unwrap();
        let folder = project.path().join(".marvin");
        std::fs::create_dir(&folder).unwrap();
        let log: String = (0..150).map(|n| format!("{{\"n\":{n}}}\n\n")).collect();
        std::fs::write(folder.join("auto-audit.jsonl"), log).unwrap();
        let tail = super::audit_tail(project.path());
        assert_eq!(tail.len(), super::AUDIT_ENTRIES);
        assert_eq!((&tail[0]["n"], &tail[119]["n"]), (&30.into(), &149.into()));
    }
}
