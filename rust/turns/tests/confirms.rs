//! `confirm-registry-timeout.test.ts` and `confirm-registry-list.test.ts`.

use std::time::Duration;

use marvin_claude::PermissionResult;
use marvin_turns::confirms::{Card, Confirms, PendingCard, Rule, excerpt, timeout_from};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

fn card(turn: &str, tool_use: &str, tool: &str, input: Value) -> Card {
    Card {
        turn: turn.into(),
        tool_use: tool_use.into(),
        tool_name: tool.into(),
        input,
        raised_by: None,
        timeout: None,
        timeout_message: None,
    }
}

fn allow() -> PermissionResult {
    PermissionResult::Allow {
        updated_input: Some(json!({})),
        updated_permissions: None,
    }
}

fn waiting(pending: PendingCard) -> JoinHandle<PermissionResult> {
    tokio::spawn(pending.answer())
}

fn denial(result: PermissionResult) -> String {
    match result {
        PermissionResult::Deny {
            message,
            interrupt: false,
        } => message,
        other => panic!("not a denial: {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn a_card_with_a_timeout_is_denied_when_it_passes() {
    let confirms = Confirms::default();
    let mut c = card("t", "u", "Bash", json!({}));
    c.timeout = Some(Duration::from_secs(300));
    let answer = waiting(confirms.ask(c));
    tokio::time::sleep(Duration::from_secs(299)).await;
    assert!(!answer.is_finished());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        denial(answer.await.expect("task")),
        "Auto-denied — no user response within 300s."
    );
    assert!(!confirms.resolve("t", "u", allow()));
}

#[tokio::test(start_paused = true)]
async fn a_card_without_a_timeout_waits_for_the_person() {
    let confirms = Confirms::default();
    let answer = waiting(confirms.ask(card("t", "u", "AskUserQuestion", json!({}))));
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert!(!answer.is_finished());
    assert!(confirms.resolve("t", "u", allow()));
    assert!(matches!(
        answer.await.expect("task"),
        PermissionResult::Allow { .. }
    ));
}

#[tokio::test(start_paused = true)]
async fn an_answered_card_is_not_answered_again_by_its_timer() {
    let confirms = Confirms::default();
    let mut c = card("t", "u", "Bash", json!({}));
    c.timeout = Some(Duration::from_secs(300));
    let pending = confirms.ask(c);
    assert!(confirms.resolve("t", "u", allow()));
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(matches!(
        pending.answer().await,
        PermissionResult::Allow { .. }
    ));
    assert!(!confirms.resolve("t", "u", allow()));
}

#[tokio::test]
async fn cards_list_oldest_first_and_go_as_they_are_answered() {
    let confirms = Confirms::default();
    let first = confirms.ask(card("t", "u1", "Bash", json!({})));
    let second = confirms.ask(card("t", "u2", "AskUserQuestion", json!({})));
    let listed = |c: &Confirms| {
        c.open("t")
            .into_iter()
            .map(|p| (p.tool_use, p.tool_name))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        listed(&confirms),
        [
            ("u1".into(), "Bash".into()),
            ("u2".into(), "AskUserQuestion".into())
        ]
    );
    let no = PermissionResult::Deny {
        message: "no".into(),
        interrupt: false,
    };
    assert!(confirms.resolve("t", "u1", no));
    assert_eq!(denial(first.answer().await), "no");
    assert_eq!(listed(&confirms).len(), 1);
    confirms.clear("t");
    assert!(listed(&confirms).is_empty());
    assert_eq!(
        denial(second.answer().await),
        "turn aborted before user confirmed"
    );
}

#[tokio::test]
async fn payloads_are_kept_for_a_late_window_in_the_order_raised() {
    let confirms = Confirms::default();
    let _a = confirms.ask(card("t", "u1", "Bash", json!({"command": "ls"})));
    let _b = confirms.ask(card("t", "u2", "AskUserQuestion", json!({})));
    let _c = confirms.ask(card("t", "u3", "Edit", json!({})));
    assert!(confirms.payloads("t").is_empty());
    assert!(confirms.attach_payload("t", "u2", json!({"toolUseId": "u2"})));
    assert!(confirms.attach_payload("t", "u1", json!({"toolUseId": "u1"})));
    assert!(!confirms.attach_payload("t", "nope", json!({})));
    let ids = |c: &Confirms| {
        c.payloads("t")
            .iter()
            .map(|p| p["toolUseId"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&confirms), [json!("u1"), json!("u2")]);
    confirms.resolve("t", "u1", allow());
    assert_eq!(ids(&confirms), [json!("u2")]);
    assert_eq!(confirms.original_input("t", "u3"), Some(json!({})));
    confirms.clear("t");
    assert!(ids(&confirms).is_empty());
}

#[tokio::test]
async fn a_listed_card_has_one_line_and_the_reason_once_announced() {
    let confirms = Confirms::default();
    let mut c = card("t", "u1", "Bash", json!({"command": "rm -rf build"}));
    c.raised_by = Some(Rule::Gated);
    let _a = confirms.ask(c);
    assert_eq!(confirms.open("t")[0].excerpt, None);
    confirms.attach_payload(
        "t",
        "u1",
        json!({"input": {"command": "rm   -rf\n build"}, "reason": "destructive"}),
    );
    let listed = confirms.open("t")[0].to_json();
    assert_eq!(listed["excerpt"], "rm -rf build");
    assert_eq!(listed["reason"], "destructive");
    assert_eq!(listed["raisedBy"], "gated");
    assert_eq!(
        excerpt(&json!({"input": {"questions": [{"question": "Ship it?"}]}})).as_deref(),
        Some("Ship it?")
    );
    assert_eq!(
        excerpt(&json!({"input": {"file_path": "/a/b.ts"}})).as_deref(),
        Some("/a/b.ts")
    );
    assert_eq!(excerpt(&Value::Null), None);
    let long = excerpt(&json!({"title": "x".repeat(200)})).expect("title");
    assert_eq!(long, format!("{}…", "x".repeat(157)));
    assert!(confirms.open("never").is_empty());
}

/// Plan 5.2 point 8 and the safety rule: whatever becomes of a card other than
/// an answer is not a permission.
#[tokio::test]
async fn a_dropped_or_replaced_card_is_not_a_permission() {
    let confirms = Confirms::default();
    drop(confirms.ask(card("t", "u", "Bash", json!({}))));
    assert!(confirms.open("t").is_empty());
    assert!(!confirms.resolve("t", "u", allow()));

    let old = confirms.ask(card("t", "u", "Bash", json!({})));
    let new = confirms.ask(card("t", "u", "Bash", json!({})));
    assert_eq!(
        denial(old.answer().await),
        "turn aborted before user confirmed"
    );
    assert_eq!(
        confirms.open("t").len(),
        1,
        "the old one left the new alone"
    );
    assert!(confirms.resolve("t", "u", allow()));
    assert!(matches!(new.answer().await, PermissionResult::Allow { .. }));
}

#[test]
fn the_timeout_variable() {
    assert_eq!(timeout_from(None), Some(Duration::from_secs(300)));
    assert_eq!(
        timeout_from(Some("nonsense")),
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        timeout_from(Some("1500")),
        Some(Duration::from_millis(1500))
    );
    assert_eq!(timeout_from(Some("0")), None);
}
