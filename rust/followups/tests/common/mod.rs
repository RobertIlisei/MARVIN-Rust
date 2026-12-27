//! A scheduler on its own data folder, with a fake engine and a clock that
//! follows tokio's paused time.

#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

pub mod jobs;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use marvin_base::paths::DataDir;
use marvin_followups::clock::{Clock, TokioClock};
use marvin_followups::supervisor::ledger::Ledger;
use marvin_followups::wakeups::{Host, Wakeups};
use marvin_turns::host::{BoxFuture, TurnDone, WakeupRecord};
use serde_json::{Value, json};

pub const EPOCH: i64 = 1_800_000_000_000;
pub const SESSION: &str = "sess-1";
pub const PROJECT: &str = "proj-1";

#[derive(Default)]
pub struct FakeHost {
    pub busy: Mutex<HashSet<String>>,
    pub rewinding: Mutex<HashSet<String>>,
    pub stopping: AtomicBool,
    pub started: Mutex<Vec<WakeupRecord>>,
}

impl Host for FakeHost {
    fn busy(&self, session: &str) -> bool {
        self.busy.lock().unwrap().contains(session)
    }
    fn rewinding(&self, session: &str) -> bool {
        self.rewinding.lock().unwrap().contains(session)
    }
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        Box::pin(async move {
            self.started.lock().unwrap().push(record);
            None
        })
    }
}

pub struct Bench {
    pub dir: tempfile::TempDir,
    pub clock: Arc<dyn Clock>,
    pub ledger: Arc<Ledger>,
    pub wakeups: Wakeups,
    pub host: Arc<FakeHost>,
}

impl Bench {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(TokioClock::from(EPOCH));
        let data = DataDir(dir.path().to_path_buf());
        let ledger = Arc::new(Ledger::new(data.clone(), clock.clone()));
        let wakeups = Wakeups::new(data, clock.clone(), ledger.clone());
        let host = Arc::new(FakeHost::default());
        wakeups.set_host(host.clone());
        Self {
            dir,
            clock,
            ledger,
            wakeups,
            host,
        }
    }

    pub fn file(&self) -> std::path::PathBuf {
        self.dir
            .path()
            .join("wakeups")
            .join(format!("{PROJECT}.json"))
    }

    pub fn write_file(&self, records: &[&WakeupRecord]) {
        let rows: Vec<Value> = records.iter().map(|r| Value::Object(r.0.clone())).collect();
        std::fs::create_dir_all(self.file().parent().unwrap()).unwrap();
        std::fs::write(self.file(), json!({ "wakeups": rows }).to_string()).unwrap();
    }

    pub fn record(&self, extra: Value) -> WakeupRecord {
        let mut record = json!({
            "id": "fixed-id", "marvinSessionId": SESSION, "projectId": PROJECT,
            "cwd": "/tmp/project", "model": "claude-opus-4-8", "advisorModel": null,
            "personality": "marvin", "permissionStrategy": "auto", "thinkingMode": "high",
            "prompt": "Check the build.", "reason": "check build",
            "createdAt": "2027-01-15T08:00:00.000Z",
            "fireAt": self.clock.now_ms() + 600_000, "depth": 1,
        });
        merge(&mut record, extra);
        WakeupRecord(record.as_object().unwrap().clone())
    }

    pub fn started(&self) -> Vec<WakeupRecord> {
        self.host.started.lock().unwrap().clone()
    }

    pub fn busy(&self, session: &str) {
        self.host.busy.lock().unwrap().insert(session.into());
    }

    pub fn idle(&self, session: &str) {
        self.host.busy.lock().unwrap().remove(session);
    }
}

pub fn merge(target: &mut Value, extra: Value) {
    for (key, value) in extra.as_object().unwrap() {
        target[key] = value.clone();
    }
}

pub fn input(extra: Value) -> Value {
    let mut request = json!({
        "marvinSessionId": SESSION, "projectId": PROJECT, "cwd": "/tmp/project",
        "model": "claude-opus-4-8", "advisorModel": null, "personality": "marvin",
        "permissionStrategy": "auto", "thinkingMode": "high", "delaySeconds": 600,
        "reason": "check build", "prompt": "Check the build status.", "schedulingDepth": 0,
    });
    merge(&mut request, extra);
    request
}

/// Lets the due timers run.
pub async fn advance(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms + 1)).await;
}
