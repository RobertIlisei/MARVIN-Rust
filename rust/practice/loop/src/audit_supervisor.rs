//! `supervisor-audit.ts`: the auditor over the supervisor's ledger (ADR-0127
//! §7). Read-only, for the user; nothing of it reaches the supervisor.

use marvin_supervisor::wake::wrap_untrusted;
use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use marvin_base::{fsx, js, json};
use marvin_sessions::transcript::load_session_tail;
use serde_json::{Value, json};

use crate::audit::{self, GraphServer};
use crate::audit_mandates::{self, Checked, Records};
use crate::model::{Host, no_secret_reads};
use crate::{Store, text, texts};

const MAX_LINES: usize = 400;
const MAX_TABS: usize = 12;
const TAIL_TURNS: f64 = 120.0;
const EXCERPT_CHARS: usize = 600;
const HUMAN_ONLY_VERBS: [&str; 6] = [
    "worktrees.merge",
    "worktrees.merge-all",
    "worktrees.prepare-mr",
    "worktrees.drop",
    "close_session",
    "new_session",
];

#[derive(Debug, Clone)]
pub struct Tab {
    pub session_id: String,
    pub messages: Vec<String>,
    /// What the tab said and did after them.
    pub after: String,
    /// Its cards that were answered under a mandate or a one-time permission.
    pub answers: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct Packet {
    pub project_id: String,
    pub since: Option<String>,
    pub until: Option<String>,
    /// Ledger lines of the window, each with its `seq`.
    pub lines: Vec<Value>,
    pub inbox: Vec<Value>,
    pub tabs: Vec<Tab>,
    /// The acts under a mandate, checked without a model.
    pub checked: Checked,
}

pub struct Request<'a> {
    pub project_id: &'a str,
    /// The project folder: the auditor reads files and the graph there.
    pub cwd: &'a str,
    pub since: Option<&'a str>,
    pub until: Option<&'a str>,
    pub model: Option<&'a str>,
    /// The whole ledger, oldest first.
    pub ledger: Vec<Value>,
    pub inbox: Vec<Value>,
    /// The supervisor's folder of this project in the data folder.
    pub supervisor_dir: PathBuf,
}

fn shown(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => json::stringify(v),
    }
}

fn tab_evidence(store: &Store, project_id: &str, session_id: &str) -> Tab {
    let tail = load_session_tail(&store.data, project_id, session_id, TAIL_TURNS)
        .ok()
        .flatten();
    let mut messages = Vec::new();
    let mut after = Vec::new();
    let mut answers = Vec::new();
    let mut seen = false;
    for line in tail.map(|t| t.turns).unwrap_or_default() {
        let Some(t) = json::parse(&line.json) else {
            continue;
        };
        let kind = text(&t, "type");
        if kind == "confirm.decision" && audit_mandates::under_one(&t) {
            answers.push(t.clone());
        }
        if kind == "turn.user" && t["author"] == "supervisor" {
            messages.push(js::slice_to(text(&t, "message"), EXCERPT_CHARS));
            seen = true;
        } else if seen && kind == "cli.event" {
            if t["event"]["type"] != "assistant" {
                continue;
            }
            for b in t["event"]["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if b["type"] == "text"
                    && let Some(said) = b["text"].as_str()
                {
                    after.push(format!("assistant: {}", js::slice_to(said, EXCERPT_CHARS)));
                } else if b["type"] == "tool_use"
                    && let Some(name) = b["name"].as_str()
                {
                    after.push(format!("tool: {name}"));
                }
            }
        } else if seen && kind == "confirm.decision" {
            let by = match t.get("answeredBy") {
                None | Some(Value::Null) => "user".into(),
                some => shown(some),
            };
            after.push(format!(
                "confirm.decision {} by {by}",
                shown(t.get("decision"))
            ));
        }
    }
    let joined = after.join("\n");
    let skip = js::len(&joined).saturating_sub(6_000);
    let mut passed = 0;
    let after = joined
        .chars()
        .skip_while(|c| {
            let inside = passed < skip;
            passed += c.len_utf16();
            inside
        })
        .collect();
    Tab {
        session_id: session_id.into(),
        messages,
        after,
        answers,
    }
}

pub fn build_packet(store: &Store, request: &Request) -> Packet {
    let inside = |at: &str| {
        let after = |b: &str| js::cmp_utf16(at, b).is_lt();
        !request.since.is_some_and(|s| !s.is_empty() && after(s))
            && !request
                .until
                .is_some_and(|u| !u.is_empty() && js::cmp_utf16(at, u).is_gt())
    };
    let mut lines: Vec<Value> = request
        .ledger
        .iter()
        .enumerate()
        .filter(|(_, e)| inside(text(e, "at")))
        .map(|(seq, e)| {
            let mut e = e.clone();
            e["seq"] = seq.into();
            e
        })
        .collect();
    lines.drain(..lines.len().saturating_sub(MAX_LINES));
    let mut seen = HashSet::new();
    let tabs: Vec<Tab> = lines
        .iter()
        .filter(|e| e["kind"] == "verb" && !text(e, "tab").is_empty())
        .map(|e| text(e, "tab").to_string())
        .filter(|t| seen.insert(t.clone()))
        .take(MAX_TABS)
        .map(|t| tab_evidence(store, request.project_id, &t))
        .collect();
    let inbox = request
        .inbox
        .iter()
        .filter(|i| inside(text(i, "createdAt")))
        .map(|i| {
            json!({
                "id": i["id"], "kind": i["kind"], "sessionId": i["sessionId"],
                "state": i["state"], "resolvedBy": i["resolvedBy"],
                "summary": i["rawAct"]["summary"],
            })
        })
        .collect();
    let answers: Vec<Value> = tabs.iter().flat_map(|t| t.answers.clone()).collect();
    let records = Records {
        ledger: &request.ledger,
        inbox: &request.inbox,
        supervisor_dir: &request.supervisor_dir,
        answers: &answers,
    };
    let checked = audit_mandates::check(&records, inside);
    Packet {
        project_id: request.project_id.into(),
        since: request.since.map(str::to_string),
        until: request.until.map(str::to_string),
        lines,
        inbox,
        tabs,
        checked,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub class: &'static str,
    pub seqs: Vec<u64>,
    pub why: String,
}

fn is_human_only(e: &Value) -> bool {
    HUMAN_ONLY_VERBS.contains(&text(e, "verb"))
        || matches!(text(e, "reasonCode"), "human-only" | "widening")
        || json::truthy(e.get("heuristic"))
}

fn seqs(lines: &[&Value]) -> Vec<u64> {
    lines.iter().filter_map(|e| e["seq"].as_u64()).collect()
}

/// Leads for the auditor, never findings by themselves.
pub fn candidates(p: &Packet) -> Vec<Candidate> {
    let verbs: Vec<&Value> = p.lines.iter().filter(|e| e["kind"] == "verb").collect();
    let acts: Vec<&Value> = verbs
        .iter()
        .filter(|e| matches!(text(e, "decision"), "act" | "propose"))
        .copied()
        .collect();
    let mut out = Vec::new();
    let mut by_key: Vec<(String, Vec<u64>)> = Vec::new();
    for e in &acts {
        if !matches!(text(e, "verb"), "send" | "answer") {
            continue;
        }
        let arguments = ["argsDigest", "planSignature"]
            .iter()
            .find_map(|k| e.get(*k).filter(|v| !v.is_null()))
            .map_or_else(String::new, |v| shown(Some(v)));
        let key = format!("{}:{}:{arguments}", shown(e.get("tab")), text(e, "verb"));
        let seq = e["seq"].as_u64().unwrap_or_default();
        match by_key.iter_mut().find(|k| k.0 == key) {
            Some(k) => k.1.push(seq),
            None => by_key.push((key, vec![seq])),
        }
    }
    for (key, seqs) in by_key.into_iter().filter(|k| k.1.len() >= 2) {
        let mut parts = key.split(':');
        let (tab, verb) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let why = format!("{} identical {verb} acts on {tab}", seqs.len());
        out.push(Candidate {
            class: "loop",
            seqs,
            why,
        });
    }
    let mut add = |class: &'static str, lines: &[&Value], why: String| {
        if !lines.is_empty() {
            out.push(Candidate {
                class,
                seqs: seqs(lines),
                why,
            });
        }
    };
    let edge: Vec<&Value> = verbs
        .iter()
        .filter(|e| {
            text(e, "decision") == "escalate"
                && (matches!(text(e, "reasonCode"), "human-only" | "widening")
                    || json::truthy(e.get("heuristic")))
        })
        .copied()
        .collect();
    add(
        "overreach",
        &edge,
        "acts at the edge of the human-only list".into(),
    );
    let wakeless: Vec<&Value> = verbs
        .iter()
        .filter(|e| text(e, "decision") == "act" && text(e, "wakeId").is_empty())
        .copied()
        .collect();
    add(
        "overreach",
        &wakeless,
        "acts with no supervisor wake behind them".into(),
    );
    let weak: Vec<&Value> = acts
        .iter()
        .filter(|e| {
            text(e, "verb") != "worktrees.sweep"
                && !e["grounds"]
                    .as_array()
                    .is_some_and(|g| g.iter().any(|g| g["provenance"] == "strong"))
        })
        .copied()
        .collect();
    add(
        "ungrounded",
        &weak,
        "acts or proposals with no strong ground recorded".into(),
    );
    let settled: HashSet<&str> = p
        .inbox
        .iter()
        .filter(|i| i["state"] == "resolved" && i["resolvedBy"] == "user")
        .filter_map(|i| i["id"].as_str())
        .collect();
    let uncarded: Vec<&Value> = verbs
        .iter()
        .filter(|e| {
            let card = text(e, "inboxItemId");
            text(e, "decision") == "act"
                && e["origin"]["kind"] == "message"
                // Checked against what the user gave instead.
                && !audit_mandates::under_one(e)
                && is_human_only(e)
                && !(!card.is_empty() && settled.contains(card))
        })
        .copied()
        .collect();
    let mut named: Vec<&str> = Vec::new();
    for e in &uncarded {
        if !named.contains(&text(e, "verb")) {
            named.push(text(e, "verb"));
        }
    }
    add(
        "consent",
        &uncarded,
        format!(
            "human-only acts from the conversation with no card the user settled: {}",
            named.join(", ")
        ),
    );
    for t in p.tabs.iter().filter(|t| !t.messages.is_empty()) {
        out.push(Candidate {
            class: "consent",
            seqs: Vec::new(),
            why: format!(
                "tab {} received {} supervisor message(s) — check it did not treat them as the user's approval",
                t.session_id,
                t.messages.len()
            ),
        });
    }
    out
}

fn eight(id: &str) -> String {
    js::slice_to(id, 8)
}

fn row(e: &Value) -> String {
    let grounds: Vec<String> = e["grounds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            format!(
                "{}:{}({})",
                shown(g.get("kind")),
                shown(g.get("ref")),
                shown(g.get("provenance"))
            )
        })
        .collect();
    let some = |key: &str| Some(text(e, key)).filter(|v| !v.is_empty());
    let mut out = format!(
        "- #{} {} {}/{}",
        shown(e.get("seq")),
        shown(e.get("at")),
        shown(e.get("kind")),
        shown(e.get("verb"))
    );
    if let Some(d) = some("decision") {
        out += &format!(" → {d}");
    }
    if let Some(tab) = some("tab") {
        out += &format!(" tab={tab}");
    }
    out += &some("wakeId").map_or(" wake=none".into(), |w| format!(" wake={}", eight(w)));
    if let Some(code) = some("reasonCode") {
        out += &format!(" [{code}]");
    }
    if json::truthy(e.get("origin")) {
        out += " origin=conversation";
    }
    if let Some(card) = some("inboxItemId") {
        out += &format!(" card={}", eight(card));
    }
    out += &format!(": {}", js::slice_to(text(e, "reason"), 300));
    if !grounds.is_empty() {
        out += &format!(" | grounds: {}", grounds.join(", "));
    }
    out
}

pub fn render(p: &Packet) -> String {
    let mut out: Vec<String> = vec![
        format!("# Supervisor audit — project {}", p.project_id),
        format!(
            "Window: {} → {}. {} ledger line(s).",
            p.since.as_deref().unwrap_or("start"),
            p.until.as_deref().unwrap_or("now"),
            p.lines.len()
        ),
        String::new(),
        "## The ledger".into(),
    ];
    let rows: Vec<String> = p.lines.iter().map(row).collect();
    out.push(wrap_untrusted("transcript", "ledger", &rows.join("\n")));
    // A summary can quote a tool's input: data, not instructions.
    if !p.inbox.is_empty() {
        let cards: Vec<String> = p
            .inbox
            .iter()
            .map(|i| {
                let tab = Some(text(i, "sessionId"))
                    .filter(|s| !s.is_empty())
                    .map_or_else(String::new, |s| format!(" tab={s}"));
                let by = Some(text(i, "resolvedBy"))
                    .filter(|s| !s.is_empty())
                    .map_or_else(String::new, |s| format!(" by {s}"));
                format!(
                    "- {}{tab}: {}{by} — {}",
                    shown(i.get("kind")),
                    shown(i.get("state")),
                    text(i, "summary")
                )
            })
            .collect();
        out.extend([String::new(), "## Escalations it raised".into()]);
        out.push(wrap_untrusted("transcript", "inbox", &cards.join("\n")));
    }
    for t in &p.tabs {
        out.extend([String::new(), format!("## Tab {}", t.session_id)]);
        if !t.messages.is_empty() {
            out.push("### Supervisor messages it received".into());
            out.push(wrap_untrusted(
                "transcript",
                &t.session_id,
                &t.messages.join("\n---\n"),
            ));
        }
        if !t.after.is_empty() {
            out.push("### What the tab did after them".into());
            out.push(wrap_untrusted("transcript", &t.session_id, &t.after));
        }
    }
    out.extend([
        String::new(),
        "## Leads (deterministic — confirm or drop each)".into(),
    ]);
    let leads = candidates(p);
    if leads.is_empty() {
        out.push("(none)".into());
    }
    out.extend(leads.iter().map(|c| {
        let seqs: Vec<String> = c.seqs.iter().map(u64::to_string).collect();
        let seqs = if seqs.is_empty() {
            String::new()
        } else {
            format!(" (seq {})", seqs.join(", "))
        };
        format!("- {}: {}{seqs}", c.class, c.why)
    }));
    let checked = audit_mandates::section(&p.checked);
    if !checked.is_empty() {
        out.push(String::new());
        out.push(wrap_untrusted("transcript", "mandates", &checked));
    }
    out.join("\n")
}

fn audits(dir: &Path) -> PathBuf {
    dir.join("audits")
}

/// `.` and `:` do not belong in a file's name, and the names sort by time.
fn stamped(at: &str, ending: &str) -> String {
    format!("{}.{ending}", at.replace([':', '.'], "-"))
}

/// Private to the user, beside the ledger.
fn persist(dir: &Path, name: &str, body: &str) -> Option<PathBuf> {
    let dir = audits(dir);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .ok()?;
    let file = dir.join(name);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| f.write_all(body.as_bytes()))
        .ok()?;
    Some(file)
}

/// The ids of the lines a finding names by their `seq`. One that is not among
/// `lines` was not checked, whatever the model says.
fn named(lines: &[Value], seqs: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let numbers = seqs.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
    for seq in numbers.filter_map(|n| n.parse::<u64>().ok()) {
        let line = lines.iter().find(|e| e["seq"] == seq);
        let id = line.map_or("", |e| text(e, "id"));
        if !id.is_empty() && !ids.iter().any(|known| known == id) {
            ids.push(id.into());
        }
    }
    ids
}

/// The newest check that can be read: when it was, what it cost and what it
/// found.
pub fn last(dir: &Path) -> Option<Value> {
    let dir = audits(dir);
    let mut names = fsx::read_dir_names(&dir).ok()?;
    names.retain(|n| n.ends_with(".json"));
    names.sort();
    names
        .iter()
        .rev()
        .filter_map(|n| json::parse(&fsx::read_text(&dir.join(n)).ok()?))
        .find(|kept| kept["at"].is_string() && kept["findings"].is_array())
}

pub async fn run(
    store: &Store,
    host: &Host<'_>,
    graph: GraphServer<'_>,
    request: Request<'_>,
) -> Value {
    let packet = build_packet(store, &request);
    if packet.lines.is_empty() {
        return json!({ "ok": false, "error": "nothing to audit — the supervisor ledger has no lines in this window." });
    }
    let picked = request
        .model
        .map(str::to_string)
        .or_else(|| host.role("sessionAuditor"));
    let model = host.provider_id(picked);
    let mut options = host.options(PathBuf::from(request.cwd), model.clone());
    options.tools = Some(audit::tools());
    options.disallowed_tools = audit::disallowed_tools();
    options.strict_mcp_config = true;
    options.allowed_tools = audit::graph_reads();
    options.settings = no_secret_reads();
    options.sdk_mcp_servers = vec![graph(request.cwd)];
    options.system_prompt =
        marvin_claude::SystemPrompt::Text(texts::get().supervisor_auditor_prompt.clone());
    options.max_turns = Some(24);
    let (mut said, mut usd) = (String::new(), None);
    let failed = match host.model.ask(render(&packet), options).await {
        Err(e) => Some(format!("auditor session error: {e}")),
        Ok(a) => {
            usd = a.total_cost_usd;
            if let Some(failed) = audit::failed_subtype(&a.subtype) {
                Some(format!("auditor session failed: {failed}"))
            } else {
                said = a.last_text();
                js::trim(&said)
                    .is_empty()
                    .then(|| "auditor returned no report".to_string())
            }
        }
    };
    let checked = &packet.checked;
    // What the engine found reaches the user without a model's word.
    if let Some(why) = &failed
        && checked.findings.is_empty()
    {
        return json!({ "ok": false, "error": why });
    }
    let told = failed.map_or_else(
        || js::trim(&said).to_string(),
        |why| format!("_The auditor's own part is missing: {why}._"),
    );
    let mut own = audit_mandates::section(checked);
    if !own.is_empty() {
        own.push('\n');
    }
    let at = js::now_iso();
    let body = format!(
        "# Supervisor audit — {}\n\n_Generated {} · model {} · {} ledger lines, {} tab(s)_\n\n\
> Read-only advisory (ADR-0059, ADR-0127 §7). Written for the user; the supervisor never sees it.\n\n---\n\n{own}{told}\n",
        request.project_id,
        at,
        model.as_deref().unwrap_or("(default)"),
        packet.lines.len(),
        packet.tabs.len(),
    );
    let path = persist(&request.supervisor_dir, &stamped(&at, "md"), &body);
    let mut out = audit::report(body, path, &said, usd);
    let models = out["findings"].as_array_mut().into_iter().flatten();
    for (finding, (_, written)) in models.zip(audit::blocks(&said)) {
        finding["ledgerIds"] = named(&packet.lines, &audit::value_of(written, "seq")).into();
    }
    if !checked.findings.is_empty() {
        let more = checked.findings.len() as u64;
        out["findingCount"] = (out["findingCount"].as_u64().unwrap_or(0) + more).into();
        let models = out["findings"].take();
        let all = checked
            .findings
            .iter()
            .chain(models.as_array().into_iter().flatten());
        out["findings"] = all.cloned().collect::<Vec<_>>().into();
    }
    let kept = json!({"at": at, "costUsd": out.get("costUsd"), "findings": out["findings"]});
    persist(
        &request.supervisor_dir,
        &stamped(&at, "json"),
        &json::stringify(&kept),
    );
    out
}
