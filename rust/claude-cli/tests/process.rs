//! The run itself against `fake-claude`: preserved messages, failures, stopping.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_claude::{
    Error, HookMatcher, McpServer, Message, MessageKind, Options, PermissionResult, Prompt, Query,
    Tool, can_use_tool, hook,
};
use serde_json::{Value, json};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-claude");

fn options(mode: &str, extra: &[(&str, &str)]) -> Options {
    let mut env = BTreeMap::from([("FAKE_CLAUDE_MODE".to_owned(), mode.to_owned())]);
    env.extend(
        extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    Options {
        executable: FAKE.into(),
        env: Some(env),
        ..Options::default()
    }
}

async fn drain(query: &mut Query) -> (Vec<Message>, Option<Error>) {
    let mut messages = Vec::new();
    while let Some(next) = query.next().await {
        match next {
            Ok(m) => messages.push(m),
            Err(e) => return (messages, Some(e)),
        }
    }
    (messages, None)
}

fn alive(pid: u32) -> bool {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw);
    pid.is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

async fn gone_within(pid: u32, limit: Duration) -> bool {
    let start = Instant::now();
    while alive(pid) {
        if start.elapsed() > limit {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

#[tokio::test]
async fn keeps_unknown_types_and_fields_and_the_original_line() {
    let mut query = Query::start(options("", &[]), Prompt::Text("hi".into())).expect("start");
    let (messages, error) = drain(&mut query).await;
    assert_eq!(error, None);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].json()["made_up"], 1);
    assert_eq!(messages[1].kind(), MessageKind::Unknown("brand_new_type"));
    assert_eq!(messages[1].line(), r#"{"type":"brand_new_type","n":1}"#);
    assert_eq!(messages[2].result_text(), Some("ok"));
    let handle = query.handle();
    assert_eq!(
        handle.supported_commands().await.expect("commands")[0]["name"],
        "compact"
    );
    assert_eq!(handle.interrupt().await, Err(Error::Closed));
}

#[tokio::test]
async fn takes_several_messages_and_refuses_control_lines_from_the_prompt() {
    let mut query = Query::start(options("", &[]), Prompt::Stream).expect("start");
    let handle = query.handle();
    assert!(
        handle
            .send(json!({"type": "control_request", "request": {}}))
            .await
            .is_err()
    );
    let message = json!({"type": "user", "message": {"role": "user", "content": "a"}, "parent_tool_use_id": null});
    handle.send(message.clone()).await.expect("first");
    handle.send(message).await.expect("second");
    handle.end_input().await;
    let (messages, error) = drain(&mut query).await;
    assert_eq!(error, None);
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.kind() == MessageKind::Result)
            .count(),
        2
    );
}

#[tokio::test]
async fn reports_a_bad_exit_with_stderr() {
    let seen = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&seen);
    let mut o = options("crash", &[]);
    o.stderr = Some(Arc::new(move |s| sink.lock().expect("lock").push_str(s)));
    let mut query = Query::start(o, Prompt::Text("hi".into())).expect("start");
    let (_, error) = drain(&mut query).await;
    let text = error.expect("an error").to_string();
    assert_eq!(
        text,
        "Claude Code process exited with code 7. stderr: boom on purpose"
    );
    assert!(seen.lock().expect("lock").contains("boom on purpose"));
}

#[tokio::test]
async fn a_missing_program_is_a_spawn_error() {
    let o = Options {
        executable: "/no/such/claude".into(),
        ..Options::default()
    };
    let error = Query::start(o, Prompt::Stream).err().expect("an error");
    assert!(matches!(error, Error::Spawn(_)), "{error}");
}

#[tokio::test]
async fn abort_stops_a_child_that_ignores_a_closed_stdin() {
    let mut query = Query::start(options("hang", &[]), Prompt::Stream).expect("start");
    let pid = query.pid();
    assert!(alive(pid));
    let start = Instant::now();
    query.handle().abort();
    let (_, error) = drain(&mut query).await;
    assert_eq!(error, Some(Error::Aborted));
    // Two seconds of grace, then SIGTERM.
    assert!(start.elapsed() >= Duration::from_secs(2) && start.elapsed() < Duration::from_secs(6));
    assert!(!alive(pid));
}

/// ADR-0151: an emergency stop does not wait the usual seven seconds.
#[tokio::test]
async fn an_emergency_stop_ends_a_stubborn_child_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let program = std::env::temp_dir().join(format!("stubborn-{}", std::process::id()));
    std::fs::write(&program, "#!/bin/sh\ntrap '' TERM\nexec /bin/sleep 60\n").expect("write");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    for slow_first in [false, true] {
        let o = Options {
            executable: program.clone(),
            ..options("", &[])
        };
        let mut query = Query::start(o, Prompt::Stream).expect("start");
        let pid = query.pid();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let handle = query.handle();
        if slow_first {
            handle.abort();
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let start = Instant::now();
        handle.abort_now();
        let (_, error) = drain(&mut query).await;
        assert_eq!(error, Some(Error::Aborted));
        assert!(
            start.elapsed() < Duration::from_millis(3_500),
            "{:?}",
            start.elapsed()
        );
        assert!(!alive(pid));
    }
    std::fs::remove_file(&program).expect("remove");
}

#[tokio::test]
async fn dropping_the_run_stops_its_child() {
    let query = Query::start(options("hang", &[]), Prompt::Stream).expect("start");
    let pid = query.pid();
    drop(query);
    assert!(gone_within(pid, Duration::from_secs(6)).await);
}

/// A callback that fails or panics answers with an error, never with an allow.
#[tokio::test]
async fn failing_callbacks_answer_with_errors() {
    let tmp = common::TempDir::new("ask");
    let capture = tmp.path().join("stdin.jsonl");
    let mut o = options(
        "ask",
        &[("FAKE_CLAUDE_CAPTURE", &capture.display().to_string())],
    );
    o.can_use_tool = Some(can_use_tool(|r| async move {
        if r.tool_name() == "Write" {
            panic!("gate bug");
        }
        Ok(PermissionResult::Allow {
            updated_input: None,
            updated_permissions: None,
        })
    }));
    let failing = hook(|_, _| async { Err("hook bug".to_owned()) });
    o.hooks = vec![(
        "PreToolUse".into(),
        vec![HookMatcher {
            hooks: vec![failing],
            ..HookMatcher::default()
        }],
    )];
    let tool = Tool::new("boom", "Fails.", json!({"type": "object"}), |_| async {
        Err("tool bug".to_owned())
    });
    o.sdk_mcp_servers
        .push(McpServer::new("lab", "1", vec![tool]));
    let query = Query::start(o, Prompt::Stream).expect("start");
    let message = json!({"type": "user", "message": {"role": "user", "content": "a"}, "parent_tool_use_id": null});
    query.handle().send(message).await.expect("send");

    let start = Instant::now();
    let responses = loop {
        let found: Vec<Value> = common::json_lines(&capture)
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l["stdin"].as_str()?).ok())
            .filter(|m| m["type"] == "control_response")
            .map(|m| m["response"].clone())
            .collect();
        if found.len() == 4 || start.elapsed() > Duration::from_secs(10) {
            break found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let by_id = |id: &str| {
        responses
            .iter()
            .find(|r| r["request_id"] == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(by_id("q1")["subtype"], "error");
    assert_eq!(by_id("q2")["error"], "hook bug");
    let mcp = &by_id("q3")["response"]["mcp_response"]["result"];
    assert_eq!(
        mcp,
        &json!({"content": [{"type": "text", "text": "tool bug"}], "isError": true})
    );
    assert_eq!(
        by_id("q4")["error"],
        "Unsupported control request subtype: no_such_thing"
    );
}

fn guarded(mode: &str, capture: &std::path::Path) -> Options {
    let mut o = options(
        mode,
        &[("FAKE_CLAUDE_CAPTURE", capture.to_str().expect("utf-8 path"))],
    );
    o.hooks = vec![(
        "PreToolUse".into(),
        vec![HookMatcher {
            hooks: vec![hook(|_, _| async { Ok(json!({})) })],
            block_on_failure: true,
            ..HookMatcher::default()
        }],
    )];
    o
}

fn sent(capture: &std::path::Path) -> Vec<Value> {
    common::json_lines(capture)
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l["stdin"].as_str()?).ok())
        .collect()
}

#[tokio::test]
async fn a_hook_that_must_not_fail_open_says_so() {
    let dir = common::TempDir::new("hooks");
    let capture = dir.path().join("capture");
    let mut query =
        Query::start(guarded("", &capture), Prompt::Text("a".into())).expect("the program starts");
    let (_, error) = drain(&mut query).await;
    assert!(error.is_none(), "{error:?}");
    let sent = sent(&capture);
    let hooks = &sent[0]["request"]["hooks"]["PreToolUse"][0];
    assert_eq!(hooks["onFailure"], "block");
    assert_eq!(sent[1]["type"], "user");
}

/// A program that would let the call run gets no prompt.
#[tokio::test]
async fn a_program_that_ignores_a_failed_hook_gets_no_prompt() {
    for mode in ["old-hooks", "no-hooks"] {
        let dir = common::TempDir::new("hooks");
        let capture = dir.path().join("capture");
        let mut query = Query::start(guarded(mode, &capture), Prompt::Text("a".into()))
            .expect("the program starts");
        let (_, error) = drain(&mut query).await;
        let error = error.expect("an error").to_string();
        assert!(error.contains("hook"), "{mode}: {error}");
        let sent = sent(&capture);
        assert!(sent.iter().all(|m| m["type"] != "user"), "{mode}: {sent:?}");
    }
}
