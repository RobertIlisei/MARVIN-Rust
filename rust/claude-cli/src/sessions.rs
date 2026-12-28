//! Reading and forking session files, as the SDK's `getSessionMessages` and
//! `forkSession` do. Written from their documentation and from comparing what
//! they answer on session files; `tests/sessions.rs` holds those answers.
//!
//! Both calls block: run them with `spawn_blocking` from async code. Not done:
//! looking for a session under the other worktrees of `dir`'s repository.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value, json};

type Row = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionError(pub String);

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SessionError {}

/// Where sessions are kept. Without `config_dir`: `CLAUDE_CONFIG_DIR`, then
/// `~/.claude`. Without `dir`: every project folder is searched.
#[derive(Debug, Clone, Default)]
pub struct SessionPlace {
    pub config_dir: Option<PathBuf>,
    pub dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct ListOptions {
    pub place: SessionPlace,
    pub limit: Option<usize>,
    pub offset: usize,
    pub include_system_messages: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ForkOptions {
    pub place: SessionPlace,
    pub up_to_message_id: Option<String>,
    pub title: Option<String>,
}

fn text<'a>(row: &'a Row, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn flag(row: &Row, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool) == Some(true)
}

fn kind(row: &Row) -> &str {
    text(row, "type").unwrap_or_default()
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// An entry of the conversation tree, as opposed to bookkeeping.
fn is_node(row: &Row) -> bool {
    text(row, "uuid").is_some()
        && matches!(
            kind(row),
            "user" | "assistant" | "system" | "attachment" | "progress"
        )
}

fn is_boundary(row: &Row) -> bool {
    kind(row) == "system" && text(row, "subtype") == Some("compact_boundary")
}

fn config_dir(place: &SessionPlace) -> PathBuf {
    place
        .config_dir
        .clone()
        .or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".claude")
        })
}

/// The project folder name the program gives a working directory.
fn folder_name(dir: &Path) -> String {
    let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    real.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

fn find(place: &SessionPlace, session_id: &str) -> Option<PathBuf> {
    let projects = config_dir(place).join("projects");
    let file = format!("{session_id}.jsonl");
    let wanted = place.dir.as_deref().map(folder_name);
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&projects)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|path| {
            let Some(wanted) = &wanted else { return true };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            // A name over 200 characters is cut and given a hash.
            match wanted.get(..200) {
                Some(start) if wanted.len() > 200 => name.starts_with(&format!("{start}-")),
                _ => name == wanted.as_str(),
            }
        })
        .collect();
    folders.sort();
    folders
        .into_iter()
        .map(|folder| folder.join(&file))
        .find(|path| path.metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
}

/// Every line that is a JSON object; damaged ones are skipped.
fn read(path: &Path) -> std::io::Result<Vec<Row>> {
    let mut reader = BufReader::new(File::open(path)?);
    let (mut rows, mut line) = (Vec::new(), Vec::new());
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(rows);
        }
        if let Ok(row) = serde_json::from_slice::<Row>(&line) {
            rows.push(row);
        } else if let Ok(row) = serde_json::from_str::<Row>(&String::from_utf8_lossy(&line)) {
            rows.push(row);
        }
    }
}

/// The id of a prompt that was typed while a turn ran, if the entry is one.
fn queued_prompt(row: &Row) -> Option<&str> {
    let attachment = (kind(row) == "attachment")
        .then(|| row.get("attachment"))
        .flatten()?;
    (attachment["type"] == "queued_command" && attachment["commandMode"] == "prompt")
        .then(|| attachment["source_uuid"].as_str())
        .flatten()
}

fn is_message(row: &Row) -> bool {
    matches!(kind(row), "user" | "assistant") || queued_prompt(row).is_some()
}

fn said(row: &Row, start: &str) -> bool {
    kind(row) == "user"
        && row
            .get("message")
            .and_then(|m| m["content"].as_str())
            .is_some_and(|c| c.starts_with(start))
}

/// The tree of one file, with parents rewired for compactions that kept
/// messages.
struct Tree<'a> {
    nodes: Vec<&'a Row>,
    at: HashMap<&'a str, usize>,
    parent: Vec<Option<usize>>,
    dropped: Vec<bool>,
}

impl<'a> Tree<'a> {
    fn new(rows: &'a [Row]) -> Self {
        let nodes: Vec<&Row> = rows.iter().filter(|r| is_node(r)).collect();
        let at: HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((text(r, "uuid")?, i)))
            .collect();
        let parent = nodes
            .iter()
            .map(|r| text(r, "parentUuid").and_then(|p| at.get(p).copied()))
            .collect();
        let dropped = vec![false; nodes.len()];
        let mut tree = Self {
            nodes,
            at,
            parent,
            dropped,
        };
        for i in 0..tree.nodes.len() {
            if is_boundary(tree.nodes[i]) {
                tree.keep_preserved(i);
            }
        }
        tree
    }

    fn keep_preserved(&mut self, boundary: usize) {
        let row = self.nodes[boundary];
        let Some(meta) = row.get("compactMetadata") else {
            return;
        };
        let (segment, listed) = (&meta["preservedSegment"], &meta["preservedMessages"]);
        let (head, anchor, tail) = if segment.is_object() {
            (
                &segment["headUuid"],
                &segment["anchorUuid"],
                &segment["tailUuid"],
            )
        } else {
            let uuids = listed["uuids"].as_array();
            (
                uuids.and_then(|u| u.first()).unwrap_or(&Value::Null),
                &listed["anchorUuid"],
                uuids.and_then(|u| u.last()).unwrap_or(&Value::Null),
            )
        };
        if anchor.is_null() {
            return;
        }
        let index = |v: &Value| v.as_str().and_then(|u| self.at.get(u).copied());
        let (Some(head), Some(anchor), Some(tail)) = (index(head), index(anchor), index(tail))
        else {
            // The kept messages are gone: the compaction is passed over.
            let before = text(row, "logicalParentUuid").and_then(|u| self.at.get(u).copied());
            for i in 0..self.nodes.len() {
                if self.parent[i] == Some(boundary) && flag(self.nodes[i], "isCompactSummary") {
                    self.dropped[i] = true;
                    for j in 0..self.nodes.len() {
                        if self.parent[j] == Some(i) {
                            self.parent[j] = before;
                        }
                    }
                }
            }
            self.dropped[boundary] = true;
            return;
        };
        for i in 0..self.nodes.len() {
            if i != head && self.parent[i] == Some(anchor) {
                self.parent[i] = Some(tail);
            }
        }
        self.parent[head] = Some(anchor);
    }

    /// From the newest entry that nothing follows, back to the start.
    fn chain(&self) -> Vec<usize> {
        let mut followed = vec![false; self.nodes.len()];
        for (i, parent) in self.parent.iter().enumerate() {
            if let (false, Some(p)) = (self.dropped[i], parent) {
                followed[*p] = true;
            }
        }
        let mut next = (0..self.nodes.len())
            .rev()
            .find(|&i| !followed[i] && !self.dropped[i]);
        let (mut chain, mut seen) = (Vec::new(), HashSet::new());
        while let Some(i) = next {
            if !seen.insert(i) {
                break;
            }
            chain.push(i);
            next = self.parent[i];
        }
        chain.reverse();
        // What trails the last message is not part of the conversation.
        let end = chain.iter().rposition(|&i| is_message(self.nodes[i]));
        chain.truncate(end.map_or(0, |e| e + 1));
        chain
    }

    /// A command the program ran by itself: it and its output hang from the
    /// note that says so.
    fn ran_locally(&self, row: &Row) -> bool {
        let part = |r: &Row| {
            said(r, "<command-name>")
                || said(r, "<local-command-stdout>")
                || said(r, "<local-command-stderr>")
        };
        let mut at = text(row, "uuid").and_then(|u| self.at.get(u).copied());
        if !part(row) {
            return false;
        }
        let mut seen = HashSet::new();
        while let Some(p) = at.and_then(|i| self.parent[i]) {
            if !seen.insert(p) || !part(self.nodes[p]) {
                return said(self.nodes[p], "<local-command-caveat>");
            }
            at = Some(p);
        }
        false
    }

    /// Parallel tool calls leave lines beside the chain: the other parts of an
    /// assistant message and their results. They follow the message's last part.
    fn with_siblings(&self, chain: Vec<usize>) -> Vec<usize> {
        fn message_id(row: &Row) -> Option<&str> {
            (kind(row) == "assistant")
                .then(|| row.get("message")?.get("id")?.as_str())
                .flatten()
        }
        let mut anchor: HashMap<&str, usize> = HashMap::new();
        for &i in &chain {
            if let Some(id) = message_id(self.nodes[i]) {
                anchor.insert(id, i);
            }
        }
        let on_chain: HashSet<usize> = chain.iter().copied().collect();
        let mut beside: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, row) in self.nodes.iter().enumerate() {
            if on_chain.contains(&i) || self.dropped[i] {
                continue;
            }
            let id = message_id(row).or_else(|| {
                let result = kind(row) == "user"
                    && row
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                        .is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result"));
                result
                    .then(|| message_id(self.nodes[self.parent[i]?]))
                    .flatten()
            });
            if let Some(&a) = id.and_then(|id| anchor.get(id)) {
                beside.entry(a).or_default().push(i);
            }
        }
        let mut out = Vec::with_capacity(chain.len());
        for i in chain {
            out.push(i);
            if let Some(mut more) = beside.remove(&i) {
                more.sort_by_key(|&j| text(self.nodes[j], "timestamp").unwrap_or_default());
                out.append(&mut more);
            }
        }
        out
    }
}

/// The messages of a session, oldest first; empty when it cannot be found.
pub fn get_session_messages(session_id: &str, options: &ListOptions) -> Vec<Value> {
    if !is_uuid(session_id) {
        return Vec::new();
    }
    let Some(rows) = find(&options.place, session_id).and_then(|path| read(&path).ok()) else {
        return Vec::new();
    };
    let tree = Tree::new(&rows);
    tree.with_siblings(tree.chain())
        .into_iter()
        .map(|i| tree.nodes[i])
        .filter(|r| {
            (is_message(r) || (options.include_system_messages && kind(r) == "system"))
                && !flag(r, "isMeta")
                && !flag(r, "isSidechain")
                && text(r, "teamName").is_none_or(str::is_empty)
        })
        .skip(options.offset)
        .take(match options.limit {
            Some(n) if n > 0 => n,
            _ => usize::MAX,
        })
        .map(|r| listed(r, session_id, tree.ran_locally(r)))
        .collect()
}

fn listed(r: &Row, session_id: &str, local: bool) -> Value {
    let queued = queued_prompt(r);
    let mut m = Row::new();
    m.insert("type".into(), queued.map_or(kind(r), |_| "user").into());
    m.insert("uuid".into(), queued.map_or(r["uuid"].clone(), Value::from));
    m.insert(
        "session_id".into(),
        r.get("sessionId").cloned().unwrap_or(session_id.into()),
    );
    if queued.is_some() {
        let prompt = r["attachment"]["prompt"].clone();
        m.insert("message".into(), json!({"role": "user", "content": prompt}));
        m.insert("isQueuedCommand".into(), true.into());
    } else if let Some(message) = r.get("message") {
        m.insert("message".into(), message.clone());
    }
    m.insert("parent_tool_use_id".into(), Value::Null);
    m.insert("parent_agent_id".into(), Value::Null);
    if flag(r, "isCompactSummary") {
        m.insert("isCompactSummary".into(), true.into());
    }
    if flag(r, "isCompactSummary") || flag(r, "isVisibleInTranscriptOnly") {
        m.insert("is_meta".into(), true.into());
    }
    if local {
        m.insert("isCompletedLocalCommand".into(), true.into());
    }
    if let Some(meta) = result_meta(r) {
        m.insert("tool_result_meta".into(), json!([meta]));
    }
    for key in ["timestamp", "origin"] {
        if let Some(v) = r.get(key) {
            m.insert(key.into(), v.clone());
        }
    }
    Value::Object(m)
}

/// What the program noted beside a tool result.
fn result_meta(r: &Row) -> Option<Value> {
    let id = r
        .get("message")?
        .get("content")?
        .as_array()?
        .iter()
        .find_map(|b| b.get("tool_use_id"))?;
    let mut meta = Row::new();
    for (from, to) in [
        ("toolResultParts", "parts"),
        ("toolResultWriteKind", "write_kind"),
        ("toolDenialKind", "non_execution_kind"),
    ] {
        if let Some(v) = r.get(from) {
            meta.insert(to.into(), v.clone());
        }
    }
    let decision = r.get("permissionDecision");
    if let Some(d) = decision.filter(|d| d["source"] == "hook") {
        meta.insert("refused_by".into(), "hook".into());
        if let Some(framing) = d.get("hookFraming") {
            meta.insert("hook_framing".into(), framing.clone());
        }
    }
    if meta.is_empty() {
        return None;
    }
    meta.insert("id".into(), id.clone());
    Some(Value::Object(meta))
}

/// Copies a session into a new file beside it, with new ids, and returns the
/// new session's id.
pub fn fork_session(session_id: &str, options: &ForkOptions) -> Result<String, SessionError> {
    let fail = |m: String| Err(SessionError(m));
    if !is_uuid(session_id) {
        return fail(format!("Invalid sessionId: {session_id}"));
    }
    let io = |e: std::io::Error| SessionError(e.to_string());
    let Some(path) = find(&options.place, session_id) else {
        return fail(format!("Session {session_id} not found"));
    };
    let rows = read(&path).map_err(io)?;

    // Every branch is copied, in file order; subagents' lines are not.
    let mut nodes: Vec<&Row> = rows
        .iter()
        .filter(|r| is_node(r) && !flag(r, "isSidechain"))
        .collect();
    if !nodes.iter().any(|r| kind(r) != "progress") {
        return fail(format!("Session {session_id} has no messages to fork"));
    }

    let mut unrestored = None;
    if let Some(up_to) = &options.up_to_message_id {
        let Some(at) = nodes.iter().position(|r| {
            text(r, "uuid") == Some(up_to.as_str())
                || r.get("attachment").is_some_and(|a| {
                    a["type"] == "queued_command" && a["source_uuid"] == up_to.as_str()
                })
        }) else {
            return fail(format!("Message {up_to} not found in session {session_id}"));
        };
        // A boundary alone would say a compaction happened with no summary.
        let end = if is_boundary(nodes[at]) { at } else { at + 1 };
        // Cut at a compaction summary, the messages it kept are not restored.
        unrestored = flag(nodes[at], "isCompactSummary")
            .then(|| (text(nodes[at], "parentUuid"), up_to.as_str()))
            .and_then(|(boundary, summary)| Some((boundary?, summary)));
        nodes.truncate(end);
        // A line written ahead of the one it follows does not come along.
        let mut after: HashSet<&str> = HashSet::new();
        let mut before: HashSet<&str> = HashSet::from([up_to.as_str()]);
        let mut at = nodes.last().and_then(|_| {
            rows.iter()
                .find(|r| text(r, "uuid") == Some(up_to.as_str()))
        });
        while let Some(p) = at.and_then(|r| text(r, "parentUuid")) {
            if !before.insert(p) {
                break;
            }
            at = rows.iter().find(|r| text(r, "uuid") == Some(p));
        }
        nodes.retain(|r| {
            if text(r, "uuid").is_some_and(|u| before.contains(u)) {
                return true;
            }
            let child =
                text(r, "parentUuid").is_some_and(|p| p == up_to.as_str() || after.contains(p));
            if child {
                after.extend(text(r, "uuid"));
            }
            !child
        });
    }
    if nodes.is_empty() {
        return fail(format!("Session {session_id} has no messages to fork"));
    }

    let mut ids = Ids::open().map_err(io)?;
    let new_session = ids.next().map_err(io)?;
    let mut new_id: HashMap<&str, String> = HashMap::new();
    let mut old: HashMap<&str, &Row> = HashMap::new();
    for row in &nodes {
        if let Some(uuid) = text(row, "uuid") {
            new_id.insert(uuid, ids.next().map_err(io)?);
            old.insert(uuid, row);
        }
    }
    // The nearest ancestor that is written; progress lines are not.
    let parent_of = |row: &Row| -> Value {
        let mut at = text(row, "parentUuid");
        let mut seen = HashSet::new();
        while let Some(uuid) = at.filter(|u| seen.insert(*u)) {
            match old.get(uuid) {
                Some(p) if kind(p) == "progress" => at = text(p, "parentUuid"),
                Some(_) => return new_id[uuid].clone().into(),
                None => break,
            }
        }
        Value::Null
    };
    let remap = |v: &mut Value| {
        if let Some(n) = v.as_str().and_then(|u| new_id.get(u)) {
            *v = n.clone().into();
        }
    };

    let now = iso_now();
    let written: Vec<&&Row> = nodes.iter().filter(|r| kind(r) != "progress").collect();
    let mut out: Vec<Value> = routes(&rows, &new_session);
    for (i, row) in written.iter().enumerate() {
        let uuid = text(row, "uuid").unwrap_or_default();
        let mut copy: Row = (**row).clone();
        // The SDK's `requestSessionId`: whose request an answer was.
        let asked = (kind(row) == "assistant"
            || (row
                .get("attachment")
                .is_some_and(|a| a["type"] == "session_cron_carry" && a["forCalls"] == true)))
        .then(|| {
            text(row, "requestSessionId")
                .or_else(|| row.get("forkedFrom").and_then(|f| f["sessionId"].as_str()))
                .or_else(|| text(row, "sessionId"))
        })
        .flatten()
        .map(str::to_owned);
        for key in [
            "teamName",
            "agentName",
            "slug",
            "sessionKind",
            "sourceToolAssistantUUID",
            "turnAttributionKey",
            "entrypointInherited",
            "nestedSession",
            "summarizedTurnPromptUuids",
            "droppedPromptUuids",
            "sentAsUuid",
            "askedToGoOn",
        ] {
            copy.shift_remove(key);
        }
        if kind(row) == "system" && row.get("subtype") == Some(&"model_refusal_fallback".into()) {
            copy.insert("neutralizedByFork".into(), true.into());
        }
        // An object spread in the SDK: a key keeps its place, a new one goes
        // to the end in this order.
        copy.insert("isSidechain".into(), false.into());
        copy.insert("sessionId".into(), new_session.clone().into());
        match asked {
            Some(asked) => {
                copy.insert("requestSessionId".into(), asked.into());
            }
            None => {
                copy.shift_remove("requestSessionId");
            }
        }
        copy.insert(
            "forkedFrom".into(),
            json!({"sessionId": session_id, "messageUuid": uuid}),
        );
        copy.insert("uuid".into(), new_id[uuid].clone().into());
        copy.insert("parentUuid".into(), parent_of(row));
        if i + 1 == written.len() {
            copy.insert("timestamp".into(), now.clone().into());
        }
        if let Some(v) = copy.get_mut("logicalParentUuid") {
            remap(v);
        }
        if let Some(meta) = copy
            .get_mut("compactMetadata")
            .and_then(Value::as_object_mut)
        {
            // Only when the kept messages hang from that summary.
            if unrestored.is_some_and(|(boundary, summary)| {
                boundary == uuid
                    && ["preservedSegment", "preservedMessages"]
                        .iter()
                        .any(|p| meta.get(*p).is_some_and(|p| p["anchorUuid"] == summary))
            }) {
                meta.shift_remove("preservedSegment");
                meta.shift_remove("preservedMessages");
                meta.shift_remove("postTokens");
            }
            for name in ["preservedSegment", "preservedMessages"] {
                if let Some(part) = meta.get_mut(name).and_then(Value::as_object_mut) {
                    for v in part.values_mut() {
                        match v.as_array_mut() {
                            Some(list) => list.iter_mut().for_each(remap),
                            None => remap(v),
                        }
                    }
                }
            }
        }
        out.push(Value::Object(copy));
    }
    bookkeeping(&rows, session_id, &new_session, &now, &mut ids, &mut out).map_err(io)?;
    let title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map_or_else(|| format!("{} (fork)", title_of(&rows)), str::to_owned);
    out.push(
        json!({"type": "custom-title", "sessionId": new_session, "customTitle": title,
                    "uuid": ids.next().map_err(io)?, "timestamp": now}),
    );

    let target = path.with_file_name(format!("{new_session}.jsonl"));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .map_err(io)?;
    let mut writer = BufWriter::new(file);
    for row in &out {
        writeln!(writer, "{row}").map_err(io)?;
    }
    writer.flush().map_err(io)?;
    Ok(new_session)
}

fn all<'a>(rows: &'a [Row], name: &'static str) -> impl DoubleEndedIterator<Item = &'a Row> {
    rows.iter().filter(move |r| kind(r) == name)
}

/// Which provider and credential served the requests, one line per pair.
fn routes(rows: &[Row], session: &str) -> Vec<Value> {
    // Values outside the ones seen to be kept are written as "other".
    let known = |row: &Row, key: &str, values: &[&str]| {
        text(row, key)
            .filter(|v| values.contains(v))
            .unwrap_or("other")
            .to_owned()
    };
    let providers = [
        "anthropic",
        "bedrock",
        "vertex",
        "gateway",
        "foundry",
        "unrecorded",
    ];
    let mut pairs: Vec<(String, String)> = Vec::new();
    for row in all(rows, "api-request-route") {
        let pair = (
            known(row, "provider", &providers),
            known(row, "credential", &["login", "token", "unrecorded"]),
        );
        if !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    if pairs.is_empty() {
        pairs.push(("unrecorded".into(), "unrecorded".into()));
    }
    pairs
        .into_iter()
        .map(|(provider, credential)| {
            json!({"type": "api-request-route", "provider": provider, "credential": credential, "sessionId": session})
        })
        .collect()
}

/// The records that follow the messages into a fork.
fn bookkeeping(
    rows: &[Row],
    source: &str,
    session: &str,
    now: &str,
    ids: &mut Ids,
    out: &mut Vec<Value>,
) -> std::io::Result<()> {
    let list = |row: &Row, key: &str| row.get(key).and_then(Value::as_array).cloned();

    let replacements: Vec<Value> = all(rows, "content-replacement")
        .filter_map(|r| list(r, "replacements"))
        .flatten()
        .collect();
    if !replacements.is_empty() {
        out.push(json!({"type": "content-replacement", "sessionId": session, "replacements": replacements,
                        "uuid": ids.next()?, "timestamp": now}));
    }
    if let Some(latch) = all(rows, "atis-latch")
        .rev()
        .find(|r| text(r, "atis").is_some())
    {
        out.push(json!({"type": "atis-latch", "atis": latch["atis"], "sessionId": session}));
    }
    // The newest list first, then what only older ones name.
    let mut tools: Vec<Value> = Vec::new();
    for tool in all(rows, "tools-used")
        .rev()
        .filter_map(|r| list(r, "tools"))
        .flatten()
    {
        if !tools.contains(&tool) {
            tools.push(tool);
        }
    }
    if all(rows, "tools-used").next().is_some() {
        out.push(json!({"type": "tools-used", "tools": tools, "sessionId": session}));
    }

    // Data-flow lineage: the records themselves are not copied. The codes say
    // why the copy's record is incomplete; their meaning is inferred.
    let has_records = all(rows, "data-flow-records").next().is_some();
    let had_codes: Vec<u64> = all(rows, "data-flow-incomplete")
        .filter_map(|r| list(r, "codes"))
        .flatten()
        .filter_map(|c| c.as_u64())
        .collect();
    let derived: Vec<Value> = all(rows, "derived-from")
        .filter_map(|r| list(r, "sessions"))
        .flatten()
        .collect();
    let has_flow = has_records || !had_codes.is_empty();
    if has_flow {
        let mut codes = had_codes;
        let first_record = rows.iter().position(|r| kind(r) == "data-flow-records");
        let answered_later =
            first_record.is_some_and(|i| all(&rows[i..], "assistant").next().is_some());
        let filled = all(rows, "data-flow-records")
            .any(|r| list(r, "records").is_some_and(|l| !l.is_empty()));
        if filled {
            codes.push(12);
        }
        if answered_later && derived.is_empty() {
            codes.push(11);
        }
        if has_records && rows.iter().any(is_boundary) {
            codes.push(13);
        }
        codes.dedup();
        if !codes.is_empty() {
            out.push(json!({"type": "data-flow-incomplete", "v": 1, "codes": codes, "sessionId": session}));
        }
        out.push(json!({"type": "data-flow-records", "v": 1, "records": [], "snapshot": true, "sessionId": session}));
    }
    if has_flow || !derived.is_empty() {
        let mut sessions = derived;
        sessions.push(json!({"type": "claude_code_session", "id": source, "via": "fork"}));
        out.push(
            json!({"type": "derived-from", "v": 1, "sessions": sessions, "sessionId": session}),
        );
    }
    Ok(())
}

/// The session's own title, else the model's, else the first thing typed.
fn title_of(rows: &[Row]) -> String {
    let named = |name: &'static str, key: &str| {
        all(rows, name)
            .rev()
            .find_map(|r| text(r, key).filter(|t| !t.is_empty()).map(str::to_owned))
    };
    named("custom-title", "customTitle")
        .or_else(|| named("ai-title", "aiTitle"))
        .or_else(|| first_prompt(rows))
        .unwrap_or_else(|| "Forked session".into())
}

fn first_prompt(rows: &[Row]) -> Option<String> {
    let mut command = None;
    for row in all(rows, "user") {
        if flag(row, "isMeta") || flag(row, "isCompactSummary") || flag(row, "isSidechain") {
            continue;
        }
        let Some(content) = row.get("message").and_then(|m| m.get("content")) else {
            continue;
        };
        let texts: Vec<&str> = match content {
            Value::String(s) => vec![s],
            Value::Array(blocks) => blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect(),
            _ => Vec::new(),
        };
        for raw in texts {
            let one_line = raw.replace('\n', " ");
            let line = one_line.trim();
            if let Some(rest) = line.split_once("<command-name>").map(|(_, r)| r) {
                command = command.or_else(|| rest.split_once('<').map(|(name, _)| name.to_owned()));
                continue;
            }
            // Text the program or an IDE put there starts with a tag.
            let tagged =
                line.starts_with('<') && line[1..].starts_with(|c: char| c.is_ascii_lowercase());
            if line.is_empty() || tagged || line.starts_with("[Request interrupted") {
                continue;
            }
            return Some(match line.char_indices().nth(200) {
                Some((end, _)) => format!("{}…", line[..end].trim_end()),
                None => line.to_owned(),
            });
        }
    }
    command
}

/// Random version 4 UUIDs.
struct Ids(BufReader<File>);

impl Ids {
    fn open() -> std::io::Result<Self> {
        Ok(Self(BufReader::new(File::open("/dev/urandom")?)))
    }

    fn next(&mut self) -> std::io::Result<String> {
        let mut b = [0u8; 16];
        self.0.read_exact(&mut b)?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let hex = format!("{:032x}", u128::from_be_bytes(b));
        Ok(format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        ))
    }
}

/// Now, as `2026-01-02T03:04:05.678Z`.
fn iso_now() -> String {
    iso(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default())
}

fn iso(since: std::time::Duration) -> String {
    let (seconds, millis) = (since.as_secs(), since.subsec_millis());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Civil date from a day count, with years that start in March.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn dates_are_written_like_javascript_does() {
        for (ms, want) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_827_696_007, "2000-02-29T12:34:56.007Z"),
            (1_798_761_599_999, "2026-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(super::iso(Duration::from_millis(ms)), want);
        }
    }
}
