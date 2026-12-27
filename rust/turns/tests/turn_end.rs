//! `turn-end.test.ts`, `turn-input.test.ts`, `background-tasks.test.ts` and
//! `result-preamble.test.ts`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_turns::background::{Bound, Ledger, Task, notification_task_id, tasks_of};
use marvin_turns::turn_end::{Limits, PREAMBLE_GRACE, TurnEnd, is_preamble_result};
use marvin_turns::turn_input::TurnInput;
use serde_json::{Value, json};
use tokio::time::Instant;

fn init() -> Value {
    json!({"type": "system", "subtype": "init"})
}
fn assistant() -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [{"type": "text"}]}})
}
fn tool_call() -> Value {
    json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [{"type": "tool_use", "name": "Read"}]}})
}
fn subagent_text() -> Value {
    json!({"type": "assistant", "parent_tool_use_id": "toolu_x", "message": {"content": [{"type": "text"}]}})
}
fn settled() -> Value {
    json!({"type": "system", "subtype": "task_notification", "task_id": "a"})
}
fn progress() -> Value {
    json!({"type": "system", "subtype": "task_progress", "task_id": "a"})
}
fn live_of(n: usize, task_type: &str) -> Value {
    let tasks: Vec<Value> = (0..n)
        .map(|i| json!({"task_id": format!("t{i}"), "task_type": task_type, "description": "d"}))
        .collect();
    json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks})
}
fn live(n: usize) -> Value {
    live_of(n, "local_agent")
}
fn result_of(num_turns: u32) -> Value {
    json!({"type": "result", "subtype": "success", "num_turns": num_turns})
}
fn result() -> Value {
    result_of(3)
}

const LIMITS: Limits = Limits {
    settle: Duration::from_millis(2_000),
    preamble: Duration::from_millis(60_000),
    watchdog: Duration::from_millis(5_000),
    resumed: Duration::from_millis(300_000),
    drain: Duration::from_millis(900_000),
};

struct Harness {
    input: Arc<TurnInput>,
    end: TurnEnd,
    kinds: Arc<Mutex<Vec<String>>>,
    now: Instant,
}

impl Harness {
    fn new() -> Self {
        let input = Arc::new(TurnInput::default());
        let kinds = Arc::new(Mutex::new(Vec::new()));
        let log = kinds.clone();
        let end = TurnEnd::new(
            input.clone(),
            LIMITS,
            Box::new(move |kind, _| log.lock().expect("log").push(kind.to_string())),
        );
        Self {
            input,
            end,
            kinds,
            now: Instant::now(),
        }
    }

    fn play(&mut self, events: &[Value]) {
        for event in events {
            self.end.on_event(event, self.now);
            if event["type"] == "result" {
                self.end.on_result(event, self.now);
            }
        }
    }

    /// Each timer at its own time, as timers run.
    fn advance(&mut self, millis: u64) {
        let until = self.now + Duration::from_millis(millis);
        while let Some(due) = self.end.next_due().filter(|due| *due <= until) {
            self.now = due;
            self.end.fire(due);
        }
        self.now = until;
    }

    fn closed(&self) -> bool {
        self.input.is_closed()
    }

    fn aborted(&self) -> bool {
        self.end.abort_requested()
    }

    /// One message written by the runner and taken by the program.
    async fn inject(&mut self) {
        assert!(self.input.push("more"));
        self.input.next().await;
        assert!(self.input.push("next"));
        self.input.next().await;
    }
}

#[test]
fn a_plain_turn_closes_at_its_result() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result()]);
    assert!(h.closed() && h.end.captured());
    assert_eq!(h.end.cut_short(), None);
}

#[test]
fn it_stays_open_while_settled_tasks_wait_for_their_prompt() {
    let mut h = Harness::new();
    h.play(&[
        init(),
        assistant(),
        live(3),
        result(),
        settled(),
        live(2),
        init(),
        settled(),
    ]);
    h.play(&[live(1), settled(), live(0), assistant(), result()]);
    assert!(!h.closed());
    h.advance(4);
    h.play(&[init(), result_of(0), init()]);
    h.advance(30_000);
    h.play(&[assistant(), tool_call()]);
    h.advance(30_000);
    assert!(!h.closed() && !h.aborted());
    h.play(&[assistant(), result()]);
    assert!(h.closed());
    assert_eq!(h.end.cut_short(), None);
}

#[tokio::test]
async fn it_stays_open_while_an_injected_message_waits_for_its_prompt() {
    let mut h = Harness::new();
    h.play(&[init(), tool_call()]);
    h.inject().await;
    h.play(&[assistant(), result()]);
    assert!(!h.closed());
    h.play(&[init(), assistant(), result()]);
    assert!(h.closed());
}

#[test]
fn it_closes_after_the_settle_window_when_the_notification_was_absorbed() {
    let mut h = Harness::new();
    h.play(&[init(), live(1), settled(), live(0), assistant(), result()]);
    assert!(h.end.captured(), "a Stop now still leaves a completed turn");
    h.advance(1_999);
    assert!(!h.closed());
    h.advance(1);
    assert!(h.closed());
}

#[tokio::test]
async fn a_message_inside_the_settle_window_gets_its_own() {
    let mut h = Harness::new();
    h.play(&[init(), settled(), assistant(), result()]);
    h.advance(1_990);
    h.inject().await;
    h.advance(10);
    assert!(!h.closed());
    h.play(&[init(), assistant(), result()]);
    assert!(h.closed());
}

#[test]
fn an_unrelated_event_neither_ends_nor_holds_the_window() {
    let mut h = Harness::new();
    h.play(&[init(), settled(), assistant(), result(), progress()]);
    h.advance(2_000);
    assert!(h.closed());
}

#[test]
fn an_empty_result_before_the_model_spoke_waits_for_the_real_prompt() {
    let mut h = Harness::new();
    h.play(&[init(), settled(), result_of(0)]);
    h.advance(59_999);
    assert!(!h.closed());
    h.advance(1);
    assert!(h.closed());
}

#[test]
fn a_deferred_result_arms_neither_the_close_nor_the_watchdog() {
    let mut h = Harness::new();
    h.play(&[init(), live(2), assistant(), result()]);
    h.advance(50_000);
    assert!(!h.closed() && !h.aborted());
    assert_eq!(*h.kinds.lock().expect("log"), ["runagent.result.deferred"]);
}

#[test]
fn the_watchdog_ends_a_program_that_hangs_after_its_result() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result()]);
    h.advance(5_000);
    assert!(h.aborted() && h.end.captured());
    assert_eq!(h.end.cut_short(), None);
}

#[test]
fn the_watchdog_does_not_fire_while_events_come() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result()]);
    for _ in 0..20 {
        h.advance(4_999);
        h.play(&[progress()]);
    }
    assert!(!h.aborted());
}

#[test]
fn only_the_long_silence_bound_ends_a_live_subagent_and_that_is_cut_short() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result(), live(1)]);
    h.advance(15_000);
    assert!(!h.aborted());
    h.advance(900_000);
    assert!(h.aborted());
    assert!(h.end.cut_short().is_some());
}

#[test]
fn the_program_is_ended_when_the_last_subagent_settles_after_the_close() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result(), live(1)]);
    h.advance(5_000);
    h.play(&[live(0)]);
    h.advance(5_000);
    assert!(h.aborted());
}

#[test]
fn work_that_resumed_after_the_close_gets_the_long_bound() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result(), init()]);
    h.advance(30_000);
    assert!(!h.aborted());
    h.advance(300_000);
    assert!(h.aborted());
    assert!(h.end.cut_short().is_some());
}

#[test]
fn a_timer_that_fires_late_waits_again() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result()]);
    h.now += Duration::from_secs(28);
    h.end.fire(h.now);
    assert!(!h.aborted());
    h.advance(5_000);
    assert!(h.aborted());
}

#[test]
fn dispose_leaves_no_timer() {
    let mut h = Harness::new();
    h.play(&[init(), assistant(), result()]);
    h.end.dispose();
    assert_eq!(h.end.next_due(), None);
    h.advance(2_000_000);
    assert!(!h.aborted());
}

#[test]
fn what_counts_as_cut_short() {
    let cut = |events: &[Value]| {
        let mut h = Harness::new();
        h.play(&[init(), assistant(), result()]);
        h.play(events);
        h.end.cut_short().is_some()
    };
    assert!(cut(&[init(), assistant()]), "no second result");
    assert!(
        cut(&[init(), tool_call(), assistant(), result()]),
        "a call nobody could answer"
    );
    assert!(
        !cut(&[init(), assistant(), result()]),
        "text that reached its result"
    );
    assert!(!cut(&[subagent_text()]), "a subagent is not the main loop");
}

#[test]
fn a_silent_subagent_is_cut_work_and_a_silent_shell_is_not() {
    for (task_type, cut) in [("local_agent", true), ("local_bash", false)] {
        let mut h = Harness::new();
        h.play(&[init(), live_of(1, task_type), assistant(), result()]);
        h.advance(900_000);
        assert!(h.aborted() && h.end.captured());
        assert_eq!(h.end.cut_short().is_some(), cut, "{task_type}");
    }
}

#[test]
fn limits_from_the_variables() {
    let limits = Limits::from_variables(Some("100"), Some("nonsense"));
    assert_eq!(limits.watchdog, Duration::from_millis(100));
    assert_eq!(limits.drain, Duration::from_secs(900));
    assert_eq!(
        Limits::from_variables(Some("0"), None).watchdog,
        Duration::from_secs(5)
    );
}

#[tokio::test]
async fn input_is_handed_out_in_order_and_ends_when_closed() {
    let input = TurnInput::default();
    assert!(input.push("second"));
    assert!(input.push("third"));
    assert_eq!(input.pending(), 2);
    assert_eq!(input.next().await.as_deref(), Some("second"));
    assert_eq!(input.pending(), 1);
    assert_eq!(input.next().await.as_deref(), Some("third"));
    assert_eq!(input.injected(), 1);
    input.close();
    assert_eq!(input.next().await, None);
    assert_eq!(input.injected(), 2);
    // Closed before the next ask: as in the original, not proven written.
    assert_eq!(input.drain_unconsumed(), ["third"]);
}

#[tokio::test]
async fn a_push_wakes_a_waiting_reader() {
    let input = Arc::new(TurnInput::default());
    let reader = input.clone();
    let next = tokio::spawn(async move { reader.next().await });
    tokio::task::yield_now().await;
    input.push("late");
    assert_eq!(next.await.expect("task").as_deref(), Some("late"));
}

#[tokio::test]
async fn what_was_not_proven_written_is_given_back_once() {
    let input = TurnInput::default();
    input.push("how are we looking so far ?");
    input.next().await;
    assert_eq!((input.pending(), input.injected()), (0, 0));
    input.push("never consumed");
    input.close();
    assert!(!input.push("too late") && input.is_closed());
    assert_eq!(
        input.drain_unconsumed(),
        ["how are we looking so far ?", "never consumed"]
    );
    assert!(input.drain_unconsumed().is_empty());
}

fn task(id: &str) -> Task {
    Task {
        id: id.into(),
        task_type: "local_agent".into(),
        description: "scout: survey auth".into(),
    }
}

#[test]
fn a_report_is_the_whole_live_set() {
    let mut ledger = Ledger::default();
    assert!(!ledger.has_live());
    ledger.replace(vec![task("a"), task("b")]);
    assert_eq!(ledger.live(), 2);
    ledger.replace(vec![task("b")]);
    assert_eq!(ledger.describe(), "local_agent:scout: survey auth");
    ledger.replace(Vec::new());
    assert!(!ledger.has_live());
}

#[test]
fn only_the_live_set_event_is_read_and_a_broken_one_is_empty() {
    let event = json!({"type": "system", "subtype": "background_tasks_changed",
        "tasks": [null, {}, {"task_id": "ok", "task_type": "local_agent", "description": "scout: survey auth"}]});
    assert_eq!(tasks_of(&event), Some(vec![task("ok")]));
    assert_eq!(
        tasks_of(&json!({"type": "system", "subtype": "background_tasks_changed"})),
        Some(Vec::new())
    );
    for other in [
        json!({"type": "system", "subtype": "task_started"}),
        result(),
        Value::Null,
    ] {
        assert_eq!(tasks_of(&other), None);
    }
    assert_eq!(notification_task_id(&settled()), Some("a"));
}

#[test]
fn a_bound_is_of_silence_and_arming_twice_keeps_the_clock() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut bound = Bound::new(Duration::from_millis(1000));
    bound.touch(start);
    bound.clear();
    assert!(!bound.armed());
    bound.arm(start);
    for i in 1..=20 {
        assert!(!bound.expired(at(i * 900)));
        bound.touch(at(i * 900));
    }
    assert!(bound.expired(at(19_000)));
    assert!(!bound.armed() && !bound.expired(at(30_000)));
    bound.arm(at(30_000));
    bound.arm(at(30_600));
    assert!(bound.expired(at(31_000)));
}

#[test]
fn preamble_results() {
    assert!(is_preamble_result(Some(0.0), false, true));
    assert!(!is_preamble_result(Some(0.0), true, true));
    assert!(!is_preamble_result(Some(3.0), true, true));
    assert!(!is_preamble_result(Some(0.0), false, false));
    assert!(!is_preamble_result(Some(1.0), false, true));
    assert!(!is_preamble_result(None, false, true));
    assert!(PREAMBLE_GRACE <= Duration::from_secs(120));
}
