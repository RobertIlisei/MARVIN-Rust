//! What waits for the user is said again until it is settled (ADR-0152), on a
//! real engine.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::sync::atomic::Ordering;

use engine_world::*;
use marvin_base::{js, tz};
use marvin_sessions::meta;
use marvin_supervisor::inbox::Draft;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

const HOUR: i64 = 60;

fn later(w: &World, minutes: i64) {
    w.ahead.0.fetch_add(minutes * 60_000, Ordering::SeqCst);
}

/// One look, and what it said on the feed.
fn look(w: &World) -> Vec<Value> {
    let mut feed = w.engine.turns.feed(PROJECT);
    w.supervisor.remind(PROJECT);
    let mut out = Vec::new();
    while let Some(event) = feed.try_recv() {
        if event.name == "supervisor.reminder" {
            out.push((*event.data).clone());
        }
    }
    out
}

fn card(w: &World, label: &str) -> String {
    let because = json!({"code": "human-only", "label": label, "rule": "ADR-0151"});
    let draft = Draft::new(None, "queue", because, "shadow");
    let item = w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
    item["id"].as_str().unwrap().to_string()
}

fn set(w: &World, hand: Hand, to: Value) -> u16 {
    let body = json!({"reminders": to}).to_string();
    w.supervisor
        .reminders_post(Some(&w.token), hand, body.as_bytes())
        .status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_is_said_again_less_and_less_often_until_it_is_settled() {
    let w = World::new(json!([]));
    w.start_supervisor(json!({}));
    let id = card(&w, "A merge needs you");
    let wakes = || w.ledger().iter().filter(|l| l["kind"] == "wake").count();
    let before = wakes();
    later(&w, HOUR - 1);
    assert!(look(&w).is_empty());
    later(&w, 1);
    let said = look(&w);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0]["text"], "Something has waited for you for 1 h.");
    // What the card says is for the holder of the token.
    assert!(!said[0].to_string().contains("A merge needs you"));
    assert_eq!(said[0]["items"][0]["id"], id.as_str());
    assert!(look(&w).is_empty(), "once is once");
    // Two hours, then four.
    later(&w, 2 * HOUR - 1);
    assert!(look(&w).is_empty());
    later(&w, 1);
    assert_eq!(look(&w)[0]["items"][0]["times"], 2);

    // What was said is kept over a restart.
    let w = w.restarted();
    later(&w, 4 * HOUR - 1);
    assert!(look(&w).is_empty());
    later(&w, 1);
    assert_eq!(look(&w)[0]["items"][0]["times"], 3);

    let no = json!({"projectId": PROJECT, "id": id, "actionId": "dismiss"}).to_string();
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, no.as_bytes())
        .await;
    assert_eq!(reply.status, 200);
    later(&w, 48 * HOUR);
    assert!(look(&w).is_empty());
    let wakes = w.ledger().iter().filter(|l| l["kind"] == "wake").count();
    assert_eq!(wakes, before, "no model is woken for it");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_said_in_quiet_hours_and_it_comes_after_them() {
    let w = World::new(json!([]));
    w.start_supervisor(json!({}));
    card(&w, "One");
    card(&w, "Two");
    let clock = |minutes: i64| {
        let at = tz::here().local_of(w.supervisor.now_ms()) / 60_000 + minutes;
        let at = at.rem_euclid(24 * 60);
        format!("{:02}:{:02}", at / 60, at % 60)
    };
    let quiet = json!({"quiet": {"from": clock(30), "to": clock(180)}});
    for hand in [Hand::External, Hand::Unkeyed] {
        assert_eq!(set(&w, hand, quiet.clone()), 403);
    }
    assert_eq!(set(&w, Hand::User, json!({"afterMinutes": 0})), 400);
    assert_eq!(set(&w, Hand::User, quiet), 200);
    later(&w, 90);
    assert!(look(&w).is_empty());
    later(&w, 95);
    let said = look(&w);
    assert_eq!(said.len(), 1, "one text for all that waits");
    assert_eq!(said[0]["items"].as_array().unwrap().len(), 2);
    // And never, when the user wants none.
    assert_eq!(set(&w, Hand::User, json!({"afterMinutes": null})), 200);
    later(&w, 48 * HOUR);
    assert!(look(&w).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tabs_open_question_is_said_again_too() {
    let w = World::new(scripts(json!([
        {"name": "tab", "match": "Ask me", "steps": [
            {"tool": "AskUserQuestion", "id": "q1", "input": {"questions": [{"question": QUESTION,
                "header": "Which", "multiSelect": false,
                "options": [{"label": "a", "description": ""}, {"label": "b", "description": ""}]}]}},
            {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    w.tab("asks", "gated");
    w.tab("ended", "gated");
    let raised = json!({"kind": "prose-question", "excerpt": "SECRET WORDS", "turnId": "t",
        "since": js::iso(w.supervisor.now_ms())});
    let patch = [("attention", Some(raised))];
    meta::update_session_meta(&w.engine.data, PROJECT, "ended", &patch, 1).unwrap();
    w.turn("asks", "Ask me");
    w.until("the card is open", || {
        let live = w.engine.turns.live_in(PROJECT);
        live.iter()
            .any(|t| !w.engine.confirms.open(&t.turn).is_empty())
    })
    .await;
    later(&w, HOUR + 1);
    let said = look(&w);
    let sessions: Vec<&str> = said[0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["sessionId"].as_str().unwrap())
        .collect();
    assert_eq!(sessions.len(), 2, "{said:?}");
    assert!(sessions.contains(&"asks") && sessions.contains(&"ended"));
    assert!(!said[0].to_string().contains("SECRET WORDS"));
    // A tab the user works in again waits no more.
    meta::update_session_meta(&w.engine.data, PROJECT, "ended", &[("attention", None)], 1).unwrap();
    later(&w, 3 * HOUR);
    assert_eq!(look(&w)[0]["items"].as_array().unwrap().len(), 1);
    w.runtime.stop();
}
