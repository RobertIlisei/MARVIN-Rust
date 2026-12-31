//! `cut-short-turn`, `server-turn-posture`, `supervisor-failed-turn-spend`,
//! `unknown-outcome-turn` and the queue and preemption cases of
//! `preempting-message`, through the real orchestrator with a scripted runner.

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use marvin_sessions::posture::{Actor, apply_posture_change, validate_posture_patch};
use marvin_turns::engine::Engine;
use marvin_turns::host::{RunInput, RunResult};
use marvin_turns::registry::Kind;
use marvin_turns::supervisor::TouchBy;
use marvin_turns::turn_end::CUT_SHORT_MESSAGE;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

fn always(result: RunResult) -> Script {
    Box::new(move |_, _| {
        let result = result.clone();
        Box::pin(async move { result })
    })
}

fn cut() -> RunResult {
    RunResult {
        session_id: Some("sdk-1".into()),
        ..RunResult::failed(CUT_SHORT_MESSAGE)
    }
}

#[tokio::test]
async fn a_cut_turn_is_interrupted_and_continues_by_a_wakeup() {
    let bench = Bench::new(always(cut()));
    bench.tab("tab", &[]);
    bench.run("t1", "tab", "m").await;
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "interrupted");
    let lines = bench.transcript("tab");
    assert_eq!(types(&lines), ["turn.error"]);
    assert_eq!(lines[0]["interrupted"], true);
    let scheduled = bench.recorded.scheduled.lock().expect("lock").clone();
    assert_eq!(scheduled.len(), 1);
    let prompt = scheduled[0]["prompt"].as_str().expect("prompt");
    assert!(prompt.contains("was not refused by the user"));
    assert_eq!(scheduled[0]["delaySeconds"], 60);
}

/// Each turn as it ran: its message, whether the supervisor's touch was on it,
/// and whether it counts as another program's.
type Whose = Arc<Mutex<Vec<(String, bool, bool)>>>;

/// A bench whose turns note whose they are. `during` runs inside each of them.
fn noting(
    result: fn() -> RunResult,
    during: impl Fn(&Arc<Engine>, &RunInput) + Send + Sync + 'static,
) -> (Bench, Whose) {
    let slot: Arc<Mutex<Option<Arc<Engine>>>> = Arc::default();
    let (of_turn, seen) = (slot.clone(), Whose::default());
    let noted = seen.clone();
    let bench = Bench::new(Box::new(move |input, _| {
        let engine = of_turn.lock().expect("lock").clone().expect("engine");
        during(&engine, &input);
        noted.lock().expect("lock").push((
            input.message.clone(),
            engine.is_turn_touched(&input.turn_id),
            input.turn.heard_external(),
        ));
        Box::pin(async move { result() })
    }));
    *slot.lock().expect("lock") = Some(bench.engine.clone());
    bench.tab("tab", &[]);
    (bench, seen)
}

/// ADR-0127 §5: the engine goes on by itself after a transport error, and that
/// is no turn of the user's.
#[tokio::test]
async fn a_cut_turn_goes_on_as_whose_it_was() {
    for said in ["the supervisor's", "another program's", "the user's"] {
        let (bench, _) = noting(cut, move |engine, input| match said {
            "the supervisor's" => {
                engine.mark_turn_touched(PROJECT, "tab", &input.turn_id, TouchBy::Answer);
            }
            "another program's" => input.turn.note_external("theirs"),
            _ => {}
        });
        bench.run("t1", "tab", "m").await;
        let scheduled = bench.recorded.scheduled.lock().expect("lock")[0].clone();
        let touched = (said == "the supervisor's").then_some("answer");
        assert_eq!(scheduled["supervisorTouched"].as_str(), touched, "{said}");
        let external = (said == "another program's").then_some(true);
        assert_eq!(scheduled["external"].as_bool(), external, "{said}");
    }
}

/// The supervisor and another program can step into a turn after it armed its
/// wakeup. The wakeup's turn grows out of that one all the same.
#[tokio::test]
async fn a_wakeups_turn_is_whose_the_arming_turn_became() {
    let (bench, seen) = noting(ok, |engine, input| match input.message.as_str() {
        "touched" => {
            engine.mark_turn_touched(PROJECT, "tab", &input.turn_id, TouchBy::Confirm);
        }
        "spoken into" => input.turn.note_external("theirs"),
        _ => {}
    });
    // The two armed one after the other and both fire after a third turn.
    bench.run("t1", "tab", "touched").await;
    bench.run("t2", "tab", "spoken into").await;
    bench.run("t3", "tab", "the user's").await;
    for (marks, touched, external) in [
        (json!({"fromTurn": "t1"}), true, false),
        (json!({"fromTurn": "t2"}), false, true),
        (json!({"fromTurn": "t3"}), false, false),
        (
            json!({"fromTurn": "gone", "supervisorTouched": "message"}),
            true,
            false,
        ),
        (json!({"fromTurn": "gone", "external": true}), false, true),
        // The supervisor's own message is its own, whatever came before.
        (
            json!({"author": "supervisor", "external": true}),
            true,
            false,
        ),
    ] {
        let done = bench
            .engine
            .start_scheduled(bench.wakeup("tab", marks.clone()));
        done.await.expect("started").await.expect("turn");
        let ran = seen.lock().expect("lock").last().cloned().expect("ran");
        assert_eq!((ran.1, ran.2), (touched, external), "{marks}");
    }
    // And the turn after that one.
    bench.run("t4", "tab", "touched").await;
    let next = bench.wakeup("tab", json!({"fromTurn": "t4"}));
    bench
        .engine
        .start_scheduled(next)
        .await
        .expect("started")
        .await
        .expect("turn");
    let turn = bench.meta("tab")["lastTurn"]["turnId"].clone();
    let next = bench.wakeup("tab", json!({"fromTurn": turn}));
    bench
        .engine
        .start_scheduled(next)
        .await
        .expect("started")
        .await
        .expect("turn");
    assert!(seen.lock().expect("lock").last().expect("ran").1);
}

/// What waited behind a touched turn starts a turn of the user's only when it
/// is the user's.
#[tokio::test]
async fn the_queue_ends_a_touch_only_with_the_users_words() {
    for (external, touched) in [(true, true), (false, false)] {
        let (bench, seen) = noting(ok, move |engine, input| {
            if input.message == "first" {
                engine.mark_turn_touched(PROJECT, "tab", &input.turn_id, TouchBy::Message);
                let queue = &engine.pending;
                queue
                    .enqueue_from(PROJECT, "tab", "next", 1, false, external)
                    .expect("queued");
            }
        });
        bench.run("t1", "tab", "first").await;
        until(|| seen.lock().expect("lock").len() == 2).await;
        let ran = seen.lock().expect("lock")[1].clone();
        assert_eq!((ran.1, ran.2), (touched, external));
    }
}

/// A tab's own wakeup is not the user's word.
#[tokio::test]
async fn a_wakeup_is_recorded_as_the_runtimes() {
    let (bench, _) = noting(ok, |_, _| {});
    for (extra, author) in [
        (json!({}), "runtime"),
        (json!({"external": true}), "runtime"),
        (json!({"author": "supervisor"}), "supervisor"),
    ] {
        let done = bench
            .engine
            .start_scheduled(bench.wakeup("tab", extra))
            .await;
        done.expect("started").await.expect("turn");
        let lines = bench.transcript("tab");
        let said = lines.iter().rfind(|l| l["type"] == "turn.user");
        assert_eq!(said.expect("a message")["author"], author);
    }
}

/// "Retry" sends the user's last message again, which is not what a turn that
/// MARVIN started had failed at. The error says whose message it was.
#[tokio::test]
async fn an_error_says_whose_turn_failed() {
    let (bench, _) = noting(|| RunResult::failed("no luck"), |_, _| {});
    let told = |lines: Vec<Value>| {
        let last = lines.iter().rfind(|l| l["type"] == "turn.error").cloned();
        last.expect("an error")["author"].clone()
    };
    bench.run("t1", "tab", "the user's").await;
    assert_eq!(told(bench.transcript("tab")), Value::Null);
    for (extra, author) in [
        (json!({}), "runtime"),
        (json!({"author": "supervisor"}), "supervisor"),
    ] {
        let done = bench.engine.start_scheduled(bench.wakeup("tab", extra));
        done.await.expect("started").await.expect("turn");
        assert_eq!(told(bench.transcript("tab")), author);
    }
    for (kind, by_supervisor, author) in [
        (Kind::Human, false, None),
        (Kind::Machine, false, Some("runtime")),
        (Kind::Machine, true, Some("supervisor")),
    ] {
        let turn = bench.register("t2", "tab", kind, by_supervisor);
        let mut events = turn.subscribe();
        bench.engine.run_detached(turn, bench.params("m")).await;
        let sent = std::iter::from_fn(|| events.try_recv()).find(|e| e.name == "turn.error");
        let sent = sent.expect("told");
        assert_eq!(sent.data["author"].as_str(), author, "{}", sent.data);
    }
}

#[tokio::test]
async fn a_cut_turn_the_user_stopped_stays_stopped() {
    let bench = Bench::new(always(cut()));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Human, false);
    turn.abort();
    bench.engine.run_detached(turn, bench.params("m")).await;
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "stopped");
    assert!(bench.recorded.scheduled.lock().expect("lock").is_empty());
}

type Seen = Arc<Mutex<Vec<(String, String, String, Option<String>)>>>;

fn recording(seen: Seen) -> impl Fn(&RunInput) {
    move |input| {
        seen.lock().expect("lock").push((
            input.message.clone(),
            input.permission_strategy.clone(),
            input.mode.clone().unwrap_or_default(),
            input.plan_context.clone(),
        ));
    }
}

fn recorded_ok(seen: &Seen) -> Script {
    let note = recording(seen.clone());
    Box::new(move |input, _| {
        note(&input);
        Box::pin(async { ok() })
    })
}

#[tokio::test]
async fn a_plan_tabs_wakeup_turn_starts_in_plan_mode() {
    let seen = Seen::default();
    let bench = Bench::new(recorded_ok(&seen));
    let mut plan = posture();
    plan["mode"] = "plan".into();
    bench.tab("tab", &[("posture", Some(plan))]);
    let record = bench.wakeup("tab", json!({}));
    let done = bench.engine.start_scheduled(record).await.expect("started");
    done.await.expect("turn");
    let seen = seen.lock().expect("lock").clone();
    assert_eq!((seen[0].1.as_str(), seen[0].2.as_str()), ("auto", "plan"));
    assert_eq!(seen[0].0, "[scheduled wakeup — test]\n\ncheck the build");
    assert_eq!(
        types(&bench.transcript("tab")),
        ["turn.user", "turn.started", "turn.completed"]
    );
}

#[tokio::test]
async fn a_narrowing_during_a_turn_survives_into_the_queued_one() {
    let seen = Seen::default();
    let note = recording(seen.clone());
    let slot: Arc<Mutex<Option<Arc<marvin_turns::engine::Engine>>>> = Arc::default();
    let engine = slot.clone();
    let bench = Bench::new(Box::new(move |input, _| {
        note(&input);
        if input.message == "first" {
            let engine = engine.lock().expect("lock").clone().expect("engine");
            let patch =
                validate_posture_patch(&json!({"permissionStrategy": "gated", "mode": "ask"}))
                    .expect("patch");
            apply_posture_change(
                &engine.data,
                PROJECT,
                "tab",
                &patch,
                Actor::Supervisor,
                &|_| None,
                2,
            )
            .expect("applied");
            engine
                .pending
                .enqueue(PROJECT, "tab", "and then this", 1, false)
                .expect("queued");
        }
        Box::pin(async { ok() })
    }));
    *slot.lock().expect("lock") = Some(bench.engine.clone());
    bench.tab("tab", &[]);
    bench.run("t1", "tab", "first").await;
    until(|| {
        types(&bench.transcript("tab"))
            .iter()
            .filter(|t| **t == "turn.completed")
            .count()
            == 2
    })
    .await;
    let seen = seen.lock().expect("lock").clone();
    assert_eq!((seen[0].1.as_str(), seen[0].2.as_str()), ("auto", "agent"));
    assert_eq!((seen[1].1.as_str(), seen[1].2.as_str()), ("gated", "ask"));
    let lines = bench.transcript("tab");
    let started = lines
        .iter()
        .find(|r| r["type"] == "turn.started")
        .expect("started");
    assert_eq!(started["queued"], true);
    assert!(bench.engine.pending.list(PROJECT, "tab").is_empty());
}

fn priced(ok: bool, cost: f64) -> RunResult {
    RunResult {
        ok,
        error: (!ok).then(|| "boom".into()),
        cost_usd: Some(json!(cost)),
        session_id: Some("sdk-1".into()),
        token_usage: Some(json!({"input_tokens": 10, "output_tokens": 5})),
        ..RunResult::default()
    }
}

fn in_order(results: Vec<RunResult>) -> Script {
    let results = Mutex::new(results.into_iter());
    Box::new(move |_, _| {
        let next = results.lock().expect("lock").next().unwrap_or_else(ok);
        Box::pin(async move { next })
    })
}

#[tokio::test]
async fn a_failed_supervisor_turn_is_charged_once() {
    let bench = Bench::new(in_order(vec![priced(false, 0.4), priced(true, 0.5)]));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Machine, true);
    bench.engine.run_detached(turn, bench.params("m")).await;
    bench.run("t2", "tab", "m").await;
    let spend = bench.recorded.spend.lock().expect("lock").clone();
    assert_eq!(
        spend,
        [Some(0.4)],
        "the user's turn is not the supervisor's spend"
    );
    let ledger = bench.engine.cost.read(&bench.engine.data).expect("cost");
    let file = ledger.to_value();
    let total: f64 = file["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|e| e["costUsd"].as_f64())
        .sum();
    assert!((total - 0.5).abs() < 1e-9, "{total}");
}

#[tokio::test]
async fn failures_in_a_row_are_counted_and_cleared() {
    let failed = || RunResult::failed("boom");
    let bench = Bench::new(in_order(vec![failed(), failed(), ok()]));
    bench.tab("tab", &[]);
    bench.run("t1", "tab", "m").await;
    bench.run("t2", "tab", "m").await;
    assert_eq!(bench.meta("tab")["failedTurnsInARow"], 2);
    bench.run("t3", "tab", "m").await;
    assert!(!bench.meta("tab").contains_key("failedTurnsInARow"));
    assert!(bench.recorded.spend.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn a_resumed_session_is_told_once_about_the_call_in_flight() {
    let seen = Seen::default();
    let bench = Bench::new(recorded_ok(&seen));
    bench.tab("tab", &[]);
    for record in [
        json!({"type": "turn.user", "message": "ship it"}),
        json!({"type": "turn.started", "turnId": "t-cut"}),
        json!({"type": "cli.event", "event": {"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "git push origin topic"}}]}}}),
        json!({"type": "turn.error", "error": "turn interrupted by a MARVIN restart", "interrupted": true}),
    ] {
        bench.engine.append(PROJECT, "tab", &record).expect("line");
    }
    for (turn, message) in [("t1", "where were we?"), ("t2", "and now?")] {
        // As the chat route records a turn before it runs.
        let started = json!({"type": "turn.started", "turnId": turn});
        bench.engine.append(PROJECT, "tab", &started).expect("line");
        bench.run(turn, "tab", message).await;
    }
    let seen = seen.lock().expect("lock").clone();
    assert_eq!(seen[0].0, "where were we?");
    assert!(
        seen[0]
            .3
            .as_deref()
            .is_some_and(|c| c.contains("- Bash: \"git push origin topic\""))
    );
    assert!(
        !seen[1]
            .3
            .as_deref()
            .unwrap_or_default()
            .contains("git push origin topic")
    );
}

/// A runner that holds each turn until the test lets one go, and gives up on
/// its abort.
fn holding(seen: &Seen, gate: &Arc<Semaphore>) -> Script {
    let note = recording(seen.clone());
    let gate = gate.clone();
    Box::new(move |input, host| {
        note(&input);
        let gate = gate.clone();
        Box::pin(async move {
            host.before_start().await;
            tokio::select! {
                permit = gate.acquire() => {
                    permit.expect("gate").forget();
                    ok()
                }
                () = input.turn.abort_signal() => RunResult::failed("aborted"),
            }
        })
    })
}

fn ran(seen: &Seen, text: &str) -> usize {
    seen.lock()
        .expect("lock")
        .iter()
        .filter(|s| s.0.contains(text))
        .count()
}

#[tokio::test]
async fn a_preempted_wakeup_is_armed_again_and_the_users_turn_runs_once() {
    let (seen, gate) = (Seen::default(), Arc::new(Semaphore::new(0)));
    let bench = Bench::new(holding(&seen, &gate));
    bench.tab("tab", &[]);
    let record = bench.wakeup("tab", json!({}));
    let done = bench.engine.start_scheduled(record).await.expect("started");
    until(|| ran(&seen, "check the build") == 1).await;

    let queued = bench
        .engine
        .pending
        .enqueue(PROJECT, "tab", "do this", 1, true)
        .expect("queued");
    let machine = bench.engine.turns.get("tab").expect("live");
    assert!(bench.engine.turns.preempt(&machine));
    machine.preempted();
    let mine = bench.register("t2", "tab", Kind::Human, false);
    bench.engine.pending.claim(&queued.message.id);
    let mut params = bench.params("do this");
    params.queued_id = Some(queued.message.id);
    let users = tokio::spawn(bench.engine.run_detached(mine, params));
    until(|| ran(&seen, "do this") == 1).await;
    done.await.expect("machine turn");
    gate.add_permits(1);
    users.await.expect("user turn");

    assert_eq!(ran(&seen, "do this"), 1);
    assert!(bench.engine.pending.list(PROJECT, "tab").is_empty());
    let rearmed = bench.recorded.rearmed.lock().expect("lock").clone();
    assert_eq!(rearmed.len(), 1);
    assert_eq!(rearmed[0].text("id"), Some("w1"));
}

#[tokio::test]
async fn a_message_left_by_a_restart_runs_once() {
    let bench = Bench::new(Box::new(|_, _| Box::pin(std::future::pending())));
    bench.tab("tab", &[]);
    bench
        .engine
        .pending
        .enqueue(PROJECT, "tab", "do this", 1, true)
        .expect("queued");

    let seen = Seen::default();
    let after = bench.restarted(recorded_ok(&seen));
    after.start_messages_left_by_restart().await;
    until(|| types(&transcript(&after, "tab")).contains(&"turn.completed")).await;
    after.start_messages_left_by_restart().await;
    assert!(after.pending.list(PROJECT, "tab").is_empty());
    assert_eq!(ran(&seen, "do this"), 1);
}

/// Whose words a message is does not get lost in the queue: one that is not
/// the user's makes the turn of the whole batch not theirs.
#[tokio::test]
async fn a_queued_message_keeps_whose_words_it_is() {
    for (marked, author) in [(true, json!("external")), (false, Value::Null)] {
        let slot: Arc<Mutex<Option<Arc<marvin_turns::engine::Engine>>>> = Arc::default();
        let engine = slot.clone();
        let external = Arc::new(Mutex::new(Vec::new()));
        let of_turn = external.clone();
        let bench = Bench::new(Box::new(move |input, _| {
            of_turn.lock().expect("lock").push(input.turn.external);
            if input.message == "first" {
                let engine = engine.lock().expect("lock").clone().expect("engine");
                engine
                    .pending
                    .enqueue_from(PROJECT, "tab", "the user's", 1, false, false)
                    .expect("queued");
                if marked {
                    input.turn.note_external("theirs");
                }
                assert!(input.turn.inject("theirs"));
            }
            Box::pin(async { ok() })
        }));
        *slot.lock().expect("lock") = Some(bench.engine.clone());
        bench.tab("tab", &[]);
        bench.run("t1", "tab", "first").await;
        until(|| {
            types(&bench.transcript("tab"))
                .iter()
                .filter(|t| **t == "turn.completed")
                .count()
                == 2
        })
        .await;
        let lines = bench.transcript("tab");
        let said = lines.iter().rfind(|r| r["type"] == "turn.user");
        let said = said.expect("the queued message");
        assert!(said["message"].to_string().contains("theirs"), "{said}");
        assert_eq!(said["author"], author, "{said}");
        assert_eq!(*external.lock().expect("lock"), [false, marked]);
    }
}

#[tokio::test]
async fn an_injected_message_the_turn_never_took_runs_next() {
    let (seen, gate) = (Seen::default(), Arc::new(Semaphore::new(0)));
    let bench = Bench::new(holding(&seen, &gate));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Human, false);
    let first = tokio::spawn(
        bench
            .engine
            .run_detached(turn.clone(), bench.params("first")),
    );
    until(|| ran(&seen, "first") == 1).await;
    assert!(turn.inject("also this"));
    gate.add_permits(2);
    first.await.expect("turn");
    until(|| ran(&seen, "also this") == 1).await;
    assert!(!turn.inject("too late"));
}

/// §5.2: the drained queue waits for the session's lock and, once it has it,
/// leaves the message alone when another turn took the tab.
#[tokio::test]
async fn the_queue_is_not_drained_past_a_turn_that_took_the_tab() {
    let (seen, gate) = (Seen::default(), Arc::new(Semaphore::new(0)));
    let bench = Bench::new(holding(&seen, &gate));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Human, false);
    let first = tokio::spawn(bench.engine.run_detached(turn, bench.params("first")));
    until(|| ran(&seen, "first") == 1).await;
    bench
        .engine
        .pending
        .enqueue(PROJECT, "tab", "waits", 1, false)
        .expect("queued");

    let held = bench.engine.hold_session("tab").await;
    gate.add_permits(1);
    first.await.expect("turn");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(bench.engine.pending.list(PROJECT, "tab").len(), 1);
    bench.register("t2", "tab", Kind::Human, false);
    drop(held);
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(bench.engine.pending.list(PROJECT, "tab").len(), 1);
    assert_eq!(ran(&seen, "waits"), 0);
}

/// Whether the supervisor's message still holds is read when nothing else can
/// start in its tab any more. A turn that started all the same goes first.
#[tokio::test]
async fn nothing_starts_in_a_tab_while_the_supervisors_message_is_read() {
    for taken in [false, true] {
        let (seen, gate) = (Seen::default(), Arc::new(Semaphore::new(1)));
        let bench = Bench::new(holding(&seen, &gate));
        bench.tab("tab", &[]);
        let reading = bench.recorded.reading.lock().await;
        let (engine, record) = (
            bench.engine.clone(),
            bench.wakeup("tab", json!({"author": "supervisor"})),
        );
        let message = tokio::spawn(async move { engine.start_scheduled(record).await.is_some() });
        until(|| bench.recorded.read.load(Ordering::SeqCst) == 1).await;
        let other = tokio::time::timeout(Duration::ZERO, bench.engine.hold_session("tab")).await;
        assert!(other.is_err(), "another turn could start");
        if taken {
            bench.register("t2", "tab", Kind::Human, false);
        }
        drop(reading);
        assert_eq!(message.await.expect("task"), !taken);
    }
}

#[tokio::test]
async fn no_turn_starts_after_the_stop_signal_and_a_running_one_is_interrupted() {
    let (seen, gate) = (Seen::default(), Arc::new(Semaphore::new(0)));
    let bench = Bench::new(holding(&seen, &gate));
    bench.tab("tab", &[]);
    let turn = bench.register("t1", "tab", Kind::Human, false);
    let first = tokio::spawn(bench.engine.run_detached(turn, bench.params("first")));
    until(|| ran(&seen, "first") == 1).await;
    bench
        .engine
        .pending
        .enqueue(PROJECT, "tab", "queued", 1, false)
        .expect("queued");

    bench.engine.begin_stop();
    gate.add_permits(5);
    first.await.expect("turn");
    let wake = bench
        .engine
        .start_scheduled(bench.wakeup("tab", json!({})))
        .await;
    assert!(wake.is_none());
    bench.engine.start_messages_left_by_restart().await;
    bench
        .engine
        .wind_down(std::time::Duration::from_secs(1))
        .await;
    assert_eq!(seen.lock().expect("lock").len(), 1);
    assert_eq!(
        bench.engine.pending.list(PROJECT, "tab").len(),
        1,
        "kept for the next start"
    );
}

#[tokio::test]
async fn a_turn_cut_by_the_stop_of_the_engine_is_recorded_as_interrupted() {
    let slot: Arc<Mutex<Option<Arc<marvin_turns::engine::Engine>>>> = Arc::default();
    let engine = slot.clone();
    let bench = Bench::new(Box::new(move |_, _| {
        engine
            .lock()
            .expect("lock")
            .as_ref()
            .expect("engine")
            .begin_stop();
        Box::pin(async { RunResult::failed("Claude Code process terminated by signal SIGTERM") })
    }));
    *slot.lock().expect("lock") = Some(bench.engine.clone());
    bench.tab("tab", &[]);
    bench.run("t1", "tab", "m").await;
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "interrupted");
}

#[tokio::test]
async fn a_fault_in_the_runner_ends_the_turn() {
    let bench = Bench::new(Box::new(|_, _| {
        Box::pin(async { panic!("a runner fault") })
    }));
    bench.tab("tab", &[]);
    bench.run("t1", "tab", "m").await;
    assert!(bench.engine.turns.running().is_empty());
    assert_eq!(bench.meta("tab")["lastTurn"]["outcome"], "error");
}

#[tokio::test]
async fn a_turn_whose_transcript_cannot_be_written_is_stopped() {
    let slot: Arc<Mutex<Option<std::path::PathBuf>>> = Arc::default();
    let path = slot.clone();
    let bench = Bench::new(Box::new(move |input, host| {
        let file = path.lock().expect("lock").clone().expect("path");
        std::fs::create_dir_all(file).expect("in the way");
        host.event(json!({"type": "assistant"}));
        let aborted = input.turn.aborted();
        Box::pin(async move {
            if aborted {
                ok()
            } else {
                RunResult::failed("went on")
            }
        })
    }));
    bench.tab("tab", &[]);
    *slot.lock().expect("lock") = bench.engine.data.session_file(PROJECT, "tab");
    let turn = bench.register("t1", "tab", Kind::Human, false);
    let mut events = turn.subscribe();
    bench.engine.run_detached(turn, bench.params("m")).await;
    let sent: Vec<(&str, Value)> = std::iter::from_fn(|| events.try_recv())
        .map(|e| (e.name, (*e.data).clone()))
        .collect();
    assert_eq!(sent.len(), 1, "the unrecorded event was not sent: {sent:?}");
    assert_eq!(sent[0].0, "turn.error");
    assert!(sent[0].1.get("cancelled").is_none());
}

/// Which tabs were told their turn is over.
#[derive(Default)]
struct Over(Mutex<Vec<String>>);

impl marvin_turns::host::Trees for Over {
    fn turn_over(&self, _project: &str, session: &str) {
        self.0.lock().expect("lock").push(session.into());
    }
}

#[tokio::test]
async fn the_trees_are_told_when_a_turn_is_over_however_it_ended() {
    for result in [ok(), cut()] {
        let dir = tempfile::tempdir().expect("temp");
        let told = Arc::new(Over::default());
        let mut parts =
            marvin_turns::engine::Parts::with_runner(Arc::new(Scripted(always(result))));
        parts.trees = told.clone();
        let home = dir.path().to_string_lossy().into_owned();
        let policy = marvin_policy::PolicyEnv {
            home: home.clone(),
            cwd: home.clone(),
            sidecar_port: "3999".into(),
            data_dir: home,
        };
        let data = marvin_base::paths::DataDir(dir.path().to_path_buf());
        let engine = marvin_turns::engine::Engine::new(data, policy, parts, None);
        let bench = Bench {
            dir,
            engine: Arc::new(engine),
            recorded: Arc::default(),
        };
        bench.tab("tab", &[]);
        bench.run("t1", "tab", "m").await;
        assert_eq!(*told.0.lock().expect("lock"), ["tab"]);
    }
}

/// The separate app's folder that was taken from it: no turn starts, the
/// wakeup's too, and the transcript says why.
#[tokio::test]
async fn a_refused_checkout_starts_no_turn() {
    use marvin_turns::engine::Parts;
    use marvin_turns::host::{BoxFuture, RunInput, Runner, TurnHost};

    struct Closed;
    impl Runner for Closed {
        fn refusal(&self, _: &str, _: Option<&str>) -> Option<String> {
            Some("This folder is not this app's.".into())
        }
        fn run(&self, _: RunInput, _: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
            Box::pin(async { panic!("the program was started in a refused folder") })
        }
    }

    let bench = Bench::new(always(cut()));
    bench.tab("tab", &[]);
    let policy = marvin_policy::PolicyEnv {
        home: bench.work_dir(),
        cwd: bench.work_dir(),
        sidecar_port: "3999".into(),
        data_dir: bench.work_dir(),
    };
    let engine = Arc::new(Engine::new(
        marvin_base::paths::DataDir(bench.dir.path().to_path_buf()),
        policy,
        Parts::with_runner(Arc::new(Closed)),
        None,
    ));
    let done = engine.start_scheduled(bench.wakeup("tab", json!({}))).await;
    done.expect("started").await.expect("turn");

    let lines = bench.transcript("tab");
    assert_eq!(types(&lines), ["turn.user", "turn.started", "turn.error"]);
    assert_eq!(lines[2]["error"], "This folder is not this app's.");
}
