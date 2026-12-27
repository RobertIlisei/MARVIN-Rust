//! The process killed at each named step of a firing: what the next start does.
//! The window is the original's: the record leaves the disk before the turn
//! starts, so a kill between the two loses it and can never run it twice.

#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_followups::clock::{Clock, TokioClock};
use marvin_followups::supervisor::ledger::Ledger;
use marvin_followups::wakeups::{Host, Wakeups};
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use serde_json::json;

const DIR: &str = "WAKEUP_CRASH_DIR";
const STEP: &str = "WAKEUP_CRASH_STEP";
const EPOCH: i64 = 1_800_000_000_000;

/// Writes each turn it is given to a file, which outlives the process.
struct Log(PathBuf);

impl Host for Log {
    fn busy(&self, _: &str) -> bool {
        false
    }
    fn stopping(&self) -> bool {
        false
    }
    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.0)
            .unwrap();
        writeln!(file, "{}", record.text("id").unwrap_or_default()).unwrap();
        Box::pin(async { None })
    }
}

fn wakeups(dir: &Path) -> Wakeups {
    let clock: Arc<dyn Clock> = Arc::new(TokioClock::from(EPOCH));
    let data = DataDir(dir.to_path_buf());
    let ledger = Arc::new(Ledger::new(data.clone(), clock.clone()));
    let wakeups = Wakeups::new(data, clock, ledger);
    wakeups.set_host(Arc::new(Log(dir.join("turns.log"))));
    wakeups
}

fn turns(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("turns.log")).map_or(0, |text| text.lines().count())
}

/// The process that dies. Run by the test below, a no-op on its own.
#[tokio::test(start_paused = true)]
async fn child() {
    let (Ok(dir), Ok(step)) = (std::env::var(DIR), std::env::var(STEP)) else {
        return;
    };
    let wakeups = wakeups(Path::new(&dir));
    wakeups.set_step(Box::new(move |at| {
        if at == step {
            std::process::abort();
        }
    }));
    let request = json!({
        "marvinSessionId": "s", "projectId": "p", "cwd": "/w", "model": "m",
        "delaySeconds": 60, "reason": "r", "prompt": "q", "schedulingDepth": 0,
    });
    wakeups.schedule(&request).unwrap();
    tokio::time::sleep(Duration::from_secs(120)).await;
}

#[tokio::test(start_paused = true)]
async fn a_kill_at_any_step_never_runs_a_wakeup_twice() {
    // (step, turns started before the kill, turns after the next start)
    for (step, before, after) in [
        ("wakeup.firing", 0, 1),
        ("wakeup.unpersisted", 0, 0),
        ("wakeup.started", 1, 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "child", "--nocapture"])
            .env(DIR, dir.path())
            .env(STEP, step)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{step}: the process was not killed");
        assert_eq!(turns(dir.path()), before, "{step}");
        // Twice: a second start finds nothing left to run.
        for _ in 0..2 {
            wakeups(dir.path()).arm_all();
            tokio::time::sleep(Duration::from_secs(600)).await;
            assert_eq!(turns(dir.path()), after, "{step}");
        }
    }
}
