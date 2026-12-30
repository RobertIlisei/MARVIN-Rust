//! ADR-0022: how full a tab's context is, kept from the events of its turns.

mod common;

use common::*;
use marvin_sessions::context_load::Contexts;
use marvin_turns::host::RunResult;
use serde_json::{Value, json};

fn said(input: u64, cached: u64) -> Value {
    json!({"type": "assistant", "message": {"model": "claude-opus-5-5",
        "usage": {"input_tokens": input, "cache_read_input_tokens": cached,
                  "cache_creation_input_tokens": 900_000}}})
}

fn says(events: Vec<Value>, end: fn() -> RunResult) -> Script {
    Box::new(move |_, host| {
        let events = events.clone();
        Box::pin(async move {
            for event in events {
                host.event(event);
            }
            end()
        })
    })
}

/// What the project's feed said about the context of its tabs.
async fn told(b: &Bench, turn: &str) -> Vec<Value> {
    let mut feed = b.engine.turns.feed(PROJECT);
    b.run(turn, "s", "go").await;
    let mut out = Vec::new();
    while let Ok(Some(event)) =
        tokio::time::timeout(std::time::Duration::from_secs(5), feed.recv()).await
    {
        if event.name == "session.context" {
            out.push((*event.data).clone());
        }
        if event.name == "turn.ended" {
            break;
        }
    }
    out
}

#[tokio::test]
async fn a_turn_keeps_and_tells_how_full_the_context_is() {
    let b = Bench::new(says(
        vec![
            json!({"type": "assistant", "message": {"usage": {"input_tokens": 0}}}),
            said(1_000, 30_000),
            said(1_000, 31_000),
            // A subagent has a context of its own.
            json!({"type": "assistant", "parent_tool_use_id": "t1", "message": {
                "usage": {"input_tokens": 1, "cache_read_input_tokens": 190_000}}}),
            json!({"type": "system", "subtype": "status", "status": "compacting"}),
            json!({"type": "system", "subtype": "compact_boundary"}),
            said(2_000, 88_000),
            json!({"type": "result", "modelUsage": {
                "claude-opus-5-5": {"contextWindow": 200_000},
                "claude-haiku-5-5": {"contextWindow": 100_000}}}),
        ],
        ok,
    ));
    b.tab("s", &[]);
    let states: Vec<Value> = told(&b, "t")
        .await
        .into_iter()
        .map(|e| {
            assert_eq!(
                (&e["marvinSessionId"], &e["turnId"]),
                (&json!("s"), &json!("t"))
            );
            json!([
                e["context"]["tokens"],
                e["context"]["band"],
                e["context"]["compacting"]
            ])
        })
        .collect();
    // Only what the user would see change.
    assert_eq!(
        states,
        [
            json!([31_000, "healthy", false]),
            json!([32_000, "healthy", true]),
            json!([32_000, "healthy", false]),
            json!([90_000, "high", false]),
        ]
    );
    assert_eq!(
        b.meta("s")["context"],
        json!({"tokens": 90_000, "window": 200_000, "model": "claude-opus-5-5"})
    );
}

/// The program summarises long before the model's window is full, so that is
/// what full means.
#[tokio::test]
async fn full_is_where_the_turn_compacts() {
    let b = Bench::new(says(
        vec![
            said(0, 150_000),
            // The program says where this turn compacts.
            json!({"type": "system", "subtype": "marvin.context.baseline",
                   "autoCompactThreshold": 367_000, "maxTokens": 400_000}),
            said(0, 260_000),
            json!({"type": "result", "modelUsage": {
                "claude-opus-5-5": {"contextWindow": 1_000_000}}}),
        ],
        ok,
    ));
    *b.engine.contexts.lock().expect("contexts") = Contexts::new(400_000);
    let kept = json!({"tokens": 10_000, "window": 1_000_000, "model": "claude-opus-5-5"});
    b.tab("s", &[("context", Some(kept))]);
    let states: Vec<Value> = told(&b, "t")
        .await
        .into_iter()
        .map(|e| {
            json!([
                e["context"]["tokens"],
                e["context"]["window"],
                e["context"]["band"]
            ])
        })
        .collect();
    assert_eq!(
        states,
        [
            json!([150_000, 400_000, "climbing"]),
            json!([150_000, 367_000, "high"]),
            json!([260_000, 367_000, "critical"]),
        ]
    );
    assert_eq!(b.meta("s")["context"]["window"], 367_000);
}

#[tokio::test]
async fn a_failed_turn_keeps_it_too_and_a_silent_one_changes_nothing() {
    let failed = || RunResult::failed("no");
    let b = Bench::new(says(vec![said(0, 50_000)], failed));
    b.tab("s", &[]);
    b.run("t", "s", "go").await;
    let kept = b.meta("s")["context"].clone();
    assert_eq!(kept["tokens"], 50_000);
    let again = b.restarted(says(Vec::new(), ok));
    let live = again.turns.register(marvin_turns::registry::NewTurn {
        turn: "t2".into(),
        session: "s".into(),
        project: PROJECT.into(),
        kind: marvin_turns::registry::Kind::Human,
        by_supervisor: false,
        external: false,
    });
    again.run_detached(live, b.params("go")).await;
    assert_eq!(b.meta("s")["context"], kept);
}
