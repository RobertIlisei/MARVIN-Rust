//! Lines the program's own JSON writer can produce and a strict reader refuses.
//! None of them may be lost in silence.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use marvin_claude::{
    Error, Message, MessageKind, Options, PermissionResult, Prompt, Query, can_use_tool,
};
use serde_json::{Value, json};

mod common;
use common::{TempDir, json_lines};

struct Run {
    asked: Vec<Value>,
    answers: Vec<Value>,
    messages: Vec<Result<Message, Error>>,
}

/// A program that answers `initialize`, writes `lines`, keeps what it is told
/// and, if `end` is set, finishes with a result.
async fn run(lines: &[Vec<u8>], answers: usize, end: bool) -> Run {
    let dir = TempDir::new("odd");
    let at = dir.path().display();
    let mut output = Vec::new();
    for line in lines {
        output.extend_from_slice(line);
        output.push(b'\n');
    }
    std::fs::write(dir.path().join("lines"), output).unwrap();
    let mut script = format!(
        "#!/bin/sh\nread -r init\n\
         echo '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"marvin_1\",\"response\":{{}}}}}}'\n\
         cat '{at}/lines'\n"
    );
    for _ in 0..answers {
        script.push_str(&format!(
            "read -r a; printf '%s\\n' \"$a\" >> '{at}/answers'\n"
        ));
    }
    if end {
        script.push_str("echo '{\"type\":\"result\",\"subtype\":\"success\"}'\ncat >/dev/null\n");
    } else {
        script.push_str("cat >/dev/null\n");
    }
    let program = dir.path().join("claude");
    std::fs::write(&program, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let options = Options {
        executable: program,
        can_use_tool: Some(can_use_tool(move |request| {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Value::Object(request.request));
            async {
                Ok(PermissionResult::Deny {
                    message: "no".into(),
                    interrupt: false,
                })
            }
        })),
        ..Options::default()
    };
    let mut query = Query::start(options, Prompt::Stream).unwrap();
    let handle = query.handle();
    let mut messages = Vec::new();
    let finished = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(message) = query.next().await {
            let done = message
                .as_ref()
                .is_ok_and(|m| m.kind() == MessageKind::Result);
            messages.push(message);
            if done {
                handle.end_input().await;
            }
        }
    })
    .await;
    assert!(finished.is_ok(), "the run never ended");
    Run {
        asked: asked.lock().unwrap_or_else(PoisonError::into_inner).clone(),
        answers: json_lines(&dir.path().join("answers")),
        messages,
    }
}

fn question(command: &str) -> String {
    format!(
        r#"{{"type":"control_request","request_id":"q1","request":{{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1","input":{command}}}}}"#
    )
}

#[tokio::test]
async fn a_question_a_strict_reader_refuses_is_still_asked() {
    let deep = format!(
        r#"{{"command":"x","a":{}1{}}}"#,
        "[".repeat(500),
        "]".repeat(500)
    );
    let mut bad_utf8 = question(r#"{"command":"echo XX"}"#).into_bytes();
    let at = bad_utf8.windows(2).position(|w| w == b"XX").unwrap();
    bad_utf8[at] = 0xff;
    bad_utf8[at + 1] = 0xfe;
    for (name, line, command) in [
        (
            "half a surrogate pair",
            question(r#"{"command":"echo \ud83d"}"#).into_bytes(),
            "echo \u{fffd}",
        ),
        (
            "a low half alone",
            question(r#"{"command":"echo \udc00 \ud83d\ude00 \\ud800"}"#).into_bytes(),
            "echo \u{fffd} \u{1f600} \\ud800",
        ),
        ("deep nesting", question(&deep).into_bytes(), "x"),
        (
            "a number past the largest",
            question(r#"{"command":"echo","timeout":-1e999}"#).into_bytes(),
            "echo",
        ),
        ("bytes that are no text", bad_utf8, "echo \u{fffd}\u{fffd}"),
    ] {
        let run = run(&[line], 1, true).await;
        assert_eq!(run.asked.len(), 1, "{name}");
        assert_eq!(run.asked[0]["input"]["command"], command, "{name}");
        assert_eq!(run.answers[0]["response"]["request_id"], "q1", "{name}");
    }
}

#[tokio::test]
async fn a_result_with_half_a_pair_ends_the_turn() {
    let line = br#"{"type":"result","subtype":"success","result":"cut \ud83d"}"#.to_vec();
    let run = run(&[line], 0, false).await;
    let result = run.messages[0].as_ref().unwrap();
    assert_eq!(result.result_text(), Some("cut \u{fffd}"));
}

#[tokio::test]
async fn a_question_that_cannot_be_read_is_answered_with_an_error() {
    let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
    for line in [
        question(&format!(r#"{{"a":{deep}}}"#)),
        question(r#"{"command": nonsense}"#),
    ] {
        let run = run(&[line.into_bytes()], 1, true).await;
        assert!(run.asked.is_empty());
        let response = &run.answers[0]["response"];
        assert_eq!(response["subtype"], "error", "{response}");
        assert_eq!(response["request_id"], "q1", "{response}");
    }
}

#[tokio::test]
async fn any_other_line_that_cannot_be_read_ends_the_turn_with_an_error() {
    for line in [
        r#"{"type":"result","subtype":"succ"#.to_owned(),
        r#"{"type":"control_request","request":{"request_id":"inner"}, "#.to_owned(),
    ] {
        let run = run(&[line.into_bytes()], 0, false).await;
        let last = run.messages.last().expect("an end");
        assert!(
            matches!(last, Err(e) if e.to_string().contains("cannot be read")),
            "{last:?}"
        );
        assert!(run.answers.is_empty());
    }
}

#[tokio::test]
async fn what_is_no_protocol_line_is_passed_over() {
    let lines: Vec<Vec<u8>> = ["", "warning: something", "null", "[1]", "5"]
        .iter()
        .map(|l| l.as_bytes().to_vec())
        .collect();
    let run = run(&lines, 0, true).await;
    assert_eq!(run.messages.len(), 1);
    assert_eq!(
        run.messages[0].as_ref().unwrap().json()["type"],
        json!("result")
    );
}
