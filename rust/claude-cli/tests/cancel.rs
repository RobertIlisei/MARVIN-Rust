//! A dropped callback future cleans up through its `CancelGuard`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_claude::{
    CancelGuard, HookMatcher, Options, PermissionResult, Prompt, Query, can_use_tool, hook,
};
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-claude");

/// A run whose permission question and hook both wait for ever; each tells
/// when it began to wait and when it was cleaned up.
async fn waiting(mode: &str) -> (Query, UnboundedReceiver<String>) {
    let (tell, told) = unbounded_channel::<String>();
    let note = move |name: &'static str| {
        let tell = tell.clone();
        async move {
            let _ = tell.send(format!("{name} waits"));
            let done = tell.clone();
            let _guard = CancelGuard::new(move || {
                let _ = done.send(format!("{name} cleaned up"));
            });
            std::future::pending::<()>().await;
        }
    };
    let mut o = Options {
        executable: FAKE.into(),
        env: Some(BTreeMap::from([(
            "FAKE_CLAUDE_MODE".to_owned(),
            mode.to_owned(),
        )])),
        ..Options::default()
    };
    let asked = note.clone();
    o.can_use_tool = Some(can_use_tool(move |_| {
        let wait = asked("gate");
        async move {
            wait.await;
            Ok(PermissionResult::Allow {
                updated_input: None,
                updated_permissions: None,
            })
        }
    }));
    let waits = hook(move |_, _| {
        let wait = note("hook");
        async move {
            wait.await;
            Ok(json!({}))
        }
    });
    o.hooks = vec![(
        "PreToolUse".into(),
        vec![HookMatcher {
            hooks: vec![waits],
            ..HookMatcher::default()
        }],
    )];
    let query = Query::start(o, Prompt::Stream).expect("start");
    let message = json!({"type": "user", "message": {"role": "user", "content": "a"}, "parent_tool_use_id": null});
    query.handle().send(message).await.expect("send");
    (query, told)
}

async fn next_two(told: &mut UnboundedReceiver<String>) -> Vec<String> {
    let mut two = Vec::new();
    for _ in 0..2 {
        let next = tokio::time::timeout(Duration::from_secs(10), told.recv()).await;
        two.push(next.expect("in time").expect("open"));
    }
    two.sort();
    two
}

#[tokio::test]
async fn cleans_up_when_the_program_withdraws_its_question() {
    let (_query, mut told) = waiting("withdraw").await;
    assert_eq!(next_two(&mut told).await, ["gate waits", "hook waits"]);
    assert_eq!(
        next_two(&mut told).await,
        ["gate cleaned up", "hook cleaned up"]
    );
}

#[tokio::test]
async fn cleans_up_when_the_run_is_aborted() {
    let (query, mut told) = waiting("ask").await;
    assert_eq!(next_two(&mut told).await, ["gate waits", "hook waits"]);
    query.handle().abort();
    assert_eq!(
        next_two(&mut told).await,
        ["gate cleaned up", "hook cleaned up"]
    );
}

#[test]
fn a_disarmed_guard_does_nothing() {
    let ran = Arc::new(Mutex::new(0));
    let count = |ran: &Arc<Mutex<i32>>| {
        let ran = Arc::clone(ran);
        CancelGuard::new(move || *ran.lock().expect("lock") += 1)
    };
    count(&ran).disarm();
    assert_eq!(*ran.lock().expect("lock"), 0);
    drop(count(&ran));
    assert_eq!(*ran.lock().expect("lock"), 1);
}
