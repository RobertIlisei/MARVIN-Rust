//! One expensive answer for everybody who asks for it at the same time, and
//! never two of them side by side (`shared-run.ts`). A caller never gets an
//! answer that was already being built when it asked.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

const GATHER: Duration = Duration::from_millis(50);

/// Set when every caller of a run has gone away.
pub type Cancel = Arc<AtomicBool>;

struct Run<T> {
    callers: AtomicUsize,
    cancel: Cancel,
    result: watch::Receiver<Option<T>>,
}

struct State<T> {
    /// The run still gathering callers, by key.
    open: HashMap<String, Arc<Run<T>>>,
    /// Held by the run of a key that is working.
    turns: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
}

pub struct SharedRuns<T> {
    gather: Duration,
    state: Arc<Mutex<State<T>>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A caller of a run; leaving it, however that happens, is counted.
struct Caller<T> {
    run: Arc<Run<T>>,
    state: Arc<Mutex<State<T>>>,
    key: String,
}

impl<T> Drop for Caller<T> {
    fn drop(&mut self) {
        let mut state = held(&self.state);
        if self.run.callers.fetch_sub(1, Ordering::SeqCst) == 1
            && self.run.result.borrow().is_none()
        {
            self.run.cancel.store(true, Ordering::SeqCst);
            if state
                .open
                .get(&self.key)
                .is_some_and(|r| Arc::ptr_eq(r, &self.run))
            {
                state.open.remove(&self.key);
            }
        }
    }
}

impl<T: Clone + Send + Sync + 'static> Default for SharedRuns<T> {
    fn default() -> Self {
        SharedRuns::new(GATHER)
    }
}

impl<T: Clone + Send + Sync + 'static> SharedRuns<T> {
    pub fn new(gather: Duration) -> Self {
        SharedRuns {
            gather,
            state: Arc::new(Mutex::new(State {
                open: HashMap::new(),
                turns: HashMap::new(),
            })),
        }
    }

    /// `work` runs once per run. Dropping the returned future is how a caller
    /// goes away. `None` only if the work itself died.
    pub async fn join<F, Fut>(&self, key: &str, work: F) -> Option<T>
    where
        F: FnOnce(Cancel) -> Fut + Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let caller = {
            let mut state = held(&self.state);
            let run = match state.open.get(key) {
                Some(run) => run.clone(),
                None => self.begin(&mut state, key, work),
            };
            run.callers.fetch_add(1, Ordering::SeqCst);
            Caller {
                run,
                state: self.state.clone(),
                key: key.to_string(),
            }
        };
        let mut result = caller.run.result.clone();
        let value = result.wait_for(Option::is_some).await.ok()?.clone();
        drop(result);
        value
    }

    fn begin<F, Fut>(&self, state: &mut State<T>, key: &str, work: F) -> Arc<Run<T>>
    where
        F: FnOnce(Cancel) -> Fut + Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let (send, receive) = watch::channel(None);
        let run = Arc::new(Run {
            callers: AtomicUsize::new(0),
            cancel: Cancel::default(),
            result: receive,
        });
        state.open.insert(key.to_string(), run.clone());
        let turn = state.turns.entry(key.to_string()).or_default().clone();
        let (shared, gather, key, this) = (
            self.state.clone(),
            self.gather,
            key.to_string(),
            run.clone(),
        );
        tokio::spawn(async move {
            // Queued in the order the runs began; the run before must end first.
            let _turn = turn.lock().await;
            tokio::time::sleep(gather).await;
            {
                let mut state = held(&shared);
                if state.open.get(&key).is_some_and(|r| Arc::ptr_eq(r, &this)) {
                    state.open.remove(&key);
                }
            }
            if !this.cancel.load(Ordering::SeqCst) {
                let value = work(this.cancel.clone()).await;
                let _ = send.send(Some(value));
            }
        });
        run
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::Notify;
    use tokio::task::JoinHandle;

    /// What each started run waits for, and how it is cancelled.
    type Started = Arc<Mutex<Vec<(Arc<Notify>, Cancel)>>>;

    /// Work the test finishes by hand, with a record of what ran.
    #[derive(Clone)]
    struct Bench {
        runs: Arc<SharedRuns<usize>>,
        started: Started,
        live: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
    }

    fn bench(gather_ms: u64) -> Bench {
        Bench {
            runs: Arc::new(SharedRuns::new(Duration::from_millis(gather_ms))),
            started: Arc::default(),
            live: Arc::default(),
            peak: Arc::default(),
        }
    }

    impl Bench {
        fn join(&self, key: &'static str) -> JoinHandle<Option<usize>> {
            let b = self.clone();
            tokio::spawn(async move {
                let inner = b.clone();
                b.runs
                    .join(key, move |cancel| async move {
                        let finish = Arc::new(Notify::new());
                        let n = {
                            let mut started = held(&inner.started);
                            started.push((finish.clone(), cancel.clone()));
                            started.len()
                        };
                        let live = inner.live.fetch_add(1, Ordering::SeqCst) + 1;
                        inner.peak.fetch_max(live, Ordering::SeqCst);
                        loop {
                            tokio::select! {
                                () = finish.notified() => break,
                                () = tokio::time::sleep(Duration::from_millis(2)) => {
                                    if cancel.load(Ordering::SeqCst) { break; }
                                }
                            }
                        }
                        inner.live.fetch_sub(1, Ordering::SeqCst);
                        n
                    })
                    .await
            })
        }
        fn count(&self) -> usize {
            held(&self.started).len()
        }
        fn finish(&self, i: usize) {
            held(&self.started)[i].0.notify_one();
        }
        fn cancelled(&self, i: usize) -> bool {
            held(&self.started)[i].1.load(Ordering::SeqCst)
        }
        async fn until(&self, n: usize) {
            for _ in 0..200 {
                if self.count() >= n {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(self.count(), n);
        }
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    #[tokio::test]
    async fn requests_at_the_same_time_share_one_run() {
        let b = bench(5);
        let all = [b.join("k"), b.join("k"), b.join("k")];
        b.until(1).await;
        b.finish(0);
        for one in all {
            assert_eq!(one.await.ok().flatten(), Some(1));
        }
        settle().await;
        assert_eq!(b.count(), 1);
    }

    #[tokio::test]
    async fn whoever_asks_while_a_run_works_shares_the_next_one() {
        let b = bench(5);
        let first = b.join("k");
        b.until(1).await;
        let later = [b.join("k"), b.join("k")];
        settle().await;
        assert_eq!(b.count(), 1);
        b.finish(0);
        assert_eq!(first.await.ok().flatten(), Some(1));
        b.until(2).await;
        b.finish(1);
        for one in later {
            assert_eq!(one.await.ok().flatten(), Some(2));
        }
        assert_eq!(b.peak.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stops_the_work_when_the_last_caller_has_gone_and_only_then() {
        let b = bench(5);
        let one = b.join("k");
        let two = b.join("k");
        b.until(1).await;
        one.abort();
        settle().await;
        assert!(!b.cancelled(0));
        two.abort();
        settle().await;
        assert!(b.cancelled(0));
    }

    #[tokio::test]
    async fn never_starts_for_callers_that_left_and_the_next_is_not_harmed() {
        let b = bench(20);
        let gone = b.join("k");
        tokio::time::sleep(Duration::from_millis(5)).await;
        gone.abort();
        let _ = gone.await;
        let next = b.join("k");
        b.until(1).await;
        b.finish(0);
        assert_eq!(next.await.ok().flatten(), Some(1));
    }

    #[tokio::test]
    async fn other_keys_run_on_their_own() {
        let b = bench(5);
        let all = [b.join("x"), b.join("y")];
        b.until(2).await;
        b.finish(0);
        b.finish(1);
        let mut got = Vec::new();
        for one in all {
            got.push(one.await.ok().flatten());
        }
        got.sort();
        assert_eq!(got, [Some(1), Some(2)]);
    }
}
