//! One ordinary tab for one question (ADR-0155), on a real engine.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use engine_world::*;
use marvin_base::js;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

const QUESTION: &str = "Why does the nightly test fail since this morning?";

fn world() -> World {
    let w = World::new(scripts(json!([
        {"name": "look", "match": "Answer one question", "steps": [{"say": "Looking."}, {"hang": true}]},
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({"charter": "Postgres, not SQLite"}));
    w.tab("mine", "gated");
    w.begun("mine");
    w
}

async fn ask(w: &World, question: &str) -> String {
    let args = json!({"question": question, "reason": "the log does not say it",
        "grounds": [{"kind": "charter", "ref": "Postgres, not SQLite"}]});
    w.verbs().call("investigate", &args).await
}

fn cards(w: &World) -> Vec<Value> {
    let mut all = w.supervisor.open_inbox(PROJECT);
    all.retain(|i| i["kind"] == "new-tab");
    all
}

/// The tabs that are not the user's own one.
fn opened(w: &World) -> Vec<Value> {
    let metas = w.metas().into_iter().map(Value::from);
    metas.filter(|m| m["marvinSessionId"] != "mine").collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_investigation_is_a_card_and_then_one_tab_in_its_own_copy() {
    let w = world();
    let said = ask(&w, QUESTION).await;
    assert!(said.starts_with("Escalated"), "{said}");
    let card = cards(&w).remove(0);
    let first = card["newTab"]["firstMessage"].as_str().unwrap();
    assert!(first.contains(QUESTION), "{first}");
    assert!(first.contains("Do not fix it"), "{first}");
    assert_eq!(card["newTab"]["requestedBy"]["kind"], "supervisor");
    w.is_a_tab_card(&card["newTab"]);
    assert_eq!(card["recommendation"]["text"], "the log does not say it");
    let other = world();
    let secret = ["sk-ant-", &"a".repeat(40)].concat();
    let args = json!({"question": QUESTION, "reason": format!("{} {secret}", "b".repeat(480)),
        "grounds": [{"kind": "charter", "ref": "Postgres, not SQLite"}]});
    other.verbs().call("investigate", &args).await;
    let shown = cards(&other).remove(0)["recommendation"]["text"].to_string();
    assert!(
        shown.contains("bbbb") && !shown.contains("sk-ant"),
        "{shown}"
    );
    assert!(opened(&w).is_empty(), "nothing opens before the click");

    // One at a time, and one card for one question.
    assert!(
        ask(&w, "What else is slow?")
            .await
            .contains("waits for the user's click")
    );
    assert!(
        ask(&w, QUESTION)
            .await
            .contains("already has its tab or its card")
    );
    assert_eq!(cards(&w).len(), 1);

    w.approve("new-tab").await;
    w.until("the tab is there", || opened(&w).len() == 1).await;
    let tab = opened(&w).remove(0);
    assert_eq!(tab["tree"]["mode"], "worktree");
    // The posture of the user's tabs, and no wider one.
    assert_eq!(tab["posture"]["permissionStrategy"], "gated");
    let level =
        w.supervisor.state(PROJECT)["delegation"][tab["marvinSessionId"].as_str().unwrap()].clone();
    assert_eq!(level, "answer-questions");
    assert!(
        ask(&w, "What else is slow?")
            .await
            .contains("is open already")
    );
    assert!(
        ask(&w, QUESTION)
            .await
            .contains("already has its tab or its card")
    );
    assert_eq!(opened(&w).len(), 1);
}

/// The user's mandate for opening tabs, on.
async fn give_open(w: &World) {
    for mode in ["shadow", "on"] {
        let until = js::iso(w.supervisor.now_ms() + 3_600_000);
        let body = json!({"projectId": PROJECT, "action": "propose", "category": "open",
            "mode": mode, "perDay": 5, "expiresAt": until});
        let reply =
            w.supervisor
                .mandates_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
        assert_eq!(reply.status, 200);
        w.approve("queue").await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn under_the_users_mandate_it_opens_at_once_unless_the_question_is_theirs() {
    let w = world();
    give_open(&w).await;
    // A question about an act of the user's stays a card.
    let said = ask(&w, "Why does the push to the main branch fail?").await;
    assert!(said.starts_with("Escalated"), "{said}");
    let id = cards(&w).remove(0)["id"].clone();
    let no = json!({"projectId": PROJECT, "id": id, "actionId": "dismiss"}).to_string();
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, no.as_bytes())
        .await;
    assert_eq!(reply.status, 200);

    let said = ask(&w, QUESTION).await;
    assert!(
        said.starts_with("Done under the user's mandate"),
        "{said}\n{}",
        w.dump()
    );
    assert_eq!(opened(&w).len(), 1);
    assert!(cards(&w).is_empty());
    let ledger = w.ledger();
    let of = |kind: &str| {
        ledger.iter().position(|l| {
            l["verb"] == "investigate" && l["kind"] == kind && !l["mandateId"].is_null()
        })
    };
    assert!(of("verb").is_some(), "{}", w.dump());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_with_a_secret_or_without_words_opens_nothing() {
    let w = world();
    let secret = format!("Why is {} refused?", ["sk-ant-", &"a".repeat(40)].concat());
    for question in ["", "  ", secret.as_str(), &"a".repeat(2_001)] {
        let said = ask(&w, question).await;
        assert!(said.starts_with("Refused"), "{said}");
    }
    w.state_edit(|s| s["mode"] = "off".into());
    assert!(cards(&w).is_empty());
}
