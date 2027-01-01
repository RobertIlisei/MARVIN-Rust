//! A tab that stopped at the limit of automatic turns, through the real
//! orchestrator with a scripted runner.

mod common;

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use common::*;
use marvin_sessions::attention::ChainCapRefusal;
use marvin_turns::host::RunResult;
use serde_json::{Value, json};

fn in_order(results: Vec<RunResult>) -> Script {
    let left = Mutex::new(results.into_iter());
    Box::new(move |_, _| {
        let next = left.lock().expect("lock").next().expect("a result");
        Box::pin(async move { next })
    })
}

fn said(text: &str) -> RunResult {
    RunResult {
        final_text: Some(text.into()),
        ..ok()
    }
}

fn refused(result: RunResult) -> RunResult {
    RunResult {
        chain_cap: Some(ChainCapRefusal {
            job: true,
            label: "make check".into(),
        }),
        ..result
    }
}

fn plan(bench: &Bench, statuses: &[&str]) {
    let steps: Vec<Value> = statuses.iter().map(|s| json!({"status": s})).collect();
    let state = json!({"plans": [{"id": "p", "steps": steps}], "activePlanId": "p"});
    let file = bench
        .dir
        .path()
        .join(format!("sessions/{PROJECT}/tab.plans.json"));
    std::fs::write(file, state.to_string()).expect("a plan");
}

async fn machine_turn(bench: &Bench, depth: i64) {
    let record = bench.wakeup("tab", json!({"depth": depth}));
    let done = bench.engine.start_scheduled(record).await;
    done.expect("started").await.expect("a turn");
}

fn item(bench: &Bench) -> Value {
    let meta = bench.meta("tab");
    meta.get("attention").cloned().unwrap_or(Value::Null)
}

#[tokio::test]
async fn the_eighth_turn_with_steps_open_is_told_to_the_user() {
    let bench = Bench::new(in_order(vec![
        said("Two done."),
        said("Three done."),
        said("All."),
    ]));
    bench.tab("tab", &[]);
    plan(&bench, &["completed", "pending", "pending"]);
    machine_turn(&bench, 7).await;
    assert_eq!(item(&bench), Value::Null, "one more may follow");
    machine_turn(&bench, 8).await;
    assert_eq!(item(&bench)["kind"], "chain-cap");
    assert_eq!(item(&bench)["reason"], "limit");
    plan(&bench, &["completed", "completed", "completed"]);
    machine_turn(&bench, 8).await;
    assert_eq!(item(&bench), Value::Null, "nothing is open");
}

#[tokio::test]
async fn a_refusal_is_told_even_when_its_turn_fails_but_not_after_a_stop() {
    let bench = Bench::new(in_order(vec![refused(RunResult::failed("boom"))]));
    bench.tab("tab", &[]);
    machine_turn(&bench, 8).await;
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "error");
    assert_eq!(item(&bench)["reason"], "refused");

    let bench = Bench::new(Box::new(|input, _| {
        Box::pin(async move {
            input.turn.abort();
            refused(RunResult::failed("stopped"))
        })
    }));
    bench.tab("tab", &[]);
    machine_turn(&bench, 8).await;
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "stopped");
    assert_eq!(item(&bench), Value::Null, "the user's own act");
}

/// Another job of the tab ends while it stands: that turn must not take the
/// item away for good.
#[tokio::test]
async fn a_later_machine_turn_leaves_the_item_as_it_was() {
    let bench = Bench::new(in_order(vec![
        refused(said("Out of turns.")),
        said("That job is green."),
        RunResult::failed("boom"),
        said("Go on."),
        said("Done."),
    ]));
    bench.tab("tab", &[]);
    plan(&bench, &["completed", "pending"]);
    machine_turn(&bench, 8).await;
    let first = item(&bench);
    assert_eq!(first["reason"], "refused");
    machine_turn(&bench, 3).await;
    assert_eq!(item(&bench), first);
    machine_turn(&bench, 3).await;
    assert_eq!(item(&bench), first, "after a failed one too");
    // While something of its own is pending, it is waiting and not paused.
    bench.recorded.waiting.store(true, Ordering::SeqCst);
    machine_turn(&bench, 3).await;
    assert_eq!(item(&bench), Value::Null);
    bench.recorded.waiting.store(false, Ordering::SeqCst);
    machine_turn(&bench, 4).await;
    assert_eq!(item(&bench), first);
}

#[tokio::test]
async fn the_users_message_ends_it() {
    let bench = Bench::new(in_order(vec![
        refused(said("Out.")),
        said("On it."),
        said("x"),
    ]));
    bench.tab("tab", &[]);
    plan(&bench, &["pending"]);
    machine_turn(&bench, 8).await;
    bench.run("t2", "tab", "go on").await;
    assert_eq!(item(&bench), Value::Null);
    machine_turn(&bench, 1).await;
    assert_eq!(item(&bench), Value::Null, "nothing comes back");
}

#[tokio::test]
async fn it_outlives_the_engine() {
    let bench = Bench::new(in_order(vec![refused(said("Out."))]));
    bench.tab("tab", &[]);
    machine_turn(&bench, 8).await;
    let before = item(&bench);
    let again = bench.restarted(in_order(Vec::new()));
    let meta = again.meta(PROJECT, "tab").expect("meta");
    assert_eq!(meta["attention"], before);
}
