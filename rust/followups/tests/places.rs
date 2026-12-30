//! The working limit (step 4.2 of the mandate plan): tabs that resume together
//! wait for a place, oldest first.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Bench, EPOCH, PROJECT, advance, input};
use marvin_followups::clock::{Clock, TokioClock};
use marvin_followups::supervisor::ledger::Ledger;
use marvin_followups::wakeups::{Host, Places, Wakeups};
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use serde_json::json;

/// An engine that needs a moment to start a turn, and a limit.
struct Engine {
    limit: usize,
    working: Mutex<Vec<String>>,
    started: Mutex<Vec<String>>,
}

impl Engine {
    fn end(&self, session: &str) {
        self.working.lock().unwrap().retain(|s| s != session);
    }
    fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }
    /// Two that get their places together start in any order.
    fn sorted(&self) -> Vec<String> {
        let mut all = self.started();
        all.sort();
        all
    }
}

impl Host for Engine {
    fn busy(&self, session: &str) -> bool {
        self.working.lock().unwrap().iter().any(|s| s == session)
    }
    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let session = record.text("marvinSessionId").unwrap().to_string();
            self.working.lock().unwrap().push(session.clone());
            self.started.lock().unwrap().push(session);
            Some(tokio::spawn(async {}))
        })
    }
}

impl Places for Engine {
    fn granted(&self, _: &str, starting: &[String], line: &[String]) -> Vec<bool> {
        let mut taken: HashSet<String> = self.working.lock().unwrap().iter().cloned().collect();
        taken.extend(starting.iter().cloned());
        line.iter()
            .map(|s| {
                let free = taken.contains(s) || taken.len() < self.limit;
                if free {
                    taken.insert(s.clone());
                }
                free
            })
            .collect()
    }
}

fn over(b: &Bench, limit: usize) -> (Wakeups, Arc<Engine>) {
    let clock: Arc<dyn Clock> = Arc::new(TokioClock::from(EPOCH));
    let data = marvin_base::paths::DataDir(b.dir.path().to_path_buf());
    let ledger = Arc::new(Ledger::new(data.clone(), clock.clone()));
    let wakeups = Wakeups::new(data, clock, ledger);
    let engine = Arc::new(Engine {
        limit,
        working: Mutex::default(),
        started: Mutex::default(),
    });
    wakeups.set_host(engine.clone());
    wakeups.set_places(engine.clone());
    (wakeups, engine)
}

/// Five tabs that wait for the same reset; `t0` has been due the longest.
fn five_due(b: &Bench) {
    let rows: Vec<WakeupRecord> = [3, 1, 4, 0, 2]
        .into_iter()
        .map(|n: i64| {
            b.record(
                json!({"id": format!("w{n}"), "marvinSessionId": format!("t{n}"),
                "fireAt": EPOCH - 60_000 + n * 1000}),
            )
        })
        .collect();
    b.write_file(&rows.iter().collect::<Vec<_>>());
}

#[tokio::test(start_paused = true)]
async fn tabs_that_resume_together_never_pass_the_working_limit() {
    let b = Bench::new();
    five_due(&b);
    let (wakeups, engine) = over(&b, 2);
    wakeups.arm_all();
    advance(5_000).await;
    assert_eq!(engine.sorted(), ["t0", "t1"]);
    // However long it takes, none is dropped and none passes the limit.
    advance(8 * 3_600_000).await;
    assert_eq!(engine.sorted(), ["t0", "t1"]);
    assert_eq!(wakeups.list(None, None).len(), 3);
    for (ended, next) in [("t1", "t2"), ("t0", "t3"), ("t2", "t4")] {
        engine.end(ended);
        wakeups.place_freed(PROJECT);
        advance(1_000).await;
        assert_eq!(engine.started().last().unwrap(), next);
        assert!(engine.working.lock().unwrap().len() <= 2);
    }
    assert!(wakeups.list(None, None).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_place_is_found_again_without_a_word_from_anyone() {
    let b = Bench::new();
    five_due(&b);
    let (wakeups, engine) = over(&b, 1);
    wakeups.arm_all();
    advance(5_000).await;
    engine.end("t0");
    advance(60_000).await;
    assert_eq!(engine.started(), ["t0", "t1"]);
}

#[tokio::test(start_paused = true)]
async fn the_line_outlives_a_restart_in_its_order() {
    let b = Bench::new();
    five_due(&b);
    {
        let (wakeups, _) = over(&b, 1);
        wakeups.arm_all();
        advance(5_000).await;
        assert_eq!(wakeups.list(None, None).len(), 4);
    }
    advance(1_000).await;
    let (wakeups, engine) = over(&b, 2);
    wakeups.arm_all();
    advance(60_000).await;
    assert_eq!(engine.sorted(), ["t1", "t2"]);
}

#[tokio::test(start_paused = true)]
async fn an_events_wakeup_waits_behind_the_older_ones() {
    let b = Bench::new();
    let (wakeups, engine) = over(&b, 1);
    for tab in ["t0", "t1", "t2"] {
        let now = EPOCH + 10;
        let record = b.record(json!({"id": tab, "marvinSessionId": tab, "fireAt": now}));
        assert_eq!(wakeups.fire_now(record).await.is_some(), tab == "t0");
        advance(100).await;
    }
    engine.end("t0");
    wakeups.place_freed(PROJECT);
    advance(1_000).await;
    assert_eq!(engine.started(), ["t0", "t1"]);
    // One the tab planned for later is not in the line yet.
    let later = input(json!({"marvinSessionId": "t9", "delaySeconds": 3_600}));
    wakeups.schedule(&later).unwrap();
    engine.end("t1");
    wakeups.place_freed(PROJECT);
    advance(1_000).await;
    assert_eq!(engine.started(), ["t0", "t1", "t2"]);
}

#[tokio::test(start_paused = true)]
async fn without_a_limit_everything_starts_as_before() {
    let b = Bench::new();
    five_due(&b);
    b.wakeups.arm_all();
    advance(5_000).await;
    assert_eq!(b.started().len(), 5);
}
