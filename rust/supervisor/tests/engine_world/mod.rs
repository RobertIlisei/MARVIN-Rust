//! A real engine for the supervisor's tests: the runner, the stand-in program
//! in place of the model, and throw-away repositories. A push target is a bare
//! repository in the temp folder, and nothing pushes to it.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_claude::ClaudeCode;
use marvin_files::routes::Query;
use marvin_followups::Followups;
use marvin_followups::clock::{Clock, SystemClock};
use marvin_graph::Graph;
use marvin_policy::PolicyEnv;
use marvin_runner::design::Design;
use marvin_runner::{AgentRunner, Parts as RunnerParts, Surroundings};
use marvin_sessions::meta::{self, Seed};
use marvin_settings::{Cache, Ctx, NoHttp, SystemKeychain};
use marvin_supervisor::dispatch::{Host, Launch};
use marvin_supervisor::inbox::{Draft, build_raw_act};
use marvin_supervisor::perform::Hands;
use marvin_supervisor::runtime::Runtime;
use marvin_supervisor::verbs::live::Live;
use marvin_supervisor::verbs::{Context, Verbs, WakeCount};
use marvin_supervisor::{Loop, Supervisor};
use marvin_trees::Trees;
use marvin_turns::answer::Hand;
use marvin_turns::engine::{Engine, Parts};
use serde_json::{Value, json};

pub const PROJECT: &str = "proj";

/// The system clock, moved ahead by a test that needs time to have passed.
#[derive(Default)]
pub struct Ahead(pub std::sync::atomic::AtomicI64);

impl Clock for Ahead {
    fn now_ms(&self) -> i64 {
        SystemClock.now_ms() + self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

pub const PATIENCE: Duration = Duration::from_secs(40);

pub struct Ground {
    pub root: PathBuf,
    pub env: HashMap<String, String>,
}

impl Ground {
    pub fn text(&self, p: &str) -> String {
        self.root.join(p).display().to_string()
    }

    pub fn graph(&self) -> Arc<Graph> {
        Arc::new(Graph::new(
            self.env.clone().into_iter().collect(),
            self.text("home"),
            self.text("home"),
        ))
    }

    pub fn ctx(&self, work: &mut dyn FnMut(&Ctx<'_>)) {
        let keychain = SystemKeychain {
            search_path: String::new(),
        };
        let cache = Cache::default();
        let (data, home) = (self.root.join("data"), self.root.join("home"));
        work(&Ctx {
            data_dir: &data,
            home: &home,
            cwd: &home,
            env: &self.env,
            macos: false,
            keychain: &keychain,
            http: &NoHttp,
            cache: &cache,
        });
    }
}

pub struct Around(Arc<Ground>);

impl Surroundings for Around {
    fn with(&self, work: &mut dyn FnMut(&Ctx<'_>)) {
        self.0.ctx(work);
    }
}

pub struct Wakes(pub Arc<Ground>);

impl Host for Wakes {
    fn launch(&self) -> Result<Launch, String> {
        Ok(Launch {
            executable: program(),
            env: self.0.env.clone().into_iter().collect::<BTreeMap<_, _>>(),
            graph: self.0.graph(),
        })
    }
    fn with_ctx(&self, read: &mut dyn FnMut(&Ctx)) {
        self.0.ctx(read);
    }
}

pub fn program() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../target"),
        PathBuf::from,
    );
    let path = target.join("debug/fake-claude");
    assert!(
        path.is_file(),
        "build it first: cargo build -p marvin-claude --bin fake-claude"
    );
    path
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub struct World {
    pub ground: Arc<Ground>,
    pub followups: Arc<Followups>,
    pub engine: Arc<Engine>,
    pub supervisor: Arc<Supervisor>,
    pub runtime: Arc<Runtime>,
    pub token: String,
    pub ahead: Arc<Ahead>,
    _runner: Arc<AgentRunner>,
    /// Not in a process that works on another one's folders.
    _temp: Option<Arc<tempfile::TempDir>>,
}

impl Drop for World {
    fn drop(&mut self) {
        // Whatever still runs is stopped: the programs die with their turns.
        self.runtime.stop();
        for turn in self.engine.turns.live_in(PROJECT) {
            self.engine.turns.cancel(&turn.session, "user");
        }
    }
}

impl World {
    pub fn new(scripts: Value) -> Self {
        Self::with_env(scripts, &[])
    }

    pub fn with_env(scripts: Value, extra: &[(&str, &str)]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for dir in ["home", "data", "proj", "log"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("script.json"), scripts.to_string()).unwrap();
        let repo = root.join("proj");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.invalid"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("readme.txt"), "made up\n").unwrap();
        std::fs::write(repo.join(".gitignore"), ".marvin/\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "start"]);
        git(&root, &["init", "-q", "--bare", "remote.git"]);
        git(&repo, &["remote", "add", "origin", "../remote.git"]);
        std::fs::write(
            root.join("data/projects.json"),
            json!({"projects": [{"id": PROJECT, "name": "made up", "workDir": repo}]}).to_string(),
        )
        .unwrap();
        let ground = Self::ground(&root, extra);
        Self::open(ground, Some(Arc::new(temp)), Arc::default())
    }

    /// An engine over the folders of another process's world.
    pub fn over(root: &Path) -> Self {
        Self::open(Self::ground(root, &[]), None, Arc::default())
    }

    fn ground(root: &Path, extra: &[(&str, &str)]) -> Arc<Ground> {
        let text = |p: &str| root.join(p).display().to_string();
        let env: HashMap<String, String> = [
            ("PATH", std::env::var("PATH").unwrap()),
            ("HOME", text("home")),
            ("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key".into()),
            ("MARVIN_USE_HOST_CREDENTIALS", "0".into()),
            ("MARVIN_WORKTREE_MIN_FREE_GB", "0".into()),
            ("FAKE_CLAUDE_SCRIPT", text("script.json")),
            ("FAKE_CLAUDE_LOG", text("log")),
            ("FAKE_CLAUDE_ROOT", root.display().to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .chain(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())))
        .collect();
        Arc::new(Ground {
            root: root.to_path_buf(),
            env,
        })
    }

    /// This engine goes, as when its process is killed, and another starts
    /// over the same folders.
    pub fn restarted(&self) -> Self {
        self.runtime.stop();
        for turn in self.engine.turns.live_in(PROJECT) {
            self.engine.turns.cancel(&turn.session, "user");
        }
        Self::open(self.ground.clone(), self._temp.clone(), self.ahead.clone())
    }

    fn open(ground: Arc<Ground>, temp: Option<Arc<tempfile::TempDir>>, ahead: Arc<Ahead>) -> Self {
        let root = ground.root.clone();
        let text = |p: &str| root.join(p).display().to_string();
        let data = DataDir(root.join("data"));
        let locks = Locks::default();
        let glue = Arc::new(Glue::default());
        let trees = Trees::new(
            data.clone(),
            ground.env.clone().into_iter().collect(),
            glue.clone(),
            locks.clone(),
        );
        let clock: Arc<dyn Clock> = ahead.clone();
        let followups = Followups::new(data.clone(), text("home"), clock, trees.clone());
        let _ = glue.0.set(Arc::downgrade(&followups));
        let (supervisor, runtime) =
            Runtime::assemble(followups.clone(), Arc::new(Wakes(ground.clone())));
        let policy = PolicyEnv {
            home: text("home"),
            cwd: text("proj"),
            sidecar_port: "1".into(),
            data_dir: text("data"),
        };
        let surroundings: Arc<dyn Surroundings> = Arc::new(Around(ground.clone()));
        let runner = Arc::new(AgentRunner::new(
            Arc::new(ClaudeCode::stand_in(program(), root.clone())),
            None,
            1,
            surroundings.clone(),
            ground.graph(),
            RunnerParts {
                // The real design rules, as the app wires them.
                hooks: Arc::new(Design::new(data.clone(), surroundings)),
                ..RunnerParts::default()
            },
        ));
        let mut parts = Parts::with_runner(runner.clone());
        parts.followups = followups.clone();
        parts.trees = Arc::new(trees);
        parts.oversight = supervisor.clone();
        let mut engine = Engine::new(data, policy, parts, None);
        engine.locks = locks;
        let engine = Arc::new(engine);
        let _ = runner.engine.set(Arc::downgrade(&engine));
        followups.attach(&engine);
        followups.supervisor.boot(&followups.ledger).unwrap();
        let token = followups.supervisor.current_token().unwrap();
        Self {
            ground,
            followups,
            engine,
            supervisor,
            runtime,
            token,
            ahead,
            _runner: runner,
            _temp: temp,
        }
    }

    pub fn repo(&self) -> PathBuf {
        self.ground.root.join("proj")
    }

    /// The verbs of one wake over the real engine, as the loop makes them.
    pub fn verbs(&self) -> Verbs {
        let state = self.supervisor.state(PROJECT);
        assert_ne!(state["mode"], "off");
        let work_dir = self.repo().display().to_string();
        let live = Arc::new(Live {
            supervisor: self.supervisor.clone(),
            project: PROJECT.into(),
            work_dir: work_dir.clone(),
            wake_id: Some("w-test".into()),
            conversation: None,
            follows: Vec::new(),
            news: None,
        });
        Verbs {
            supervisor: self.supervisor.clone(),
            cx: Context {
                project: PROJECT.into(),
                work_dir,
                wake_id: Some("w-test".into()),
                wake: std::sync::Mutex::new(WakeCount::default()),
                conversation: None,
                follows: Vec::new(),
                news: None,
                deps: live,
            },
        }
    }

    pub fn supervisor_snapshot(&self) -> Value {
        self.runtime.snapshot(PROJECT)
    }

    /// Every card of a new tab has these, whoever asked for the tab.
    pub fn is_a_tab_card(&self, shown: &Value) {
        let head = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(self.repo())
                .args(args)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let tree = json!({"baseRef": head(&["symbolic-ref", "--short", "HEAD"]),
            "baseSha": head(&["rev-parse", "HEAD"]), "mode": "worktree"});
        assert_eq!(shown["tree"], tree, "{shown}");
        let posture = shown["posture"].as_object().unwrap();
        let keys: Vec<&str> = posture.keys().map(String::as_str).collect();
        assert_eq!(keys, ["model", "modelLabel", "effort", "strategy", "mode"]);
        assert!(posture.values().all(Value::is_string), "{shown}");
        assert!(shown["wider"].is_array(), "{shown}");
        let known = shown.get("notCompared").expect("whether it was compared");
        assert!(known.is_null() || known.is_string(), "{shown}");
        assert!(shown["delegation"].is_string(), "{shown}");
        assert!(shown["requestedBy"]["kind"].is_string(), "{shown}");
    }

    pub fn start_supervisor(&self, extra: Value) {
        let mut body = json!({"projectId": PROJECT, "action": "start"});
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        self.supervisor
            .apply_action(&body, Some(&self.token))
            .unwrap();
    }

    pub fn state_edit(&self, edit: impl FnOnce(&mut Value)) {
        let mut state = self.supervisor.state(PROJECT);
        edit(&mut state);
        self.followups.supervisor.commit(PROJECT, state).unwrap();
    }

    /// A tab of the shared checkout, as the chat route leaves one.
    pub fn tab(&self, id: &str, strategy: &str) {
        self.tab_with(id, strategy, &[]);
    }

    /// The user's first message of a tab, as the chat route records it.
    pub fn begun(&self, id: &str) {
        let line = json!({"type": "turn.user", "at": "2027-01-15T08:00:00.000Z",
            "message": "Repair the counter"});
        marvin_sessions::transcript::append_session_turn(&self.engine.data, PROJECT, id, &line)
            .unwrap();
    }

    pub fn tab_with(&self, id: &str, strategy: &str, patch: &[(&str, Option<Value>)]) {
        let repo = self.repo().display().to_string();
        let posture = json!({"model": "claude-opus-5-5", "advisorModel": null,
            "personality": "marvin", "permissionStrategy": strategy,
            "thinkingMode": "high", "mode": "agent"});
        meta::upsert_session_meta(
            &self.engine.data,
            PROJECT,
            id,
            Seed {
                work_dir: repo,
                tree: json!({"mode": "shared"}),
                posture,
            },
            patch,
            1,
        )
        .unwrap();
    }

    /// A turn of a tab, started as a scheduled one, left running.
    pub fn turn(&self, session: &str, message: &str) {
        let record = json!({"id": format!("w-{session}-{message}"), "marvinSessionId": session,
            "projectId": PROJECT, "cwd": self.repo(), "workDir": self.repo(),
            "model": "claude-opus-5-5", "advisorModel": null, "personality": "marvin",
            "permissionStrategy": "gated", "thinkingMode": "high",
            "prompt": message, "reason": "test", "depth": 0});
        let engine = self.engine.clone();
        let record = marvin_turns::host::WakeupRecord(record.as_object().unwrap().clone());
        tokio::spawn(async move {
            if let Some(done) = engine.start_scheduled(record).await {
                let _ = done.await;
            }
        });
    }

    pub fn metas(&self) -> Vec<meta::Meta> {
        meta::list_session_metas(&self.engine.data, PROJECT).unwrap()
    }

    pub fn ledger(&self) -> Vec<Value> {
        self.followups.ledger.read(PROJECT, None, None)
    }

    pub fn says(&self, verb: &str, code: &str) -> usize {
        self.ledger()
            .iter()
            .filter(|l| l["verb"] == verb && (code.is_empty() || l["reasonCode"] == code))
            .count()
    }

    /// The entries of the ledger's route.
    pub fn log(&self) -> Vec<Value> {
        let query = Query::of(Some(&format!("projectId={PROJECT}&limit=500")));
        let reply = self.supervisor.ledger_get(Some(&self.token), &query);
        let body: Value = serde_json::from_slice(&reply.body).unwrap();
        body["entries"].as_array().unwrap().clone()
    }

    /// Whom the route names for the lines of a verb.
    pub fn actors(&self, verb: &str) -> Vec<Value> {
        let mut log = self.log();
        log.retain(|e| e["verb"] == verb);
        log.iter().map(|e| e["actor"].clone()).collect()
    }

    pub fn dump(&self) -> String {
        let mut out = String::from("ledger:\n");
        for line in self.ledger() {
            out.push_str(&format!("  {line}\n"));
        }
        out.push_str(&format!(
            "inbox: {:?}\n",
            self.supervisor.list_inbox(PROJECT)
        ));
        out.push_str(&format!("metas: {:?}\n", self.metas()));
        for entry in std::fs::read_dir(self.ground.root.join("log"))
            .unwrap()
            .flatten()
        {
            let log = std::fs::read_to_string(entry.path()).unwrap_or_default();
            let ends: Vec<String> = log
                .lines()
                .filter(|l| {
                    l.contains("tool_result")
                        || l.contains("\"tool_use\"")
                        || l.contains("\"ev\":\"note\"")
                        || l.contains("\"ev\":\"exit\"")
                })
                .map(|l| marvin_base::js::slice_to(l, 400).to_string())
                .collect();
            out.push_str(&format!(
                "-- {:?}\n{}\n",
                entry.file_name(),
                ends.join("\n")
            ));
        }
        out
    }

    pub async fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let start = std::time::Instant::now();
        while !done() {
            assert!(start.elapsed() < PATIENCE, "never: {what}\n{}", self.dump());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    /// The user's click on a card for a standing merge or for the queue's guard.
    /// Not over the route, which starts the loops as well.
    pub fn allow(&self, tool: &str, queue: Value) {
        let kind = queue["kind"].as_str().unwrap().to_string();
        let shown = if kind == "merge" {
            &queue["proposal"]
        } else {
            &queue
        };
        let mut draft = Draft::new(None, "queue", json!({"code": "human-only"}), "shadow");
        draft.raw_act = build_raw_act(tool, shown);
        draft.act = json!({"type": "queue", "what": kind});
        draft.queue = queue;
        let item = self.supervisor.add_inbox_item(PROJECT, draft).unwrap();
        let hands = Hands {
            supervisor: self.supervisor.clone(),
            project: PROJECT.into(),
            work_dir: self.repo().display().to_string(),
            token: Some(self.token.clone()),
            hand: Hand::User,
            under: None,
        };
        let id = item["id"].as_str().unwrap();
        tokio::task::block_in_place(|| {
            let edits = json!({});
            let act = self
                .supervisor
                .act_on_item(PROJECT, id, "approve", &edits, &hands);
            tokio::runtime::Handle::current().block_on(act)
        })
        .map_err(|f| f.error)
        .unwrap();
    }

    pub fn guard(&self, command: &str) {
        self.allow(
            "propose_guard",
            json!({"kind": "guard", "command": command}),
        );
    }

    pub async fn approve(&self, kind: &str) -> Value {
        let item = self
            .supervisor
            .open_inbox(PROJECT)
            .into_iter()
            .find(|i| i["kind"] == kind)
            .unwrap_or_else(|| panic!("no {kind} card\n{}", self.dump()));
        let action = item["recommendation"]["actionId"]
            .as_str()
            .unwrap_or("approve");
        let body = json!({"projectId": PROJECT, "id": item["id"], "actionId": action});
        let reply = self
            .supervisor
            .inbox_post(Some(&self.token), Hand::User, body.to_string().as_bytes())
            .await;
        let said: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(reply.status, 200, "{said}\n{}", self.dump());
        said
    }
}

/// Where a child process of a crash test dies.
pub const DIE_AT: &str = "MARVIN_TEST_DIE_AT";

pub fn die_at(step: &str) {
    if std::env::var(DIE_AT).is_ok_and(|at| at == step) {
        // Not `abort`, for which the system writes a report each time.
        let me = nix::unistd::Pid::this();
        nix::sys::signal::kill(me, nix::sys::signal::Signal::SIGKILL).unwrap();
        // The call can return before the end; nothing more may be written.
        loop {
            std::thread::park();
        }
    }
}

#[derive(Default)]
pub struct Glue(std::sync::OnceLock<std::sync::Weak<Followups>>);

impl marvin_trees::World for Glue {
    fn session_busy(&self, session: &str) -> bool {
        self.0
            .get()
            .and_then(std::sync::Weak::upgrade)
            .and_then(|f| f.engine())
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()))
    }
    fn step(&self, name: &str) {
        die_at(name);
    }
    fn job_running(&self, _: &str) -> Option<String> {
        None
    }
    fn foreign_job_dirs(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

pub fn scripts(list: Value) -> Value {
    json!({ "scripts": list })
}

pub fn supervise(id: &str, verb: &str, input: Value, covered: bool) -> Value {
    json!({"tool": format!("mcp__marvin-supervise__{verb}"), "id": id, "input": input, "covered": covered})
}

pub const BRIEF: &str = "build the widget";

pub fn tab_script() -> Value {
    json!({"name": "tab", "match": BRIEF, "steps": [
        {"tool": "Write", "id": "t1", "input": {"file_path": "$CWD/widget.txt", "content": "widget\n"}},
        {"tool": "Bash", "id": "t2", "input": {"command": "git add widget.txt && git commit -qm widget"}},
        {"say": "**Scope met:** the widget is built. Anything else, or should I stop?\n<!-- marvin:scope-met -->"},
        {"result": {}},
    ]})
}

pub const QUESTION: &str = "Which database?";

pub fn asking_tab() -> Value {
    json!({"name": "asker", "match": "choose the database", "steps": [
        {"tool": "AskUserQuestion", "id": "q1", "input": {"questions": [{"question": QUESTION,
            "header": "Db", "multiSelect": false,
            "options": [{"label": "Postgres", "description": "a"}, {"label": "SQLite", "description": "b"}]}]}},
        {"say": "Chosen."},
        {"result": {}},
    ]})
}

pub fn answering_wake(covered: bool) -> Value {
    let input = json!({"marvinSessionId": "tab", "toolUseId": "q1",
        "answers": {QUESTION: "Postgres"},
        "grounds": [{"kind": "charter", "ref": "Postgres, not SQLite"}]});
    let mut steps = vec![];
    if covered {
        steps.push(supervise("s1", "answer", input, true));
    } else {
        for n in 0..3 {
            let mut step = supervise(&format!("s{n}"), "answer", input.clone(), false);
            step["mcp_server"] = json!({"name": "marvin-supervise", "source": "user"});
            steps.push(step);
        }
    }
    steps.push(json!({"say": "Done."}));
    steps.push(json!({"result": {}}));
    json!({"name": "wake", "match": "# Wake —", "steps": steps})
}

pub fn delegated(w: &World) {
    w.tab("tab", "gated");
    w.start_supervisor(json!({"charter": "Postgres, not SQLite",
        "delegations": [{"sessionId": "tab", "level": "answer-questions"}]}));
    w.state_edit(|s| {
        s["caps"]["debounceMs"] = 50.into();
        s["autonomy"]["questions"] = "autonomous".into();
    });
    // The runtime listens from the first route that asks.
    w.supervisor
        .status_get(Some(&w.token), &Query::of(Some("projectId=proj")));
}

/// A branch with one commit, in a tree of its own, its tab still open.
pub async fn finished_tab(w: &World, name: &str) -> (String, PathBuf) {
    let repo = w.repo().display().to_string();
    let made = w
        .followups
        .trees
        .create_prepared_session_worktree(&repo, name, None, false)
        .await
        .unwrap();
    let tree = PathBuf::from(made.record["path"].as_str().unwrap());
    let branch = made.record["branch"].as_str().unwrap().to_string();
    std::fs::write(tree.join(format!("{name}.txt")), "made up\n").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-qm", name]);
    let patch = [
        (
            "tree",
            Some(json!({"mode": "worktree", "path": tree, "branch": branch})),
        ),
        ("scopeMetAt", Some(json!("2026-01-01T00:00:00.000Z"))),
    ];
    w.tab_with(name, "auto", &patch);
    (branch, tree)
}

pub async fn close_tab(w: &World, name: &str) {
    let body = json!({"projectId": PROJECT, "marvinSessionId": name, "worktree": "keep"});
    let reply = w.supervisor.close_tab(body.to_string().as_bytes()).await;
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
}

pub const CHARTER: &str = "finish the second part";

pub fn cited() -> Value {
    json!([{"kind": "charter", "ref": CHARTER}])
}
