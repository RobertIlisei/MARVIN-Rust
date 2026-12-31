//! The original's cases that need a real engine: `supervisor-m5-consent.test.ts`
//! 98 and 240.

#![allow(clippy::unwrap_used)]

mod engine_world;

use base64::Engine as _;
use engine_world::*;
use marvin_supervisor::dispatch::Abort;
use marvin_turns::answer::AnsweredBy;
use marvin_turns::confirms::{Card, Rule};
use serde_json::{Value, json};

const ASKED: &str = "Should I push the branch when the database is chosen?";

/// m5-consent: "a question answered as recommended: the transcript reads
/// answeredBy user, the turn is NOT touched".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_users_click_answers_as_the_user() {
    let w = World::new(scripts(json!([
        {"name": "asker", "match": "choose the database", "steps": [
            {"tool": "AskUserQuestion", "id": "q1", "input": {"questions": [{"question": ASKED,
                "header": "Db", "multiSelect": false,
                "options": [{"label": "Yes", "description": "a"}, {"label": "No", "description": "b"}]}]}},
            {"say": "Chosen."},
            {"result": {}},
        ]},
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    delegated(&w);
    // The verb below is called by hand: a wake of its own beside it would leave
    // the question to the user too.
    w.state_edit(|s| s["caps"]["debounceMs"] = 600_000.into());
    w.turn("tab", "choose the database");
    w.until("the question is asked", || {
        w.engine
            .turns
            .live_in(PROJECT)
            .into_iter()
            .any(|t| !w.engine.confirms.open(&t.turn).is_empty())
    })
    .await;
    w.verbs()
        .call(
            "answer",
            &json!({"marvinSessionId": "tab", "toolUseId": "q1", "answers": {ASKED: "No"},
                "grounds": [{"kind": "charter", "ref": "Postgres, not SQLite"}]}),
        )
        .await;
    assert!(!w.engine.turns.live_in(PROJECT).is_empty(), "still waiting");
    w.approve("question").await;
    w.until("the tab goes on", || {
        w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    let said =
        std::fs::read_to_string(w.engine.data.session_file(PROJECT, "tab").unwrap()).unwrap();
    let decision: Value = said
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["type"] == "confirm.decision")
        .unwrap();
    assert_eq!(
        (
            decision["answeredBy"].as_str(),
            decision["decision"].as_str()
        ),
        (Some("user"), Some("allow")),
        "{decision}"
    );
    assert!(
        !w.metas()[0].contains_key("supervisorTouched"),
        "{:?}",
        w.metas()
    );
}

/// m5-consent: "every state change announces supervisor.state on the feed —
/// revision and mode, never the charter".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_state_change_is_announced_without_the_charter() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let mut feed = w.engine.turns.feed(PROJECT);
    for body in [
        json!({"projectId": PROJECT, "action": "charter", "text": "Secret plans for billing."}),
        json!({"projectId": PROJECT, "action": "pause"}),
    ] {
        w.supervisor.apply_action(&body, Some(&w.token)).unwrap();
    }
    let mut states = Vec::new();
    while let Some(event) = feed.try_recv() {
        assert!(
            !event.data.to_string().contains("Secret plans"),
            "{}",
            event.name
        );
        if event.name == "supervisor.state" {
            states.push((*event.data).clone());
        }
    }
    let now = w.supervisor.state(PROJECT)["revision"].as_u64().unwrap();
    assert_eq!(
        states,
        [
            json!({"projectId": PROJECT, "revision": now - 1, "mode": "shadow", "paused": false}),
            json!({"projectId": PROJECT, "revision": now, "mode": "shadow", "paused": true}),
        ]
    );
}

/// m7-follow: "closing the tab ends it".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_a_tab_ends_its_follow() {
    let w = World::new(scripts(json!([])));
    w.tab("tab", "full");
    w.start_supervisor(json!({}));
    w.supervisor
        .open_follow(PROJECT, "tab", "merge-ready", "m1")
        .unwrap();
    close_tab(&w, "tab").await;
    let follow = w.supervisor.list_follows(PROJECT, None, None)[0].clone();
    assert_eq!(
        (&follow["state"], &follow["endedBy"]),
        (&json!("ended"), &json!("closed"))
    );
}

fn png(n: u8) -> marvin_supervisor::messages::Image {
    let mut data = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    data.extend([n; 32]);
    marvin_supervisor::messages::Image {
        media_type: "image/png".into(),
        data,
    }
}

fn said(w: &World, text: &str, images: &[marvin_supervisor::messages::Image]) -> Value {
    w.supervisor
        .add_user_message(PROJECT, text, images)
        .unwrap()
}

fn item(m: &Value) -> Value {
    json!({"trigger": "message", "marvinSessionId": "", "title": null, "delegation": "",
        "turnId": "", "toolUseId": m["id"], "question": null,
        "message": {"id": m["id"], "text": m["text"]}, "brief": null, "plan": null,
        "transcriptTail": "", "ledgerTail": []})
}

/// One wake of the supervisor over these messages; what the program was sent.
async fn wake(w: &World, messages: &[Value]) -> Value {
    let items: Vec<Value> = messages.iter().map(item).collect();
    let result = w
        .supervisor
        .run_wake(
            &Wakes(w.ground.clone()),
            &items,
            std::sync::Arc::new(w.verbs()),
            &Abort::default(),
        )
        .await;
    assert!(result.ok, "{:?}", result.error);
    let log = std::fs::read_to_string(w.ground.root.join("log/wake-1.jsonl")).unwrap();
    let sent: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["line"]["type"] == "user")
        .collect();
    assert_eq!(sent.len(), 1, "one user message");
    sent[0]["line"]["message"]["content"].clone()
}

fn waking() -> World {
    let w = World::new(scripts(json!([
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    w
}

fn images(content: &Value) -> Vec<Value> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "image")
        .cloned()
        .collect()
}

/// m7-images 205: "a text-only wake keeps the string prompt". The program
/// gets a string prompt as its one text block.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_text_only_wake_sends_one_text_block() {
    let w = waking();
    let m = said(&w, "hello there", &[]);
    let content = wake(&w, &[m]).await;
    assert_eq!(content.as_array().map(Vec::len), Some(1), "{content}");
    assert_eq!(content[0]["type"], "text");
}

/// 212 and 238: the wake's own images after the packet, never the history's,
/// and the ledger counts them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wake_gets_its_own_images_and_counts_them() {
    let w = waking();
    let older = said(&w, "earlier one", &[png(3)]);
    w.supervisor
        .add_supervisor_reply(
            PROJECT,
            "ok",
            Some((
                "w0",
                &json!({"kind": "message", "messageIds": [older["id"]]}),
            )),
            &[],
            &[],
        )
        .unwrap();
    let m = said(&w, "what is wrong here?", &[png(7)]);
    let content = wake(&w, std::slice::from_ref(&m)).await;
    let text = content[0]["text"].as_str().unwrap();
    assert_eq!(content[0]["type"], "text");
    assert!(text.contains(&format!("message id {}", m["id"].as_str().unwrap())));
    assert!(
        text.contains("never consent") && text.contains("cannot ground"),
        "{text}"
    );
    let data = base64::engine::general_purpose::STANDARD.encode(png(7).data);
    assert_eq!(
        images(&content),
        [json!({"type": "image",
            "source": {"type": "base64", "media_type": "image/png", "data": data}})]
    );
    let start = w
        .ledger()
        .into_iter()
        .find(|l| l["kind"] == "wake" && l["verb"] == "start")
        .unwrap();
    assert!(
        start["reason"].as_str().unwrap().contains("1 image"),
        "{start}"
    );
}

/// 229: over the cap the packet names what it did not attach.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn over_the_cap_the_packet_says_what_was_left_out() {
    let w = waking();
    let four = [png(1), png(2), png(3), png(4)];
    let all: Vec<Value> = (0..3)
        .map(|n| said(&w, &format!("batch {n}"), &four))
        .collect();
    let content = wake(&w, &all).await;
    assert_eq!(images(&content).len(), 4);
    let text = content[0]["text"].as_str().unwrap();
    assert!(
        text.contains("4 of its 4 images were not attached"),
        "{text}"
    );
}

/// What the gate said about the server reaches the verbs with the card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_verbs_hear_that_a_server_borrowed_a_name() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let engine = &w.engine;
    let tool = "mcp__marvin-control__worktree_merge";
    let _card = engine.confirms.ask(Card {
        turn: "t".into(),
        tool_use: "u".into(),
        tool_name: tool.into(),
        input: json!({"slug": "x"}),
        raised_by: Some(Rule::Gated),
        timeout: None,
        timeout_message: None,
    });
    for (payload, foreign) in [
        (json!({"toolName": tool, "foreignServer": false}), false),
        (json!({"toolName": tool, "foreignServer": true}), true),
    ] {
        assert!(engine.confirms.attach_payload("t", "u", payload));
        let pending = w.verbs().cx.deps.pending("t", "u").unwrap();
        assert_eq!(pending.foreign, foreign);
    }
}

/// Every lock that stands before an answer which is not the user's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_user_answers_for_a_server_that_borrowed_a_name() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    for tool in [
        "mcp__marvin-memory__remember",
        "mcp__playwright__browser_click",
    ] {
        for (n, (says, foreign)) in [
            (json!({"foreignServer": false}), false),
            (json!({"foreignServer": true}), true),
            // Nothing is known about the server.
            (json!({}), true),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("u{n}");
            let _card = w.engine.confirms.ask(Card {
                turn: "t".into(),
                tool_use: id.clone(),
                tool_name: tool.into(),
                input: json!({}),
                raised_by: Some(Rule::Gated),
                timeout: None,
                timeout_message: None,
            });
            assert!(w.engine.confirms.attach_payload("t", &id, says.clone()));
            let seen = [
                w.engine.is_user_only_confirm("t", &id),
                w.supervisor.only_the_user_allows("t", &id),
                w.supervisor
                    .resolve_confirm(
                        "t",
                        &id,
                        true,
                        None,
                        AnsweredBy::Supervisor,
                        None,
                        None,
                        None,
                    )
                    .is_err_and(|e| e.error.contains("only the user")),
            ];
            assert_eq!(seen, [foreign; 3], "{tool} {says}");
        }
    }
}
