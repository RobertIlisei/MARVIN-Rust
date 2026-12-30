//! The stand-in plays the program's side: a tool call runs every registered
//! hook, joins their answers as the real program was recorded to join them,
//! asks `can_use_tool` when the result is `ask` or no rule covers the call,
//! and only then performs the effect. What was never recorded is an error.
//!
//! Environment: `FAKE_CLAUDE_SCRIPT` (the script), `FAKE_CLAUDE_LOG` (a folder
//! for one log per process), `FAKE_CLAUDE_ROOT` (no effect outside it),
//! `FAKE_CLAUDE_FAULT=ungated` (run calls although refused, to prove that the
//! comparer notices) or `hookless` (no hook of the host is called, to prove that
//! the engine notices). The script format is described in `rust/bench/README.md`.

use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, exit};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

/// How long the program waits for the host or for the runner before giving up.
const PATIENCE: Duration = Duration::from_secs(120);

struct Log {
    file: Option<std::fs::File>,
    /// Lines written before the script, and so the file name, was known.
    early: Vec<String>,
    seq: u64,
}

impl Log {
    fn write(&mut self, mut entry: Value) {
        self.seq += 1;
        entry["seq"] = self.seq.into();
        let line = entry.to_string();
        match &mut self.file {
            Some(file) => {
                let _ = writeln!(file, "{line}");
            }
            None => self.early.push(line),
        }
    }

    /// The first free `<key>-<n>.jsonl`; `n` counts the programs of one script.
    fn open(&mut self, folder: &Path, key: &str) -> Result<u64, String> {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        for n in 1..100_000 {
            let path = folder.join(format!("{key}-{n}.jsonl"));
            if let Ok(mut file) = OpenOptions::new().create_new(true).append(true).open(path) {
                for line in self.early.drain(..) {
                    let _ = writeln!(file, "{line}");
                }
                self.file = Some(file);
                return Ok(n);
            }
        }
        Err("no free log name".into())
    }
}

#[derive(Clone)]
struct Out(Arc<Mutex<Log>>);

impl Out {
    fn log(&self, entry: Value) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(entry);
    }

    fn send(&self, line: &Value) {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        log.write(json!({"ev": "out", "line": line}));
        let out = std::io::stdout();
        let mut out = out.lock();
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            // The host is gone.
            log.write(json!({"ev": "note", "text": "stdout closed"}));
            exit(5);
        }
    }
}

enum Incoming {
    Response(Value),
    User(Value),
}

/// Reads the host, answers its requests at once and queues the rest. The
/// channel closes when stdin does.
fn read(out: Out, incoming: Sender<Incoming>) {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let message: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        out.log(json!({"ev": "in", "line": message}));
        match message["type"].as_str() {
            Some("control_request") => {
                let subtype = message["request"]["subtype"].as_str().unwrap_or_default();
                let response = match subtype {
                    "initialize" => json!({
                        "commands": [{"name": "compact", "description": "", "argumentHint": ""}],
                        "agents": [], "models": [], "output_style": "default",
                        "account": {"subscriptionType": "test"},
                        "claude_code_version": "2.1.354", "current_permission_mode": "default",
                        "hooks_applied": true, "hook_on_failure_supported": true,
                        "mcp_servers_applied": true, "settings_applied": true,
                    }),
                    "get_context_usage" => {
                        json!({"categories": [], "totalTokens": 1, "maxTokens": 2})
                    }
                    "mcp_status" => json!({"mcpServers": []}),
                    "interrupt" => json!({"still_queued": []}),
                    _ => json!({}),
                };
                out.send(&json!({"type": "control_response", "response": {
                    "subtype": "success", "request_id": message["request_id"], "response": response}}));
                if subtype == "interrupt" {
                    end_shell(&out);
                }
                if subtype == "initialize" && incoming.send(Incoming::Response(message)).is_err() {
                    break;
                }
            }
            Some("control_response") => {
                if incoming
                    .send(Incoming::Response(message["response"].clone()))
                    .is_err()
                {
                    break;
                }
            }
            Some("user") => {
                if incoming.send(Incoming::User(message)).is_err() {
                    break;
                }
            }
            _ => {}
        }
    }
    out.log(json!({"ev": "eof"}));
}

/// One registered hook callback.
struct Hook {
    event: String,
    matcher: Option<String>,
    callback: String,
}

struct Program {
    out: Out,
    incoming: Receiver<Incoming>,
    closed: bool,
    users: VecDeque<Value>,
    responses: HashMap<String, Value>,
    hooks: Vec<Hook>,
    servers: Vec<String>,
    root: PathBuf,
    cwd: PathBuf,
    session: String,
    /// The id a supervisor's wake names for the user's message.
    message_id: String,
    next_id: u64,
    next_uuid: u64,
    ungated: bool,
    hookless: bool,
}

/// What the hooks of one event said.
#[derive(Default)]
struct Joined {
    denied: Option<String>,
    ask: bool,
    allow: bool,
    input: Option<Value>,
    errors: usize,
}

/// The recorded rules (`PROTOCOL.md`, section 4a). Answers are in
/// registration order; `None` is a callback that answered with an error.
fn join(answers: &[Option<Value>]) -> Result<Joined, String> {
    let mut joined = Joined::default();
    let (mut bare, mut allowed): (Option<Value>, Option<Value>) = (None, None);
    for answer in answers {
        let Some(answer) = answer else {
            joined.errors += 1;
            continue;
        };
        if let Some(key) = answer
            .as_object()
            .and_then(|o| o.keys().find(|k| *k != "hookSpecificOutput"))
        {
            return Err(format!(
                "a PreToolUse answer with `{key}` was never recorded"
            ));
        }
        let specific = &answer["hookSpecificOutput"];
        let input = specific.get("updatedInput").cloned();
        match specific["permissionDecision"].as_str() {
            None => bare = input.or(bare),
            Some("deny") => {
                joined.denied = Some(
                    specific["permissionDecisionReason"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
            Some("ask") if input.is_none() => joined.ask = true,
            Some("allow") => {
                joined.allow = true;
                allowed = input.or(allowed);
            }
            Some(other) => return Err(format!("the decision `{other}` was never recorded")),
        }
    }
    if joined.denied.is_none() {
        if bare.is_some() && allowed.is_some() {
            return Err("two changed inputs, one with `allow`: never recorded".into());
        }
        // A changed input next to `allow` is dropped when another hook asks.
        joined.input = bare.or(if joined.ask { None } else { allowed });
    }
    Ok(joined)
}

fn matches(matcher: Option<&str>, tool: &str) -> bool {
    matcher.is_none_or(|m| m.split('|').any(|name| name == tool))
}

/// Replaces `$ROOT`, `$CWD`, `$SESSION` and `$MESSAGE` in every string of a script value.
fn expand(value: &Value, vars: &[(&str, String)]) -> Value {
    match value {
        Value::String(s) => {
            let mut s = s.clone();
            for (name, with) in vars {
                s = s.replace(name, with);
            }
            Value::String(s)
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| expand(v, vars)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (k.clone(), expand(v, vars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

impl Program {
    fn vars(&self) -> Vec<(&'static str, String)> {
        vec![
            ("$ROOT", self.root.display().to_string()),
            ("$CWD", self.cwd.display().to_string()),
            ("$SESSION", self.session.clone()),
            ("$MESSAGE", self.message_id.clone()),
        ]
    }

    fn uuid(&mut self) -> String {
        self.next_uuid += 1;
        format!("00000000-0000-4000-8000-{:012}", self.next_uuid)
    }

    /// Sends a stream message with the session id and a uuid.
    fn message(&mut self, mut body: Value) {
        if body.get("session_id").is_none() {
            body["session_id"] = self.session.clone().into();
        }
        if body.get("uuid").is_none() {
            body["uuid"] = self.uuid().into();
        }
        self.out.send(&body);
    }

    /// Waits for one more thing from the host; false once stdin is closed.
    fn receive(&mut self) -> Result<bool, String> {
        if self.closed {
            return Ok(false);
        }
        match self.incoming.recv_timeout(PATIENCE) {
            Ok(Incoming::User(m)) => self.users.push_back(m),
            Ok(Incoming::Response(r)) => {
                let id = r["request_id"].as_str().unwrap_or_default().to_owned();
                self.responses.insert(id, r);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => self.closed = true,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err("the host said nothing for two minutes".into());
            }
        }
        Ok(!self.closed)
    }

    fn request(&mut self, request: Value) -> String {
        self.next_id += 1;
        let id = format!("req-{}", self.next_id);
        self.out
            .send(&json!({"type": "control_request", "request_id": id, "request": request}));
        id
    }

    /// The answer, or `None` when stdin closed first.
    fn answer(&mut self, id: &str) -> Result<Option<Value>, String> {
        loop {
            if let Some(r) = self.responses.remove(id) {
                return Ok(Some(r));
            }
            if !self.receive()? {
                return Ok(None);
            }
        }
    }

    /// Calls every hook of `event` at once, as the program does, and collects
    /// the answers in registration order. `Err` inside means the host is gone.
    fn hooks(
        &mut self,
        event: &str,
        tool: Option<&str>,
        input: &Value,
        tool_use_id: Option<&str>,
    ) -> Result<Option<Vec<Option<Value>>>, String> {
        if self.hookless {
            return Ok(Some(Vec::new()));
        }
        let callbacks: Vec<String> = self
            .hooks
            .iter()
            .filter(|h| h.event == event && tool.is_none_or(|t| matches(h.matcher.as_deref(), t)))
            .map(|h| h.callback.clone())
            .collect();
        let ids: Vec<String> = callbacks
            .iter()
            .map(|callback| {
                let mut request =
                    json!({"subtype": "hook_callback", "callback_id": callback, "input": input});
                if let Some(id) = tool_use_id {
                    request["tool_use_id"] = id.into();
                }
                self.request(request)
            })
            .collect();
        let mut answers = Vec::new();
        for id in ids {
            let Some(r) = self.answer(&id)? else {
                return Ok(None);
            };
            answers.push((r["subtype"] == "success").then(|| r["response"].clone()));
        }
        Ok(Some(answers))
    }

    fn hook_input(&self, event: &str, step: &Value) -> Value {
        let mut input = json!({
            "session_id": self.session,
            "transcript_path": self.transcript().display().to_string(),
            "cwd": self.cwd.display().to_string(),
            "permission_mode": "default",
        });
        if let Some(id) = step["agent"]["id"].as_str() {
            input["agent_id"] = id.into();
            input["agent_type"] = step["agent"]["type"].clone();
        }
        input["hook_event_name"] = event.into();
        input
    }

    fn transcript(&self) -> PathBuf {
        let config = std::env::var("CLAUDE_CONFIG_DIR").map_or_else(
            |_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".claude"),
            PathBuf::from,
        );
        let folder: String = self
            .cwd
            .display()
            .to_string()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        config
            .join("projects")
            .join(folder)
            .join(format!("{}.jsonl", self.session))
    }

    /// Keeps a session file as the program does, so that rewind finds messages.
    fn remember(&mut self, kind: &str, message: Value, uuid: Option<String>) {
        let path = self.transcript();
        if !path.starts_with(&self.root) {
            return;
        }
        let parent = std::fs::read_to_string(&path).ok().and_then(|t| {
            let last: Value = serde_json::from_str(t.lines().last()?).ok()?;
            last["uuid"].as_str().map(str::to_owned)
        });
        let uuid = uuid.unwrap_or_else(|| {
            let count = std::fs::read_to_string(&path).map_or(0, |t| t.lines().count());
            format!("10000000-0000-4000-8000-{:012}", count + 1)
        });
        let entry = json!({
            "parentUuid": parent, "isSidechain": false, "type": kind, "message": message,
            "uuid": uuid, "timestamp": "2026-01-05T10:00:00.000Z", "cwd": self.cwd.display().to_string(),
            "sessionId": self.session, "userType": "external", "version": "2.1.354",
        });
        if let Some(folder) = path.parent()
            && std::fs::create_dir_all(folder).is_ok()
            && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path)
        {
            let _ = writeln!(f, "{entry}");
        }
    }

    fn result_block(&mut self, id: &str, step: &Value, content: Value, is_error: bool) {
        let mut block = json!({"type": "tool_result", "content": content, "tool_use_id": id});
        if is_error {
            block["is_error"] = true.into();
        }
        let message = json!({"role": "user", "content": [block]});
        let uuid = self.uuid();
        self.remember("user", message.clone(), Some(uuid.clone()));
        let mut line = json!({"type": "user", "message": message, "parent_tool_use_id": step["parent"], "uuid": uuid});
        if let Some(agent) = step["agent"]["id"].as_str() {
            line["agent_id"] = agent.into();
        }
        self.message(line);
    }

    fn inside(&self, path: &str) -> Result<PathBuf, String> {
        let path = self.cwd.join(path);
        if !path.starts_with(&self.root) || path.components().any(|c| c == Component::ParentDir) {
            return Err(format!("an effect outside the fixture: {}", path.display()));
        }
        Ok(path)
    }

    /// Performs the call: `Ok(output)` or `Err(error text)`.
    /// Runs the command in its own process group, as the real program does,
    /// and reports one that takes long as a task.
    fn shell(&mut self, command: &str, description: &str) -> Result<std::process::Output, String> {
        let child = std::os::unix::process::CommandExt::process_group(
            Command::new("/bin/sh")
                .args(["-c", command])
                .current_dir(&self.cwd)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped()),
            0,
        )
        .spawn()
        .map_err(|e| e.to_string())?;
        let group = i32::try_from(child.id()).map_err(|e| e.to_string())?;
        *shell_running() = Some(Shell {
            group,
            stopped: None,
        });
        let (ended, waited) = channel();
        std::thread::spawn(move || ended.send(child.wait_with_output()));
        let done = match waited.recv_timeout(LONG_COMMAND) {
            Ok(done) => done,
            Err(_) => {
                static TASKS: AtomicU32 = AtomicU32::new(1);
                let id = format!("bash-{}", TASKS.fetch_add(1, Ordering::SeqCst));
                let task = json!({"task_id": id, "tool_use_id": id, "run_id": id, "description": description});
                let mut started = task.clone();
                started["subtype"] = "task_started".into();
                started["task_type"] = "local_bash".into();
                started["is_backgrounded"] = false.into();
                self.system(started);
                let mut stopped = task;
                stopped["type"] = "system".into();
                stopped["subtype"] = "task_notification".into();
                stopped["status"] = "stopped".into();
                stopped["summary"] = description.into();
                stopped["output_file"] = "".into();
                stopped["duration_ms"] = 5.into();
                stopped["session_id"] = self.session.clone().into();
                stopped["uuid"] = self.uuid().into();
                if let Some(shell) = shell_running().as_mut() {
                    shell.stopped = Some(stopped);
                }
                waited.recv().map_err(|e| e.to_string())?
            }
        };
        *shell_running() = None;
        done.map_err(|e| e.to_string())
    }

    fn system(&mut self, mut body: Value) {
        body["type"] = "system".into();
        self.message(body);
    }

    /// A background helper: announced, its steps, then its end.
    fn background(&mut self, step: &Value) -> Result<(), String> {
        let agent = &step["background"];
        let task = json!({"task_id": agent["id"], "task_type": "local_agent", "subagent_type": agent["type"],
            "description": agent["description"].as_str().unwrap_or("bench"), "run_id": agent["id"]});
        self.system(json!({"subtype": "background_tasks_changed", "tasks": [task]}));
        let mut started = task.clone();
        started["subtype"] = "task_started".into();
        started["prompt"] = agent["prompt"].clone();
        started["is_backgrounded"] = true.into();
        started["spawn_depth"] = 1.into();
        self.system(started);
        self.steps(agent["steps"].as_array().map_or(&[], Vec::as_slice))?;
        self.system(json!({"subtype": "task_updated", "task_id": agent["id"], "patch": {"status": "completed"}}));
        self.system(
            json!({"subtype": "task_notification", "task_id": agent["id"], "status": "completed",
            "summary": "done", "output_file": ""}),
        );
        self.system(json!({"subtype": "background_tasks_changed", "tasks": []}));
        Ok(())
    }

    fn effect(&mut self, tool: &str, input: &Value) -> Result<Result<String, String>, String> {
        let text = |key: &str| input[key].as_str().unwrap_or_default().to_owned();
        self.out
            .log(json!({"ev": "effect", "tool": tool, "input": input}));
        Ok(match tool {
            "Write" => {
                let path = self.inside(&text("file_path"))?;
                path.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&path, text("content")))
                    .map(|()| format!("File created successfully at: {}", path.display()))
                    .map_err(|e| e.to_string())
            }
            "Edit" => {
                let path = self.inside(&text("file_path"))?;
                std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|old| {
                        let from = text("old_string");
                        if !old.contains(&from) {
                            return Err("String to replace not found in file.".into());
                        }
                        std::fs::write(&path, old.replacen(&from, &text("new_string"), 1))
                            .map_err(|e| e.to_string())
                    })
                    .map(|()| format!("The file {} has been updated.", path.display()))
            }
            "Read" => {
                std::fs::read_to_string(self.cwd.join(text("file_path"))).map_err(|e| e.to_string())
            }
            "Bash" => {
                // Its own process group, as the real program does it.
                let done = self.shell(&text("command"), &text("description"));
                done.and_then(|o| {
                    let mut all = String::from_utf8_lossy(&o.stdout).into_owned();
                    all.push_str(&String::from_utf8_lossy(&o.stderr));
                    if o.status.success() {
                        Ok(all)
                    } else {
                        Err(all)
                    }
                })
            }
            _ => Ok(String::new()),
        })
    }

    /// The server of this tool, if the host serves it.
    fn host_server(&self, tool: &str) -> Option<&String> {
        let name = tool.strip_prefix("mcp__")?.split("__").next()?;
        self.servers.iter().find(|s| *s == name)
    }

    /// A call of an in-process tool, over `mcp_message`.
    fn mcp(
        &mut self,
        tool: &str,
        input: &Value,
        id: &str,
    ) -> Result<Option<Result<Value, Value>>, String> {
        let mut parts = tool.splitn(3, "__");
        let (server, name) = (
            parts.nth(1).unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        if !self.servers.iter().any(|s| s == server) {
            return Err(format!("the host registered no server `{server}`"));
        }
        let number = self.next_id;
        let request = self.request(
            json!({"subtype": "mcp_message", "server_name": server, "message": {
            "method": "tools/call",
            "params": {"name": name, "arguments": input, "_meta": {"claudecode/toolUseId": id}},
            "jsonrpc": "2.0", "id": number}}),
        );
        let Some(r) = self.answer(&request)? else {
            return Ok(None);
        };
        let result = &r["response"]["mcp_response"]["result"];
        Ok(Some(if result["isError"] == true {
            Err(result["content"].clone())
        } else {
            Ok(result["content"].clone())
        }))
    }

    fn tool(&mut self, step: &Value) -> Result<(), String> {
        let tool = step["tool"].as_str().unwrap_or_default().to_owned();
        let id = step["id"]
            .as_str()
            .ok_or("a tool step needs an `id`")?
            .to_owned();
        let mut input = step.get("input").cloned().unwrap_or_else(|| json!({}));
        let message = json!({"role": "assistant", "model": "claude-test", "id": format!("msg-{id}"), "type": "message",
            "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]});
        let uuid = self.uuid();
        self.remember("assistant", message.clone(), Some(uuid.clone()));
        let mut line = json!({"type": "assistant", "message": message, "parent_tool_use_id": step["parent"], "uuid": uuid});
        if let Some(agent) = step["agent"]["id"].as_str() {
            line["agent_id"] = agent.into();
        }
        self.message(line);

        let mut pre = self.hook_input("PreToolUse", step);
        pre["tool_name"] = tool.clone().into();
        pre["tool_input"] = input.clone();
        pre["tool_use_id"] = id.clone().into();
        let Some(answers) = self.hooks("PreToolUse", Some(&tool), &pre, Some(&id))? else {
            // Recorded (R4): stdin closed with a hook open, the call is not run.
            self.result_block(&id, step, "The user doesn't want to take this action right now. STOP what you are doing and wait for the user to tell you how to proceed.".into(), true);
            return Ok(());
        };
        let joined = join(&answers)?;
        if let Some(reason) = joined.denied
            && !self.ungated
        {
            self.result_block(
                &id,
                step,
                format!("PreToolUse:{tool} hook error: {reason}").into(),
                true,
            );
            return Ok(());
        }
        // What the program's own rules allow without a question: the script says so.
        let covered = step["covered"] == true;
        if joined.input.is_some() && !joined.allow && !joined.ask && !covered {
            return Err(
                "a changed input on an uncovered call without `ask` was never recorded".into(),
            );
        }
        if let Some(changed) = joined.input {
            input = changed;
        }
        if joined.ask || (!joined.allow && !covered) {
            let mut question = json!({"subtype": "can_use_tool", "tool_name": tool, "display_name": tool,
                "input": input, "tool_use_id": id});
            if joined.ask {
                question["decision_reason_type"] = "hook".into();
            }
            if let Some(agent) = step["agent"]["id"].as_str() {
                question["agent_id"] = agent.into();
            }
            // Where an MCP tool comes from, as the program says it. A step with
            // `null` leaves it out.
            if let Some(server) = step.get("mcp_server") {
                if !server.is_null() {
                    question["mcp_server"] = server.clone();
                }
            } else if let Some(name) = self.host_server(&tool) {
                question["mcp_server"] = json!({"name": name, "source": "sdk"});
            }
            let request = self.request(question);
            let Some(r) = self.answer(&request)? else {
                // Recorded (R4).
                self.result_block(&id, step, "Tool permission request failed: AbortError: Tool permission stream closed before response received".into(), true);
                return Ok(());
            };
            if r["subtype"] != "success" {
                let error = r["error"].as_str().unwrap_or_default();
                if !self.ungated {
                    self.result_block(
                        &id,
                        step,
                        format!("Tool permission request failed: Error: {error}").into(),
                        true,
                    );
                    return Ok(());
                }
            }
            let decided = &r["response"];
            match decided["behavior"].as_str() {
                Some("allow") => {
                    if let Some(updated) = decided.get("updatedInput") {
                        input = updated.clone();
                    }
                }
                Some("deny") if decided["interrupt"] != true => {
                    if !self.ungated {
                        self.result_block(&id, step, decided["message"].clone(), true);
                        return Ok(());
                    }
                }
                _ if self.ungated => {}
                _ => {
                    return Err(format!(
                        "a permission answer that was never recorded: {decided}"
                    ));
                }
            }
        }

        // Allowed: from here on the call happens. `inner` is what a subagent
        // does between its dispatch and its report.
        if let Some(inner) = step["inner"].as_array() {
            self.steps(inner)?;
        }
        let outcome = if tool.starts_with("mcp__") {
            self.out
                .log(json!({"ev": "effect", "tool": tool, "input": input}));
            match self.mcp(&tool, &input, &id)? {
                Some(r) => r,
                None => return Ok(()),
            }
        } else if tool == "AskUserQuestion" {
            let answers = input["answers"]
                .as_object()
                .map(Map::iter)
                .map(|all| {
                    all.map(|(q, a)| format!("\"{q}\"=\"{}\"", a.as_str().unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            Ok(format!("Your questions have been answered: {answers}. You can now continue with these answers in mind.").into())
        } else {
            let done = self.effect(&tool, &input)?;
            match (step["output"].as_str(), step["fail"].as_str()) {
                (_, Some(fail)) => Err(fail.into()),
                (Some(output), None) => Ok(output.into()),
                (None, None) => done.map(Value::from).map_err(Value::from),
            }
        };
        let event = if outcome.is_ok() {
            "PostToolUse"
        } else {
            "PostToolUseFailure"
        };
        let mut post = self.hook_input(event, step);
        post["tool_name"] = tool.clone().into();
        post["tool_input"] = input;
        post["tool_use_id"] = id.clone().into();
        let (content, is_error) = match outcome {
            Ok(content) => {
                post["tool_response"] = match (&content, tool.as_str()) {
                    (Value::String(s), "Bash") => {
                        json!({"stdout": s, "stderr": "", "interrupted": false, "isImage": false})
                    }
                    _ => content.clone(),
                };
                (content, false)
            }
            Err(error) => {
                post["error"] = error.clone();
                post["is_interrupt"] = false.into();
                (error, true)
            }
        };
        // PostToolUse answers do not change what already happened; they are logged.
        if self.hooks(event, Some(&tool), &post, Some(&id))?.is_some() {
            self.result_block(&id, step, content, is_error);
        }
        Ok(())
    }

    /// Stop hooks, then the result. A block makes the program go on.
    fn finish(&mut self, step: &Value, last_text: &str) -> Result<(), String> {
        let overrides = step["result"].as_object().cloned().unwrap_or_default();
        let failed = overrides.get("is_error").and_then(Value::as_bool) == Some(true);
        let mut active = false;
        let mut blocks = 0;
        let mut row = 0;
        // A failed result runs no Stop hook.
        loop {
            if failed {
                break;
            }
            let mut input = self.hook_input("Stop", step);
            input["stop_hook_active"] = active.into();
            input["last_assistant_message"] = last_text.into();
            let Some(answers) = self.hooks("Stop", None, &input, None)? else {
                break;
            };
            let Some(reason) = answers
                .iter()
                .flatten()
                .find(|a| a["decision"] == "block")
                .map(|a| a["reason"].as_str().unwrap_or_default().to_owned())
            else {
                break;
            };
            // After 8 in a row with no tool call it overrides the next one.
            if row == 8 {
                break;
            }
            row += 1;
            let message = json!({"role": "user", "content": [{"type": "text", "text": format!("Stop hook feedback:\n{reason}")}]});
            self.message(json!({"type": "user", "message": message, "parent_tool_use_id": null, "isSynthetic": true}));
            let more = step["on_block"][blocks].as_array().cloned();
            blocks += 1;
            match more {
                Some(steps) => {
                    if steps.iter().any(|s| s.get("tool").is_some()) {
                        row = 0;
                    }
                    self.steps(&steps)?;
                }
                None => self.say(&json!({"say": last_text}))?,
            }
            active = true;
        }
        let mut result = json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 5,
            "duration_api_ms": 4, "num_turns": 1, "result": last_text, "stop_reason": "end_turn",
            "total_cost_usd": 0.001, "usage": {"input_tokens": 10, "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": 0, "output_tokens": 5}, "permission_denials": []});
        for (key, value) in overrides {
            result[key] = value;
        }
        self.message(result);
        Ok(())
    }

    fn say(&mut self, step: &Value) -> Result<(), String> {
        let text = step["say"].as_str().unwrap_or_default();
        let id = self.uuid();
        let message = json!({"role": "assistant", "model": "claude-test", "id": format!("msg-{id}"), "type": "message",
            "content": [{"type": "text", "text": text}]});
        let uuid = self.uuid();
        self.remember("assistant", message.clone(), Some(uuid.clone()));
        self.message(
            json!({"type": "assistant", "message": message, "parent_tool_use_id": step["parent"], "uuid": uuid}),
        );
        Ok(())
    }

    fn steps(&mut self, steps: &[Value]) -> Result<(), String> {
        let mut last_text = String::new();
        for raw in steps {
            let step = expand(raw, &self.vars());
            if step.get("tool").is_some() {
                self.tool(&step)?;
            } else if let Some(text) = step["say"].as_str() {
                text.clone_into(&mut last_text);
                self.say(&step)?;
            } else if step.get("result").is_some() {
                self.finish(&step, &last_text)?;
            } else if step.get("background").is_some() {
                self.background(&step)?;
            } else if let Some(line) = step.get("emit") {
                self.message(line.clone());
            } else if let Some(name) = step["mark"].as_str() {
                let path = self.root.join("marks").join(name);
                std::fs::create_dir_all(self.root.join("marks"))
                    .and_then(|()| std::fs::write(path, ""))
                    .map_err(|e| e.to_string())?;
            } else if let Some(name) = step["await"].as_str() {
                let path = self.root.join("marks").join(name);
                let start = Instant::now();
                while !path.exists() {
                    if start.elapsed() > PATIENCE {
                        return Err(format!("the mark `{name}` never came"));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            } else if let Some(ms) = step["sleep_ms"].as_u64() {
                std::thread::sleep(Duration::from_millis(ms));
            } else if step.get("wait_user").is_some() {
                while self.users.is_empty() {
                    if !self.receive()? {
                        return Ok(());
                    }
                }
                if let Some(user) = self.users.pop_front() {
                    self.remember(
                        "user",
                        user["message"].clone(),
                        user["uuid"].as_str().map(str::to_owned),
                    );
                }
            } else if step.get("hang").is_some() {
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            } else if step.get("ignore_term").is_some() {
                IGNORE_TERM.store(true, Ordering::SeqCst);
            } else if let Some(code) = step["exit"].as_i64() {
                if let Some(text) = step["stderr"].as_str() {
                    eprintln!("{text}");
                }
                self.out.log(json!({"ev": "exit", "code": code}));
                exit(i32::try_from(code).unwrap_or(1));
            } else {
                return Err(format!("an unknown step: {step}"));
            }
        }
        Ok(())
    }
}

/// Set by the `ignore_term` step.
static IGNORE_TERM: AtomicBool = AtomicBool::new(false);

/// How long a shell command runs before the program calls it a task.
const LONG_COMMAND: Duration = Duration::from_secs(3);

struct Shell {
    group: i32,
    /// What is sent when the command is stopped, once it is a task.
    stopped: Option<Value>,
}

fn shell_running() -> std::sync::MutexGuard<'static, Option<Shell>> {
    static SHELL: Mutex<Option<Shell>> = Mutex::new(None);
    SHELL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stop ends the command under way with its whole group.
fn end_shell(out: &Out) {
    let Some(shell) = shell_running().take() else {
        return;
    };
    if let Some(group) = rustix::process::Pid::from_raw(shell.group) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    if let Some(line) = shell.stopped {
        out.send(&line);
    }
}

/// SIGTERM ends the real program with code 143. A script with `die_by_signal`
/// leaves the signal to kill it, as a crash or a SIGKILL would be seen.
fn catch_term(out: Out) -> Result<(), String> {
    let (ready, waited) = channel();
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            let kind = tokio::signal::unix::SignalKind::terminate();
            let Ok(mut term) = tokio::signal::unix::signal(kind) else {
                return;
            };
            let _ = ready.send(());
            while term.recv().await.is_some() {
                if !IGNORE_TERM.load(Ordering::SeqCst) {
                    end_shell(&out);
                    exit(143);
                }
                out.log(json!({"ev": "note", "text": "SIGTERM ignored"}));
            }
        });
    });
    waited
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())
}

fn user_text(message: &Value) -> String {
    match &message["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn argument(name: &str) -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix(name).map(str::to_owned))
}

fn play(script: &Value, out: &Out) -> Result<(), String> {
    let folder =
        PathBuf::from(std::env::var("FAKE_CLAUDE_LOG").map_err(|_| "FAKE_CLAUDE_LOG unset")?);
    let root =
        PathBuf::from(std::env::var("FAKE_CLAUDE_ROOT").map_err(|_| "FAKE_CLAUDE_ROOT unset")?);
    if let Some(fail) = script.get("fail_at_start") {
        let n = out
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open(&folder, "refused")?;
        out.log(json!({"ev": "exit", "n": n}));
        eprintln!("{}", fail["stderr"].as_str().unwrap_or_default());
        exit(i32::try_from(fail["code"].as_i64().unwrap_or(1)).unwrap_or(1));
    }
    let (sender, incoming) = channel();
    let reader = out.clone();
    std::thread::spawn(move || read(reader, sender));
    let mut program = Program {
        out: out.clone(),
        incoming,
        closed: false,
        users: VecDeque::new(),
        responses: HashMap::new(),
        hooks: Vec::new(),
        servers: Vec::new(),
        root,
        cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        session: String::new(),
        message_id: String::new(),
        next_id: 0,
        next_uuid: 0,
        ungated: std::env::var("FAKE_CLAUDE_FAULT").is_ok_and(|f| f == "ungated"),
        hookless: std::env::var("FAKE_CLAUDE_FAULT").is_ok_and(|f| f == "hookless"),
    };

    // `initialize` arrives as a response slot of its own, then the first user line.
    while program.users.is_empty() {
        match program.incoming.recv_timeout(PATIENCE) {
            Ok(Incoming::User(m)) => program.users.push_back(m),
            Ok(Incoming::Response(m)) => {
                let request = &m["request"];
                for (event, entries) in request["hooks"].as_object().into_iter().flatten() {
                    for entry in entries.as_array().into_iter().flatten() {
                        for callback in entry["hookCallbackIds"].as_array().into_iter().flatten() {
                            program.hooks.push(Hook {
                                event: event.clone(),
                                matcher: entry["matcher"].as_str().map(str::to_owned),
                                callback: callback.as_str().unwrap_or_default().to_owned(),
                            });
                        }
                    }
                }
                program.servers = request["sdkMcpServers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect();
            }
            Err(_) => return Ok(()),
        }
    }
    let first = program.users.pop_front().unwrap_or_default();
    let text = user_text(&first);
    program.message_id = text
        .split_once("(message id ")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map_or_else(String::new, |(id, _)| id.to_owned());
    let chosen: Vec<&Value> = script["scripts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| text.contains(s["match"].as_str().unwrap_or_default()))
        .collect();
    let key = chosen
        .first()
        .and_then(|s| s["name"].as_str())
        .unwrap_or("unmatched");
    let n = out
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .open(&folder, key)?;
    // The nth program of a script takes the entry with that `nth`, else the last.
    let entry = chosen
        .iter()
        .find(|s| s["nth"].as_u64() == Some(n))
        .or_else(|| chosen.iter().rev().find(|s| s["nth"].is_null()))
        .ok_or_else(|| format!("no script for program {n} with the first message {text:?}"))?;
    program.session = argument("--resume=").unwrap_or_else(|| {
        entry["session"]
            .as_str()
            .map_or_else(|| format!("sdk-{key}-{n}"), str::to_owned)
    });
    // A resumed session file must not hold one id twice.
    program.next_uuid = std::fs::read_to_string(program.transcript())
        .map_or(0, |t| 1000 * t.lines().count() as u64);
    program.remember(
        "user",
        first["message"].clone(),
        first["uuid"].as_str().map(str::to_owned),
    );
    let mut init = json!({"type": "system", "subtype": "init", "cwd": program.cwd.display().to_string(),
        "tools": ["Task", "AskUserQuestion", "Bash", "Edit", "Read", "Skill", "TodoWrite", "Write"],
        "mcp_servers": program.servers.iter().map(|s| json!({"name": s, "status": "connected"})).collect::<Vec<_>>(),
        "model": argument("--model="), "permissionMode": "default", "slash_commands": ["compact"],
        "apiKeySource": "none", "claude_code_version": "2.1.354", "output_style": "default",
        "agents": [], "skills": [], "plugins": []});
    if entry["tools"].is_array() {
        init["tools"] = entry["tools"].clone();
    }
    program.message(init);
    let steps = entry["steps"].as_array().cloned().unwrap_or_default();
    program.steps(&steps)?;
    while program.receive()? {}
    out.log(json!({"ev": "exit", "code": 0}));
    Ok(())
}

pub fn run(path: &str) -> ! {
    if std::env::args().any(|a| a == "--version" || a == "-v") {
        println!("2.1.354 (Claude Code)");
        exit(0);
    }
    let out = Out(Arc::new(Mutex::new(Log {
        file: None,
        early: Vec::new(),
        seq: 0,
    })));
    let environment: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    out.log(json!({"ev": "start", "argv": std::env::args().skip(1).collect::<Vec<_>>(), "env": environment,
        "cwd": std::env::current_dir().ok()}));
    let played = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the script: {e}"))
        .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| format!("bad script: {e}")))
        .and_then(|script| {
            if script["die_by_signal"] != true {
                catch_term(out.clone())?;
            }
            play(&script, &out)
        });
    match played {
        Ok(()) => exit(0),
        Err(why) => {
            out.log(json!({"ev": "refused", "why": why}));
            eprintln!("fake-claude: {why}");
            exit(9);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decide(decision: &str, input: Option<Value>) -> Option<Value> {
        let mut specific = json!({"hookEventName": "PreToolUse", "permissionDecision": decision});
        if let Some(input) = input {
            specific["updatedInput"] = input;
        }
        Some(json!({"hookSpecificOutput": specific}))
    }

    #[test]
    fn a_deny_wins_and_an_error_counts_for_nothing() {
        let joined = join(&[None, decide("allow", None), decide("deny", None)]);
        assert!(joined.is_ok_and(|j| j.denied.is_some() && j.errors == 1));
    }

    #[test]
    fn an_ask_drops_the_input_an_allow_changed() {
        let changed = Some(json!({"command": "other"}));
        let joined = join(&[decide("allow", changed), decide("ask", None)]);
        assert!(joined.is_ok_and(|j| j.ask && j.input.is_none()));
    }

    #[test]
    fn what_was_never_recorded_is_not_guessed() {
        assert!(join(&[decide("defer", None)]).is_err());
        assert!(join(&[decide("ask", Some(json!({})))]).is_err());
        assert!(join(&[Some(json!({"continue": false}))]).is_err());
    }
}
