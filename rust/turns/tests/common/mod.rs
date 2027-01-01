//! An engine on its own data folder, with a runner that does what a test says.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_policy::PolicyEnv;
use marvin_sessions::meta::{Seed, upsert_session_meta};
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{
    BoxFuture, Followups, Oversight, RunInput, RunResult, Runner, TurnHost, WakeupRecord,
};
use marvin_turns::orch::TurnParams;
use marvin_turns::registry::{Kind, LiveTurn, NewTurn};
use serde_json::{Value, json};

pub const PROJECT: &str = "proj";

pub type Script =
    Box<dyn Fn(RunInput, Arc<dyn TurnHost>) -> BoxFuture<'static, RunResult> + Send + Sync>;

pub struct Scripted(pub Script);

impl Runner for Scripted {
    fn run(&self, input: RunInput, host: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        (self.0)(input, host)
    }
}

pub fn ok() -> RunResult {
    RunResult {
        ok: true,
        cost_usd: Some(json!(0)),
        ..RunResult::default()
    }
}

/// What the stand-ins were asked for.
#[derive(Default)]
pub struct Recorded {
    pub scheduled: Mutex<Vec<Value>>,
    pub rearmed: Mutex<Vec<WakeupRecord>>,
    pub spend: Mutex<Vec<Option<f64>>>,
    /// Held: the supervisor's message is read until the test lets go.
    pub reading: tokio::sync::Mutex<()>,
    pub read: AtomicUsize,
    /// The tab has a job or wakeup of its own pending.
    pub waiting: AtomicBool,
}

struct Recorder(Arc<Recorded>);

impl Followups for Recorder {
    fn schedule(&self, request: Value) -> Result<(), String> {
        self.0.scheduled.lock().expect("lock").push(request);
        Ok(())
    }

    fn rearm_preempted(&self, record: &WakeupRecord, _: i64) {
        self.0.rearmed.lock().expect("lock").push(record.clone());
    }

    fn at_limit(&self, depth: i64) -> bool {
        depth >= 8
    }

    fn waiting(&self, _: &str) -> bool {
        self.0.waiting.load(Ordering::SeqCst)
    }
}

impl Oversight for Recorder {
    fn fire_refusal<'a>(
        &'a self,
        _: &'a WakeupRecord,
    ) -> BoxFuture<'a, Option<(&'static str, String)>> {
        Box::pin(async {
            self.0.read.fetch_add(1, Ordering::SeqCst);
            let _done = self.0.reading.lock().await;
            None
        })
    }

    fn tab_spend(&self, _: &str, cost: Option<f64>) {
        self.0.spend.lock().expect("lock").push(cost);
    }
}

pub struct Bench {
    pub dir: tempfile::TempDir,
    pub engine: Arc<Engine>,
    pub recorded: Arc<Recorded>,
}

impl Bench {
    pub fn new(script: Script) -> Self {
        let dir = tempfile::tempdir().expect("temp");
        let recorded = Arc::new(Recorded::default());
        let engine = Arc::new(engine_on(dir.path(), script, &recorded));
        Self {
            dir,
            engine,
            recorded,
        }
    }

    /// Another engine on the same data folder: the process after a restart.
    pub fn restarted(&self, script: Script) -> Arc<Engine> {
        Arc::new(engine_on(self.dir.path(), script, &self.recorded))
    }

    pub fn work_dir(&self) -> String {
        self.dir.path().to_string_lossy().into_owned()
    }

    pub fn tab(&self, session: &str, extra: &[(&str, Option<Value>)]) {
        let seed = Seed {
            work_dir: self.work_dir(),
            tree: json!({"mode": "shared"}),
            posture: posture(),
        };
        upsert_session_meta(&self.engine.data, PROJECT, session, seed, extra, 1).expect("meta");
    }

    pub fn params(&self, message: &str) -> TurnParams {
        TurnParams {
            message: message.into(),
            cwd: self.work_dir(),
            work_dir: Some(self.work_dir()),
            model: "claude-opus-5-5".into(),
            permission_strategy: "auto".into(),
            mode: Some("agent".into()),
            thinking_mode: "high".into(),
            personality: "ultron".into(),
            ..TurnParams::default()
        }
    }

    pub fn register(
        &self,
        turn: &str,
        session: &str,
        kind: Kind,
        by_supervisor: bool,
    ) -> Arc<LiveTurn> {
        self.engine.turns.register(NewTurn {
            turn: turn.into(),
            session: session.into(),
            project: PROJECT.into(),
            kind,
            by_supervisor,
            external: false,
        })
    }

    /// A turn run to its end, as the chat route starts one.
    pub async fn run(&self, turn: &str, session: &str, message: &str) {
        let live = self.register(turn, session, Kind::Human, false);
        self.engine.run_detached(live, self.params(message)).await;
    }

    pub fn transcript(&self, session: &str) -> Vec<Value> {
        transcript(&self.engine, session)
    }

    pub fn meta(&self, session: &str) -> marvin_sessions::meta::Meta {
        self.engine.meta(PROJECT, session).expect("meta")
    }

    pub fn wakeup(&self, session: &str, extra: Value) -> WakeupRecord {
        let mut record = json!({
            "id": "w1", "marvinSessionId": session, "projectId": PROJECT,
            "cwd": self.work_dir(), "workDir": self.work_dir(),
            "model": "claude-opus-5-5", "advisorModel": null, "personality": "ultron",
            "permissionStrategy": "auto", "thinkingMode": "high",
            "prompt": "check the build", "reason": "test", "depth": 0,
        });
        for (key, value) in extra.as_object().expect("object") {
            record[key] = value.clone();
        }
        WakeupRecord(record.as_object().expect("object").clone())
    }
}

pub fn posture() -> Value {
    json!({"model": "claude-opus-5-5", "advisorModel": null, "personality": "ultron",
           "permissionStrategy": "auto", "thinkingMode": "high", "mode": "agent"})
}

pub fn engine_on(dir: &std::path::Path, script: Script, recorded: &Arc<Recorded>) -> Engine {
    let home = dir.to_string_lossy().into_owned();
    let mut parts = Parts::with_runner(Arc::new(Scripted(script)));
    parts.followups = Arc::new(Recorder(recorded.clone()));
    parts.oversight = Arc::new(Recorder(recorded.clone()));
    let policy = PolicyEnv {
        home: home.clone(),
        cwd: home.clone(),
        sidecar_port: "3999".into(),
        data_dir: home,
    };
    Engine::new(DataDir(dir.to_path_buf()), policy, parts, None)
}

pub fn transcript(engine: &Engine, session: &str) -> Vec<Value> {
    let path = engine.data.session_file(PROJECT, session).expect("path");
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).expect("a transcript line"))
        .collect()
}

pub fn types(records: &[Value]) -> Vec<&str> {
    records.iter().filter_map(|r| r["type"].as_str()).collect()
}

/// Waits, a little, for something another task does.
pub async fn until(mut done: impl FnMut() -> bool) {
    for _ in 0..2_000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("never happened");
}
