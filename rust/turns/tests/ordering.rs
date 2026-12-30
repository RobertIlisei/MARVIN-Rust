//! The orders of plan 1.2 (O1 to O8), over 1,000 turns on many threads with
//! cards answered at odd moments. O2 and O9 belong to the chat route.

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::*;
use marvin_claude::PermissionResult;
use marvin_turns::confirms::{Card, Rule};
use marvin_turns::engine::Engine;
use marvin_turns::host::RunResult;
use marvin_turns::registry::{Kind, Subscription};
use serde_json::{Value, json};

const TURNS: usize = 1_000;
const EVENTS: usize = 3;

async fn pause(n: usize) {
    for _ in 0..n % 7 {
        tokio::task::yield_now().await;
    }
}

type Slot = Arc<std::sync::OnceLock<Arc<Engine>>>;

/// Says something, asks for a card, and goes on when it is answered.
fn asking(engine: Slot) -> Script {
    Box::new(move |input, host| {
        let engine = engine.get().expect("engine").clone();
        Box::pin(async move {
            host.before_start().await;
            for i in 0..EVENTS {
                host.event(json!({"type": "assistant", "n": i}));
            }
            let id = format!("u-{}", input.turn_id);
            let card = engine.confirms.ask(Card {
                turn: input.turn_id.clone(),
                tool_use: id.clone(),
                tool_name: "Bash".into(),
                input: json!({"command": "make"}),
                raised_by: Some(Rule::Gated),
                timeout: None,
                timeout_message: None,
            });
            host.confirm_request(
                json!({"turnId": input.turn_id, "toolUseId": id, "toolName": "Bash",
                    "input": {"command": "make"}, "reason": "It writes."}),
            );
            let allowed = matches!(card.answer().await, PermissionResult::Allow { .. });
            host.event(json!({"type": "user", "allowed": allowed}));
            if allowed {
                ok()
            } else {
                RunResult::failed("denied")
            }
        })
    })
}

async fn read_all(mut events: Subscription) -> Vec<(&'static str, Arc<Value>)> {
    let mut out = Vec::new();
    while let Some(event) = events.recv().await {
        let last = matches!(event.name, "turn.completed" | "turn.error");
        out.push((event.name, event.data));
        if last {
            break;
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_orders_hold_over_a_thousand_turns() {
    let slot = Slot::default();
    let bench = Bench::new(asking(slot.clone()));
    let engine = bench.engine.clone();
    assert!(slot.set(engine.clone()).is_ok());

    // O3, O4, O6, O8 as a reader of the project sees them.
    let mut feed = engine.turns.feed(PROJECT);
    let watcher = {
        let engine = engine.clone();
        tokio::spawn(async move {
            let (mut ended, mut answered) = (0, 0);
            let mut poor = Vec::new();
            let mut resolved: HashMap<String, usize> = HashMap::new();
            while ended < TURNS {
                let event = feed.recv().await.expect("feed");
                let data = &event.data;
                let session = data["marvinSessionId"]
                    .as_str()
                    .expect("session")
                    .to_string();
                match event.name {
                    "turn.registered" => assert!(engine.turns.get(&session).is_some(), "O3"),
                    "confirm.pending" => {
                        answered += 1;
                        let line = ["excerpt", "whole", "reason", "raisedBy"].map(|k| &data[k]);
                        if json!(line) != json!(["make", true, "It writes.", "gated"]) {
                            poor.push(data.clone());
                        }
                        let (engine, n) = (engine.clone(), answered);
                        let turn = data["turnId"].as_str().expect("turn").to_string();
                        let tool_use = data["toolUseId"].as_str().expect("id").to_string();
                        tokio::spawn(async move {
                            pause(n).await;
                            let allow = PermissionResult::Allow {
                                updated_input: None,
                                updated_permissions: None,
                            };
                            let decision = marvin_turns::answer::Decision {
                                turn: &turn,
                                tool_use: &tool_use,
                                allow: true,
                                ..Default::default()
                            };
                            assert!(engine.decide(decision, allow), "O6");
                        });
                    }
                    "confirm.resolved" => {
                        *resolved.entry(session).or_default() += 1;
                    }
                    "turn.ended" => {
                        ended += 1;
                        assert_eq!(data["outcome"], "completed");
                        assert_eq!(resolved.get(&session), Some(&1), "O8");
                        // O4: the record is complete when the end is announced.
                        let lines = transcript(&engine, &session);
                        assert_eq!(types(&lines).last(), Some(&"turn.completed"), "O4");
                        let meta = engine.meta(PROJECT, &session).expect("meta");
                        assert_eq!(meta["lastTurn"]["outcome"], "completed", "O4");
                    }
                    _ => {}
                }
            }
            // Enough to show the card, and to offer Allow on it. Said last:
            // a watcher that stops here would leave the cards unanswered.
            assert_eq!(poor.first(), None, "{} of {TURNS}", poor.len());
        })
    };

    let mut readers = Vec::new();
    for n in 0..TURNS {
        let session = format!("s{n}");
        bench.tab(&session, &[]);
        let turn = bench.register(&format!("t{n}"), &session, Kind::Human, false);
        let whole = tokio::spawn(read_all(turn.subscribe()));
        // O7: a window that attaches while the turn runs sees its card once,
        // replayed or live.
        let late = {
            let (engine, turn) = (engine.clone(), turn.clone());
            tokio::spawn(async move {
                pause(n / 3).await;
                let (events, replay) = turn.subscribe_with(|| engine.confirms.payloads(&turn.turn));
                if turn.ended() {
                    return (replay.len(), None);
                }
                (replay.len(), Some(read_all(events).await))
            })
        };
        let run = tokio::spawn(engine.run_detached(turn, bench.params("go")));
        readers.push((session, run, whole, late));
    }
    for (session, run, whole, late) in readers {
        run.await.expect("turn");
        let sent = whole.await.expect("reader");
        let names: Vec<&str> = sent
            .iter()
            .map(|s| s.0)
            .filter(|n| *n != "turn.started")
            .collect();
        assert_eq!(
            names,
            [
                "cli.event",
                "cli.event",
                "cli.event",
                "confirm.request",
                "cli.event",
                "turn.completed"
            ]
        );
        // O1 and O8: the transcript has the same order, the decision before
        // what follows from it.
        let lines = transcript(&engine, &session);
        assert_eq!(
            types(&lines),
            [
                "cli.event",
                "cli.event",
                "cli.event",
                "confirm.request",
                "confirm.decision",
                "cli.event",
                "turn.completed"
            ]
        );
        let (replayed, live) = late.await.expect("late");
        // A reader that attached after the turn's end is told so by the route.
        let Some(live) = live.filter(|l| !l.is_empty()) else {
            continue;
        };
        let requested = live.iter().filter(|e| e.0 == "confirm.request").count();
        match replayed + requested {
            1 => {}
            // Attached after the answer: nothing from before it is left.
            0 => assert!(
                live[0].0 == "turn.completed" || live[0].1["type"] == "user",
                "O7: {session} lost its card: {live:?}"
            ),
            seen => panic!("O7: {session} saw its card {seen} times"),
        }
    }
    watcher.await.expect("watcher");
    assert!(engine.turns.running().is_empty());
}

/// O5: a Stop ends the stream at once, though the program has not let go and
/// nothing is written yet.
#[tokio::test]
async fn a_stop_is_sent_before_the_program_lets_go() {
    let bench = Bench::new(Box::new(|input, _| {
        Box::pin(async move {
            input.turn.abort_signal().await;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            RunResult::failed("aborted")
        })
    }));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Human, false);
    let mut events = turn.subscribe();
    let run = tokio::spawn(bench.engine.run_detached(turn, bench.params("go")));
    tokio::task::yield_now().await;
    assert!(bench.engine.turns.cancel("tab", "test"));
    assert_eq!(events.try_recv().expect("at once").name, "turn.error");
    assert!(bench.transcript("tab").is_empty());
    run.await.expect("turn");
    assert_eq!(types(&bench.transcript("tab")), ["turn.error"]);
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "stopped");
}
