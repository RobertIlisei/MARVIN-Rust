//! Programs a stop must end (ADR-0151). A caller that may be stopped runs its
//! work in [`until_stopped`]; every program [`crate::git::Git::exec`] starts in
//! there then leads its own process group, and a stop ends that group: SIGTERM,
//! and SIGKILL for what is still there a second later. Outside of it nothing
//! changes.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::sync::watch;
use tokio::time::Instant;

/// How long a program has to end by itself.
pub const POLITE: Duration = Duration::from_secs(1);
/// How long taking back a half-made tree may go on after a stop, in all.
const CLEANUP: Duration = Duration::from_millis(1_500);

#[derive(Clone)]
pub(crate) struct Scope {
    stop: watch::Receiver<bool>,
    /// Set for a clean-up: when its time is over, known once the stop came.
    cleanup: Option<Arc<OnceLock<Instant>>>,
}

impl Scope {
    /// Returns when the program must end.
    pub(crate) async fn over(&mut self) {
        if self.stop.wait_for(|stopped| *stopped).await.is_err() {
            // Nobody is left who could stop it.
            std::future::pending::<()>().await;
        }
        if let Some(until) = &self.cleanup {
            let until = *until.get_or_init(|| Instant::now() + CLEANUP);
            tokio::time::sleep_until(until).await;
        }
    }
}

tokio::task_local! {
    static SCOPE: Option<Scope>;
}

pub(crate) fn current() -> Option<Scope> {
    SCOPE.try_with(Clone::clone).ok().flatten()
}

/// Runs `work`; a stop ends the program it runs at that moment and lets it
/// start no other, so `work` sees them fail and takes back what it made.
pub async fn until_stopped<F: Future>(stop: watch::Receiver<bool>, work: F) -> F::Output {
    let scope = Scope {
        stop,
        cleanup: None,
    };
    SCOPE.scope(Some(scope), work).await
}

/// Runs `work` and gives it up where it is when the stop comes. For work that
/// takes a failed program for an answer, and that only reads until its end.
pub async fn unless_stopped<F: Future>(
    mut stop: watch::Receiver<bool>,
    work: F,
) -> Option<F::Output> {
    let work = until_stopped(stop.clone(), work);
    tokio::select! {
        biased;
        Ok(_) = stop.wait_for(|stopped| *stopped) => None,
        out = work => Some(out),
    }
}

/// For the one step that must be whole: no stop reaches it.
pub async fn whole<F: Future>(work: F) -> F::Output {
    SCOPE.scope(None, work).await
}

/// For taking back what was made: it goes on after a stop, for a short time.
pub async fn cleaning<F: Future>(work: F) -> F::Output {
    let scope = current().map(|scope| Scope {
        cleanup: Some(scope.cleanup.unwrap_or_default()),
        ..scope
    });
    SCOPE.scope(scope, work).await
}

/// [`cleaning`] for a caller that is in no scope of its own.
pub async fn cleaning_until<F: Future>(stop: watch::Receiver<bool>, work: F) -> F::Output {
    until_stopped(stop, cleaning(work)).await
}

/// The scope of this task for one that it starts.
pub(crate) fn inherit<F: Future>(work: F) -> impl Future<Output = F::Output> {
    SCOPE.scope(current(), work)
}

/// The group a program leads. Dropped before the program was waited for, it
/// kills the whole group.
pub struct Group(Option<i32>);

impl Group {
    pub fn led_by(pid: Option<u32>) -> Self {
        // Never 0 or 1: those would mean the engine's own group or every
        // process.
        Self(pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1))
    }

    fn signal(&self, signal: Option<Signal>) -> bool {
        self.0
            .is_some_and(|pid| killpg(Pid::from_raw(pid), signal).is_ok())
    }

    pub fn kill(&self) {
        self.signal(Some(Signal::SIGKILL));
    }

    /// The program was waited for: its id may name another one now.
    pub fn done(&mut self) {
        self.0 = None;
    }

    /// Asks the group to end and kills what is left after [`POLITE`]. The
    /// program must not have been waited for yet: until then its id is its own.
    pub async fn end(&self) {
        let until = Instant::now() + POLITE;
        let mut left = self.signal(Some(Signal::SIGTERM));
        while left && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(25)).await;
            left = self.signal(None);
        }
        self.kill();
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}
