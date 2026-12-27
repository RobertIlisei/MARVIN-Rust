//! The port side of `difftest/drive.py`: the same ops as `original.mjs`.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::Followups;
use marvin_followups::clock::{Clock, SystemClock, TokioClock};
use marvin_followups::control::ControlCtx;
use marvin_followups::wakeups::Host;
use marvin_policy::PolicyEnv;
use marvin_trees::{Trees, World};
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{
    BoxFuture, RunInput, RunResult, Runner, TurnDone, TurnHost, WakeupRecord,
};
use marvin_turns::registry::{Kind, LiveTurn, NewTurn, Terminal};
use serde_json::{Value, json};

const EPOCH: i64 = 1_800_000_000_000;

struct NoRunner;
impl Runner for NoRunner {
    fn run(&self, _: RunInput, _: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        Box::pin(async { RunResult::default() })
    }
}

/// What the trees ask, answered from the package, as the application would.
#[derive(Default)]
struct Glue(std::sync::OnceLock<std::sync::Weak<Followups>>);

impl Glue {
    fn followups(&self) -> Option<Arc<Followups>> {
        self.0.get()?.upgrade()
    }
}

impl World for Glue {
    fn session_busy(&self, session: &str) -> bool {
        self.followups()
            .and_then(|f| f.engine())
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()))
    }
    fn job_running(&self, session: &str) -> Option<String> {
        self.followups()?.job_running(session)
    }
    fn foreign_job_dirs(&self, session: &str) -> Vec<String> {
        self.followups()
            .map(|f| f.foreign_job_dirs(session))
            .unwrap_or_default()
    }
}

/// Wakeups that fire are written down; nothing is started.
#[derive(Default)]
struct Fired {
    records: Mutex<Vec<Value>>,
    busy: Mutex<HashMap<String, bool>>,
    stopping: AtomicBool,
}

struct Recorder(Arc<Fired>);

impl Host for Recorder {
    fn busy(&self, session: &str) -> bool {
        self.0.busy.lock().unwrap().get(session) == Some(&true)
    }
    fn stopping(&self) -> bool {
        self.0.stopping.load(Ordering::SeqCst)
    }
    fn start(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        Box::pin(async move {
            self.0.records.lock().unwrap().push(Value::Object(record.0));
            None
        })
    }
}

fn reply(r: Reply) -> Value {
    json!({"status": r.status, "body": String::from_utf8_lossy(&r.body)})
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn ctx_of(v: &Value) -> ControlCtx {
    ControlCtx {
        marvin_session_id: text(v, "marvinSessionId").into(),
        project_id: text(v, "projectId").into(),
        cwd: text(v, "cwd").into(),
        work_dir: v["workDir"].as_str().map(str::to_string),
        model: text(v, "model").into(),
        advisor_model: v["advisorModel"].as_str().map(str::to_string),
        personality: text(v, "personality").into(),
        permission_strategy: text(v, "permissionStrategy").into(),
        playwright_enabled: v["playwrightEnabled"].as_bool(),
        thinking_mode: text(v, "thinkingMode").into(),
        advisor_thinking_mode: v["advisorThinkingMode"].as_str().map(str::to_string),
        depth: v["depth"].as_i64().unwrap_or(0),
        on_chain_cap: None,
    }
}

struct Side {
    root: String,
    followups: Arc<Followups>,
    engine: Arc<Engine>,
    fired: Arc<Fired>,
    live: HashMap<String, Arc<LiveTurn>>,
    token: String,
    fake: bool,
}

impl Side {
    async fn http(&mut self, op: &Value) -> Value {
        let mut query = form_urlencoded::Serializer::new(String::new());
        for (k, v) in op["query"].as_object().into_iter().flatten() {
            query.append_pair(k, v.as_str().unwrap_or_default());
        }
        let query = Query::of(Some(&query.finish()));
        let body = op["body"].as_str().unwrap_or_default().as_bytes();
        let token = match &op["token"] {
            Value::Bool(true) => Some(self.token.as_str()),
            Value::String(s) => Some(s.as_str()),
            _ => None,
        };
        let f = &self.followups;
        let out = match (text(op, "method"), text(op, "route")) {
            ("GET", "session/stop-all") => f.stop_all_get(&query),
            ("POST", "session/stop-all") => f.stop_all_post(body),
            ("POST", "sessions/attention") => f.attention_post(body),
            ("POST", "sessions/close") => f.close_post(body).await,
            ("GET", "sessions/interrupted") => f.interrupted_get(&query),
            ("PUT", "sessions/posture") => f.posture_put(token, body, &|_| None).await,
            ("POST", "sessions/resume") => f.resume_post(body).await,
            ("POST", "sessions/sync") => f.sync_post(body).await,
            ("PUT", "sessions/meta") => f.meta_put(body).await,
            ("PUT", "sessions/plans") => f.plans_put(&query, body),
            ("GET", "sessions/watch") => f.watch_get(&query).await,
            ("GET", "wakeups") => f.wakeups_get(&query),
            ("DELETE", "wakeups") => f.wakeups_delete(&query),
            ("GET", "background-jobs") => f.jobs_get(&query),
            ("DELETE", "background-jobs") => f.jobs_delete(&query),
            ("POST", "notices") => f.notices_post(token, body),
            ("DELETE", "notices") => f.notices_delete(token, &query),
            ("GET", "backlog/counts") => f.backlog_counts(&query),
            ("GET", "audit/auto") => {
                let ctx = Ctx {
                    data_dir: f.data.clone(),
                    server_dir: self.root.clone(),
                    home: format!("{}/home", self.root),
                    env: std::env::vars().collect(),
                    trash: "/usr/bin/false".into(),
                };
                marvin_followups::routes::audit_auto(&ctx, &query)
            }
            other => panic!("no route {other:?}"),
        };
        reply(out)
    }

    async fn run(&mut self, op: &Value) -> Value {
        match text(op, "op") {
            "tool" => {
                let out = self
                    .followups
                    .control()
                    .call(&ctx_of(&op["ctx"]), text(op, "name"), &op["args"])
                    .await;
                let words: Vec<&str> = out
                    .content
                    .iter()
                    .filter_map(|c| c["text"].as_str())
                    .collect();
                json!({"text": words.join("\n"), "isError": out.is_error})
            }
            "http" => self.http(op).await,
            "fire" => {
                let record = op["record"].as_object().cloned().unwrap_or_default();
                drop(self.followups.wakeups.fire_now(WakeupRecord(record)).await);
                Value::Null
            }
            "advance" => {
                tokio::time::sleep(Duration::from_millis(op["ms"].as_u64().unwrap_or(0))).await;
                Value::Null
            }
            "arm" => {
                let stats = self.followups.wakeups.arm_all();
                json!({"armed": stats.armed, "firedImmediately": stats.fired_immediately,
                       "dropped": stats.dropped})
            }
            "busy" => {
                let session = text(op, "session").to_string();
                let on = op["on"] == true;
                self.fired.busy.lock().unwrap().insert(session.clone(), on);
                if on && !self.live.contains_key(&session) {
                    let turn = self.engine.turns.register(NewTurn {
                        turn: format!("t-{session}"),
                        session: session.clone(),
                        project: text(op, "project").into(),
                        kind: Kind::Human,
                        by_supervisor: false,
                    });
                    self.live.insert(session, turn);
                } else if !on && let Some(turn) = self.live.remove(&session) {
                    self.engine.turns.end(
                        &turn,
                        Terminal {
                            name: "turn.completed",
                            data: json!({}),
                        },
                    );
                }
                Value::Null
            }
            "boot" => {
                self.followups
                    .supervisor
                    .boot(&self.followups.ledger)
                    .unwrap();
                self.token =
                    std::fs::read_to_string(format!("{}/data/supervisor/token", self.root))
                        .unwrap()
                        .trim()
                        .into();
                Value::Null
            }
            "write" => {
                let file = std::path::Path::new(&self.root).join(text(op, "path"));
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text(op, "content")).unwrap();
                Value::Null
            }
            "git" => {
                let args: Vec<&str> = op["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let out = std::process::Command::new("git")
                    .args(args)
                    .current_dir(std::path::Path::new(&self.root).join(text(op, "cwd")))
                    .output()
                    .unwrap();
                json!({"status": out.status.code()})
            }
            "jobs-done" => {
                for _ in 0..1000 {
                    if self.followups.jobs.list(None).is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                Value::Null
            }
            other => panic!("unknown op {other} fake={}", self.fake),
        }
    }
}

fn main() {
    let root = std::env::var("ROOT").expect("ROOT");
    let fake = std::env::var("CLOCK").is_ok_and(|c| c == "fake");
    // Reading stdin blocks its thread, so what an op leaves running needs
    // others. The paused clock of the fake mode allows only one.
    let mut builder = if fake {
        let mut one = tokio::runtime::Builder::new_current_thread();
        one.start_paused(true);
        one
    } else {
        let mut some = tokio::runtime::Builder::new_multi_thread();
        some.worker_threads(2);
        some
    };
    let runtime = builder.enable_all().build().unwrap();
    runtime.block_on(async move {
        let data = DataDir(format!("{root}/data").into());
        let clock: Arc<dyn Clock> = if fake {
            Arc::new(TokioClock::from(EPOCH))
        } else {
            Arc::new(SystemClock)
        };
        let glue = Arc::new(Glue::default());
        let locks = Locks::default();
        let trees = Trees::new(
            data.clone(),
            std::env::vars().collect(),
            glue.clone(),
            locks.clone(),
        );
        let home = format!("{root}/home");
        let followups = Followups::new(data.clone(), home.clone(), clock, trees.clone());
        let _ = glue.0.set(Arc::downgrade(&followups));
        let mut parts = Parts::with_runner(Arc::new(NoRunner));
        parts.followups = followups.clone();
        parts.trees = Arc::new(trees);
        let policy = PolicyEnv {
            home: home.clone(),
            cwd: home,
            sidecar_port: "3999".into(),
            data_dir: format!("{root}/data"),
        };
        let mut engine = Engine::new(data, policy, parts, None);
        engine.locks = locks;
        let engine = Arc::new(engine);
        let fired = Arc::new(Fired::default());
        // The first host stands: the recorder, before the engine's.
        followups
            .wakeups
            .set_host(Arc::new(Recorder(fired.clone())));
        followups.attach(&engine);
        let mut side = Side {
            root: root.clone(),
            followups,
            engine,
            fired,
            live: HashMap::new(),
            token: String::new(),
            fake,
        };
        let mut seen = 0;
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap().replace("<ROOT>", &side.root);
            let op: Value = serde_json::from_str(&line).unwrap();
            let result = side.run(&op).await;
            for _ in 0..4 {
                tokio::task::yield_now().await;
            }
            if !side.fake {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let records = side.fired.records.lock().unwrap().clone();
            let news = records[seen..].to_vec();
            seen = records.len();
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", json!({"result": result, "fired": news})).unwrap();
        }
    });
}
