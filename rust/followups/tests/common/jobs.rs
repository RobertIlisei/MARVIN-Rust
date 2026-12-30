//! A job runner over real processes, the real clock and a fake engine.

#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_followups::clock::{Clock, SystemClock};
use marvin_followups::jobs::{JobContext, Jobs};
use marvin_followups::machine::Machine;
use marvin_followups::supervisor::ledger::Ledger;
use marvin_followups::wakeups::Wakeups;
use marvin_trees::{Trees, World};
use marvin_turns::host::WakeupRecord;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};

use super::{FakeHost, merge};

struct Alone;
impl World for Alone {}

pub fn trees(data: &DataDir) -> Trees {
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| k == "PATH" || k == "HOME")
        .collect();
    Trees::new(data.clone(), env, Arc::new(Alone), Locks::default())
}

pub struct Jobbed {
    pub dir: tempfile::TempDir,
    pub root: String,
    pub data: DataDir,
    pub clock: Arc<dyn Clock>,
    pub wakeups: Wakeups,
    pub jobs: Jobs,
    pub machine: Arc<Machine>,
    pub host: Arc<FakeHost>,
    /// Processes a test must not leave behind.
    pub mine: std::sync::Mutex<Vec<i32>>,
}

impl Drop for Jobbed {
    fn drop(&mut self) {
        for job in self.jobs.list(None) {
            self.jobs.cancel(&job.id);
        }
        for pid in self.mine.lock().unwrap().drain(..) {
            if pid > 1 && alive(pid) {
                let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
            }
        }
    }
}

impl Jobbed {
    pub fn new() -> Self {
        Self::at(tempfile::tempdir().unwrap())
    }

    /// A second engine on the folder of the first is one after a restart.
    pub fn at(dir: tempfile::TempDir) -> Self {
        let root = std::fs::canonicalize(dir.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let data = DataDir(root.clone().into());
        let (clock, wakeups, jobs, host, machine) = engine(&data);
        Self {
            dir,
            root,
            data,
            clock,
            wakeups,
            jobs,
            machine,
            host,
            mine: Default::default(),
        }
    }

    pub fn ctx(&self, extra: Value) -> JobContext {
        let mut ctx = json!({
            "marvinSessionId": "sess", "projectId": "proj", "cwd": self.root,
            "model": "m", "advisorModel": null, "personality": "marvin",
            "permissionStrategy": "auto", "thinkingMode": "high", "depth": 0,
        });
        merge(&mut ctx, extra);
        JobContext(ctx.as_object().unwrap().clone())
    }

    pub fn start(&self, command: &str) -> (String, i32) {
        self.start_with(command, "t", json!({}))
    }

    pub fn start_with(&self, command: &str, reason: &str, extra: Value) -> (String, i32) {
        let (id, pid) = self
            .jobs
            .start(command, reason, self.ctx(extra))
            .unwrap_or_else(|e| panic!("{command}: {}", e.error));
        self.mine.lock().unwrap().push(pid);
        (id, pid)
    }

    pub fn ledger_file(&self) -> std::path::PathBuf {
        self.data.0.join("background-jobs.json")
    }

    pub fn ledger_ids(&self) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(self.ledger_file()) else {
            return Vec::new();
        };
        let file: Value = serde_json::from_str(&text).unwrap();
        file["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|j| j["id"].as_str().unwrap().to_string())
            .collect()
    }

    pub fn fired(&self) -> Vec<WakeupRecord> {
        self.host.started.lock().unwrap().clone()
    }

    pub async fn next_fire(&self) -> WakeupRecord {
        let before = self.fired().len();
        until(|| self.fired().len() > before).await;
        self.fired()[before].clone()
    }

    /// The pid a job's own shell wrote into `file`.
    pub async fn child_pid(&self, file: &str) -> i32 {
        let path = format!("{}/{file}", self.root);
        let read = || {
            std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| t.trim().parse::<i32>().ok())
                .filter(|p| *p > 1)
        };
        until(|| read().is_some()).await;
        let pid = read().unwrap();
        self.mine.lock().unwrap().push(pid);
        pid
    }
}

pub fn engine(data: &DataDir) -> (Arc<dyn Clock>, Wakeups, Jobs, Arc<FakeHost>, Arc<Machine>) {
    let machine = Machine::new(data.clone());
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ledger = Arc::new(Ledger::new(data.clone(), clock.clone()));
    let wakeups = Wakeups::new(data.clone(), clock.clone(), ledger);
    let host = Arc::new(FakeHost::default());
    wakeups.set_host(host.clone());
    let jobs = Jobs::new(
        data.clone(),
        data.0.join("home").to_string_lossy().into_owned(),
        clock.clone(),
        wakeups.clone(),
        trees(data),
        machine.clone(),
    );
    (clock, wakeups, jobs, host, machine)
}

pub fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

pub async fn until(mut done: impl FnMut() -> bool) {
    for _ in 0..1_000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened");
}
