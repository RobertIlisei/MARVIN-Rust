//! The standing merge and the queue's guard run a command of the user's
//! choice, so the file alone does not give one (ADR-0134): the approved card
//! and the ledger's line of the click say the same, or nothing runs.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;
mod merge_lab;

use std::path::PathBuf;

use engine_world::*;
use marvin_turns::answer::Hand;
use merge_lab::*;
use serde_json::{Value, json};

fn file(lab: &Lab, name: &str) -> PathBuf {
    lab.w.supervisor.dir(PROJECT).unwrap().join(name)
}

fn read(lab: &Lab, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file(lab, name)).unwrap()).unwrap()
}

fn write(lab: &Lab, name: &str, what: &Value) {
    std::fs::write(file(lab, name), what.to_string()).unwrap();
}

fn told(lab: &Lab, kind: &str) -> Vec<Value> {
    let mut all = lab.w.supervisor.open_inbox(PROJECT);
    all.retain(|i| i["queue"]["kind"] == kind);
    all
}

/// Nothing merges, and the user is told once with the reason.
async fn counts_for_nothing(lab: &Lab, tab: &Tab, why: &str) {
    let before = lab.tip("integration");
    for _ in 0..2 {
        assert!(lab.run().await.merged.is_empty(), "{why}");
    }
    assert_eq!(lab.tip("integration"), before);
    assert_eq!(lab.state_of(&tab.branch).await, "ready");
    let cards = told(lab, "merge-refused");
    assert_eq!(cards.len(), 1, "{why}: {cards:?}");
    let text = cards[0]["queue"]["text"].to_string();
    assert!(text.contains(why) && text.contains("again"), "{text}");
    assert_eq!(lab.lines("merge.unapproved").len(), 1);
    let view = lab.w.supervisor.merge_view(PROJECT)["authorisation"].clone();
    assert!(view["refused"].as_str().unwrap().contains(why), "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_authorisation_that_is_only_in_the_file_merges_nothing() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.w.start_supervisor(json!({}));
    let now = lab.w.supervisor.now_ms();
    write(
        &lab,
        "merge.json",
        &json!({"version": 1, "authorisation": {"target": "integration", "gate": "true",
            "timeoutMs": 60000, "holds": [], "approvedBy": "user", "timeZone": "UTC",
            "approvedAt": marvin_base::js::iso(now), "expiresAt": marvin_base::js::iso(now + 3_600_000)}}),
    );
    counts_for_nothing(&lab, &tab, "no card says").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_authorisation_that_was_changed_in_the_file_merges_nothing() {
    for (key, value) in [
        ("gate", json!("true")),
        ("holds", json!([])),
        ("expiresAt", json!(null)),
        ("target", json!("main")),
    ] {
        let lab = Lab::new();
        let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
        lab.authorise(json!({"holds": [{"pathGlob": "a.txt",
            "window": {"from": "00:00", "to": "00:01"}}], "gate": "exit 1"}));
        let mut m = read(&lab, "merge.json");
        m["authorisation"][key] = if value.is_null() {
            let later = lab.w.supervisor.now_ms() + 9 * 24 * 3_600_000;
            marvin_base::js::iso(later).into()
        } else {
            value
        };
        write(&lab, "merge.json", &m);
        let why = if key == "target" {
            "no card says"
        } else {
            "says something else"
        };
        counts_for_nothing(&lab, &tab, why).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_authorisation_that_was_taken_back_stays_so_when_its_file_returns() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    let kept = read(&lab, "merge.json");
    assert!(lab.w.supervisor.revoke_merge(PROJECT));
    write(&lab, "merge.json", &kept);
    counts_for_nothing(&lab, &tab, "you took it back").await;
    // Given anew it counts.
    lab.proposal(json!({}));
    assert_eq!(lab.run().await.merged, [tab.branch]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_without_its_line_in_the_ledger_gives_nothing() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    let ledger = file(&lab, "ledger.jsonl");
    let text = std::fs::read_to_string(&ledger).unwrap();
    let left: String = text
        .lines()
        .filter(|l| !l.contains("inbox.consent"))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(&ledger, left).unwrap();
    counts_for_nothing(&lab, &tab, "the ledger does not say").await;
}

/// The click over the route is enough: the pass finds every record there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_click_starts_the_merge_without_a_word_that_it_does_not_count() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.w.start_supervisor(json!({}));
    let ask = json!({"projectId": PROJECT, "action": "propose", "target": "integration",
        "gate": "exit 0", "validForHours": 1});
    let s = &lab.w.supervisor;
    let reply = s
        .merge_post(Some(&lab.w.token), Hand::User, ask.to_string().as_bytes())
        .await;
    assert_eq!(reply.status, 200);
    let asked: Value = serde_json::from_slice(&reply.body).unwrap();
    let click = json!({"projectId": PROJECT, "id": asked["itemId"], "actionId": "approve"});
    let reply = s
        .inbox_post(Some(&lab.w.token), Hand::User, click.to_string().as_bytes())
        .await;
    assert_eq!(reply.status, 200);
    lab.w
        .until("it merged", || {
            lab.record(&tab.branch)["status"] == "merged"
        })
        .await;
    assert!(told(&lab, "merge-refused").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guard_that_no_card_gave_does_not_run_and_holds_the_queue() {
    let lab = Lab::new();
    lab.w.start_supervisor(json!({}));
    let s = &lab.w.supervisor;
    assert_eq!(s.queue_guard(PROJECT), Ok(None));
    let forged = lab.mark("forged");
    s.set_guard(PROJECT, &format!("touch '{forged}'")).unwrap();
    let why = s.queue_guard(PROJECT).unwrap_err();
    assert!(why.contains("no card says"), "{why}");
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.proposal(json!({}));
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.record(&tab.branch)["code"], "guard");
    assert!(!std::path::Path::new(&forged).exists());
    let cards = told(&lab, "guard-refused");
    assert_eq!(cards.len(), 1, "{cards:?}");
    lab.w.guard("exit 0");
    assert_eq!(s.queue_guard(PROJECT), Ok(Some("exit 0".into())));
    assert_eq!(lab.run().await.merged, [tab.branch]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guard_that_was_taken_out_of_its_file_or_changed_holds_the_queue() {
    let lab = Lab::new();
    lab.w.start_supervisor(json!({}));
    lab.w.guard("exit 1");
    let s = &lab.w.supervisor;
    let mut q = read(&lab, "queue.json");
    q["guard"]["command"] = "exit 0".into();
    write(&lab, "queue.json", &q);
    let why = s.queue_guard(PROJECT).unwrap_err();
    assert!(why.contains("says something else"), "{why}");
    q["guard"] = Value::Null;
    write(&lab, "queue.json", &q);
    let why = s.queue_guard(PROJECT).unwrap_err();
    assert!(why.contains("not in its file"), "{why}");
    std::fs::remove_file(file(&lab, "queue.json")).unwrap();
    assert!(s.queue_guard(PROJECT).is_err());
}

/// The card says to approve the command again, so that must be possible.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guard_that_no_longer_counts_can_be_approved_again() {
    for by_verb in [false, true] {
        let lab = Lab::new();
        lab.w.start_supervisor(json!({}));
        let s = &lab.w.supervisor;
        let ask = json!({"projectId": PROJECT, "action": "propose-guard", "command": "exit 0"});
        let propose = async || {
            if by_verb {
                let said = lab.w.verbs().call("propose_guard", &ask).await;
                (!said.contains("already the approved guard")).then_some(())?;
                let mut cards = told(&lab, "guard");
                return cards.pop().map(|c| c["id"].clone());
            }
            let ask = ask.to_string();
            let reply = s.queue_post(Some(&lab.w.token), Hand::User, ask.as_bytes());
            let said: Value = serde_json::from_slice(&reply.body).unwrap();
            said.get("itemId").cloned()
        };
        let approve = async |id: Value| {
            let click = json!({"projectId": PROJECT, "id": id, "actionId": "approve"});
            let click = click.to_string();
            let reply = s
                .inbox_post(Some(&lab.w.token), Hand::User, click.as_bytes())
                .await;
            assert_eq!(reply.status, 200);
            assert_eq!(s.queue_guard(PROJECT), Ok(Some("exit 0".into())));
        };
        approve(propose().await.unwrap()).await;
        assert_eq!(
            propose().await,
            None,
            "it counts, so there is nothing to ask"
        );
        let mut q = read(&lab, "queue.json");
        q["guard"]["approvedAt"] = "2020-01-01T00:00:00.000Z".into();
        write(&lab, "queue.json", &q);
        assert!(s.queue_guard(PROJECT).is_err());
        let again = propose().await.expect("a card for the same command");
        approve(again).await;
    }
}
