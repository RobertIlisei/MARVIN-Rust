//! What the engine says about its memory (ADR-0140). There is no heap with a
//! ceiling, so there is nothing to warn about: the fields the health route shows
//! stay, the heap ones at zero.
//!
//! `rssMb` is the physical footprint, the number Activity Monitor shows: what
//! macOS charges to the process, with what it compressed or swapped out. The
//! resident size leaves that out, so on a Mac short of memory an engine that
//! holds 2.4 GB looks like one of 0.5 GB.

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

const FOOTPRINT: [&str; 4] = ["-f", "bytes", "--noCategories", "-p"];

/// In MB: what the process holds, and the most it ever held.
#[derive(Debug, PartialEq)]
struct Size {
    now: u64,
    most: u64,
}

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

    /// Reads the size of this process and writes it to `memory-state.json`.
    /// The answer is the most it ever held, in MB; the size read is `rssMb`.
    pub async fn measure(&self, data: &Path) -> u64 {
        let size = match size_from("/usr/bin/footprint", &FOOTPRINT, footprint_of).await {
            Some(size) => Some(size),
            None => size_from("/bin/ps", &["-o", "rss=", "-p"], resident_of).await,
        };
        if let (Some(size), Ok(mut mb)) = (&size, self.rss_mb.lock()) {
            *mb = size.now;
        }
        write_state_file(data, &self.state());
        size.map_or(0, |s| s.most)
    }

    /// Keeps `memory-state.json` current, writes a `process.memory` line now and
    /// every ten minutes, and a line when the engine was stalled. Runs until
    /// the task is dropped.
    pub async fn run(self: Arc<Memory>, data: PathBuf, log: impl Fn(Value) + Send) {
        let mut most = self.measure(&data).await;
        let mut peak = most;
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
            // A peak between two samples shows only in the most it ever held.
            let ever = self.measure(&data).await;
            peak = peak.max(if ever > most { ever } else { self.rss() });
            most = most.max(ever);
        }
    }
}

/// What `program args <own pid>` says, as `read` understands it.
async fn size_from(program: &str, args: &[&str], read: fn(&str) -> Option<Size>) -> Option<Size> {
    let command = marvin_base::spawn::command(program, None);
    let mut command = tokio::process::Command::from(command);
    command
        .args(args)
        .arg(std::process::id().to_string())
        .kill_on_drop(true);
    let run = tokio::time::timeout(Duration::from_secs(5), command.start_output());
    let out = run.await.ok()?.ok()?;
    read(&String::from_utf8_lossy(&out.stdout))
}

/// Of `footprint -f bytes`: `    phys_footprint: 2451229576 B`.
fn footprint_of(out: &str) -> Option<Size> {
    let of = |name: &str| {
        let line = out.lines().find_map(|l| l.trim().strip_prefix(name))?;
        let bytes: u64 = line.trim().strip_suffix(" B")?.parse().ok()?;
        Some((bytes + (1 << 19)) >> 20)
    };
    let now = of("phys_footprint:")?;
    Some(Size {
        now,
        most: of("phys_footprint_peak:").unwrap_or(now).max(now),
    })
}

/// Of `ps -o rss=`, in KB. It knows no peak.
fn resident_of(out: &str) -> Option<Size> {
    let now = (out.trim().parse::<u64>().ok()? + 512) / 1024;
    Some(Size { now, most: now })
}

/// Atomic, so a script that polls never reads half of it. Never fails a turn.
pub fn write_state_file(data: &Path, state: &Value) {
    if std::fs::create_dir_all(data).is_ok() {
        let _ = fsx::write_atomic(&data.join("memory-state.json"), json::stringify(state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_footprint_is_read_with_its_peak() {
        let out = "marvin-engine [7]: 64-bit    Footprint: 2451409800 B (16384 bytes per page)\n\
            Auxiliary data:\n    phys_footprint: 2451229576 B\n    phys_footprint_peak: 2453310344 B\n";
        let size = |now, most| Some(Size { now, most });
        assert_eq!(footprint_of(out), size(2338, 2340));
        assert_eq!(footprint_of("phys_footprint: 10485760 B"), size(10, 10));
        assert_eq!(footprint_of("phys_footprint: 10 MB"), None);
        assert_eq!(footprint_of("footprint: no such process"), None);
        assert_eq!(resident_of(" 557440\n"), size(544, 544));
        assert_eq!(resident_of(""), None);
    }
}
