//! Hooks are called in the order their requests were written, and one that
//! hangs or panics holds up none of the others.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use marvin_claude::{HookMatcher, MessageKind, Options, Prompt, Query, hook};
use serde_json::{Value, json};

mod common;
use common::{TempDir, json_lines};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_hook_requests_is_called_in_the_order_of_its_lines() {
    const BURST: usize = 200;
    let dir = TempDir::new("order");
    let at = dir.path().display();
    let lines: String = (0..BURST)
        .map(|n| {
            format!(
                "{}\n",
                json!({"type": "control_request", "request_id": format!("q{n}"),
                       "request": {"subtype": "hook_callback", "callback_id": "hook_0",
                                   "input": {"n": n}}})
            )
        })
        .collect();
    std::fs::write(dir.path().join("lines"), lines).unwrap();
    // Two of them answer nothing: the first panics, the second never ends.
    let answers = BURST - 1;
    let script = format!(
        "#!/bin/sh\nread -r init\n\
         echo '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"marvin_1\",\"response\":{{}}}}}}'\n\
         cat '{at}/lines'\n\
         i=0; while [ $i -lt {answers} ]; do read -r a; printf '%s\\n' \"$a\" >> '{at}/answers'; i=$((i+1)); done\n\
         echo '{{\"type\":\"result\",\"subtype\":\"success\"}}'\ncat >/dev/null\n"
    );
    let program = dir.path().join("claude");
    std::fs::write(&program, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let called = Arc::new(Mutex::new(Vec::new()));
    let seen = called.clone();
    let recording = hook(move |input, _| {
        let n = input["n"].as_u64().unwrap_or_default();
        seen.lock().unwrap_or_else(PoisonError::into_inner).push(n);
        assert!(n != 0, "a hook that panics where it is called");
        async move {
            if n == 1 {
                std::future::pending::<()>().await;
            }
            Ok(json!({}))
        }
    });
    let options = Options {
        executable: program,
        hooks: vec![(
            "PreToolUse".into(),
            vec![HookMatcher {
                hooks: vec![recording],
                ..HookMatcher::default()
            }],
        )],
        ..Options::default()
    };
    let mut query = Query::start(options, Prompt::Stream).unwrap();
    let handle = query.handle();
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(message) = query.next().await {
            if message.unwrap().kind() == MessageKind::Result {
                handle.end_input().await;
            }
        }
    })
    .await
    .expect("the hanging hook held up the others");

    let called = called
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(called, (0..BURST as u64).collect::<Vec<_>>());
    let answers: Vec<Value> = json_lines(&dir.path().join("answers"));
    let first = answers
        .iter()
        .find(|a| a["response"]["request_id"] == "q0")
        .unwrap();
    assert_eq!(first["response"]["subtype"], "error", "{first}");
}
