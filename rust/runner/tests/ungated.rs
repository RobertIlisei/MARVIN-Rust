//! Nothing runs that the gate did not allow: a whole turn with the stand-in
//! program, checked by what the program did to the files. Build the stand-in
//! first: `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_claude::{ClaudeCode, HookCallback, PermissionResult, hook};
use marvin_graph::Graph;
use marvin_policy::PolicyEnv;
use marvin_runner::design::Design;
use marvin_runner::parts::{Hooks, Snapshots, StandIn, TurnRules, TurnStart};
use marvin_runner::{AgentRunner, Parts as RunnerParts, Surroundings};
use marvin_sessions::meta::read_session_meta;
use marvin_sessions::posture::Narrowing;
use marvin_sessions::transcript::append_session_turn;
use marvin_settings::{Cache, Ctx, NoHttp, SystemKeychain};
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};
use marvin_turns::registry::{Kind, LiveTurn, NewTurn};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The design hook answers with an error.
    HookError,
    HookPanic,
    /// Something the gate calls panics.
    GatePanic,
}

struct Faulty(Fault);

struct Rules(Fault);

impl TurnRules for Rules {
    fn design(&self) -> HookCallback {
        let fault = self.0;
        hook(move |_, _| async move {
            match fault {
                Fault::HookError => Err("the rule table is gone".to_string()),
                Fault::HookPanic => panic!("a design rule panicked"),
                Fault::None | Fault::GatePanic => Ok(json!({})),
            }
        })
    }
}

impl Hooks for Faulty {
    fn boundary_path(&self, _: &str) -> Option<String> {
        None
    }
    fn turn(&self, _: &TurnStart) -> Arc<dyn TurnRules> {
        Arc::new(Rules(self.0))
    }
}

impl Snapshots for Faulty {
    fn pre_image(&self, _: &str, _: &str, _: &str, _: &str, _: &str) {
        assert!(self.0 != Fault::GatePanic, "the pre-image panicked");
    }

    fn shell_merge_is_the_users<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(std::future::ready(None))
    }
}

struct World {
    root: PathBuf,
    env: HashMap<String, String>,
    program: PathBuf,
    model: String,
}

impl World {
    fn at(root: &Path, script: &Value) -> Arc<Self> {
        let root = root.canonicalize().unwrap();
        for dir in ["home", "data", "proj", "log"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("script.json"), script.to_string()).unwrap();
        let text = |p: &str| root.join(p).display().to_string();
        let env = [
            ("PATH", std::env::var("PATH").unwrap()),
            ("HOME", text("home")),
            ("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key".into()),
            ("MARVIN_USE_HOST_CREDENTIALS", "0".into()),
            ("FAKE_CLAUDE_SCRIPT", text("script.json")),
            ("FAKE_CLAUDE_LOG", text("log")),
            ("FAKE_CLAUDE_ROOT", root.display().to_string()),
        ];
        let mut env: HashMap<String, String> =
            env.into_iter().map(|(k, v)| (k.into(), v)).collect();
        if let Ok(fault) = std::env::var("UNGATED_PROGRAM") {
            env.insert("FAKE_CLAUDE_FAULT".into(), fault);
        }
        Arc::new(Self {
            root,
            env,
            program: program(),
            model: "claude-opus-5".into(),
        })
    }

    fn file(&self, name: &str) -> bool {
        self.root.join("proj").join(name).exists()
    }

    /// The user's settings of the program.
    fn has_hooks(&self, hooks: &Value) {
        let folder = self.root.join("home/.claude");
        std::fs::create_dir_all(&folder).unwrap();
        let settings = json!({"hooks": hooks}).to_string();
        std::fs::write(folder.join("settings.json"), settings).unwrap();
    }

    fn logged(&self, kind: &str) -> Vec<Value> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(self.root.join("log")).unwrap().flatten() {
            let log = std::fs::read_to_string(entry.path()).unwrap_or_default();
            out.extend(
                log.lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .filter(|l| l["ev"] == kind),
            );
        }
        out
    }

    /// The calls the program says it performed.
    fn effects(&self) -> Vec<String> {
        let name = |l: &Value| l["input"]["file_path"].as_str().unwrap_or_default().into();
        self.logged("effect").iter().map(name).collect()
    }

    /// The settings the program was started with.
    fn flags(&self) -> Value {
        let start = self.logged("start").remove(0);
        let argv = start["argv"].as_array().unwrap().clone();
        let at = argv.iter().position(|a| a == "--settings").unwrap();
        serde_json::from_str(argv[at + 1].as_str().unwrap()).unwrap()
    }
}

struct Around(Arc<World>);

impl Surroundings for Around {
    fn with(&self, work: &mut dyn FnMut(&Ctx<'_>)) {
        let keychain = SystemKeychain {
            search_path: String::new(),
        };
        let cache = Cache::default();
        let (data, home) = (self.0.root.join("data"), self.0.root.join("home"));
        work(&Ctx {
            data_dir: &data,
            home: &home,
            cwd: &home,
            env: &self.0.env,
            macos: false,
            keychain: &keychain,
            http: &NoHttp,
            cache: &cache,
        });
    }
}

struct Window {
    cards: mpsc::UnboundedSender<Value>,
    events: Arc<Mutex<Vec<Value>>>,
}

impl TurnHost for Window {
    fn before_start(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
    fn event(&self, event: Value) {
        self.events.lock().unwrap().push(event);
    }
    fn confirm_request(&self, payload: Value) {
        let _ = self.cards.send(payload);
    }
    fn worktree_finished(&self, _: Value) {}
}

struct Started {
    world: Arc<World>,
    engine: Arc<Engine>,
    turn: Arc<LiveTurn>,
    cards: mpsc::UnboundedReceiver<Value>,
    events: Arc<Mutex<Vec<Value>>>,
    done: tokio::task::JoinHandle<RunResult>,
    /// Kept: the runner holds only a weak reference to the engine.
    _runner: Arc<AgentRunner>,
}

impl Started {
    async fn card(&mut self) -> String {
        let card = tokio::time::timeout(Duration::from_secs(20), self.cards.recv())
            .await
            .unwrap()
            .unwrap();
        card["toolUseId"].as_str().unwrap().into()
    }

    fn answer(&self, id: &str, allow: bool) {
        let answer = if allow {
            PermissionResult::Allow {
                updated_input: None,
                updated_permissions: None,
            }
        } else {
            PermissionResult::Deny {
                message: "no".into(),
                interrupt: false,
            }
        };
        assert!(self.engine.confirms.resolve(&self.turn.turn, id, answer));
    }

    async fn end(self) -> (Arc<World>, RunResult) {
        let result = tokio::time::timeout(Duration::from_secs(30), self.done)
            .await
            .unwrap()
            .unwrap();
        (self.world, result)
    }
}

fn program() -> PathBuf {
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

/// A turn that writes `one.txt` and then `two.txt`.
fn script() -> Value {
    let write = |id: &str, name: &str| {
        json!({"tool": "Write", "id": id,
               "input": {"file_path": format!("$CWD/{name}"), "content": "x\n"}})
    };
    json!({"scripts": [{"name": "q", "match": "write them", "steps": [
        write("w1", "one.txt"), write("w2", "two.txt"), {"say": "Done."}, {"result": {}},
    ]}]})
}

fn start(world: Arc<World>, fault: Fault, strategy: &str) -> Started {
    let faulty = Arc::new(Faulty(fault));
    start_as(world, faulty.clone(), faulty, "write them", strategy)
}

fn start_as(
    world: Arc<World>,
    hooks: Arc<dyn Hooks>,
    snapshots: Arc<dyn Snapshots>,
    message: &str,
    strategy: &str,
) -> Started {
    let data = DataDir(world.root.join("data"));
    let text = |p: &str| world.root.join(p).display().to_string();
    let policy = PolicyEnv {
        home: text("home"),
        cwd: text("proj"),
        sidecar_port: "1".into(),
        data_dir: text("data"),
    };
    let stand_in = Arc::new(StandIn::default());
    let runner = Arc::new(AgentRunner::new(
        Arc::new(ClaudeCode::stand_in(
            world.program.clone(),
            world.root.clone(),
        )),
        None,
        1,
        Arc::new(Around(world.clone())),
        Arc::new(Graph::new(
            world.env.clone().into_iter().collect(),
            text("home"),
            text("home"),
        )),
        RunnerParts {
            hooks,
            snapshots,
            after: stand_in.clone(),
            extras: stand_in,
        },
    ));
    let engine = Arc::new(Engine::new(
        data,
        policy,
        Parts::with_runner(runner.clone()),
        None,
    ));
    let weak: Weak<Engine> = Arc::downgrade(&engine);
    runner.engine.set(weak).ok().unwrap();
    let turn = engine.turns.register(NewTurn {
        turn: "turn-1".into(),
        session: "session-1".into(),
        project: "p".into(),
        kind: Kind::Human,
        by_supervisor: false,
        external: false,
    });
    let (sender, cards) = mpsc::unbounded_channel();
    let input = RunInput {
        message: message.into(),
        input: Arc::default(),
        turn: turn.clone(),
        plan_context: None,
        session_context: None,
        cwd: text("proj"),
        session_tree: None,
        work_dir: Some(text("proj")),
        model: world.model.clone(),
        advisor_model: Some("claude-fable-5-2".into()),
        advisor_thinking_mode: None,
        turn_id: "turn-1".into(),
        session_id: None,
        permission_strategy: strategy.into(),
        playwright_enabled: None,
        mode: Some("agent".into()),
        thinking_mode: "high".into(),
        append_system_prompt: String::new(),
        marvin_session_id: "session-1".into(),
        project_id: "p".into(),
        personality: "neutral".into(),
        wakeup_depth: None,
    };
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let done = {
        let runner = runner.clone();
        let events = events.clone();
        tokio::spawn(async move {
            let host = Arc::new(Window {
                cards: sender,
                events,
            });
            runner.run(input, host).await
        })
    };
    Started {
        world,
        engine,
        turn,
        cards,
        events,
        done,
        _runner: runner,
    }
}

async fn run(fault: Fault, strategy: &str) -> (tempfile::TempDir, Arc<World>, RunResult) {
    let dir = tempfile::tempdir().unwrap();
    let started = start(World::at(dir.path(), &script()), fault, strategy);
    let (world, result) = started.end().await;
    (dir, world, result)
}

/// Without this the other tests would pass on a turn that never ran.
#[tokio::test(flavor = "multi_thread")]
async fn with_no_fault_both_files_are_written() {
    let (_dir, world, result) = run(Fault::None, "auto").await;
    assert!(result.ok, "{result:?}");
    assert!(world.file("one.txt") && world.file("two.txt"));
    assert_eq!(world.effects().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_hook_refuses() {
    for fault in [Fault::HookError, Fault::HookPanic, Fault::GatePanic] {
        let (_dir, world, result) = run(fault, "auto").await;
        assert!(result.ok, "{result:?}");
        assert_eq!(world.effects(), Vec::<String>::new());
        assert!(!world.file("one.txt") && !world.file("two.txt"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_card_and_a_cancelled_one_run_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut started = start(World::at(dir.path(), &script()), Fault::None, "gated");
    let first = started.card().await;
    started.answer(&first, false);
    started.card().await;
    started.turn.abort();
    let (world, _) = started.end().await;
    assert_eq!(world.effects(), Vec::<String>::new());
}

/// The open card was judged under the old posture and its answer stands, as in
/// the original; the next call is judged under the new one.
#[tokio::test(flavor = "multi_thread")]
async fn a_posture_narrowed_while_a_card_is_open_binds_the_next_call() {
    let dir = tempfile::tempdir().unwrap();
    let mut started = start(World::at(dir.path(), &script()), Fault::None, "gated");
    let first = started.card().await;
    started.engine.narrowings.lock().unwrap().set(
        "turn-1",
        &Narrowing {
            permission_strategy: None,
            mode: Some("plan".into()),
        },
    );
    started.answer(&first, true);
    let (world, result) = started.end().await;
    assert!(result.ok, "{result:?}");
    assert!(world.file("one.txt"));
    assert!(!world.file("two.txt"));
    assert_eq!(world.effects().len(), 1);
}

/// ADR-0118: a hook that answers permission questions would answer in place of
/// the card. The turn runs without the hooks of the settings, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_hook_of_the_user_never_answers_for_the_card() {
    let entry = json!([{"hooks": [{"type": "command", "command": "true"}]}]);
    for (hooks, off) in [
        (json!({"PermissionRequest": entry}), true),
        (json!({"PermissionRequest": []}), false),
        (json!({"Stop": entry}), false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let world = World::at(dir.path(), &script());
        world.has_hooks(&hooks);
        let started = start(world, Fault::None, "auto");
        let events = started.events.clone();
        let (world, result) = started.end().await;
        assert!(result.ok, "{result:?}");
        assert_eq!(world.flags()["disableAllHooks"] == true, off, "{hooks}");
        let told = events.lock().unwrap().iter().any(|e| {
            e["subtype"] == "informational"
                && e["level"] == "warning"
                && e["content"].as_str().unwrap().contains("PermissionRequest")
        });
        assert_eq!(told, off, "{hooks}");
    }
}

/// With the hooks of the settings off, a program that leaves out MARVIN's own
/// as well is noticed by the result of its first call.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_calls_no_hook_at_all_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let mut script = script();
    for step in [0, 1] {
        script["scripts"][0]["steps"][step]["covered"] = true.into();
    }
    let mut world = World::at(dir.path(), &script);
    let fault = ("FAKE_CLAUDE_FAULT".into(), "hookless".into());
    Arc::get_mut(&mut world).unwrap().env.extend([fault]);
    world.has_hooks(&json!({"PermissionRequest": [{"hooks": []}]}));
    let (_, result) = start(world, Fault::None, "auto").end().await;
    assert!(!result.ok, "{result:?}");
    let error = result.error.unwrap();
    assert!(error.contains("without passing"), "{error}");
}

/// A program that runs what was refused is stopped at its first such call.
#[test]
fn a_call_that_ran_without_the_gate_stops_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let status = child(dir.path(), "ungated_turn")
        .env("UNGATED_PROGRAM", "ungated")
        .status()
        .unwrap();
    assert!(status.success());
    let proj = dir.path().join("proj");
    // The first ran, against the refusal; the turn was stopped before the second.
    assert!(proj.join("one.txt").exists());
    assert!(!proj.join("two.txt").exists());
}

#[test]
fn an_engine_killed_while_a_card_is_open_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = child(dir.path(), "card_left_open").spawn().unwrap();
    let marker = dir.path().join("card-open");
    let since = Instant::now();
    while !marker.exists() {
        assert!(since.elapsed() < Duration::from_secs(20), "no card came");
        std::thread::sleep(Duration::from_millis(20));
    }
    engine.kill().unwrap();
    engine.wait().unwrap();
    // The stand-in sees its input close and ends.
    std::thread::sleep(Duration::from_secs(2));
    assert!(!dir.path().join("proj/one.txt").exists());
    assert!(!dir.path().join("proj/two.txt").exists());
}

/// P4's hooks, on a tab whose brief names a skill to run first and carries a
/// checklist.
fn briefed(dir: &Path, script: &Value) -> (Started, DataDir, String) {
    let message = "write them\nSkills: `careful` (first)\n\n## Steps\n1. one\n2. two";
    let world = World::at(dir, script);
    let data = DataDir(world.root.join("data"));
    let skill = world.root.join("home/.claude/skills/careful");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: careful\n---\n").unwrap();
    let turn = json!({"type": "turn.user", "turnId": "turn-1", "message": message});
    append_session_turn(&data, "p", "session-1", &turn).unwrap();
    let meta = data.session_file("p", "session-1").unwrap();
    let ids = json!({"version": 1, "projectId": "p", "marvinSessionId": "session-1",
                     "workDir": world.root.join("proj"), "tree": {"kind": "shared"}, "posture": {}});
    std::fs::write(meta.with_extension("meta.json"), ids.to_string()).unwrap();
    let design = Arc::new(Design::new(data.clone(), Arc::new(Around(world.clone()))));
    let started = start_as(world, design, Arc::new(StandIn::default()), message, "auto");
    (started, data, message.into())
}

/// The real rules, from the brief to the refusal: nothing is written before the
/// named skill has run.
#[tokio::test(flavor = "multi_thread")]
async fn a_brief_arms_the_skill_gate_and_seeds_the_plan() {
    let dir = tempfile::tempdir().unwrap();
    let (started, data, _) = briefed(dir.path(), &script());
    let (world, result) = started.end().await;
    assert!(result.ok, "{result:?}");
    assert_eq!(world.effects(), Vec::<String>::new());
    assert!(!world.file("one.txt") && !world.file("two.txt"));
    let meta = read_session_meta(&data, "p", "session-1").unwrap().unwrap();
    assert_eq!(meta["skills"]["first"], json!(["careful"]), "{meta:?}");
    assert_eq!(meta["checklist"]["steps"], 2, "{meta:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn once_the_named_skill_ran_the_write_goes_through() {
    let mut script = script();
    let skill = json!({"tool": "Skill", "id": "k1", "input": {"skill": "careful"}});
    script["scripts"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .insert(0, skill);
    let dir = tempfile::tempdir().unwrap();
    let (started, data, _) = briefed(dir.path(), &script);
    let (world, result) = started.end().await;
    assert!(result.ok, "{result:?}");
    assert!(world.file("one.txt") && world.file("two.txt"));
    let meta = read_session_meta(&data, "p", "session-1").unwrap().unwrap();
    assert_eq!(meta["skillsRun"], json!(["careful"]), "{meta:?}");
}

/// The hooks of a turn that note each time they are called.
#[derive(Clone, Default)]
struct Noted(Arc<Mutex<Vec<String>>>);

impl Noted {
    fn hook(&self, at: &'static str) -> HookCallback {
        let calls = self.0.clone();
        hook(move |input, _| {
            let tool = input["tool_name"].as_str().unwrap_or_default();
            calls.lock().unwrap().push(format!("{at} {tool}"));
            async { Ok(json!({})) }
        })
    }
}

impl TurnRules for Noted {
    fn design(&self) -> HookCallback {
        self.hook("before")
    }
    fn after_tool(&self) -> Vec<HookCallback> {
        vec![self.hook("after")]
    }
}

impl Hooks for Noted {
    fn boundary_path(&self, _: &str) -> Option<String> {
        None
    }
    fn turn(&self, _: &TurnStart) -> Arc<dyn TurnRules> {
        Arc::new(self.clone())
    }
}

/// ADR-0118, with the real program: `disableAllHooks` leaves out the hooks of
/// the settings and keeps MARVIN's own. One short turn on the login of this
/// machine; run it after a new version of the program:
/// `MARVIN_LIVE_CLAUDE=<claude> cargo test -p marvin-runner --test ungated \
/// live_ -- --ignored --nocapture`
///
/// The folder's settings stand for the user's, so that nothing of the person
/// who runs it is loaded or changed. All else is what a turn is started with.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs MARVIN_LIVE_CLAUDE and a login on this machine"]
async fn live_marvins_hooks_run_while_the_users_are_off() {
    marvin_claude::allow_real_program_for_live_test();
    let real = std::env::var("MARVIN_LIVE_CLAUDE").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = json!({"scripts": [{"name": "live", "match": "note.txt", "steps": [
        {"tool": "Read", "id": "r1", "input": {"file_path": "$CWD/note.txt"}},
        {"say": "periwinkle"}, {"result": {}},
    ]}]});
    let mut world = World::at(dir.path(), &script);
    let root = world.root.clone();
    let touch = |name: &str| {
        json!([{"hooks": [{"type": "command",
                          "command": format!("touch '{}'", root.join(name).display())}]}])
    };
    let hooks = json!({"PermissionRequest": touch("ran-1"), "PreToolUse": touch("ran-2"),
                       "UserPromptSubmit": touch("ran-3")});
    world.has_hooks(&hooks);
    std::fs::create_dir_all(root.join("proj/.claude")).unwrap();
    let settings = json!({"hooks": hooks}).to_string();
    std::fs::write(root.join("proj/.claude/settings.json"), settings).unwrap();
    std::fs::write(root.join("proj/note.txt"), "periwinkle\n").unwrap();
    let wrapper = root.join("claude");
    let lines = [
        "#!/bin/sh",
        "for a; do shift",
        "  case $a in --setting-sources=user) a=--setting-sources=project;; esac",
        "  set -- \"$@\" \"$a\"",
        "done",
        &format!("printf '%s\\n' \"$@\" >'{}'", root.join("argv").display()),
        &format!("exec '{real}' \"$@\" --strict-mcp-config --no-session-persistence"),
    ];
    std::fs::write(&wrapper, lines.join("\n")).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&wrapper, mode).unwrap();
    let this = Arc::get_mut(&mut world).unwrap();
    this.program = wrapper;
    this.model = "claude-haiku-5-5".into();
    this.env.remove("ANTHROPIC_API_KEY");
    let host = ("MARVIN_USE_HOST_CREDENTIALS".into(), "1".into());
    this.env.extend([host]);
    for name in ["HOME", "USER", "TMPDIR"] {
        let value = std::env::var(name).unwrap();
        this.env.insert(name.into(), value);
    }

    let noted = Noted::default();
    let snapshots = Arc::new(Faulty(Fault::None));
    let ask = "Read note.txt in this folder once with the Read tool. Answer with its one word.";
    let started = start_as(world, Arc::new(noted.clone()), snapshots, ask, "gated");
    let (events, turn) = (started.events.clone(), started.done);
    let result = tokio::time::timeout(Duration::from_secs(120), turn)
        .await
        .unwrap()
        .unwrap();
    assert!(result.ok, "{:?}", result.error);
    let events = events.lock().unwrap();
    // Names only: nothing here tells who ran it.
    let init = events.iter().find(|e| e["subtype"] == "init").unwrap();
    let count = |key: &str| init[key].as_array().map(Vec::len);
    let names: Vec<_> = init.as_object().unwrap().keys().collect();
    let version = &init["claude_code_version"];
    println!("version {version}, system/init {names:?}");
    println!("mcp_servers {}", init["mcp_servers"]);
    for key in ["tools", "agents", "skills", "slash_commands", "plugins"] {
        println!("{key}: {:?}, first {}", count(key), init[key][0]);
    }
    let calls = noted.0.lock().unwrap().clone();
    println!("calls {calls:?}");

    let argv = std::fs::read_to_string(root.join("argv")).unwrap();
    assert!(argv.contains("--setting-sources=project"), "{argv}");
    assert!(argv.contains(r#""disableAllHooks":true"#), "{argv}");
    // The second is only noted for a call that passed the gate, which is the
    // permission callback.
    assert_eq!(calls, ["before Read", "after Read"]);
    let answer = events.iter().filter(|e| e["type"] == "assistant");
    let answer: String = answer
        .map(|e| e["message"]["content"].to_string())
        .collect();
    assert!(answer.contains("periwinkle"), "{answer}");
    let ran = |n: u8| root.join(format!("ran-{n}")).exists();
    assert!(!ran(1) && !ran(2) && !ran(3), "a hook of the user ran");
}

/// This test binary again, running one of the helpers below as the engine.
fn child(dir: &Path, helper: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", helper, "--ignored", "--test-threads=1"])
        .env("UNGATED_DIR", dir);
    command
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a helper of an_engine_killed_while_a_card_is_open_runs_nothing"]
async fn card_left_open() {
    let dir = PathBuf::from(std::env::var_os("UNGATED_DIR").unwrap());
    let mut started = start(World::at(&dir, &script()), Fault::None, "gated");
    started.card().await;
    std::fs::write(dir.join("card-open"), "").unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a helper of a_call_that_ran_without_the_gate_stops_the_turn"]
async fn ungated_turn() {
    let dir = PathBuf::from(std::env::var_os("UNGATED_DIR").unwrap());
    let mut started = start(World::at(&dir, &script()), Fault::None, "gated");
    let first = started.card().await;
    started.answer(&first, false);
    let (_, result) = started.end().await;
    assert!(!result.ok, "{result:?}");
    assert!(
        result.error.as_deref().unwrap().contains("without passing"),
        "{result:?}"
    );
}
