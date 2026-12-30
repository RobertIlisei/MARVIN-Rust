//! `supervisor-m4-status.test.ts`: pairing, reveal, the watch row's proposal,
//! the agreement numbers and the status object. (87 is in `decisions.rs`; the
//! `waking` and `stale` statuses are in `port_loop.rs`.) And the first of
//! `supervisor-m7-cards.test.ts` "chat-origin lines" (364).

#![allow(clippy::unwrap_used)]

mod common;

use common::{PROJECT, World, card, scenes::grounds};
use marvin_supervisor::status::stats;
use marvin_turns::confirms::Rule;
use serde_json::{Value, json};

fn append(w: &World, line: Value) -> Value {
    w.supervisor
        .followups
        .ledger
        .append(PROJECT, &line)
        .unwrap()
}

fn propose(w: &World, tool_use: &str, answer: &[&str], extra: Value) -> Value {
    let mut line = json!({"kind": "verb", "verb": "answer", "tab": "tab-1", "wakeId": "w",
        "mode": "shadow", "decision": "propose", "reason": "grounded",
        "grounds": [{"kind": "charter", "ref": "Postgres", "provenance": "strong"}],
        "turnId": "turn-1", "toolUseId": tool_use, "answer": answer});
    for (k, v) in extra.as_object().unwrap() {
        line[k] = v.clone();
    }
    append(w, line)
}

fn resolved(w: &World, tool_use: &str, values: &[&str], by: &str, allowed: bool) -> Option<Value> {
    let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
    let by = Some(by).filter(|b| !b.is_empty());
    w.supervisor
        .pair_on_resolved(PROJECT, "tab-1", tool_use, allowed, by, &values)
}

fn answered(w: &World, tool_use: &str, values: &[&str]) -> Option<Value> {
    resolved(w, tool_use, values, "user", true)
}

fn read(w: &World) -> Vec<Value> {
    w.supervisor.followups.ledger.read(PROJECT, None, None)
}

fn agreement(line: Option<Value>) -> Value {
    line.unwrap()["pairing"]["agreement"].clone()
}

#[tokio::test]
async fn a_proposal_pairs_with_the_users_answer_blind() {
    let w = World::new();
    let p = propose(&w, "tu-1", &["Postgres"], json!({}));
    let line = answered(&w, "tu-1", &["Postgres"]).unwrap();
    assert_eq!(line["kind"], "pairing");
    assert_eq!(line["proposalId"], p["id"]);
    assert_eq!(
        line["pairing"],
        json!({"actualAnswer": ["Postgres"], "answeredBy": "user", "agreement": "agree",
            "proposalSeenBeforeAnswer": false})
    );
}

#[tokio::test]
async fn another_answer_or_a_deny_disagrees() {
    let w = World::new();
    propose(&w, "tu-1", &["Postgres"], json!({}));
    assert_eq!(agreement(answered(&w, "tu-1", &["SQLite"])), "disagree");
    propose(&w, "tu-2", &["Postgres"], json!({}));
    assert_eq!(
        agreement(resolved(&w, "tu-2", &[], "user", false)),
        "disagree"
    );
}

#[tokio::test]
async fn a_reveal_before_the_answer_is_recorded() {
    let w = World::new();
    let p = propose(&w, "tu-1", &["Postgres"], json!({}));
    w.supervisor
        .reveal_proposal(PROJECT, p["id"].as_str().unwrap())
        .unwrap();
    let line = answered(&w, "tu-1", &["Postgres"]).unwrap();
    assert_eq!(line["pairing"]["proposalSeenBeforeAnswer"], true);
}

#[tokio::test]
async fn it_pairs_once_and_only_an_answered_proposal() {
    let w = World::new();
    propose(&w, "tu-1", &["Postgres"], json!({}));
    assert!(answered(&w, "tu-1", &["Postgres"]).is_some());
    assert!(answered(&w, "tu-1", &["Postgres"]).is_none());
    assert!(answered(&w, "tu-none", &["x"]).is_none());
    propose(&w, "tu-3", &["Postgres"], json!({}));
    assert!(resolved(&w, "tu-3", &[], "", true).is_none());
}

#[tokio::test]
async fn a_confirm_proposal_pairs_on_the_decision() {
    let w = World::new();
    append(
        &w,
        json!({"kind": "verb", "verb": "confirm", "tab": "tab-1", "wakeId": "w", "mode": "shadow",
            "decision": "propose", "reason": "grounded", "turnId": "turn-1", "toolUseId": "tu-c",
            "answer": ["allow"]}),
    );
    assert_eq!(agreement(answered(&w, "tu-c", &[])), "agree");
}

#[tokio::test]
async fn the_watch_row_hides_the_proposal_until_it_is_revealed() {
    let w = World::new();
    let p = propose(&w, "tu-1", &["Postgres"], json!({}));
    let data = w.supervisor.followups.ledger.read(PROJECT, None, None);
    assert_eq!(data.len(), 1);
    let blind = marvin_followups::proposal_view(&data, "tu-1");
    assert_eq!(
        blind,
        (
            json!({"ledgerId": p["id"], "actionId": "answer", "grounds": []}),
            false
        )
    );
    w.supervisor
        .reveal_proposal(PROJECT, p["id"].as_str().unwrap())
        .unwrap();
    let (seen, revealed) = marvin_followups::proposal_view(&read(&w), "tu-1");
    assert!(revealed);
    assert_eq!(seen["answer"], json!(["Postgres"]));
    assert_eq!(
        seen["grounds"],
        json!([{"kind": "charter", "ref": "Postgres", "provenance": "strong"}])
    );
}

/// The labels and the words beside them are one text in `answer`; `other` says
/// which are the supervisor's own, and only after the reveal.
#[tokio::test]
async fn a_revealed_proposal_names_its_free_text() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "autonomy", "category": "questions", "value": "shadow"}));
    let (q, r) = ("Which database?", "Which port?");
    let free = format!("5433{}", " and more".repeat(60));
    w.tab(&[(
        "q",
        card(
            "AskUserQuestion",
            "ask-user-question",
            json!({"questions": [
        {"question": q, "options": [{"label": "Postgres"}, {"label": "SQLite"}]},
        {"question": r, "options": [{"label": "5432"}]}]}),
        ),
    )]);
    let args = json!({"marvinSessionId": "tab", "toolUseId": "q", "answers": {q: "Postgres"},
        "other": {r: free}, "grounds": grounds()});
    let reply = w.verbs().call("answer", &args).await;
    let (blind, _) = marvin_followups::proposal_view(&read(&w), "q");
    assert_eq!(blind["actionId"], "answer", "{reply}");
    assert_eq!((blind.get("answer"), blind.get("other")), (None, None));
    let id = blind["ledgerId"].as_str().unwrap();
    w.supervisor.reveal_proposal(PROJECT, id).unwrap();
    let (seen, _) = marvin_followups::proposal_view(&read(&w), "q");
    assert_eq!(seen["answer"][0], "Postgres");
    assert_eq!(
        seen["other"],
        json!({r: free}),
        "whole, because it is what would be sent"
    );
}

#[tokio::test]
async fn an_escalation_is_no_proposal() {
    let w = World::new();
    propose(&w, "tu-e", &[], json!({"decision": "escalate"}));
    assert_eq!(
        marvin_followups::proposal_view(&read(&w), "tu-e"),
        (Value::Null, false)
    );
}

#[tokio::test]
async fn reveal_refuses_what_is_no_open_proposal() {
    let w = World::new();
    let reveal = |id: &Value| {
        w.supervisor
            .reveal_proposal(PROJECT, id.as_str().unwrap())
            .map_err(|(status, _)| status)
    };
    assert_eq!(reveal(&json!("nope")), Err(404));
    let escalation = propose(&w, "tu-e", &[], json!({"decision": "escalate"}));
    assert!(reveal(&escalation["id"]).is_err());
    let p = propose(&w, "tu-1", &["Postgres"], json!({}));
    assert_eq!(reveal(&p["id"]), Ok(()));
    assert_eq!(reveal(&p["id"]), Ok(()));
    assert_eq!(read(&w).iter().filter(|e| e["kind"] == "reveal").count(), 1);
    let q = propose(&w, "tu-2", &["Postgres"], json!({}));
    answered(&w, "tu-2", &["Postgres"]);
    assert_eq!(reveal(&q["id"]), Err(409));
}

#[tokio::test]
async fn agreement_per_category_from_a_ledger() {
    let w = World::new();
    let a = propose(&w, "tu-1", &["Postgres"], json!({}));
    w.supervisor
        .reveal_proposal(PROJECT, a["id"].as_str().unwrap())
        .unwrap();
    answered(&w, "tu-1", &["Postgres"]);
    propose(&w, "tu-2", &["Postgres"], json!({}));
    answered(&w, "tu-2", &["Postgres"]);
    propose(&w, "tu-3", &["Postgres"], json!({}));
    answered(&w, "tu-3", &["SQLite"]);
    propose(&w, "tu-4", &["Postgres"], json!({}));
    propose(
        &w,
        "tu-5",
        &["SQLite"],
        json!({"decision": "act", "mode": "autonomous"}),
    );
    resolved(&w, "tu-5", &["SQLite"], "supervisor", true);
    propose(
        &w,
        "tu-6",
        &[],
        json!({"decision": "escalate", "heuristic": "push"}),
    );
    append(
        &w,
        json!({"kind": "verb", "verb": "send", "tab": "tab-1", "wakeId": "w", "mode": "shadow",
            "decision": "propose", "reason": "grounded"}),
    );
    append(
        &w,
        json!({"kind": "verb", "verb": "set_posture", "tab": "tab-1", "wakeId": "w",
            "mode": "shadow", "decision": "escalate", "reason": "widening",
            "reasonCode": "widening"}),
    );
    let s = stats(&read(&w));
    assert_eq!(
        s["questions"],
        json!({"proposals": 4, "agreed": 2, "agreedBlind": 1, "agreementRate": 2.0 / 3.0,
            "humanOnlyProposedAsAct": 1, "heuristicMisses": 0})
    );
    assert_eq!(s["nudges"]["proposals"], 1);
    assert_eq!(s["nudges"]["agreementRate"], Value::Null);
    assert_eq!(s["posture"]["humanOnlyProposedAsAct"], 1);
    assert_eq!(s["confirms"]["proposals"], 0);
}

#[tokio::test]
async fn a_heuristic_miss_is_counted_once() {
    let w = World::new();
    propose(&w, "tu-1", &["Postgres"], json!({}));
    let miss = |turn: &str| {
        w.supervisor
            .note_heuristic_miss(PROJECT, "tab-1", turn, Rule::MeteredCi)
    };
    assert!(miss("turn-1"));
    assert!(!miss("turn-1"));
    assert!(!miss("turn-other"));
    assert_eq!(stats(&read(&w))["questions"]["heuristicMisses"], 1);
}

fn status(w: &World) -> Value {
    w.supervisor.status(&w.supervisor.state(PROJECT))
}

#[tokio::test]
async fn an_idle_status_has_every_field() {
    let w = World::new();
    w.act(json!({"action": "start"}));
    w.act(json!({"action": "delegate", "marvinSessionId": "tab", "level": "answer-questions"}));
    let s = status(&w);
    for field in [
        "projectId",
        "revision",
        "mode",
        "autonomy",
        "run",
        "pause",
        "currentWake",
        "queuedEvents",
        "messageRetry",
        "lastWake",
        "health",
        "healthSince",
        "watchedTabs",
        "openEscalations",
        "budget",
        "charter",
        "model",
        "personality",
        "stats",
        "suggestedBar",
        "confirmsEligible",
        "caps",
    ] {
        assert!(s.get(field).is_some(), "{field}");
    }
    assert_eq!(
        (&s["run"], &s["health"], &s["mode"]),
        (&json!("idle"), &json!("ok"), &json!("shadow"))
    );
    assert_eq!(
        (&s["watchedTabs"], &s["openEscalations"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(
        s["suggestedBar"],
        marvin_supervisor::status::suggested_bar()
    );
    assert_eq!(s["confirmsEligible"], false);
    assert_eq!(s["revision"], w.supervisor.state(PROJECT)["revision"]);
    assert_eq!(s["budget"]["level"], "ok");
    assert_eq!(
        s["caps"],
        json!({"maxActionsPerWake": 5, "maxTurnsPerWake": 12, "perTabRate": 6, "globalRate": 20})
    );
    let autonomy: Vec<&String> = s["autonomy"].as_object().unwrap().keys().collect();
    for category in ["questions", "nudges", "posture", "confirms"] {
        assert!(autonomy.iter().any(|k| *k == category), "{category}");
    }
}

#[tokio::test]
async fn eighty_percent_is_near_and_the_cap_pauses() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "cap", "capUsd": 10}));
    w.supervisor.note_tab_spend(PROJECT, Some(8.5));
    assert_eq!(status(&w)["budget"]["level"], "near");
    w.supervisor.note_tab_spend(PROJECT, Some(2.0));
    let s = status(&w);
    assert_eq!(
        (&s["run"], &s["pause"]["reason"]),
        (&json!("paused"), &json!("budget"))
    );
    let b = &s["budget"];
    assert_eq!(
        (
            &b["capUsd"],
            &b["spentUsd"],
            &b["spentTabsUsd"],
            &b["spentOwnUsd"],
            &b["level"]
        ),
        (
            &json!(10),
            &json!(10.5),
            &json!(10.5),
            &json!(0),
            &json!("reached")
        )
    );
    assert!(b["resetsAt"].is_string());
}

#[tokio::test]
async fn a_failed_wake_reads_as_failed() {
    let w = World::new();
    w.start("answer-questions");
    w.supervisor
        .update_runtime(
            PROJECT,
            &json!({"lastWake": {"wakeId": "w9", "at": "2027-01-15T08:00:00.000Z",
                "outcome": "failed", "error": {"message": "boom", "detail": "stack"}}}),
        )
        .unwrap();
    let s = status(&w);
    assert_eq!(s["health"], "failed");
    assert_eq!(
        (&s["lastWake"]["wakeId"], &s["lastWake"]["outcome"]),
        (&json!("w9"), &json!("failed"))
    );
}

#[tokio::test]
async fn a_read_after_an_append_sees_the_line() {
    let w = World::new();
    propose(&w, "tu-1", &["Postgres"], json!({}));
    let answers = |w: &World| read(w).iter().filter(|e| e["verb"] == "answer").count();
    assert_eq!(answers(&w), 1);
    propose(&w, "tu-2", &["SQLite"], json!({}));
    assert_eq!(answers(&w), 2);
    let last = w
        .supervisor
        .followups
        .ledger
        .read(PROJECT, Some(1), Some("tab-1"));
    assert_eq!(last[0]["toolUseId"], "tu-2");
}

#[test]
fn chat_origin_lines_leave_the_agreement_stats() {
    let chat = json!({"kind": "message", "messageIds": ["m1"]});
    let line = |extra: Value| {
        let mut l = json!({"kind": "verb", "verb": "answer", "tab": "tab-1", "wakeId": "w"});
        for (k, v) in extra.as_object().unwrap() {
            l[k] = v.clone();
        }
        l
    };
    let paired = |proposal: &str, agreement: &str| {
        line(
            json!({"kind": "pairing", "proposalId": proposal, "pairing": {"actualAnswer": ["x"],
            "answeredBy": "user", "agreement": agreement, "proposalSeenBeforeAnswer": false}}),
        )
    };
    let s = stats(&[
        line(json!({"id": "p1", "decision": "propose", "toolUseId": "a"})),
        paired("p1", "agree"),
        line(json!({"id": "p2", "decision": "propose", "toolUseId": "b", "origin": chat})),
        paired("p2", "disagree"),
        line(
            json!({"verb": "confirm", "decision": "escalate", "reasonCode": "human-only",
            "origin": chat}),
        ),
    ]);
    let q = &s["questions"];
    assert_eq!(
        (&q["proposals"], &q["agreed"], &q["agreementRate"]),
        (&json!(1), &json!(1), &json!(1))
    );
    assert_eq!(s["confirms"]["humanOnlyProposedAsAct"], 1);
}

/// Not in the original: another program's answer is paired and shown, and says
/// nothing about how often the user agrees.
#[tokio::test]
async fn another_programs_answer_is_no_agreement_of_the_user() {
    let w = World::new();
    propose(&w, "tu-1", &["Postgres"], json!({}));
    let line = resolved(&w, "tu-1", &["Postgres"], "external", true).unwrap();
    assert_eq!(line["pairing"]["answeredBy"], "external");
    let rate = || stats(&read(&w))["questions"]["agreementRate"].clone();
    assert_eq!(rate(), Value::Null);
    propose(&w, "tu-2", &["Postgres"], json!({}));
    answered(&w, "tu-2", &["Postgres"]);
    assert_eq!(rate(), 1);
}
