//! `practice-extractors.ts`: deterministic functions from one transcript to
//! occurrences of a fingerprint. No model, no file but the transcript.
//!
//! The transcript is read line by line, and of each tool call only the fields
//! an extractor reads are kept, so memory follows the conversation and not the
//! file.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read as _};
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{js, json};
use marvin_graph::areas::Areas;
use marvin_practice::{PLAN_SHAPE_MIN_STEPS, PlanShape, Shape, classify_plan, plan_steps_of};
use marvin_sessions::ending::{Ending, classify_turn_ending, has_scope_met};
use marvin_sessions::secrets::scrub_lone_surrogates;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{corrections, texts};

/// A longer line is skipped and named: no record of a session is this long.
pub const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Position within the turn, shared with text blocks.
    pub seq: u64,
    pub name: String,
    pub input: Value,
    pub parent: bool,
    /// The first 400 units of the tool result.
    pub result: Option<String>,
    pub is_error: bool,
    /// The rule of MARVIN's that refused the call, read from the whole result.
    pub refusal: Option<marvin_hooks::Refusal>,
}

#[derive(Debug, Clone, Default)]
pub struct Turn {
    pub index: usize,
    pub turn_id: Option<String>,
    pub message: String,
    /// Wakeups, queued replays, supervisor notes.
    pub machine: bool,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub tools: Vec<Call>,
    pub text_blocks: Vec<(u64, String)>,
    pub last_text: String,
    pub error: Option<String>,
    pub cache_creation_tokens: f64,
    pub cost_usd: f64,
    /// Messages merged into the turn while it ran.
    pub injected: Vec<String>,
    /// Those of its messages that the user typed: not a machine's, a program's
    /// or the supervisor's.
    pub typed: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub id: String,
    pub cwd: Option<String>,
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Occurrence {
    pub fingerprint: String,
    pub turn_id: Option<String>,
    pub at: String,
    pub cost: f64,
    pub detail: String,
}

impl Occurrence {
    pub fn to_json(&self, session_id: &str) -> Value {
        json!({
            "fingerprint": self.fingerprint, "sessionId": session_id, "turnId": self.turn_id,
            "at": self.at, "cost": crate::num(self.cost), "detail": self.detail,
        })
    }
}

fn re(pattern: &str) -> Regex {
    // INFALLIBLE: constant patterns, each compiled by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re(&$source));
    };
}

pattern!(
    HEREDOC,
    format!(
        r#"<<-?{}*(?:'([^']+)'|"([^"]+)"|([A-Za-z_][0-9A-Za-z_]*))"#,
        js::WS
    )
);
pattern!(ASSIGNMENT, r"^[A-Za-z_][0-9A-Za-z_]*=");
pattern!(
    FILE_NAME,
    r"\.[A-Za-z]{1,5}$|^(Dockerfile|\.gitlab-ci\.ya?ml|sudoers)$|/(Dockerfile|sudoers)$"
);
pattern!(HANDOFF, r"(^|__)(schedule_wakeup|run_background_job)$");
pattern!(
    BARE_CONTINUE,
    format!(
        r"^{ws}*(continue|proceed|go on|resume|carry on|keep going|go ahead|next)(?-u:\b)(?:{ws}|[.!,])*$",
        ws = js::WS
    )
);
pattern!(SUPERVISOR, r"^Supervisor|^\[supervisor\]|^\[queued ");
pattern!(
    TRANSIENT,
    format!(
        "^stopped\\.?$|aborted by user|stream idle|econnreset|socket hang up|timeout|rate{}?limit|overloaded|529|502|503|turn interrupted (by a marvin restart|— the marvin process was stopped)",
        js::DOT
    )
);
pattern!(DIGITS, r"[0-9]+");
pattern!(
    SKILL_DIR,
    format!(
        r"(^|/|{ws})\.(claude|marvin)/skills/([A-Za-z0-9._-]+)(?:/|{ws}|$)",
        ws = js::WS
    )
);
pattern!(
    READ_SHAPED,
    format!(
        r"^{ws}*(cat|sed{ws}+-n|head|tail|awk|less|bat)(?-u:\b)",
        ws = js::WS
    )
);
pattern!(
    MARKED,
    r"\[(important|critical|high)\]|🔴|(?-u:\b)[1-9][0-9]* important(?-u:\b)"
);
pattern!(COUNTED, r"(?-u:\b)[1-9][0-9]* (critical|high)(?-u:\b)");
pattern!(CVES, format!(r"^{}+cves?(?-u:\b)", js::WS));
pattern!(
    CLEAN,
    r"(?-u:\b)0 important(?-u:\b)|(?-u:\b)no (?:blocking )?findings(?-u:\b)|(?-u:\b)clean, no(?-u:\b)|(?-u:\b)0 (?:critical|high)(?-u:\b)"
);
pattern!(
    SKILL_BODY,
    format!(r"^{}*Base directory for this skill:", js::WS)
);
pattern!(
    ITEMS_SECTION,
    r"(?m)^#{1,4}[ \t]*(?i-u:(?:backlog[ \t]+)?items?\b)[^\n]*\n((?:[ \t]*(?:[0-9]+[.)]|[-*])[ \t]+[^\n]*(?:\n|$))+)"
);
pattern!(
    BATCH_STEP,
    format!(
        r"(?-u:\b)(?:each|every|per){ws}+items?(?-u:\b)|(?-u:\b)items?{ws}+[0-9]+(?-u:\b)|(?-u:\b)items{ws}+in{ws}+order(?-u:\b)",
        ws = js::WS
    )
);

pattern!(
    MACHINE,
    r"^\[(scheduled wakeup|queued |[0-9]+ messages queued|Message from the MARVIN supervisor)"
);

/// The fields of a call's input that an extractor reads.
const KEPT: [&str; 6] = ["command", "file_path", "skill", "todos", "path", "pattern"];

fn kept_input(input: Option<&Value>) -> Value {
    let mut out = Map::new();
    if let Some(Value::Object(all)) = input {
        for (key, value) in all {
            if KEPT.contains(&key.as_str()) {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(out)
}

fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => {
            let texts: Vec<&str> = blocks
                .iter()
                .map(|x| x.get("text").and_then(Value::as_str).unwrap_or_default())
                .collect();
            texts.join("\n")
        }
        _ => String::new(),
    }
}

fn string_of(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_string)
}

/// Builds a session from transcript lines. A line that is no JSON is skipped,
/// a turn with no completion record is closed by the next `turn.user`.
#[derive(Default)]
pub struct Parser {
    turns: Vec<Turn>,
    cwd: Option<String>,
    /// Call id to (turn, call).
    calls: HashMap<String, (usize, usize)>,
    seq: u64,
    /// Turns whose `turn.user` line had no `turn.started` of its own.
    no_start: HashSet<usize>,
    /// Lines that were no record.
    pub damaged: usize,
}

impl Parser {
    pub fn line(&mut self, line: &str) {
        let line = js::trim(line);
        if line.is_empty() {
            return;
        }
        let Some(record) = json::parse(&scrub_lone_surrogates(line)).filter(Value::is_object)
        else {
            self.damaged += 1;
            return;
        };
        let kind = crate::text(&record, "type");
        let at = crate::text(&record, "at");
        if kind == "turn.user" {
            let message = crate::text(&record, "message").to_string();
            self.seq = 0;
            self.no_start.insert(self.turns.len());
            let machine = MACHINE.is_match(&message);
            let theirs = !matches!(crate::text(&record, "author"), "" | "user");
            let typed = !machine && !theirs && !SUPERVISOR.is_match(&message);
            self.turns.push(Turn {
                machine,
                typed: typed.then(|| message.clone()).into_iter().collect(),
                message,
                started_at: at.to_string(),
                ..Turn::default()
            });
            return;
        }
        let Some(index) = self.turns.len().checked_sub(1) else {
            return;
        };
        let Some(cur) = self.turns.last_mut() else {
            return;
        };
        match kind {
            "turn.started" => {
                self.no_start.remove(&index);
                if let Some(id) = string_of(record.get("turnId")) {
                    cur.turn_id = Some(id);
                }
            }
            "turn.completed" => {
                cur.ended_at = Some(at.to_string());
                cur.cache_creation_tokens = record
                    .pointer("/tokenUsage/cache_creation_input_tokens")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                cur.cost_usd = record.get("costUsd").and_then(Value::as_f64).unwrap_or(0.0);
            }
            "turn.error" => {
                cur.ended_at = Some(at.to_string());
                cur.error = Some(string_of(record.get("error")).unwrap_or_else(|| "error".into()));
            }
            "cli.event" => {
                if let Some(event) = record.get("event") {
                    self.event(index, event);
                }
            }
            _ => {}
        }
    }

    fn event(&mut self, index: usize, event: &Value) {
        let kind = crate::text(event, "type");
        let subtype = crate::text(event, "subtype");
        if kind == "system" && subtype == "init" && self.cwd.is_none() {
            self.cwd = string_of(event.get("cwd"));
        }
        let content = event
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let Some(cur) = self.turns.get_mut(index) else {
            return;
        };
        if kind == "assistant" {
            for block in content {
                match crate::text(block, "type") {
                    "tool_use" => {
                        self.seq += 1;
                        if let Some(id) = block.get("id").and_then(Value::as_str) {
                            self.calls.insert(id.to_string(), (index, cur.tools.len()));
                        }
                        cur.tools.push(Call {
                            seq: self.seq,
                            name: crate::text(block, "name").to_string(),
                            input: kept_input(block.get("input")),
                            parent: event
                                .get("parent_tool_use_id")
                                .is_some_and(Value::is_string),
                            result: None,
                            is_error: false,
                            refusal: None,
                        });
                    }
                    "text" => {
                        let Some(text) = block.get("text").and_then(Value::as_str) else {
                            continue;
                        };
                        if js::trim(text).is_empty() {
                            continue;
                        }
                        self.seq += 1;
                        cur.text_blocks.push((self.seq, text.to_string()));
                        cur.last_text = text.to_string();
                    }
                    _ => {}
                }
            }
        } else if kind == "system" && subtype == "marvin.graph.preorient" {
            // The runtime ran the turn's first graph call itself.
            self.seq += 1;
            cur.tools.push(Call {
                seq: self.seq,
                name: "mcp__marvin-graph__graph_search".into(),
                input: json!({}),
                parent: false,
                result: None,
                is_error: false,
                refusal: None,
            });
        } else if kind == "user" {
            for block in content {
                if crate::text(block, "type") != "tool_result" {
                    continue;
                }
                let Some(&(turn, call)) = block
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .and_then(|id| self.calls.get(id))
                else {
                    continue;
                };
                if let Some(call) = self.turns.get_mut(turn).and_then(|t| t.tools.get_mut(call)) {
                    let result = result_text(block.get("content"));
                    call.is_error = block.get("is_error") == Some(&Value::Bool(true));
                    call.refusal = call
                        .is_error
                        .then(|| marvin_hooks::refusal_of(&result))
                        .flatten();
                    call.result = Some(js::slice_to(&result, 400));
                }
            }
        }
    }

    pub fn finish(self, session_id: &str) -> Session {
        Session {
            id: session_id.to_string(),
            cwd: self.cwd,
            turns: merge_injected(self.turns, &self.no_start),
        }
    }
}

/// A message that reaches a tab while its turn still runs is a `turn.user` line
/// with no `turn.started`: the same turn goes on.
fn merge_injected(turns: Vec<Turn>, no_start: &HashSet<usize>) -> Vec<Turn> {
    let mut out: Vec<Turn> = Vec::new();
    for (at, mut t) in turns.into_iter().enumerate() {
        let open = no_start.contains(&at) && out.last().is_some_and(|p| p.ended_at.is_none());
        let Some(prev) = out.last_mut().filter(|_| open) else {
            out.push(t);
            continue;
        };
        let offset = prev
            .tools
            .iter()
            .map(|c| c.seq)
            .chain(prev.text_blocks.iter().map(|b| b.0))
            .max()
            .unwrap_or(0);
        for c in &mut t.tools {
            c.seq += offset;
        }
        for b in &mut t.text_blocks {
            b.0 += offset;
        }
        prev.tools.append(&mut t.tools);
        prev.text_blocks.append(&mut t.text_blocks);
        if !t.last_text.is_empty() {
            prev.last_text = t.last_text;
        }
        prev.ended_at = t.ended_at;
        prev.error = t.error;
        prev.cache_creation_tokens = t.cache_creation_tokens;
        prev.cost_usd = t.cost_usd;
        prev.injected.push(t.message);
        prev.injected.append(&mut t.injected);
        prev.typed.append(&mut t.typed);
    }
    for (index, t) in out.iter_mut().enumerate() {
        t.index = index;
    }
    out
}

pub fn parse_session(session_id: &str, raw: &str) -> Session {
    let mut parser = Parser::default();
    for line in raw.split('\n') {
        parser.line(line);
    }
    parser.finish(session_id)
}

/// Reads a transcript file a line at a time. The second value says what of it
/// was left out.
pub fn read_session(session_id: &str, path: &Path) -> io::Result<(Session, Option<String>)> {
    let read = read_session_while(session_id, path, &|| true)?;
    read.ok_or_else(|| io::Error::other("stopped"))
}

/// The same, given up when `go_on` says no.
pub(crate) fn read_session_while(
    session_id: &str,
    path: &Path,
    go_on: &dyn Fn() -> bool,
) -> io::Result<Option<(Session, Option<String>)>> {
    let mut parser = Parser::default();
    let mut reader = BufReader::with_capacity(1 << 20, File::open(path)?);
    let mut line = Vec::new();
    let mut long = 0;
    loop {
        line.clear();
        let cap = MAX_LINE_BYTES as u64 + 1;
        if (&mut reader).take(cap).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.len() > MAX_LINE_BYTES && line.last() != Some(&b'\n') {
            long += 1;
            reader.skip_until(b'\n')?;
            continue;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        parser.line(&String::from_utf8_lossy(&line));
        if !go_on() {
            return Ok(None);
        }
    }
    let mut left_out = Vec::new();
    if parser.damaged > 0 {
        left_out.push(format!("{} damaged lines", parser.damaged));
    }
    if long > 0 {
        left_out.push(format!("{long} lines over {MAX_LINE_BYTES} bytes"));
    }
    let note = (!left_out.is_empty()).then(|| left_out.join(", "));
    Ok(Some((parser.finish(session_id), note)))
}

/// The words of a command line, grouped into simple commands: heredoc bodies
/// dropped, quotes honoured, `&&` `||` `;` `|` and newlines ending a command.
fn simple_commands(cmd: &str) -> Vec<Vec<String>> {
    let mut lines: Vec<&str> = Vec::new();
    let mut skip_until: Option<String> = None;
    for line in cmd.split('\n') {
        if let Some(end) = &skip_until {
            if js::trim(line) == end {
                skip_until = None;
            }
            continue;
        }
        lines.push(line);
        if let Some(m) = HEREDOC.captures(line) {
            skip_until = m.iter().skip(1).flatten().next().map(|g| g.as_str().into());
        }
    }
    let text: Vec<char> = lines.join("\n").chars().collect();
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut has = false;
    let mut i = 0;
    let at = |i: usize| text.get(i).copied();
    while let Some(c) = at(i) {
        match c {
            '\'' => {
                i += 1;
                while let Some(d) = at(i).filter(|&d| d != '\'') {
                    word.push(d);
                    i += 1;
                }
                has = true;
            }
            '"' => {
                i += 1;
                while let Some(mut d) = at(i).filter(|&d| d != '"') {
                    if d == '\\'
                        && let Some(next) = at(i + 1)
                    {
                        d = next;
                        i += 1;
                    }
                    word.push(d);
                    i += 1;
                }
                has = true;
            }
            '\\' if at(i + 1).is_some() => {
                i += 1;
                word.extend(at(i));
                has = true;
            }
            '&' | '|' | ';' | '\n' | ' ' | '\t' => {
                if has {
                    words.push(std::mem::take(&mut word));
                    has = false;
                }
                if !matches!(c, ' ' | '\t') && !words.is_empty() {
                    out.push(std::mem::take(&mut words));
                }
            }
            _ => {
                word.push(c);
                has = true;
            }
        }
        i += 1;
    }
    if has {
        words.push(word);
    }
    if !words.is_empty() {
        out.push(words);
    }
    out
}

/// `git [-C dir] [-c k=v] <sub> args…`.
fn git_sub(words: &[String]) -> Option<(&str, &[String])> {
    let mut i = words.iter().take_while(|w| ASSIGNMENT.is_match(w)).count();
    if words.get(i)? != "git" {
        return None;
    }
    i += 1;
    while let Some(w) = words.get(i).filter(|w| w.starts_with('-')) {
        i += if w == "-C" || w == "-c" { 2 } else { 1 };
    }
    let sub = words.get(i)?;
    Some((sub, words.get(i + 1..).unwrap_or_default()))
}

/// A real `git commit`: not `git commit-tree`, not the word in a grep.
pub fn is_commit_command(cmd: &str) -> bool {
    simple_commands(cmd)
        .iter()
        .any(|w| git_sub(w).is_some_and(|(sub, _)| sub == "commit"))
}

/// The paths the command's own `git add` and `git commit` name.
pub fn commit_command_paths(cmd: &str) -> Vec<String> {
    const WITH_VALUE: [&str; 10] = [
        "-m",
        "-F",
        "-C",
        "-c",
        "--message",
        "--file",
        "--author",
        "--date",
        "--trailer",
        "--reuse-message",
    ];
    let mut paths = Vec::new();
    for words in simple_commands(cmd) {
        let Some((sub, args)) = git_sub(&words) else {
            continue;
        };
        if sub != "add" && sub != "commit" {
            continue;
        }
        let mut args = args.iter();
        while let Some(a) = args.next() {
            if WITH_VALUE.contains(&a.as_str()) {
                args.next();
                continue;
            }
            if a.starts_with('-') || a == "." || a.chars().any(js::is_ws) || !FILE_NAME.is_match(a)
            {
                continue;
            }
            if a.starts_with("/tmp/") || a.starts_with("/private/") || a.starts_with('~') {
                continue;
            }
            paths.push(a.clone());
        }
    }
    paths
}

/// What the next commit takes, as far as the calls name it: a transcript has
/// no diff.
#[derive(Debug, Default)]
pub(crate) struct Staged {
    /// Named by `git add` since the last commit.
    named: Vec<String>,
    /// Edited since they were last committed.
    edited: Vec<String>,
    /// Everything was staged by an earlier call.
    all: bool,
}

impl Staged {
    pub fn edit(&mut self, path: &str, cwd: Option<&str>) {
        let path = cwd
            .and_then(|cwd| path.strip_prefix(cwd))
            .map_or(path, |rest| rest.trim_start_matches('/'));
        if !path.is_empty() && !self.edited.iter().any(|e| e == path) {
            self.edited.push(path.to_string());
        }
    }

    /// The files named by the command and by the calls before it.
    fn after(&self, command: &str) -> (Vec<String>, bool) {
        let mut files = self.named.clone();
        let mut all = self.all;
        let add = |files: &mut Vec<String>, f: String| {
            if !files.contains(&f) {
                files.push(f);
            }
        };
        for path in commit_command_paths(command) {
            add(&mut files, path);
        }
        for words in simple_commands(command) {
            let Some((sub, args)) = git_sub(&words) else {
                continue;
            };
            for a in args {
                let short = a.strip_prefix('-').filter(|s| !s.starts_with('-'));
                match sub {
                    "add" if matches!(a.as_str(), "-A" | "--all" | "-u" | "--update" | ".") => {
                        all = true;
                    }
                    "add" if !a.starts_with('-') => {
                        let dir = format!("{}/", a.trim_end_matches('/'));
                        for e in self.edited.iter().filter(|e| e.starts_with(&dir)) {
                            add(&mut files, e.clone());
                        }
                    }
                    "commit" if a == "--all" => all = true,
                    // `-am`: the letters before one that takes a value.
                    "commit"
                        if short.is_some_and(|s| {
                            s.chars()
                                .take_while(|c| !"mFCct".contains(*c))
                                .any(|c| c == 'a')
                        }) =>
                    {
                        all = true;
                    }
                    _ => {}
                }
            }
        }
        if all {
            for e in &self.edited {
                add(&mut files, e.clone());
            }
        }
        (files, all)
    }

    /// What a commit command would take; `None` when it makes no commit.
    pub fn taken(&self, command: &str) -> Option<Vec<String>> {
        is_commit_command(command).then(|| self.after(command).0)
    }

    /// A command that ran. One that failed on its own may still have staged.
    pub fn ran(&mut self, command: &str, failed: bool) {
        let (files, all) = self.after(command);
        if failed || !is_commit_command(command) {
            (self.named, self.all) = (files, all);
            return;
        }
        let is_in = |e: &String| {
            files
                .iter()
                .any(|f| e == f || e.ends_with(&format!("/{}", f.trim_start_matches("./"))))
        };
        self.edited.retain(|e| !is_in(e));
        self.named.clear();
        self.all = false;
    }
}

pattern!(REVIEW_SKILL, r"(^|:)(pr-review|security-audit)$");

fn hook_deny_rules() -> &'static [(&'static str, Regex)] {
    static RULES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
        let dot = js::DOT;
        vec![
            ("graphify-first", re("graphify-first")),
            ("graph-drift", re("graph-drift|drift deny")),
            ("advisor-on-adr-trigger", re("advisor-on-ADR-trigger")),
            ("advisor-verdict", re("(?i-u)advisor (rejected|verdict)")),
            ("ship-review", re("ship-review gate")),
            (
                "subagent-read-only",
                re(&format!(
                    "(?i-u:subagent){dot}*(?i-u:read-only)|(?i-u:read-only){dot}*(?i-u:subagent)"
                )),
            ),
        ]
    });
    &RULES
}

pub(crate) fn own(turn: &Turn) -> impl Iterator<Item = &Call> + Clone {
    turn.tools.iter().filter(|c| !c.parent)
}

fn result(call: &Call) -> &str {
    call.result.as_deref().unwrap_or_default()
}

/// The gate that refused the call, by the words it refuses with now or by an
/// older wording a transcript may still hold.
fn refused_by(call: &Call) -> Option<&'static str> {
    if !call.is_error {
        return None;
    }
    if let Some(refusal) = call.refusal {
        return refusal.gate;
    }
    let rule = hook_deny_rules()
        .iter()
        .find(|(_, r)| r.is_match(result(call)));
    rule.map(|(name, _)| *name)
}

/// One of MARVIN's own gates refused the call: it never ran.
fn is_gate_deny(call: &Call) -> bool {
    call.refusal.is_some() || refused_by(call).is_some()
}

pub(crate) fn str_input<'a>(call: &'a Call, key: &str) -> &'a str {
    crate::text(&call.input, key)
}

/// The turn's last calls armed a wakeup or started a background job.
fn ends_in_handoff(turn: &Turn) -> bool {
    let calls: Vec<&Call> = own(turn).collect();
    calls
        .iter()
        .rev()
        .take(3)
        .any(|c| HANDOFF.is_match(&c.name) && !c.is_error)
}

const JOB_WAKEUP: &str = "[scheduled wakeup — background job";

fn woken_by_its_job(s: &Session, turn: &Turn) -> bool {
    s.turns
        .get(turn.index + 1)
        .is_some_and(|next| next.message.starts_with(JOB_WAKEUP))
}

pub(crate) fn is_source_read(call: &Call, cwd: Option<&str>) -> bool {
    if call.parent || is_gate_deny(call) {
        return false;
    }
    match call.name.as_str() {
        "Read" => {
            let path = str_input(call, "file_path");
            marvin_hooks::is_source_file(path)
                && cwd.is_none_or(|cwd| marvin_hooks::is_inside_cwd(cwd, path))
        }
        "Bash" => cwd.is_some_and(|cwd| {
            marvin_hooks::bash_search_target(&call.input, cwd).is_some()
                || !marvin_hooks::classify_bash_source_access(str_input(call, "command"), cwd, cwd)
                    .is_empty()
        }),
        _ => false,
    }
}

fn seconds_between(a: &str, b: &str) -> f64 {
    match (js::date_parse(a), js::date_parse(b)) {
        (Some(x), Some(y)) => ((y - x) as f64 / 1000.0).max(0.0),
        _ => 0.0,
    }
}

/// `toFixed(2)`: a tie that is exact in binary rounds up.
pub(crate) fn fixed2(x: f64) -> String {
    let scaled = x * 100.0;
    if x.abs() < 1e12 && scaled.fract() == 0.5 && (x * 8.0).fract() == 0.0 {
        return format!("{:.2}", scaled.ceil() / 100.0);
    }
    format!("{x:.2}")
}

fn occurrence(
    fingerprint: impl Into<String>,
    turn: &Turn,
    at: &str,
    cost: f64,
    detail: String,
) -> Occurrence {
    Occurrence {
        fingerprint: fingerprint.into(),
        turn_id: turn.turn_id.clone(),
        at: at.to_string(),
        cost,
        detail,
    }
}

fn ended_or_started(turn: &Turn) -> &str {
    turn.ended_at.as_deref().unwrap_or(&turn.started_at)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Boundary commits, split by whether a review skill ran earlier in the session.
fn ship_commits(s: &Session, out: &mut Vec<Occurrence>) {
    let mut reviewed = false;
    let mut staged = Staged::default();
    // The gate knows the diff: what it sent back and a review followed was a
    // commit to review, whatever the command names.
    let (mut sent_back, mut answered) = (false, false);
    for turn in &s.turns {
        let mut gate_denies = 0;
        for call in own(turn) {
            if call.name == "Skill" {
                if !call.is_error && REVIEW_SKILL.is_match(str_input(call, "skill")) {
                    reviewed = true;
                    answered = sent_back;
                    gate_denies = 0;
                }
                continue;
            }
            if matches!(call.name.as_str(), "Edit" | "Write") && !call.is_error {
                staged.edit(str_input(call, "file_path"), s.cwd.as_deref());
                continue;
            }
            let command = str_input(call, "command");
            if call.name != "Bash" {
                continue;
            }
            if is_gate_deny(call) {
                if refused_by(call) == Some("ship-review") {
                    // One that stops every time lets no commit through: what
                    // passes after it is another commit.
                    gate_denies += i32::from(!call.refusal.is_some_and(|r| r.always));
                    (sent_back, answered) = (true, false);
                }
                continue;
            }
            let taken = staged.taken(command).filter(|_| !call.is_error);
            staged.ran(command, call.is_error);
            let Some(files) = taken else {
                continue;
            };
            let after_gate = answered;
            (sent_back, answered) = (false, false);
            // A rule that gives way lets a commit through after two refusals.
            if gate_denies >= 2 {
                out.push(occurrence(
                    "ship.unreviewed",
                    turn,
                    &turn.started_at,
                    1.0,
                    format!(
                        "commit allowed after {gate_denies} ship-review refusals with no review skill run in between"
                    ),
                ));
                gate_denies = 0;
                continue;
            }
            let boundary: Vec<String> = files
                .into_iter()
                .filter(|p| marvin_hooks::matching_boundary(p).is_some())
                .take(3)
                .collect();
            let files = boundary.join(", ");
            let (kind, detail) = match (boundary.is_empty(), reviewed) {
                (true, _) if after_gate => (
                    "ship.reviewed",
                    "commit after the review gate asked for a review and one ran".to_string(),
                ),
                (true, _) => continue,
                (false, true) => (
                    "ship.reviewed",
                    format!("commit touching {files} after a review skill ran"),
                ),
                (false, false) => (
                    "ship.unreviewed",
                    format!(
                        "commit touching {files} with no pr-review / security-audit this session"
                    ),
                ),
            };
            out.push(occurrence(kind, turn, &turn.started_at, 1.0, detail));
        }
    }
}

/// Standing instructions the user typed (ADR-0156 rule 6).
fn user_corrections(s: &Session, out: &mut Vec<Occurrence>) {
    const PER_SESSION: usize = 20;
    let said = s.turns.iter().flat_map(|turn| {
        turn.typed
            .iter()
            .flat_map(|m| corrections::corrections(m))
            .map(move |found| (turn, found))
    });
    out.extend(said.take(PER_SESSION).map(|(turn, (name, words))| {
        occurrence(
            format!("user.correction:{name}"),
            turn,
            &turn.started_at,
            1.0,
            words,
        )
    }));
}

fn graph_first_turns(s: &Session, out: &mut Vec<Occurrence>) {
    for turn in s.turns.iter().filter(|t| !t.machine) {
        let (mut before, mut total, mut graph_seen) = (0, 0, false);
        for call in own(turn) {
            if marvin_practice::asks_the_graph(&call.name) {
                graph_seen = true;
            }
            if is_source_read(call, s.cwd.as_deref()) {
                total += 1;
                if !graph_seen {
                    before += 1;
                }
            }
        }
        if total < 5 {
            continue;
        }
        let (kind, cost, detail) = if before >= 5 {
            let detail = if graph_seen {
                format!("{before} source reads before the first graph call")
            } else {
                format!("{before} source reads and no graph call at all")
            };
            ("graph.first.skipped", f64::from(before), detail)
        } else {
            (
                "graph.first.followed",
                1.0,
                format!("graph consulted before {total} source reads"),
            )
        };
        out.push(occurrence(kind, turn, &turn.started_at, cost, detail));
    }
}

fn turn_endings(s: &Session, out: &mut Vec<Occurrence>) {
    for pair in s.turns.windows(2) {
        let [turn, next] = pair else { continue };
        if turn.machine || next.machine || turn.error.as_deref().is_some_and(|e| !e.is_empty()) {
            continue;
        }
        let ending = if ends_in_handoff(turn) {
            Ending::Background
        } else {
            classify_turn_ending(&turn.last_text)
        };
        match ending {
            Ending::Stopped if BARE_CONTINUE.is_match(&next.message.to_ascii_lowercase()) => {
                let waited = turn
                    .ended_at
                    .as_deref()
                    .map_or(0.0, |end| seconds_between(end, &next.started_at));
                let reply = js::slice_to(js::trim(&next.message), 20);
                out.push(occurrence(
                    "turn.stalled",
                    turn,
                    ended_or_started(turn),
                    waited,
                    format!(
                        "ended without a question; user replied \"{reply}\" after {}s",
                        js::number_to_string(crate::round(waited))
                    ),
                ));
            }
            Ending::ScopeMet | Ending::ScopeNotMet | Ending::Asked | Ending::BlockedOnHuman => {
                out.push(occurrence(
                    "turn.continued",
                    turn,
                    ended_or_started(turn),
                    1.0,
                    format!("turn ended on a {} boundary", ending.as_str()),
                ));
            }
            _ => {}
        }
    }
}

/// Work that MARVIN's own wakeups finish is handed over in a machine turn: that
/// closes what was done since the last hand-over, and is never one that is
/// missing.
fn scope_met_turns(s: &Session, out: &mut Vec<Occurrence>) {
    let (mut open_edits, mut open_calls) = (0, 0);
    for turn in &s.turns {
        let (mut calls, mut edits) = (own(turn).count(), edits(turn));
        open_calls += calls;
        open_edits += edits;
        if turn.error.as_deref().is_some_and(|e| !e.is_empty()) {
            continue;
        }
        let Some(ended_at) = &turn.ended_at else {
            continue;
        };
        if turn.machine {
            (calls, edits) = (open_calls, open_edits);
        }
        if edits < 1 || calls < 10 {
            continue;
        }
        let ending = if ends_in_handoff(turn) || woken_by_its_job(s, turn) {
            Ending::Background
        } else {
            classify_turn_ending(&turn.last_text)
        };
        let (kind, handed) = match ending {
            Ending::Background | Ending::BlockedOnHuman | Ending::Asked | Ending::ScopeNotMet => {
                continue;
            }
            Ending::ScopeMet => {
                (open_edits, open_calls) = (0, 0);
                ("scope.met.present", "handed off with scope-met")
            }
            _ if turn.machine => continue,
            _ => ("scope.met.missing", "no scope-met handoff"),
        };
        out.push(occurrence(
            kind,
            turn,
            ended_at,
            1.0,
            format!("{edits} edits, {calls} tool calls, {handed}"),
        ));
    }
}

fn edits(turn: &Turn) -> usize {
    own(turn)
        .filter(|c| c.name == "Edit" || c.name == "Write")
        .count()
}

pub const CACHE_RECREATED_THRESHOLD: f64 = 300_000.0;

/// The cache is kept for an hour. Inside it, what a turn writes to the cache is
/// its own work and no loss.
const CACHE_KEPT_MIN: f64 = 60.0;

/// How long the tab sat before the turn, and who woke it; nothing while the
/// cache was still there.
fn idle_note(s: &Session, turn: &Turn) -> Option<String> {
    let prev = turn.index.checked_sub(1).and_then(|i| s.turns.get(i))?;
    let idle = seconds_between(ended_or_started(prev), &turn.started_at) / 60.0;
    if idle < CACHE_KEPT_MIN {
        return None;
    }
    let by = if turn.message.starts_with(JOB_WAKEUP) {
        "its own background job"
    } else if turn.machine {
        "a scheduled wakeup"
    } else if !SUPERVISOR.is_match(&turn.message) {
        "a typed message"
    } else if has_scope_met(&prev.last_text) {
        "a supervisor message after it had closed its scope"
    } else {
        "a supervisor message"
    };
    Some(format!(
        "; idle {} min, woken by {by}",
        js::number_to_string(crate::round(idle))
    ))
}

fn cache_recreated(s: &Session, out: &mut Vec<Occurrence>) {
    for turn in &s.turns {
        if turn.cache_creation_tokens < CACHE_RECREATED_THRESHOLD {
            continue;
        }
        let Some(idle) = idle_note(s, turn) else {
            continue;
        };
        out.push(occurrence(
            "cache.recreated",
            turn,
            ended_or_started(turn),
            turn.cache_creation_tokens,
            format!(
                "{} cache-creation tokens in one turn (${}){idle}",
                js::number_to_string(turn.cache_creation_tokens),
                fixed2(turn.cost_usd)
            ),
        ));
    }
}

/// `(key, occurrence)` counted across turns, in the order first seen.
struct Counted<'a> {
    rows: Vec<(String, usize, &'a str, &'a Turn)>,
}

impl<'a> Counted<'a> {
    fn add(&mut self, key: &str, at: &'a str, turn: &'a Turn) {
        match self.rows.iter_mut().find(|r| r.0 == key) {
            Some(row) => row.1 += 1,
            None => self.rows.push((key.to_string(), 1, at, turn)),
        }
    }
}

fn hook_deny_repeated(s: &Session, out: &mut Vec<Occurrence>) {
    let mut repeats = Counted { rows: Vec::new() };
    for turn in &s.turns {
        let mut seen: HashMap<&str, u32> = HashMap::new();
        for call in own(turn) {
            let Some(rule) = refused_by(call) else {
                continue;
            };
            let k = seen.entry(rule).or_insert(0);
            *k += 1;
            if *k >= 2 {
                repeats.add(rule, &turn.started_at, turn);
            }
        }
    }
    for (rule, n, at, turn) in repeats.rows {
        if n < 2 {
            continue;
        }
        out.push(occurrence(
            format!("hook.deny.repeated:{rule}"),
            turn,
            at,
            n as f64,
            format!(
                "the {rule} gate denied {n} more call{} in turns it had already refused once",
                plural(n)
            ),
        ));
    }
}

fn error_repeated(s: &Session, out: &mut Vec<Occurrence>) {
    let mut by_text = Counted { rows: Vec::new() };
    for turn in &s.turns {
        let Some(error) = turn.error.as_deref().filter(|e| !e.is_empty()) else {
            continue;
        };
        if TRANSIENT.is_match(&error.to_ascii_lowercase()) {
            continue;
        }
        let key = js::slice_to(&DIGITS.replace_all(error, "#"), 120);
        by_text.add(&key, ended_or_started(turn), turn);
    }
    for (text, n, at, turn) in by_text.rows {
        if n < 2 {
            continue;
        }
        out.push(occurrence(
            "error.repeated",
            turn,
            at,
            n as f64,
            format!("\"{}\" ended {n} turns", js::slice_to(&text, 80)),
        ));
    }
}

/// The skill whose folder a path or command names. A step up, a file beside the
/// folders and the name in an example are none.
fn skill_dir(target: &str) -> Option<String> {
    const EXAMPLES: [&str; 4] = ["name", "skill", "skill-name", "example"];
    let name = SKILL_DIR.captures(target)?.get(3)?.as_str();
    let name = name.to_ascii_lowercase();
    let is_skill = name.len() >= 2
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.ends_with(".md")
        && !EXAMPLES.contains(&name.as_str());
    is_skill.then_some(name)
}

/// Skills read by hand against skills invoked.
fn skill_usage(s: &Session, out: &mut Vec<Occurrence>) {
    let mut earlier: HashSet<String> = HashSet::new();
    for turn in &s.turns {
        let mut invoked: Vec<(String, u64)> = Vec::new();
        let mut bypassed: Vec<(String, usize)> = Vec::new();
        // A turn that edits a skill's folder is maintaining it.
        let edited: HashSet<String> = own(turn)
            .filter(|c| matches!(c.name.as_str(), "Edit" | "Write" | "NotebookEdit"))
            .filter_map(|c| skill_dir(str_input(c, "file_path")))
            .collect();
        for call in own(turn) {
            if call.name == "Skill" {
                let skill = str_input(call, "skill");
                let base = skill.rsplit(':').next().unwrap_or(skill);
                let name = js::trim(base).to_lowercase();
                if call.is_error {
                    // It did not run, so reading it by hand is all that is left.
                    earlier.insert(name);
                } else if !name.is_empty() && !invoked.iter().any(|(n, _)| *n == name) {
                    invoked.push((name, call.seq));
                }
                continue;
            }
            let target = match call.name.as_str() {
                "Read" => str_input(call, "file_path"),
                "Bash" => Some(str_input(call, "command"))
                    .filter(|c| READ_SHAPED.is_match(c))
                    .unwrap_or_default(),
                _ => "",
            };
            let Some(name) = skill_dir(target) else {
                continue;
            };
            if edited.contains(&name)
                || earlier.contains(&name)
                || invoked.iter().any(|(n, at)| *n == name && *at < call.seq)
            {
                continue;
            }
            match bypassed.iter_mut().find(|(n, _)| *n == name) {
                Some(row) => row.1 += 1,
                None => bypassed.push((name, 1)),
            }
        }
        for (name, reads) in bypassed {
            out.push(occurrence(
                format!("skill.bypassed:{name}"),
                turn,
                &turn.started_at,
                reads as f64,
                format!(
                    "read {reads} file{} of the `{name}` skill by hand instead of invoking it",
                    plural(reads)
                ),
            ));
        }
        for (name, _) in invoked {
            out.push(occurrence(
                format!("skill.invoked:{name}"),
                turn,
                &turn.started_at,
                1.0,
                format!("invoked `{name}` through the Skill tool"),
            ));
            earlier.insert(name);
        }
    }
}

/// Whether a review's report says it found something.
fn has_findings(report: &[&str]) -> bool {
    let lower: Vec<String> = report.iter().map(|b| b.to_ascii_lowercase()).collect();
    lower.iter().any(|b| {
        MARKED.is_match(b)
            || COUNTED
                .find_iter(b)
                .any(|m| !b.get(m.end()..).is_some_and(|rest| CVES.is_match(rest)))
    }) && !lower.iter().any(|b| CLEAN.is_match(b))
}

fn review_outcome(s: &Session, out: &mut Vec<Occurrence>) {
    for turn in &s.turns {
        let Some(review) = own(turn).find(|c| {
            c.name == "Skill" && !c.is_error && REVIEW_SKILL.is_match(str_input(c, "skill"))
        }) else {
            continue;
        };
        // The report is what is said before the next skill or commit.
        let stop = own(turn)
            .find(|c| {
                c.seq > review.seq
                    && (c.name == "Skill"
                        || (c.name == "Bash" && is_commit_command(str_input(c, "command"))))
            })
            .map_or(u64::MAX, |c| c.seq);
        let report: Vec<&str> = turn
            .text_blocks
            .iter()
            .filter(|(seq, text)| *seq > review.seq && *seq < stop && !SKILL_BODY.is_match(text))
            .map(|(_, text)| text.as_str())
            .collect();
        if !has_findings(&report) {
            continue;
        }
        let acted =
            own(turn).any(|c| c.seq > review.seq && (c.name == "Edit" || c.name == "Write"));
        let (kind, detail) = if acted {
            (
                "review.acted",
                "a review skill reported findings and edits followed in the same turn",
            )
        } else {
            (
                "review.ignored",
                "a review skill reported findings and nothing was edited afterwards in the turn",
            )
        };
        out.push(occurrence(kind, turn, &turn.started_at, 1.0, detail.into()));
    }
}

/// An open plan left behind by a turn that did real work without touching it.
fn plan_tracking(s: &Session, out: &mut Vec<Occurrence>) {
    let mut open = false;
    let has_todo = |t: &Turn| own(t).any(|c| c.name == "TodoWrite");
    for (i, turn) in s.turns.iter().enumerate() {
        let open_before = open;
        for c in own(turn).filter(|c| c.name == "TodoWrite") {
            open = c
                .input
                .get("todos")
                .and_then(Value::as_array)
                .is_some_and(|todos| {
                    todos.iter().any(|x| {
                        (x.is_object() || x.is_array())
                            && x.get("status").and_then(Value::as_str) != Some("completed")
                    })
                });
        }
        let next = s.turns.iter().skip(i + 1).find(|t| !t.machine);
        let Some(next) = next.filter(|_| open_before && !turn.machine) else {
            continue;
        };
        let edits = edits(turn);
        if edits < 3 {
            continue;
        }
        let (kind, detail) = if has_todo(turn) || has_todo(next) {
            (
                "plan.kept",
                format!("{edits} edits with the plan updated in this turn or the next"),
            )
        } else {
            (
                "plan.stale",
                format!(
                    "{edits} edits and the plan's TodoWrite was not touched in this turn or the next"
                ),
            )
        };
        out.push(occurrence(kind, turn, &turn.started_at, 1.0, detail));
    }
}

fn shape_detail(steps: &[String], c: &PlanShape) -> String {
    if c.shape == Shape::Horizontal {
        return format!(
            "{} layer-only milestones ({}), first cross-layer step: none",
            steps.len(),
            c.layers.join(" → ")
        );
    }
    let n = c.first_cross_step.unwrap_or(1);
    let touched = c
        .layers_per_step
        .get(n.saturating_sub(1))
        .map_or(&[][..], Vec::as_slice);
    let head = if touched.len() >= 2 {
        format!("milestone {n} crosses {}", touched.join(" + "))
    } else {
        let named = if touched.is_empty() {
            "no area named".to_string()
        } else {
            touched.join(", ")
        };
        format!("milestone {n} is marked as a slice ({named})")
    };
    if n > 1 {
        format!("{head} (milestones 1–{} are layer-only)", n - 1)
    } else {
        head
    }
}

/// The plan orders work through independent items, not one change's milestones.
pub fn is_batch_plan(brief: &str, steps: &[String]) -> bool {
    let list = ITEMS_SECTION
        .captures(brief)
        .and_then(|m| m.get(1))
        .map_or("", |g| g.as_str());
    list.split('\n').filter(|l| !js::trim(l).is_empty()).count() >= 2
        || steps
            .iter()
            .any(|t| BATCH_STEP.is_match(&t.to_ascii_lowercase()))
}

/// One occurrence per distinct plan per session, at its first `TodoWrite`.
fn plan_shapes(s: &Session, areas: Option<&Areas>, out: &mut Vec<Occurrence>) {
    if areas.is_none() {
        return;
    }
    let brief = s.turns.first().map_or("", |t| t.message.as_str());
    let mut seen: HashSet<String> = HashSet::new();
    for turn in &s.turns {
        let mut found: Vec<(u64, Shape, Occurrence)> = Vec::new();
        for call in own(turn).filter(|c| c.name == "TodoWrite") {
            let steps = plan_steps_of(call.input.get("todos").unwrap_or(&Value::Null));
            if steps.len() < PLAN_SHAPE_MIN_STEPS {
                continue;
            }
            let key: Vec<String> = steps
                .iter()
                .map(|t| js::trim(&js::collapse_ws(&t.to_lowercase())).to_string())
                .collect();
            if !seen.insert(key.join("\n")) || is_batch_plan(brief, &steps) {
                continue;
            }
            let c = classify_plan(&steps, areas);
            let kind = match c.shape {
                Shape::Horizontal => "plan.horizontal",
                Shape::Vertical => "plan.vertical",
                _ => continue,
            };
            let detail = shape_detail(&steps, &c);
            found.push((
                call.seq,
                c.shape,
                occurrence(kind, turn, &turn.started_at, 1.0, detail),
            ));
        }
        // A horizontal plan re-sliced later in the same turn is the rule holding.
        let last_vertical = found
            .iter()
            .filter(|f| f.1 == Shape::Vertical)
            .map(|f| f.0)
            .max();
        out.extend(
            found
                .into_iter()
                .filter(|f| !(f.1 == Shape::Horizontal && last_vertical.is_some_and(|v| f.0 < v)))
                .map(|f| f.2),
        );
    }
}

/// The same failing command run again unchanged.
fn command_retries(s: &Session, out: &mut Vec<Occurrence>) {
    for turn in &s.turns {
        let mut failures: Vec<(String, usize)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for c in own(turn) {
            if c.name != "Bash" || !c.is_error || is_gate_deny(c) {
                continue;
            }
            let cmd = js::trim(&js::collapse_ws(str_input(c, "command"))).to_string();
            if cmd.is_empty() {
                continue;
            }
            match at.get(&cmd) {
                Some(&i) => failures.get_mut(i).into_iter().for_each(|f| f.1 += 1),
                None => {
                    at.insert(cmd.clone(), failures.len());
                    failures.push((cmd, 1));
                }
            }
        }
        if failures.is_empty() {
            continue;
        }
        let repeats: usize = failures.iter().filter(|f| f.1 >= 2).map(|f| f.1 - 1).sum();
        let worst = failures.iter().find(|f| f.1 >= 2);
        let (kind, cost, detail) = match worst {
            Some((worst, _)) => (
                "command.retried",
                repeats as f64,
                format!(
                    "`{}` failed and was re-run unchanged {repeats} time{}",
                    js::slice_to(worst, 60),
                    plural(repeats)
                ),
            ),
            None => (
                "command.adapted",
                1.0,
                "a command failed and was not re-run unchanged".to_string(),
            ),
        };
        out.push(occurrence(kind, turn, &turn.started_at, cost, detail));
    }
}

fn turn_overbudget(s: &Session, threshold: f64, out: &mut Vec<Occurrence>) {
    for turn in &s.turns {
        if turn.cost_usd < threshold {
            continue;
        }
        out.push(occurrence(
            "turn.overbudget",
            turn,
            ended_or_started(turn),
            turn.cost_usd,
            format!(
                "one turn cost ${} (threshold ${}); {}k cache-creation tokens, {} tool calls",
                fixed2(turn.cost_usd),
                js::number_to_string(threshold),
                js::number_to_string(crate::round(turn.cache_creation_tokens / 1000.0)),
                own(turn).count()
            ),
        ));
    }
}

/// ADR-0138: the skills a brief named against the skills the session ran, at
/// the first scope-met close.
fn skill_named_unused(s: &Session, out: &mut Vec<Occurrence>) {
    let Some(brief) = s
        .turns
        .first()
        .filter(|t| !t.machine)
        .and_then(|t| marvin_runner::brief::parse(&t.message))
    else {
        return;
    };
    let mut ran: HashSet<String> = HashSet::new();
    for turn in &s.turns {
        for call in own(turn) {
            if call.name == "Skill"
                && !call.is_error
                && let Some(skill) = call.input.get("skill").and_then(Value::as_str)
            {
                ran.insert(marvin_settings::brief::normalise_skill_name(skill));
            }
        }
        if !has_scope_met(&turn.last_text) {
            continue;
        }
        let waived = marvin_hooks::parse_skill_waivers(&turn.last_text);
        for name in brief.required {
            if ran.contains(&name) || waived.iter().any(|w| w.0 == name) {
                continue;
            }
            let detail = format!(
                "the brief named `{name}` and the session closed scope-met without running it or saying why not"
            );
            out.push(occurrence(
                format!("skill.named.unused:{name}"),
                turn,
                &turn.started_at,
                1.0,
                detail,
            ));
        }
        return;
    }
}

pub const DEFAULT_TURN_OVERBUDGET_USD: f64 = 10.0;

pub struct Options<'a> {
    pub turn_overbudget_usd: f64,
    /// The project's areas; without them no plan shape is judged.
    pub areas: Option<&'a Areas>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            turn_overbudget_usd: DEFAULT_TURN_OVERBUDGET_USD,
            areas: None,
        }
    }
}

/// Every occurrence of a session, kind by kind in the original's order (the
/// order decides the order of new findings in the ledger).
pub fn extract_all(s: &Session, options: &Options) -> Vec<Occurrence> {
    let mut all = Vec::new();
    ship_commits(s, &mut all);
    graph_first_turns(s, &mut all);
    turn_endings(s, &mut all);
    scope_met_turns(s, &mut all);
    cache_recreated(s, &mut all);
    hook_deny_repeated(s, &mut all);
    error_repeated(s, &mut all);
    skill_usage(s, &mut all);
    review_outcome(s, &mut all);
    plan_tracking(s, &mut all);
    plan_shapes(s, options.areas, &mut all);
    command_retries(s, &mut all);
    turn_overbudget(s, options.turn_overbudget_usd, &mut all);
    skill_named_unused(s, &mut all);
    user_corrections(s, &mut all);
    let kinds = &texts::get().kinds;
    let rank = |o: &Occurrence| {
        let kind = texts::kind_of(&o.fingerprint);
        kinds.iter().position(|k| Some(k.as_str()) == kind)
    };
    all.sort_by_cached_key(rank);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// They compile on first use, so a run would be the first to find a bad one.
    #[test]
    fn every_pattern_compiles() {
        for pattern in [
            &HEREDOC,
            &ASSIGNMENT,
            &FILE_NAME,
            &HANDOFF,
            &BARE_CONTINUE,
            &SUPERVISOR,
            &TRANSIENT,
            &DIGITS,
            &SKILL_DIR,
            &READ_SHAPED,
            &MARKED,
            &COUNTED,
            &CVES,
            &CLEAN,
            &SKILL_BODY,
            &ITEMS_SECTION,
            &BATCH_STEP,
        ] {
            LazyLock::force(pattern);
        }
        assert_eq!(hook_deny_rules().len(), 6);
    }
}
