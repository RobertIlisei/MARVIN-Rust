//! What the engine says about its memory (`memory-watch.ts`,
//! `memory-telemetry.ts`). This engine has no heap with a ceiling, so there is
//! nothing to warn about: the fields the health route shows stay, the heap ones
//! at zero, and only resident memory is measured.

use marvin_base::spawn::StartAsync as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_base::{fsx, js, json};
use serde_json::{Value, json};

const LINE_EVERY: Duration = Duration::from_secs(10 * 60);
const SAMPLE_EVERY: Duration = Duration::from_secs(15);
/// A tick late by this much means the engine was blocked, or the Mac asleep.
const STALL_MS: u128 = 5_000;

pub struct Memory {
    started: Instant,
    since: String,
    rss_mb: Mutex<u64>,
}

impl Memory {
    pub fn new() -> Arc<Memory> {
        Arc::new(Memory {
            started: Instant::now(),
            since: js::now_iso(),
            rss_mb: Mutex::new(0),
        })
    }

    /// The `memory` object of `GET /api/health`.
    pub fn state(&self) -> Value {
        let uptime = (self.started.elapsed().as_secs() + 30) / 60;
        json!({
            "heapUsedMb": 0,
            "heapLimitMb": 0,
            "share": 0,
            "level": "ok",
            "rssMb": self.rss(),
            "uptimeMin": uptime,
            "levelSince": self.since,
        })
    }

    fn rss(&self) -> u64 {
        self.rss_mb.lock().map_or(0, |v| *v)
    }

    async fn sample(&self) -> u64 {
        let pid = std::process::id().to_string();
        let mut ps = tokio::process::Command::from(marvin_base::spawn::command("/bin/ps", None));
        ps.args(["-o", "rss=", "-p", &pid]).kill_on_drop(true);
        let run = ps.start_output();
        let kib = tokio::time::timeout(Duration::from_secs(5), run)
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .parse::<u64>()
                    .ok()
            });
        if let (Some(kib), Ok(mut rss)) = (kib, self.rss_mb.lock()) {
            *rss = (kib + 512) / 1024;
        }
        self.rss()
    }

    /// Writes `memory-state.json` once, then a `process.memory` line now and
    /// every ten minutes, and a line when the engine was stalled. Runs until
    /// the task is dropped.
    pub async fn run(self: Arc<Memory>, data: PathBuf, log: impl Fn(Value) + Send) {
        self.sample().await;
        write_state_file(&data, &self.state());
        let mut peak = self.rss();
        let mut line_at = Instant::now();
        let mut ticked = Instant::now();
        let mut first = true;
        loop {
            if first || line_at.elapsed() >= LINE_EVERY {
                let state = self.state();
                log(json!({
                    "kind": "process.memory",
                    "rssMb": state["rssMb"],
                    "uptimeMin": state["uptimeMin"],
                    "rssPeakMb": peak,
                }));
                line_at = Instant::now();
                peak = 0;
                first = false;
            }
            tokio::time::sleep(SAMPLE_EVERY).await;
            let late = ticked.elapsed().saturating_sub(SAMPLE_EVERY).as_millis();
            ticked = Instant::now();
            if late >= STALL_MS {
                log(json!({"kind": "process.eventloop.stall", "blockedMs": late as u64}));
            }
            peak = peak.max(self.sample().await);
        }
    }
}

/// Atomic, so a script that polls never reads half of it. Never fails a turn.
pub fn write_state_file(data: &Path, state: &Value) {
    if std::fs::create_dir_all(data).is_ok() {
        let _ = fsx::write_atomic(&data.join("memory-state.json"), json::stringify(state));
    }
}
