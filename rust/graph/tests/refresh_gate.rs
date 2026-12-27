//! `refresh-gate.test.ts`, with a clock and a memory reader of its own.

mod common;

use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_graph::gate::{
    Deps, Gate, Outcome, Running, STALE_MS, Start, finished, refresh_max, refresh_min_free_pct,
};
use tokio::sync::oneshot;

struct World {
    clock: Arc<AtomicI64>,
    free: Arc<Mutex<Option<f64>>>,
    logs: Arc<Mutex<Vec<String>>>,
}

impl World {
    fn new() -> World {
        World {
            clock: Arc::new(AtomicI64::new(1_000_000)),
            free: Arc::new(Mutex::new(Some(80.0))),
            logs: Arc::default(),
        }
    }

    fn gate(&self, env: &[(&str, &str)]) -> Gate {
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (clock, free, logs) = (self.clock.clone(), self.free.clone(), self.logs.clone());
        Gate::new(
            &env,
            Deps {
                free_pct: Arc::new(move || {
                    let value = *free.lock().expect("free");
                    Box::pin(async move { value })
                }),
                now: Arc::new(move || clock.load(Ordering::SeqCst)),
                log: Arc::new(move |line| logs.lock().expect("logs").push(line.to_string())),
            },
        )
    }

    fn logged(&self, start: &str) -> usize {
        self.logs
            .lock()
            .expect("logs")
            .iter()
            .filter(|l| l.starts_with(start))
            .count()
    }
}

/// A child that ends when told to.
#[derive(Clone, Default)]
struct Job {
    spawned: Arc<AtomicUsize>,
    end: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl Job {
    fn start(&self) -> Start {
        let job = self.clone();
        Box::new(move || {
            job.spawned.fetch_add(1, Ordering::SeqCst);
            let (end, ended) = oneshot::channel();
            *job.end.lock().expect("end") = Some(end);
            Some(Box::pin(async move {
                let _ = ended.await;
            }) as Running)
        })
    }

    fn spawned(&self) -> usize {
        self.spawned.load(Ordering::SeqCst)
    }

    async fn finish(&self) {
        let end = self.end.lock().expect("end").take();
        let _ = end.expect("running").send(());
        tick().await;
    }
}

async fn tick() {
    tokio::time::sleep(Duration::from_millis(20)).await;
}

#[tokio::test]
async fn one_at_a_time_by_default() {
    let world = World::new();
    let gate = world.gate(&[]);
    let (a, b) = (Job::default(), Job::default());
    assert_eq!(gate.request("code:/a", a.start()).outcome, Outcome::Started);
    assert_eq!(gate.request("code:/b", b.start()).outcome, Outcome::Queued);
    tick().await;
    assert_eq!((a.spawned(), b.spawned()), (1, 0));
    assert_eq!(gate.status(), (1, 1, 1));
    a.finish().await;
    assert_eq!(b.spawned(), 1);
    assert_eq!(gate.status().0, 1);
    b.finish().await;
    assert_eq!(gate.status(), (0, 0, 1));
    assert_eq!(world.logged("finished key=code:/a duration="), 1);
}

#[tokio::test]
async fn honours_the_maximum() {
    let gate = World::new().gate(&[("MARVIN_GRAPH_REFRESH_MAX", "2")]);
    let jobs = [Job::default(), Job::default(), Job::default()];
    gate.request("a", jobs[0].start());
    gate.request("b", jobs[1].start());
    assert_eq!(gate.request("c", jobs[2].start()).outcome, Outcome::Queued);
    tick().await;
    assert_eq!(jobs.each_ref().map(Job::spawned), [1, 1, 0]);
}

#[tokio::test]
async fn the_queue_is_first_in_first_out() {
    let gate = World::new().gate(&[]);
    let first = Job::default();
    gate.request("a", first.start());
    let order: Arc<Mutex<Vec<&str>>> = Arc::default();
    for key in ["b", "c"] {
        let order = order.clone();
        gate.request(
            key,
            Box::new(move || {
                order.lock().expect("order").push(key);
                Some(Box::pin(async {}) as Running)
            }),
        );
    }
    tick().await;
    first.finish().await;
    tick().await;
    assert_eq!(*order.lock().expect("order"), ["b", "c"]);
}

#[tokio::test]
async fn a_key_running_or_queued_is_not_queued_again() {
    let world = World::new();
    let gate = world.gate(&[]);
    gate.request("k", Job::default().start());
    gate.request("other", Job::default().start());
    assert_eq!(
        gate.request("k", Job::default().start()).outcome,
        Outcome::Coalesced
    );
    assert_eq!(
        gate.request("other", Job::default().start()).outcome,
        Outcome::Coalesced
    );
    assert_eq!(gate.status().1, 1);
    assert_eq!(world.logged("coalesced"), 2);
}

#[tokio::test]
async fn drops_a_request_that_waited_too_long() {
    let world = World::new();
    let gate = world.gate(&[]);
    let (a, b) = (Job::default(), Job::default());
    gate.request("a", a.start());
    let waiting = gate.request("b", b.start());
    tick().await;
    world.clock.fetch_add(STALE_MS + 1, Ordering::SeqCst);
    a.finish().await;
    assert_eq!(finished(waiting.done).await, None);
    assert_eq!(b.spawned(), 0);
    assert_eq!(world.logged("dropped-stale key=b"), 1);
}

#[tokio::test]
async fn short_memory_skips_and_logs_once_a_minute() {
    let world = World::new();
    *world.free.lock().expect("free") = Some(10.0);
    let gate = world.gate(&[]);
    let a = Job::default();
    assert_eq!(finished(gate.request("a", a.start()).done).await, None);
    assert_eq!(a.spawned(), 0);
    assert_eq!(
        finished(gate.request("b", Job::default().start()).done).await,
        None
    );
    assert_eq!(world.logged("skipped-low-memory"), 1);
    world.clock.fetch_add(61_000, Ordering::SeqCst);
    finished(gate.request("c", Job::default().start()).done).await;
    assert_eq!(world.logged("skipped-low-memory"), 2);
    assert_eq!(gate.status().0, 0);
}

#[tokio::test]
async fn runs_when_memory_is_enough_or_unreadable() {
    let world = World::new();
    let gate = world.gate(&[("MARVIN_GRAPH_REFRESH_MIN_FREE_PCT", "50")]);
    *world.free.lock().expect("free") = Some(40.0);
    assert_eq!(
        finished(gate.request("a", Job::default().start()).done).await,
        None
    );
    for (key, free) in [("b", Some(60.0)), ("c", None)] {
        *world.free.lock().expect("free") = free;
        let job = Job::default();
        gate.request(key, job.start());
        tick().await;
        assert_eq!(job.spawned(), 1, "{key}");
        job.finish().await;
    }
}

#[tokio::test]
async fn releases_the_slot_when_the_start_fails() {
    let gate = World::new().gate(&[]);
    assert_eq!(
        finished(gate.request("a", Box::new(|| None)).done).await,
        None
    );
    let ended = gate.request("b", Box::new(|| Some(Box::pin(async {}) as Running)));
    assert!(finished(ended.done).await.is_some());
    assert_eq!(gate.status().0, 0);
}

#[test]
fn accepts_only_integers_in_range() {
    let env = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
    assert_eq!(refresh_max(&[]), 1);
    assert_eq!(refresh_max(&env("MARVIN_GRAPH_REFRESH_MAX", "3")), 3);
    for bad in ["0", "5", "-1", "2.5", "two", "", "1e1"] {
        assert_eq!(
            refresh_max(&env("MARVIN_GRAPH_REFRESH_MAX", bad)),
            1,
            "{bad}"
        );
    }
    let free = |v: &str| refresh_min_free_pct(&env("MARVIN_GRAPH_REFRESH_MIN_FREE_PCT", v));
    assert_eq!(
        (refresh_min_free_pct(&[]), free("5"), free("90")),
        (30, 5, 90)
    );
    for bad in ["4", "91", "x", "30.5"] {
        assert_eq!(free(bad), 30, "{bad}");
    }
}
