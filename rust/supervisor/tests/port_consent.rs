//! `supervisor-m5-consent.test.ts`, the cases 176, 184 and 221: what a click
//! on a new-tab card opens. (98 and 240 need a real engine:
//! `port_engine.rs`.)

#![allow(clippy::unwrap_used)]

mod common;

use common::{Fake, PROJECT, World};
use marvin_supervisor::inbox::{Draft, build_raw_act};
use marvin_supervisor::perform::{Failed, Perform};
use serde_json::{Value, json};

fn posture() -> Value {
    json!({"model": "claude-sonnet-5", "advisorModel": null, "thinkingMode": "medium",
        "permissionStrategy": "gated", "mode": "plan", "personality": "marvin"})
}

fn new_tab(w: &World) -> Value {
    let because = json!({"code": "human-only", "label": "Opening a tab is the user's act",
        "rule": "§4.7 topology"});
    let mut draft = Draft::new(None, "new-tab", because, "shadow");
    draft.raw_act = build_raw_act(
        "new_session",
        &json!({"firstMessage": "Fix the flags page."}),
    );
    draft.new_tab = json!({"firstMessage": "Fix the flags page.",
        "tree": {"baseRef": "main", "baseSha": "abc", "mode": "worktree"},
        "posture": {"model": "claude-sonnet-5", "modelLabel": "Sonnet", "effort": "medium",
            "strategy": "gated", "mode": "plan"},
        "wider": [], "requestedBy": {"kind": "user-message", "ref": "r1",
            "at": "2027-01-15T08:00:00.000Z"}});
    draft.recommendation = json!({"actionId": "open", "text": "you asked"});
    draft.act = json!({"type": "new-tab", "requestId": "r1", "posture": posture(), "grounds": []});
    draft.ledger_id = Some("ledger-7".into());
    w.supervisor.add_inbox_item(PROJECT, draft).unwrap()
}

async fn click(w: &World, item: &Value, action: &str, edits: Value) -> Result<(), Failed> {
    let hands = Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: None,
        conversation: None,
    };
    w.supervisor
        .act_on_item(
            PROJECT,
            item["id"].as_str().unwrap(),
            action,
            &edits,
            &hands as &dyn Perform,
        )
        .await
        .map(|_| ())
}

#[tokio::test]
async fn open_passes_what_was_confirmed_unedited() {
    let w = World::new();
    let item = new_tab(&w);
    assert_eq!(item["ledgerId"], "ledger-7");
    click(&w, &item, "open", json!({})).await.unwrap();
    let opened = w.performed()[0]["openTab"].clone();
    assert_eq!(opened["first"], "Fix the flags page.");
    assert_eq!(opened["posture"], posture());
    assert_eq!(opened["edited"], false);
    assert_eq!(opened["ledger"], "ledger-7");
}

#[tokio::test]
async fn an_edit_may_narrow_and_rewrite_and_is_marked() {
    let w = World::new();
    let item = new_tab(&w);
    click(
        &w,
        &item,
        "edit",
        json!({"firstMessage": "Fix the flags page, tests first.", "posture": {"mode": "ask"}}),
    )
    .await
    .unwrap();
    let opened = w.performed()[0]["openTab"].clone();
    assert_eq!(opened["first"], "Fix the flags page, tests first.");
    let mut narrowed = posture();
    narrowed["mode"] = "ask".into();
    assert_eq!(opened["posture"], narrowed);
    assert_eq!(opened["edited"], true);
}

#[tokio::test]
async fn a_refused_worktree_leaves_the_card_open() {
    let w = World::new();
    let item = new_tab(&w);
    w.scene.world.lock().unwrap()["performError"] =
        json!({"status": 409, "code": "worktree-failed", "error": "not enough free disk"});
    let refused = click(&w, &item, "open", json!({})).await.unwrap_err();
    assert_eq!(
        (refused.status, refused.code.as_deref()),
        (409, Some("worktree-failed"))
    );
    let id = item["id"].as_str().unwrap();
    assert_eq!(
        w.supervisor.inbox_item(PROJECT, id).unwrap()["state"],
        "open"
    );
}
