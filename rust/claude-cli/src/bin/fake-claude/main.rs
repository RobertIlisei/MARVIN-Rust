//! A stand-in for the `claude` program, for tests. No network, no model.
//!
//! - `FAKE_CLAUDE_CAPTURE=<file>`: record argv, environment and every stdin line.
//! - `FAKE_CLAUDE_REPLAY=<file>`: play a recorded session and check that the
//!   host says what the recorded host said. Exit 3 on a difference, 4 on a
//!   missing message.
//! - `FAKE_CLAUDE_SCRIPT=<file>`: play the program's side of the contract (`script.rs`).
//! - `FAKE_CLAUDE_MODE=hang | crash | silent | ask` for the failure tests.
//! - Otherwise: answer `initialize`, one `result` per user message.

mod script;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{BufRead, Write};
use std::process::exit;

use serde_json::{Value, json};

fn emit(line: &str) {
    let out = std::io::stdout();
    let mut out = out.lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        exit(5);
    }
}

fn record(path: Option<&str>, value: &Value) {
    let Some(path) = path else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{value}");
    }
}

fn read_line(input: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    match input.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches('\n').to_owned()),
    }
}

/// What makes two host messages "the same step".
fn key(m: &Value) -> String {
    match m["type"].as_str().unwrap_or_default() {
        "control_request" => format!(
            "request:{}",
            m["request"]["subtype"].as_str().unwrap_or_default()
        ),
        "control_response" => format!(
            "response:{}",
            m["response"]["request_id"].as_str().unwrap_or_default()
        ),
        other => other.to_owned(),
    }
}

/// The part of a host message that has to match the recording.
fn payload(m: &Value) -> Value {
    match m["type"].as_str().unwrap_or_default() {
        "control_request" => m["request"].clone(),
        "control_response" => m["response"].clone(),
        _ => m["message"].clone(),
    }
}

fn replay(path: &str) -> ! {
    let Ok(recording) = std::fs::read_to_string(path) else {
        eprintln!("fake-claude: cannot read the recording");
        exit(2);
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut waiting: Vec<Value> = Vec::new();
    // Recorded request id of the host to the id it uses now.
    let mut ids: HashMap<String, String> = HashMap::new();
    for entry in recording
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        match entry["dir"].as_str().unwrap_or_default() {
            "out" => {
                let Some(line) = entry["line"].as_str() else {
                    continue;
                };
                let mut m: Value = serde_json::from_str(line).unwrap_or(Value::Null);
                let recorded = m["response"]["request_id"].as_str().map(str::to_owned);
                match recorded
                    .filter(|_| m["type"] == "control_response")
                    .and_then(|r| ids.get(&r))
                {
                    Some(now) => {
                        m["response"]["request_id"] = now.clone().into();
                        emit(&m.to_string());
                    }
                    None => emit(line),
                }
            }
            "in" => {
                let want: Value = entry["line"]
                    .as_str()
                    .and_then(|l| serde_json::from_str(l).ok())
                    .unwrap_or_default();
                let wanted = key(&want);
                let got = loop {
                    if let Some(i) = waiting.iter().position(|m| key(m) == wanted) {
                        break waiting.remove(i);
                    }
                    let Some(line) = read_line(&mut input) else {
                        eprintln!("fake-claude: stdin closed while waiting for {wanted}");
                        exit(4);
                    };
                    waiting.push(serde_json::from_str(&line).unwrap_or_default());
                };
                if payload(&got) != payload(&want) {
                    eprintln!(
                        "fake-claude: {wanted} differs\n recorded {}\n got      {}",
                        payload(&want),
                        payload(&got)
                    );
                    exit(3);
                }
                if let (Some(old), Some(new)) =
                    (want["request_id"].as_str(), got["request_id"].as_str())
                {
                    ids.insert(old.to_owned(), new.to_owned());
                }
            }
            "exit" => {
                nothing_more(&waiting, &mut input);
                exit(
                    entry["code"]
                        .as_i64()
                        .and_then(|c| i32::try_from(c).ok())
                        .unwrap_or(0),
                );
            }
            _ => {}
        }
    }
    nothing_more(&waiting, &mut input);
    exit(0);
}

/// The host must not say more than the recorded host said.
fn nothing_more(waiting: &[Value], input: &mut impl BufRead) {
    let extra: Vec<String> = waiting
        .iter()
        .map(ToString::to_string)
        .chain(std::iter::from_fn(|| read_line(input)))
        .collect();
    if !extra.is_empty() {
        eprintln!("fake-claude: unrecorded host messages: {extra:?}");
        exit(6);
    }
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("2.1.354 (Claude Code)");
        exit(0);
    }
    if let Ok(path) = std::env::var("FAKE_CLAUDE_SCRIPT") {
        script::run(&path);
    }
    if let Ok(path) = std::env::var("FAKE_CLAUDE_REPLAY") {
        replay(&path);
    }
    let capture = std::env::var("FAKE_CLAUDE_CAPTURE").ok();
    let capture = capture.as_deref();
    let env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    record(
        capture,
        &json!({"argv": std::env::args().skip(1).collect::<Vec<_>>(), "env": env}),
    );
    let mode = std::env::var("FAKE_CLAUDE_MODE").unwrap_or_default();
    if mode == "crash" {
        eprintln!("cli_exit_cause=hidden\nboom on purpose");
        exit(7);
    }
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut users = 0;
    while let Some(line) = read_line(&mut input) {
        record(capture, &json!({"stdin": line}));
        let m: Value = serde_json::from_str(&line).unwrap_or_default();
        match m["type"].as_str().unwrap_or_default() {
            "control_request" => {
                let response = if m["request"]["subtype"] == "initialize" {
                    json!({"commands": [{"name": "compact"}], "account": {"subscriptionType": "test"},
                           "models": [], "mcp_servers_applied": true, "settings_applied": true,
                           "hooks_applied": mode != "no-hooks",
                           "hook_on_failure_supported": mode != "old-hooks"})
                } else {
                    json!({})
                };
                emit(
                    &json!({"type": "control_response", "response":
                    {"subtype": "success", "request_id": m["request_id"], "response": response}})
                    .to_string(),
                );
            }
            "user" if mode == "silent" => {}
            // Two questions the program then withdraws.
            "user" if mode == "withdraw" => {
                for (id, request) in [
                    (
                        "q1",
                        json!({"subtype": "can_use_tool", "tool_name": "Write", "input": {}, "tool_use_id": "t1"}),
                    ),
                    (
                        "q2",
                        json!({"subtype": "hook_callback", "callback_id": "hook_0", "input": {}, "tool_use_id": "t2"}),
                    ),
                ] {
                    emit(
                        &json!({"type": "control_request", "request_id": id, "request": request})
                            .to_string(),
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                for id in ["q1", "q2"] {
                    emit(&json!({"type": "control_cancel_request", "request_id": id}).to_string());
                }
            }
            "user" if mode == "ask" => {
                for (id, request) in [
                    (
                        "q1",
                        json!({"subtype": "can_use_tool", "tool_name": "Write", "input": {}, "tool_use_id": "t1"}),
                    ),
                    (
                        "q2",
                        json!({"subtype": "hook_callback", "callback_id": "hook_0", "input": {}, "tool_use_id": "t2"}),
                    ),
                    (
                        "q3",
                        json!({"subtype": "mcp_message", "server_name": "lab",
                                  "message": {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                                              "params": {"name": "boom", "arguments": {}}}}),
                    ),
                    ("q4", json!({"subtype": "no_such_thing"})),
                ] {
                    emit(
                        &json!({"type": "control_request", "request_id": id, "request": request})
                            .to_string(),
                    );
                }
            }
            "user" => {
                users += 1;
                emit(
                    &json!({"type": "system", "subtype": "init", "session_id": "s", "made_up": 1})
                        .to_string(),
                );
                emit(&json!({"type": "brand_new_type", "n": users}).to_string());
                emit(&json!({"type": "result", "subtype": "success", "is_error": false, "result": "ok", "session_id": "s"}).to_string());
            }
            _ => {}
        }
    }
    if mode == "hang" {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
