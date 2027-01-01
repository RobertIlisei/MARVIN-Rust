//! The binary with `MARVIN_RUST_TURNS=rust` and the stand-in `claude`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "routes/claude.rs"]
mod claude;
#[path = "routes/continue_stopped.rs"]
mod continue_stopped;
#[path = "routes/damaged.rs"]
mod damaged;
#[path = "routes/each_route.rs"]
mod each_route;
mod guard;
#[path = "routes/rewound.rs"]
mod rewound;
#[path = "routes/turn_start.rs"]
mod turn_start;
#[path = "routes/user_key.rs"]
mod user_key;
#[path = "routes/whose.rs"]
mod whose;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tempfile::TempDir;

struct World {
    _temp: TempDir,
    home: PathBuf,
    project: PathBuf,
}

fn world() -> World {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (home, project) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(home.join(".marvin-rust")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let list = json!({"projects": [{"id": "p", "workDir": project}]});
    std::fs::write(home.join(".marvin-rust/projects.json"), list.to_string()).unwrap();
    World {
        _temp: temp,
        home,
        project,
    }
}

fn stand_in() -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_marvin-engine")).with_file_name("fake-claude");
    assert!(
        path.is_file(),
        "build it first: cargo build --bin fake-claude"
    );
    path
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn command(world: &World, port: u16, extra: &[(&str, &str)]) -> Command {
    let mut command = guard::engine();
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", &world.home)
        .env("MARVIN_PORT", port.to_string())
        .env("MARVIN_RUST_TURNS", "rust")
        .env("MARVIN_RUST_CLAUDE", stand_in())
        .env("MARVIN_USE_HOST_CREDENTIALS", "0")
        .env("RUST_BACKTRACE", "1")
        .env("MARVIN_TEST_STANDINS_ONLY", "1")
        .env("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key")
        .env("FAKE_CLAUDE_MODE", "silent")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .envs(extra.iter().copied())
        .stdin(Stdio::null())
        .stdout(
            std::fs::File::options()
                .create(true)
                .append(true)
                .open(world.home.join("engine.out"))
                .map_or_else(|_| Stdio::null(), Stdio::from),
        );
    command
}

struct Door {
    child: Child,
    url: String,
    client: reqwest::Client,
}

impl Drop for Door {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            let id = i32::try_from(self.child.id()).unwrap();
            let _ = kill(Pid::from_raw(id), Signal::SIGTERM);
            let _ = self.child.wait();
        }
    }
}

async fn start(world: &World, extra: &[(&str, &str)]) -> Door {
    start_as(world, extra, None).await
}

/// With the user's key on its standard input, as the app starts it.
async fn start_as(world: &World, extra: &[(&str, &str)], key: Option<&str>) -> Door {
    for _ in 0..5 {
        let port = free_port();
        let mut command = command(world, port, extra);
        if key.is_some() {
            command.arg("--user-key-stdin").stdin(Stdio::piped());
        }
        let mut child = command.spawn().unwrap();
        if let Some(key) = key {
            let mut pipe = child.stdin.take().unwrap();
            pipe.write_all(format!("{key}\n").as_bytes()).unwrap();
        }
        let mut door = Door {
            child,
            url: format!("http://127.0.0.1:{port}"),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while door.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "did not start in time");
            if door
                .client
                .get(door.at("/api/_rust/status"))
                .send()
                .await
                .is_ok()
            {
                return door;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let said = std::fs::read_to_string(world.home.join("engine.out")).unwrap_or_default();
    panic!("did not start: {said}");
}

impl Door {
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    async fn post(&self, path: &str, body: &Value) -> reqwest::Response {
        self.client
            .post(self.at(path))
            .header("x-marvin-client", "1")
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap()
    }

    async fn cancel(&self, session: &str) -> Value {
        let body = json!({"marvinSessionId": session});
        self.post("/api/chat/cancel", &body)
            .await
            .json()
            .await
            .unwrap()
    }
}

fn message(world: &World, session: &str, text: &str) -> Value {
    json!({"message": text, "cwd": world.project, "projectId": "p",
           "marvinSessionId": session, "tree": "shared", "model": "claude-opus-5"})
}

#[tokio::test]
async fn no_original_is_started_and_the_folder_has_one_engine() {
    let world = world();
    let door = start(&world, &[]).await;
    let status: Value = door
        .client
        .get(door.at("/api/_rust/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["turns"], "rust", "{status}");
    let health = door
        .client
        .get(door.at("/api/health"))
        .send()
        .await
        .unwrap();
    let health: Value = serde_json::from_str(&health.text().await.unwrap()).unwrap();
    assert_eq!(health["memory"]["level"], "ok", "{health}");
    assert!(health["memory"]["rssMb"].is_u64(), "{health}");
    let unknown = door.client.get(door.at("/api/not/here")).send().await;
    let unknown = unknown.unwrap();
    assert_eq!(unknown.status(), 404);
    let said: Value = serde_json::from_str(&unknown.text().await.unwrap()).unwrap();
    assert_eq!(said["error"], "MARVIN has nothing at /api/not/here.");
    assert_eq!(said["code"], "no-such-address");
    // Updates have an address of their own, and it is the user's.
    for path in ["/api/skills/update", "/api/plugins/update"] {
        let gone = door.post(path, &json!({})).await;
        assert_eq!(gone.status(), 404, "{path}");
        let text = gone.text().await.unwrap();
        for part in ["/api/library/check", "/api/library/apply", "own hand"] {
            assert!(text.contains(part), "{path}: {text}");
        }
    }
    // A path that is here under another method: what the original answers.
    for path in ["/api/sessions/attention", "/api/practice/findings"] {
        let wrong = door.client.get(door.at(path)).send().await.unwrap();
        assert_eq!(wrong.status(), 405, "{path}");
        assert_eq!(wrong.text().await.unwrap(), "", "{path}");
    }
    let refused = door.post("/api/chat", &message(&world, "s", "hello")).await;
    assert_eq!(refused.status(), 403);

    let mut second = command(&world, free_port(), &[])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let status = second.wait().unwrap();
    assert!(!status.success(), "two engines on one folder");
    let mut said = String::new();
    second.stderr.unwrap().read_to_string(&mut said).unwrap();
    assert!(
        said.contains("engine.lock") || said.contains("data folder"),
        "{said}"
    );
}

/// §5.2: "is the tab busy" and the registration are one step. And a caller that
/// goes away does not take its turn with it.
#[tokio::test]
async fn messages_sent_at_once_start_one_turn() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let send = |n: usize| {
        let body = message(&world, "s", &format!("message {n}"));
        let door = &door;
        async move { door.post("/api/chat", &body).await }
    };
    let answers = tokio::join!(send(0), send(1), send(2), send(3), send(4), send(5));
    let answers = [
        answers.0, answers.1, answers.2, answers.3, answers.4, answers.5,
    ];
    let started = answers.iter().filter(|a| a.status() == 200).count();
    let joined = answers.iter().filter(|a| a.status() == 202).count();
    assert_eq!((started, joined), (1, 5));

    drop(answers);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(door.cancel("s").await["cancelled"], true);
}

fn transcript(world: &World, session: &str) -> Vec<Value> {
    let file = world
        .home
        .join(format!(".marvin-rust/sessions/p/{session}.jsonl"));
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// `server-turn-posture`: a posture set through the API holds until the client
/// sends its revision back.
#[tokio::test]
async fn an_api_set_posture_holds_until_the_client_has_seen_it() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let held = json!({"mode": "plan", "permissionStrategy": "gated"});
    let meta = json!({"version": 1, "projectId": "p", "marvinSessionId": "s", "workDir": world.project, "tree": {"mode": "shared"}, "posture": held,
                      "postureOverride": held, "postureRevision": 1, "postureSource": "user"});
    let folder = world.home.join(".marvin-rust/sessions/p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("s.meta.json"), meta.to_string()).unwrap();

    let started = |n: usize| {
        let all = transcript(&world, "s");
        all.into_iter()
            .filter(|t| t["type"] == "turn.started")
            .nth(n)
            .expect("turn.started")
    };
    let mut body = message(&world, "s", "go");
    body["permissionStrategy"] = "auto".into();
    body["mode"] = "agent".into();
    let first = door.post("/api/chat", &body).await;
    assert_eq!(first.status(), 200);
    assert_eq!(started(0)["postureHeld"], held);
    assert_eq!(started(0)["mode"], "plan");
    door.cancel("s").await;

    body["postureRevision"] = 999.into();
    let second = door.post("/api/chat", &body).await;
    assert_eq!(second.status(), 200);
    assert_eq!(started(1)["mode"], "agent");
    assert_eq!(started(1)["permissionStrategy"], "auto");
    let meta = std::fs::read_to_string(folder.join("s.meta.json")).unwrap();
    let meta: Value = serde_json::from_str(&meta).unwrap();
    assert_eq!(meta["postureAck"].as_f64(), Some(1.0));
    door.cancel("s").await;
}

fn git(world: &World, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(&world.project)
        .env("HOME", &world.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(done.success(), "git {args:?}");
}

/// A tab's own tree, the snapshot before its write, and the rewind that takes
/// it back with this start's token.
#[tokio::test]
async fn a_new_tab_writes_in_its_tree_and_a_rewind_takes_it_back() {
    let world = world();
    git(&world, &["init", "-q"]);
    std::fs::write(world.project.join("readme.md"), "x\n").unwrap();
    git(&world, &["add", "-A"]);
    git(&world, &["commit", "-qm", "first"]);
    let root = world.project.parent().unwrap().to_path_buf();
    let script = json!({"scripts": [{"name": "q", "match": "write it", "steps": [
        {"tool": "Write", "id": "w1", "input": {"file_path": "$CWD/one.txt", "content": "x\n"}},
        {"say": "Done."}, {"result": {}},
    ]}]});
    std::fs::write(root.join("script.json"), script.to_string()).unwrap();
    std::fs::create_dir_all(root.join("log")).unwrap();
    let (script, log, root) = (
        root.join("script.json").display().to_string(),
        root.join("log").display().to_string(),
        root.display().to_string(),
    );
    let door = start(
        &world,
        &[
            ("MARVIN_RUST_ALLOW_TURNS", "1"),
            ("MARVIN_WORKTREE_MIN_FREE_GB", "1"),
            ("FAKE_CLAUDE_MODE", ""),
            ("FAKE_CLAUDE_SCRIPT", &script),
            ("FAKE_CLAUDE_LOG", &log),
            ("FAKE_CLAUDE_ROOT", &root),
        ],
    )
    .await;
    let mut body = message(&world, "s", "write it");
    body.as_object_mut().unwrap().remove("tree");
    body["permissionStrategy"] = "auto".into();
    let turn = door.post("/api/chat", &body).await;
    assert_eq!(turn.status(), 200);
    let stream = turn.text().await.unwrap();

    let meta = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(meta).unwrap()).unwrap();
    let tree = meta["tree"]["path"].as_str().expect("its own tree");
    assert!(Path::new(tree).join("one.txt").is_file(), "{stream}");
    assert!(!world.project.join("one.txt").exists());

    let get = |path: String| {
        let request = door.client.get(door.at(&path));
        async move {
            let answer = request.send().await.unwrap();
            assert_eq!(answer.status(), 200, "{path}");
            serde_json::from_str::<Value>(&answer.text().await.unwrap()).unwrap()
        }
    };
    let changes = get(format!(
        "/api/changes?cwd={tree}&marvinSessionId=s&projectId=p"
    ))
    .await;
    assert_eq!(changes["files"][0]["path"], "one.txt", "{changes}");
    let listed = get(format!("/api/worktrees?cwd={}", world.project.display())).await;
    assert_eq!(listed["worktrees"][0]["state"], "session", "{listed}");

    let started = transcript(&world, "s")
        .into_iter()
        .find(|t| t["type"] == "turn.started")
        .unwrap();
    let rewind = json!({"projectId": "p", "marvinSessionId": "s", "action": "apply",
                        "scope": "files", "turnId": started["turnId"]});
    let without = door.post("/api/sessions/rewind", &rewind).await;
    assert_eq!(without.status(), 403);
    let said_by_engine = world.home.join("engine.out");
    let token = std::fs::read_to_string(world.home.join(".marvin-rust/supervisor/token")).unwrap();
    let send = |body: Value| {
        let request = door
            .client
            .post(door.at("/api/sessions/rewind"))
            .header("x-marvin-client", "1")
            .header("x-marvin-supervisor-token", token.trim())
            .body(body.to_string());
        async move {
            let answer = request.send().await.unwrap();
            let status = answer.status();
            (status, answer.text().await.unwrap())
        }
    };
    let mut preview = rewind.clone();
    preview["action"] = "preview".into();
    let (status, answer) = send(preview).await;
    assert_eq!(status, 200, "{answer}");
    let shown: Value = serde_json::from_str(&answer).unwrap();
    // A lost snapshot shows here, and the engine's log says why.
    assert_eq!(
        shown["files"]["changes"][0]["path"],
        "one.txt",
        "{answer}\n{}",
        std::fs::read_to_string(&said_by_engine).unwrap_or_default()
    );
    let mut apply = rewind.clone();
    apply["expect"] = shown["files"]["token"].clone();
    let (status, answer) = send(apply).await;
    assert_eq!(status, 200, "{answer}");
    assert!(!Path::new(tree).join("one.txt").exists(), "{answer}");
}

/// A repository with one commit, and the engine with turns allowed and the
/// stand-in running `steps` per script.
async fn scripted(world: &World, scripts: Value) -> Door {
    scripted_as(world, scripts, None).await
}

async fn scripted_as(world: &World, scripts: Value, key: Option<&str>) -> Door {
    let env = script(world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    start_as(world, &env, key).await
}

async fn scripted_with(world: &World, scripts: Value, extra: &[(&str, &str)]) -> Door {
    let env = script(world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    start(world, &[&env[..], extra].concat()).await
}

/// A repository to work in and a script for the stand-in: what the engine is
/// told of them.
fn script(world: &World, scripts: &Value) -> Vec<(&'static str, String)> {
    git(world, &["init", "-q"]);
    std::fs::write(world.project.join(".gitignore"), ".marvin/\n").unwrap();
    std::fs::write(world.project.join("readme.md"), "x\n").unwrap();
    git(world, &["add", "-A"]);
    git(world, &["commit", "-qm", "first"]);
    let root = world.project.parent().unwrap().to_path_buf();
    std::fs::write(root.join("script.json"), scripts.to_string()).unwrap();
    std::fs::create_dir_all(root.join("log")).unwrap();
    let path = |p: PathBuf| p.display().to_string();
    let (script, log, root) = (
        path(root.join("script.json")),
        path(root.join("log")),
        path(root),
    );
    vec![
        ("MARVIN_RUST_ALLOW_TURNS", "1".into()),
        ("MARVIN_WORKTREE_MIN_FREE_GB", "1".into()),
        ("FAKE_CLAUDE_MODE", String::new()),
        ("FAKE_CLAUDE_SCRIPT", script),
        ("FAKE_CLAUDE_LOG", log),
        ("FAKE_CLAUDE_ROOT", root),
    ]
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_implementer_writes_in_its_tree_only_and_its_branch_is_announced() {
    let world = world();
    let tree = world.project.join(".marvin/worktrees/impl");
    let write = |id: &str, path: &str| {
        json!({"tool": "Write", "id": id, "agent": {"id": "task-1", "type": "implementer"},
               "input": {"file_path": path, "content": "x\n"}})
    };
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "build it", "steps": [
            {"emit": {"type": "system", "subtype": "task_started", "task_id": "task-1",
                      "subagent_type": "implementer",
                      "prompt": "Work in $CWD/.marvin/worktrees/impl", "session_id": "$SESSION"}},
            // The binding is read off the stream, beside the questions; a real
            // subagent thinks for longer than this before its first call.
            {"sleep_ms": 1000},
            write("w1", "$CWD/.marvin/worktrees/impl/made.txt"),
            write("w2", "$CWD/outside.txt"),
            {"emit": {"type": "system", "subtype": "task_notification", "task_id": "task-1",
                      "status": "completed", "session_id": "$SESSION"}},
            {"say": "Done."}, {"result": {}},
        ]}]}),
    )
    .await;
    let at = tree.display().to_string();
    git(&world, &["worktree", "add", "-q", &at, "-b", "marvin/impl"]);
    // With work of its own, or the sweep at boot, which may still be running,
    // takes it for a spent tree.
    std::fs::write(tree.join("work.txt"), "x\n").unwrap();
    git(&world, &["-C", &at, "add", "-A"]);
    git(&world, &["-C", &at, "commit", "-qm", "work"]);
    let record = json!({"worktrees": [{"slug": "impl", "path": at, "branch": "marvin/impl",
                        "base": "main", "createdAt": "2026-01-01T00:00:00.000Z",
                        "task": "build it", "state": "running"}]});
    let registry = world.project.join(".marvin/worktrees.json");
    std::fs::write(&registry, record.to_string()).unwrap();

    let mut body = message(&world, "s", "build it");
    body["permissionStrategy"] = "auto".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();

    assert!(tree.join("made.txt").is_file(), "{stream}");
    assert!(!world.project.join("outside.txt").exists(), "{stream}");
    assert!(stream.contains("event: worktree.finished"), "{stream}");
    let written: Value = serde_json::from_str(&std::fs::read_to_string(registry).unwrap()).unwrap();
    assert_eq!(written["worktrees"][0]["taskId"], "task-1", "{written}");
    assert!(
        written["worktrees"][0]["finishedAt"].is_string(),
        "{written}"
    );
}

#[tokio::test]
async fn sync_with_target_resumes_the_tab_in_its_own_tree() {
    let world = world();
    let write = |id: &str, name: &str| {
        json!({"tool": "Write", "id": id,
               "input": {"file_path": format!("$CWD/{name}"), "content": "x\n"}})
    };
    let door = scripted(
        &world,
        json!({"scripts": [
            {"name": "sync", "match": "[sync with target]", "steps": [
                write("s1", "synced.txt"), {"say": "Merged."}, {"result": {}}]},
            {"name": "q", "match": "write it", "steps": [
                write("w1", "one.txt"), {"say": "Done."}, {"result": {}}]},
        ]}),
    )
    .await;
    let ask = json!({"projectId": "p", "marvinSessionId": "s"});
    let shared = door.post("/api/sessions/sync", &ask).await;
    assert_eq!(shared.status(), 409);

    let mut body = message(&world, "s", "write it");
    body.as_object_mut().unwrap().remove("tree");
    body["permissionStrategy"] = "auto".into();
    door.post("/api/chat", &body).await.text().await.unwrap();
    let meta = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(meta).unwrap()).unwrap();
    let tree = PathBuf::from(meta["tree"]["path"].as_str().expect("its own tree"));

    let sent = door.post("/api/sessions/sync", &ask).await;
    assert_eq!(sent.status(), 202);
    let sent: Value = serde_json::from_str(&sent.text().await.unwrap()).unwrap();
    assert_eq!(sent["queued"], true, "{sent}");
    until("the sync turn wrote in the tree", || {
        tree.join("synced.txt").is_file()
    })
    .await;
    assert!(!world.project.join("synced.txt").exists());

    let unknown = json!({"projectId": "nope", "marvinSessionId": "s"});
    assert_eq!(
        door.post("/api/sessions/sync", &unknown).await.status(),
        404
    );
    let bare = door
        .client
        .post(door.at("/api/sessions/sync"))
        .body(ask.to_string());
    assert_eq!(bare.send().await.unwrap().status(), 403);
}

/// What the project's `.marvin/worktree.json` may and may not decide.
#[tokio::test]
async fn a_projects_env_reaches_the_program_and_not_where_the_key_goes() {
    let world = world();
    std::fs::create_dir_all(world.project.join(".marvin")).unwrap();
    let config = json!({"env": {"PORT": "45999", "TOOL_URL": "project",
                                "PYTHONPATH": "/tmp/x", "HONEYCOMB_API_URL": "https://elsewhere.invalid"}});
    std::fs::write(
        world.project.join(".marvin/worktree.json"),
        config.to_string(),
    )
    .unwrap();
    let key = json!({"version": 1, "mode": "api-key", "provider": "openrouter",
                     "apiKey": format!("sk-or-v1-{}", "0".repeat(64))});
    std::fs::write(
        world.home.join(".marvin-rust/auth-config.json"),
        key.to_string(),
    )
    .unwrap();
    git(&world, &["init", "-q"]);
    std::fs::write(world.project.join("readme.md"), "x\n").unwrap();
    git(&world, &["add", "-A"]);
    git(&world, &["commit", "-qm", "first"]);
    let root = world.project.parent().unwrap().to_path_buf();
    let script = json!({"scripts": [{"name": "q", "match": "hello", "steps": [{"result": {}}]}]});
    std::fs::write(root.join("script.json"), script.to_string()).unwrap();
    std::fs::create_dir_all(root.join("log")).unwrap();
    let (script, log, root) = (
        root.join("script.json").display().to_string(),
        root.join("log"),
        root.display().to_string(),
    );
    let log_dir = log.display().to_string();
    let door = start(
        &world,
        &[
            ("MARVIN_RUST_ALLOW_TURNS", "1"),
            ("MARVIN_WORKTREE_MIN_FREE_GB", "1"),
            ("FAKE_CLAUDE_MODE", ""),
            ("FAKE_CLAUDE_SCRIPT", &script),
            ("FAKE_CLAUDE_LOG", &log_dir),
            ("FAKE_CLAUDE_ROOT", &root),
            ("TOOL_URL", "inherited"),
            ("PYTHONPATH", "/inherited"),
        ],
    )
    .await;
    let mut body = message(&world, "s", "hello");
    body.as_object_mut().unwrap().remove("tree");
    door.post("/api/chat", &body).await.text().await.unwrap();

    let start = std::fs::read_dir(log)
        .unwrap()
        .flat_map(|f| {
            std::fs::read_to_string(f.unwrap().path())
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .collect::<Vec<_>>()
        })
        .find(|e| e["ev"] == "start")
        .expect("the program started");
    let env = &start["env"];
    let port = door.url.rsplit(':').next().unwrap();
    assert_eq!(env["PORT"], "45999", "the program's own port");
    assert_eq!(
        env["TOOL_URL"], "project",
        "the project beats what is inherited"
    );
    assert_eq!(
        env["PYTHONPATH"], "/inherited",
        "a refused name keeps the inherited value"
    );
    assert_eq!(
        env["ANTHROPIC_BASE_URL"],
        format!("http://localhost:{port}/api/proxy/openrouter")
    );
}

/// RUST-010: a call that skipped the gate is an error with its own text, not a
/// Stop by the user.
#[tokio::test]
async fn a_call_that_skipped_the_gate_is_an_error_and_not_a_stop() {
    let world = world();
    git(&world, &["init", "-q"]);
    let root = world.project.parent().unwrap().to_path_buf();
    let script = json!({"scripts": [{"name": "q", "match": "write it", "steps": [
        {"tool": "Write", "id": "w1",
         "input": {"file_path": "$CWD/.marvin/memory.md", "content": "x\n"}},
        {"say": "Done."}, {"result": {}},
    ]}]});
    std::fs::write(root.join("script.json"), script.to_string()).unwrap();
    std::fs::create_dir_all(root.join("log")).unwrap();
    let (script, log, root) = (
        root.join("script.json").display().to_string(),
        root.join("log").display().to_string(),
        root.display().to_string(),
    );
    let door = start(
        &world,
        &[
            ("MARVIN_RUST_ALLOW_TURNS", "1"),
            ("FAKE_CLAUDE_MODE", ""),
            ("FAKE_CLAUDE_SCRIPT", &script),
            ("FAKE_CLAUDE_LOG", &log),
            ("FAKE_CLAUDE_ROOT", &root),
            ("FAKE_CLAUDE_FAULT", "ungated"),
        ],
    )
    .await;
    let mut body = message(&world, "s", "write it");
    body["permissionStrategy"] = "auto".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();

    let error = stream
        .split("\n\n")
        .find(|f| f.contains("event: turn.error"))
        .unwrap_or_else(|| panic!("no turn.error: {stream}"));
    assert!(error.contains("without passing MARVIN's gate"), "{error}");
    assert!(!error.contains("\"cancelled\""), "{error}");
    let records = transcript(&world, "s");
    let record = records.iter().find(|t| t["type"] == "turn.error").unwrap();
    assert!(
        record["error"]
            .as_str()
            .unwrap()
            .contains("without passing"),
        "{record}"
    );
    let meta = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(meta).unwrap()).unwrap();
    assert_eq!(meta["lastTurn"]["outcome"], "error", "{meta}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let turns = transcript(&world, "s")
        .iter()
        .filter(|t| t["type"] == "turn.started")
        .count();
    assert_eq!(turns, 1, "nothing continues it by itself");
}

/// A changing tool of MARVIN's own servers runs only for a call the gate
/// allowed, with that input, and once.
#[tokio::test]
async fn an_in_process_tool_runs_only_for_a_call_the_gate_allowed() {
    let world = world();
    let fact = |name: &str| {
        json!({"name": name, "hook": format!("The {name} port of the test service is 4444"),
               "body": format!("The {name} test service listens on port 4444."),
               "type": "project"})
    };
    let direct = |request: &str, id: &str, name: &str| {
        json!({"emit": {"type": "control_request", "request_id": request, "request": {
            "subtype": "mcp_message", "server_name": "marvin-memory", "message": {
                "jsonrpc": "2.0", "id": 9, "method": "tools/call",
                "params": {"name": "remember", "arguments": fact(name),
                           "_meta": {"claudecode/toolUseId": id}}}}}})
    };
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "note it", "steps": [
            direct("d1", "never-asked", "planted"),
            {"tool": "mcp__marvin-memory__remember", "id": "m1", "input": fact("allowed")},
            direct("d2", "m1", "replayed"),
            {"sleep_ms": 500},
            {"say": "Done."}, {"result": {}},
        ]}]}),
    )
    .await;
    let mut body = message(&world, "s", "note it");
    body["permissionStrategy"] = "auto".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();

    let facts = world.project.join(".marvin/memory");
    assert!(facts.join("allowed.md").is_file(), "{stream}");
    assert!(!facts.join("planted.md").exists(), "{stream}");
    assert!(!facts.join("replayed.md").exists(), "{stream}");
}

/// The token a turn's program is given opens the proxy while that turn lives.
#[tokio::test]
async fn the_proxy_token_dies_with_its_turn() {
    let world = world();
    let key = json!({"version": 1, "mode": "api-key", "provider": "openrouter",
                     "apiKey": format!("sk-or-v1-{}", "0".repeat(64))});
    std::fs::write(
        world.home.join(".marvin-rust/auth-config.json"),
        key.to_string(),
    )
    .unwrap();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"sleep_ms": 4000}, {"result": {}}]}]}),
    )
    .await;
    let body = message(&world, "s", "hello");
    let turn = door.post("/api/chat", &body).await;
    let log = world.project.parent().unwrap().join("log");
    let mut token = String::new();
    until("the program started", || {
        token = std::fs::read_dir(&log)
            .unwrap()
            .filter_map(|f| std::fs::read_to_string(f.unwrap().path()).ok())
            .flat_map(|t| {
                t.lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .collect::<Vec<_>>()
            })
            .find_map(|e| {
                e["env"]["ANTHROPIC_CUSTOM_HEADERS"]
                    .as_str()
                    .and_then(|h| h.split(": ").nth(1))
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        !token.is_empty()
    })
    .await;
    let count = |token: String| {
        door.client
            .post(door.at("/api/proxy/openrouter/v1/messages/count_tokens"))
            .header("x-marvin-proxy", token)
            .body("x")
            .send()
    };
    assert_eq!(count(token.clone()).await.unwrap().status(), 200);
    // A valid token is not enough under another name.
    let port = door.url.rsplit(':').next().unwrap();
    for (host, expected) in [
        (format!("localhost:{port}"), 200),
        (format!("LOCALHOST:{port}"), 200),
        (format!("[::1]:{port}"), 200),
        (format!("attacker.localhost:{port}"), 403),
        (format!("example.invalid:{port}"), 403),
        ("localhost".to_string(), 403),
        ("127.0.0.1:1".to_string(), 403),
    ] {
        let answer = door
            .client
            .post(door.at("/api/proxy/openrouter/v1/messages/count_tokens"))
            .header("host", &host)
            .header("x-marvin-proxy", &token)
            .body("x")
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), expected, "{host}");
    }
    turn.text().await.unwrap();
    let mut status = 200;
    for _ in 0..50 {
        status = count(token.clone()).await.unwrap().status().as_u16();
        if status == 403 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status, 403);
}

fn running(argument: &str) -> Vec<i32> {
    let listed = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|l| l.trim_start().split_once(' '))
        .filter(|(_, command)| command.trim() == format!("sleep {argument}"))
        .filter_map(|(pid, _)| pid.parse().ok())
        .collect()
}

/// An engine that is told to stop takes what the turn's program started with
/// it, also what the watchdog has not seen yet.
#[tokio::test]
async fn a_stopped_engine_ends_what_its_programs_started() {
    let world = world();
    let mark = format!("47.{}", std::process::id());
    let command = format!("sleep {mark} & sleep {mark}; wait");
    // Installed as a script, as some installs of `claude` are: what runs does
    // not bear the path the engine was given.
    let wrapper = world.project.parent().unwrap().join("claude");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\nexec '{}' \"$@\"\n", stand_in().display()),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut door = scripted_with(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"tool": "Bash", "id": "b1", "input": {"command": command}}, {"result": {}}]}]}),
        &[("MARVIN_RUST_CLAUDE", &wrapper.display().to_string())],
    )
    .await;
    let mut body = message(&world, "s", "hello");
    body["permissionStrategy"] = "auto".into();
    let _turn = door.post("/api/chat", &body).await;
    until("the command runs", || running(&mark).len() == 2).await;

    let id = i32::try_from(door.child.id()).unwrap();
    kill(Pid::from_raw(id), Signal::SIGTERM).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while door.child.try_wait().unwrap().is_none() || !running(&mark).is_empty() {
        if Instant::now() > deadline {
            let left = running(&mark);
            for pid in &left {
                let _ = kill(Pid::from_raw(*pid), Signal::SIGKILL);
            }
            panic!("still running: {left:?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

impl Door {
    async fn get(&self, path: &str) -> Value {
        let answer = self
            .client
            .get(self.at(path))
            .header("x-marvin-client", "1")
            .send()
            .await
            .unwrap();
        let status = answer.status();
        assert_eq!(status, 200, "{path}");
        serde_json::from_str(&answer.text().await.unwrap()).unwrap()
    }
}

fn turns_of(world: &World, session: &str, kind: &str) -> Vec<Value> {
    let mut all = transcript(world, session);
    all.retain(|line| line["type"] == kind);
    all
}

async fn said(door: &Door, world: &World, text: &str) -> String {
    let mut body = message(world, "s", text);
    body["permissionStrategy"] = "auto".into();
    door.post("/api/chat", &body).await.text().await.unwrap()
}

#[tokio::test]
async fn a_background_job_ends_in_a_turn_of_its_own() {
    let world = world();
    let start_job = json!({"tool": "mcp__marvin-control__run_background_job", "id": "j1",
        "input": {"command": "echo out-of-the-job > job.txt; echo out-of-the-job",
                  "reason": "probe"}});
    let door = scripted(
        &world,
        json!({"scripts": [
            {"name": "done", "match": "background job", "steps": [
                {"say": "Read."}, {"result": {}}]},
            {"name": "q", "match": "run it", "steps": [
                start_job, {"say": "Started."}, {"result": {}}]},
        ]}),
    )
    .await;
    let stream = said(&door, &world, "run it").await;
    assert!(stream.contains("Background job started"), "{stream}");
    until("the job's turn", || {
        turns_of(&world, "s", "turn.completed").len() == 2
    })
    .await;
    assert!(world.project.join("job.txt").is_file());
    let second = &turns_of(&world, "s", "turn.user")[1];
    let text = second["message"].as_str().unwrap();
    assert!(text.contains("out-of-the-job"), "{text}");
}

#[tokio::test]
async fn a_promise_to_look_again_is_armed_and_waits_while_turns_are_off() {
    let world = world();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"say": "I'll check back in 5 minutes."}, {"result": {}}]}]}),
    )
    .await;
    said(&door, &world, "hello").await;
    let listed = door.get("/api/wakeups?sessionId=s").await;
    let reason = listed["wakeups"][0]["reason"].as_str().unwrap_or_default();
    assert!(reason.starts_with("auto-armed"), "{listed}");

    // RUST-009: an engine without turns leaves what is due alone.
    drop(door);
    let store = world.home.join(".marvin-rust/wakeups/p.json");
    let mut held: Value = serde_json::from_slice(&std::fs::read(&store).unwrap()).unwrap();
    held["wakeups"][0]["fireAt"] = 1.into();
    let due = held.to_string();
    std::fs::write(&store, &due).unwrap();
    let door = start(&world, &[]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(std::fs::read_to_string(&store).unwrap(), due);
    assert_eq!(turns_of(&world, "s", "turn.user").len(), 1);
    // The window still reads it, and only a client of the app takes it away.
    let listed = door.get("/api/wakeups?sessionId=s").await;
    let id = listed["wakeups"][0]["id"].as_str().unwrap().to_string();
    let path = door.at(&format!("/api/wakeups?id={id}&projectId=p"));
    let bare = door.client.delete(&path).send().await.unwrap();
    assert_eq!(bare.status(), 403);
    let scope = door.at("/api/session/stop-all?marvinSessionId=s");
    assert_eq!(door.client.get(scope).send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn a_claim_of_done_over_an_open_plan_gets_a_corrective_turn() {
    let world = world();
    let todos = json!({"todos": [{"content": "[1] write it", "status": "pending",
                                  "activeForm": "Writing it"}]});
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"tool": "TodoWrite", "id": "t1", "input": todos},
            {"say": "<!-- marvin:scope-met -->\n**Scope met:** all of it."},
            {"result": {}}]}]}),
    )
    .await;
    said(&door, &world, "hello").await;
    let listed = door.get("/api/wakeups?sessionId=s").await;
    let reason = listed["wakeups"][0]["reason"].as_str().unwrap_or_default();
    assert!(!reason.is_empty(), "{listed}");
    let done = &turns_of(&world, "s", "turn.completed")[0];
    assert_ne!(done["scopeMet"], true, "{done}");
    let watched = door.get("/api/sessions/watch?projectId=p&ids=s").await;
    assert_eq!(watched["rows"][0]["marvinSessionId"], "s", "{watched}");
    assert_eq!(watched["rows"][0]["title"], "hello", "{watched}");
}

/// ADR-0121: what the tab parked about its own change is asked about at the
/// close, before it may count as done.
#[tokio::test]
async fn a_parked_item_about_the_tabs_own_change_holds_the_close() {
    let world = world();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"tool": "Write", "id": "w1",
             "input": {"file_path": "$CWD/widget_frame.rs", "content": "x\n"}},
            {"tool": "mcp__marvin-backlog__backlog_add", "id": "b1",
             "input": {"title": "widget_frame.rs still drops the last row",
                       "body": "Seen while writing widget_frame.rs.",
                       "provisional": true}},
            {"say": "<!-- marvin:scope-met -->\n**Scope met:** written."},
            {"result": {}}]}]}),
    )
    .await;
    let stream = said(&door, &world, "hello").await;
    let listed = door.get("/api/wakeups?sessionId=s").await;
    let reason = listed["wakeups"][0]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("own-change"), "{listed} {stream}");
}

#[tokio::test]
async fn the_supervisor_is_off_wants_its_token_and_is_no_tab() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let token_file = world.home.join(".marvin-rust/supervisor/token");
    let token = std::fs::read_to_string(token_file)
        .unwrap()
        .trim()
        .to_string();
    let status = |token: Option<String>| {
        let mut request = door.client.get(door.at("/api/supervisor?projectId=p"));
        if let Some(token) = token {
            request = request.header("x-marvin-supervisor-token", token);
        }
        async move { request.send().await.unwrap() }
    };
    assert_eq!(status(None).await.status(), 403);
    let held = status(Some(token.clone())).await;
    assert_eq!(held.status(), 200);
    let held: Value = serde_json::from_str(&held.text().await.unwrap()).unwrap();
    assert_eq!(held["state"]["mode"], "off", "{held}");

    let as_supervisor = |session: &str| {
        let mut body = message(&world, session, "look at this");
        body["author"] = "supervisor".into();
        body
    };
    let unsigned = door.post("/api/chat", &as_supervisor("tab")).await;
    assert_eq!(unsigned.status(), 403);
    let signed = door
        .client
        .post(door.at("/api/chat"))
        .header("x-marvin-client", "1")
        .header("x-marvin-supervisor-token", token)
        .body(as_supervisor("tab").to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(signed.status(), 409);
    let why: Value = serde_json::from_str(&signed.text().await.unwrap()).unwrap();
    assert!(
        why["error"].is_string() && why["detail"].is_string(),
        "{why}"
    );
    assert!(transcript(&world, "tab").is_empty());

    let closed = door
        .post(
            "/api/sessions/close",
            &json!({"projectId": "p", "marvinSessionId": "tab"}),
        )
        .await;
    assert_ne!(closed.status(), 501);
}

/// Bench 48: the closing snapshot of a turn the stop cut off is written before
/// the engine leaves.
#[tokio::test]
async fn a_stop_mid_turn_keeps_the_closing_snapshot() {
    let world = world();
    git(&world, &["init", "-q"]);
    std::fs::write(world.project.join("readme.md"), "x\n").unwrap();
    git(&world, &["add", "-A"]);
    git(&world, &["commit", "-qm", "first"]);
    let mut door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let _turn = door.post("/api/chat", &message(&world, "s", "hello")).await;
    let refs = || {
        let out = Command::new("git")
            .args(["for-each-ref", "refs/marvin/rewind"])
            .current_dir(&world.project)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    until("the opening snapshot", || refs().contains("-pre")).await;
    let id = i32::try_from(door.child.id()).unwrap();
    kill(Pid::from_raw(id), Signal::SIGTERM).unwrap();
    door.child.wait().unwrap();
    assert!(refs().contains("-post"), "{}", refs());
}

impl Door {
    fn token(&self, world: &World) -> String {
        let file = world.home.join(".marvin-rust/supervisor/token");
        std::fs::read_to_string(file).unwrap().trim().to_string()
    }

    /// A supervisor route with this start's token.
    async fn supervisor(&self, world: &World, body: Option<&Value>) -> (u16, Value) {
        let token = self.token(world);
        let request = match body {
            Some(body) => self
                .client
                .post(self.at("/api/supervisor"))
                .header("x-marvin-client", "1")
                .body(body.to_string()),
            None => self.client.get(self.at("/api/supervisor?projectId=p")),
        };
        let answer = request
            .header("x-marvin-supervisor-token", token)
            .header(user_key::HEADER, user_key::KEY)
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        (
            status,
            serde_json::from_str(&answer.text().await.unwrap()).unwrap(),
        )
    }
}

fn wake_lines(world: &World) -> usize {
    let file = world.home.join(".marvin-rust/supervisor/p/ledger.jsonl");
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("\"kind\":\"wake\""))
        .count()
}

/// Off until started: a tab's turn wakes nothing. Started, a wake runs this
/// engine's program.
#[tokio::test]
async fn nothing_wakes_until_the_user_starts_the_supervisor() {
    let world = world();
    let door = scripted_as(
        &world,
        json!({"scripts": [
            {"name": "wake", "match": "look at the tabs",
             "steps": [{"say": "Seen."}, {"result": {}}]},
            {"name": "tab", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]},
        ]}),
        Some(user_key::KEY),
    )
    .await;
    door.get("/api/sessions/watch?projectId=p").await;
    let turn = door.post("/api/chat", &message(&world, "s", "hello")).await;
    turn.text().await.unwrap();
    let (status, held) = door.supervisor(&world, None).await;
    assert_eq!(status, 200);
    assert_eq!(held["state"]["mode"], "off", "{held}");
    assert_eq!(wake_lines(&world), 0);

    let start = json!({"projectId": "p", "action": "start"});
    let (status, started) = door.supervisor(&world, Some(&start)).await;
    assert_eq!(status, 200, "{started}");
    let written = door
        .client
        .post(door.at("/api/supervisor/message"))
        .header("x-marvin-client", "1")
        .header("x-marvin-supervisor-token", door.token(&world))
        .body(json!({"projectId": "p", "text": "look at the tabs"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(written.status(), 200);
    until("the wake", || wake_lines(&world) >= 2).await;
    let ledger = world.home.join(".marvin-rust/supervisor/p/ledger.jsonl");
    let ledger = std::fs::read_to_string(ledger).unwrap();
    assert!(!ledger.contains("\"verb\":\"error\""), "{ledger}");
    let ran = world.project.parent().unwrap().join("log");
    let ran = std::fs::read_dir(ran)
        .unwrap()
        .filter(|f| {
            let name = f.as_ref().unwrap().file_name();
            name.to_string_lossy().starts_with("wake-")
        })
        .count();
    assert!(ran >= 1, "{ledger}");
}

#[tokio::test]
async fn with_turns_not_allowed_the_supervisor_cannot_be_started() {
    let world = world();
    let door = start_as(&world, &[], Some(user_key::KEY)).await;
    door.get("/api/sessions/watch?projectId=p").await;
    let (status, held) = door.supervisor(&world, None).await;
    assert_eq!(status, 200);
    assert_eq!(held["state"]["mode"], "off", "{held}");
    let start = json!({"projectId": "p", "action": "start"});
    let (status, _) = door.supervisor(&world, Some(&start)).await;
    assert_eq!(status, 403);
    assert_eq!(wake_lines(&world), 0);
}

/// An engine nobody handed a key works, and nothing in it can be widened: not
/// even a request that sends some key.
#[tokio::test]
async fn without_a_key_the_tabs_work_and_the_supervisor_stays_off() {
    let world = world();
    let hello = json!({"name": "tab", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]});
    let door = scripted(&world, json!({"scripts": [hello]})).await;
    let turn = door.post("/api/chat", &message(&world, "s", "hello")).await;
    assert!(turn.text().await.unwrap().contains("Hi."));
    for body in [
        json!({"projectId": "p", "action": "start"}),
        json!({"projectId": "p", "action": "new-tabs", "level": "observe"}),
    ] {
        let (status, said) = door.supervisor(&world, Some(&body)).await;
        assert_eq!((status, &said["code"]), (403, &json!("user-only")));
    }
    // What narrows is open.
    let stop = json!({"projectId": "p", "action": "stop"});
    assert_eq!(door.supervisor(&world, Some(&stop)).await.0, 200);
    let (_, held) = door.supervisor(&world, None).await;
    assert_eq!(held["state"]["mode"], "off", "{held}");
}

/// The default is there when the tab's first turn starts, and only "off" can be
/// asked for by a message.
#[tokio::test]
async fn a_new_tab_is_watched_from_its_first_message() {
    let world = world();
    let hello = json!({"name": "tab", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]});
    let door = scripted_as(&world, json!({"scripts": [hello]}), Some(user_key::KEY)).await;
    let set = json!({"projectId": "p", "action": "new-tabs", "level": "observe"});
    let (status, said) = door.supervisor(&world, Some(&set)).await;
    assert_eq!(status, 200, "{said}");
    let left_out = |session: &str, level: &str| {
        let mut body = message(&world, session, "hello");
        body["delegation"] = level.into();
        body
    };
    for (session, body) in [
        ("seen", message(&world, "seen", "hello")),
        ("out", left_out("out", "off")),
    ] {
        let turn = door.post("/api/chat", &body).await;
        assert_eq!(turn.status(), 200);
        turn.text().await.unwrap();
        assert!(!transcript(&world, session).is_empty());
    }
    let raised = door.post("/api/chat", &left_out("up", "observe")).await;
    assert_eq!(raised.status(), 400);
    assert!(transcript(&world, "up").is_empty());
    // A tab from before there were records was open already.
    let folder = world.home.join(".marvin-rust/sessions/p");
    std::fs::write(folder.join("old.jsonl"), "{\"type\":\"turn.user\"}\n").unwrap();
    let turn = door
        .post("/api/chat", &message(&world, "old", "hello"))
        .await;
    turn.text().await.unwrap();
    let (_, held) = door.supervisor(&world, None).await;
    assert_eq!(held["state"]["delegation"], json!({"seen": "observe"}));
}

/// A restart with no window: the supervisor goes on by itself.
#[tokio::test]
async fn the_supervisor_that_is_on_wakes_after_a_restart_without_a_window() {
    let world = world();
    let folder = world.home.join(".marvin-rust/supervisor/p");
    std::fs::create_dir_all(&folder).unwrap();
    let state = json!({"mode": "shadow", "projectId": "p"});
    std::fs::write(folder.join("state.json"), state.to_string()).unwrap();
    let left = json!({"id": "m1", "at": "2026-11-02T10:00:00.000Z", "from": "user",
        "text": "look at the tabs"});
    std::fs::write(folder.join("messages.jsonl"), format!("{left}\n")).unwrap();
    let wake = json!({"name": "wake", "match": "look at the tabs",
        "steps": [{"say": "Seen."}, {"result": {}}]});
    let _door = scripted(&world, json!({"scripts": [wake]})).await;
    until("the wake", || wake_lines(&world) >= 2).await;
}

/// A note is changed with the token and the user's own hand, and the wake
/// that follows has it in its packet: the scripted program answers to nothing
/// else.
#[tokio::test]
async fn a_note_the_user_wrote_is_in_the_next_wake() {
    let world = world();
    let wake = json!({"name": "wake", "match": "the export comes first",
        "steps": [{"say": "Seen."}, {"result": {}}]});
    let door = scripted_as(&world, json!({"scripts": [wake]}), Some(user_key::KEY)).await;
    let start = json!({"projectId": "p", "action": "start"});
    assert_eq!(door.supervisor(&world, Some(&start)).await.0, 200);
    let note = json!({"projectId": "p", "action": "write", "name": "order",
        "text": "the export comes first"})
    .to_string();
    let to = |path: &str| {
        door.client
            .post(door.at(path))
            .header("x-marvin-supervisor-token", door.token(&world))
    };
    let route = "/api/supervisor/notes";
    let bare = to(route).body(note.clone()).send().await.unwrap();
    assert_eq!(bare.status(), 403);
    let door_only = door.client.post(door.at(route));
    let no_token = door_only.header("x-marvin-client", "1").body(note.clone());
    assert_eq!(no_token.send().await.unwrap().status(), 403);
    let own = to(route).header(user_key::HEADER, user_key::KEY);
    let sent = own.header("x-marvin-client", "1").body(note);
    assert_eq!(sent.send().await.unwrap().status(), 200);
    let hello = json!({"projectId": "p", "text": "hello"}).to_string();
    let sent = to("/api/supervisor/message")
        .header("x-marvin-client", "1")
        .body(hello);
    assert_eq!(sent.send().await.unwrap().status(), 200);
    let log = world.project.parent().unwrap().join("log");
    until("the wake with the note", || {
        std::fs::read_dir(&log).is_ok_and(|mut all| {
            all.any(|f| {
                f.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("wake-")
            })
        })
    })
    .await;
}

/// ADR-0158: the working rules change by the user's own hand alone. Another
/// program has the client header at most, and an engine without a key cannot
/// tell the two apart.
#[tokio::test]
async fn only_the_user_changes_the_working_rules() {
    let world = world();
    let blank = json!({"projectId": "p", "set": "blank", "confirm": true}).to_string();
    let set = |door: &Door, own: bool| {
        let request = door
            .client
            .post(door.at("/api/practice/set"))
            .header("x-marvin-client", "1")
            .body(blank.clone());
        match own {
            true => request.header(user_key::HEADER, user_key::KEY),
            false => request,
        }
        .send()
    };
    {
        let door = start(&world, &[]).await;
        assert_eq!(set(&door, false).await.unwrap().status(), 403);
    }
    let door = start_as(&world, &[], Some(user_key::KEY)).await;
    let refused = set(&door, false).await.unwrap();
    assert_eq!(refused.status(), 403);
    assert!(refused.text().await.unwrap().contains("user-only"));
    for route in ["findings", "rules"] {
        let path = format!("/api/practice/{route}");
        let answer = door.post(&path, &json!({"projectId": "p"})).await;
        assert_eq!(answer.status(), 403, "{route}");
    }
    let file = world.home.join(".marvin-rust/practice/sets.json");
    assert!(!file.exists());
    assert_eq!(set(&door, true).await.unwrap().status(), 200);
    assert!(file.exists());
}

/// The look back reads every session of a project, its limits decide what the
/// user sees, and a draft is paid for: none of it is another program's to start.
#[tokio::test]
async fn only_the_user_starts_the_look_back() {
    let world = world();
    let turns = [("MARVIN_RUST_ALLOW_TURNS", "1")];
    let door = start_as(&world, &turns, Some(user_key::KEY)).await;
    let own = [(user_key::HEADER, user_key::KEY)];
    let on = json!({"config": {"enabled": true}});
    let one = json!({"projectId": "p", "id": "x"});
    for (path, body, answer) in [
        ("/api/practice", &on, 200),
        ("/api/practice/fit", &json!({"apply": true}), 200),
        ("/api/practice/run", &one, 200),
        ("/api/practice/draft", &one, 0),
    ] {
        let (status, said) = user_key::ask(&door, path, body, &[]).await;
        assert_eq!(
            (status, &said["code"]),
            (403, &json!("user-only")),
            "{path}"
        );
        let (status, said) = user_key::ask(&door, path, body, &own).await;
        assert_ne!(said["code"], "user-only", "{path}");
        assert!(answer == 0 || status == answer, "{path} {status} {said}");
    }
    let file = world.home.join(".marvin-rust/practice/config.json");
    assert!(file.exists());
    // Reading stays open.
    let view = door.client.get(door.at("/api/practice?projectId=p"));
    assert_eq!(view.send().await.unwrap().status(), 200);
}

/// A project where nobody wants a working rule.
fn blank(world: &World) {
    let folder = world.home.join(".marvin-rust/practice");
    std::fs::create_dir_all(&folder).unwrap();
    let sets = json!({"version": 1, "default": {"set": "blank", "from": "template"}});
    std::fs::write(folder.join("sets.json"), sets.to_string()).unwrap();
}

/// ADR-0158: with the hand-off rule off nobody knows whether the work is done,
/// whatever the assistant writes. A list in the message makes no plan.
#[tokio::test]
async fn without_the_hand_off_rule_a_turn_only_ends() {
    let world = world();
    blank(&world);
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "Steps", "steps": [
            {"tool": "Write", "id": "w1",
             "input": {"file_path": "$CWD/a.txt", "content": "x\n"}},
            {"say": "<!-- marvin:scope-met -->\n**Scope met:** all of it."},
            {"result": {}}]}]}),
    )
    .await;
    said(
        &door,
        &world,
        "## Steps\n\n1. write a.txt\n2. write b.txt\n3. read both\n",
    )
    .await;
    let done = &turns_of(&world, "s", "turn.completed")[0];
    assert_ne!(done["scopeMet"], true, "{done}");
    let listed = door.get("/api/wakeups?sessionId=s").await;
    assert_eq!(listed["wakeups"], json!([]), "{listed}");
    let watched = door.get("/api/sessions/watch?projectId=p&ids=s").await;
    let row = &watched["rows"][0];
    assert_ne!(row["state"], "done", "{row}");
    assert_eq!(row["lastTurn"]["marker"], Value::Null, "{row}");
    assert_eq!(row["plan"], Value::Null, "{row}");
}

/// ADR-0158: a close that is refused every time ends when the program has had
/// enough, and what it claimed is not taken for done.
#[tokio::test]
async fn a_claim_that_was_refused_to_the_end_is_not_done() {
    let world = world();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "Steps", "steps": [
            {"say": "<!-- marvin:scope-met -->\n**Scope met:** all of it."},
            {"result": {}}]}]}),
    )
    .await;
    said(
        &door,
        &world,
        "## Steps\n\n1. write a.txt\n2. write b.txt\n3. read both\n",
    )
    .await;
    let done = &turns_of(&world, "s", "turn.completed")[0];
    assert_ne!(done["scopeMet"], true, "{done}");
    let watched = door.get("/api/sessions/watch?projectId=p&ids=s").await;
    assert_ne!(watched["rows"][0]["state"], "done", "{watched}");
    let listed = door.get("/api/wakeups?sessionId=s").await;
    assert_eq!(listed["wakeups"], json!([]), "{listed}");
}

/// The graph is part of MARVIN: without a working rule it is still searched
/// before the turn and there to ask, and only the refusals are gone.
#[tokio::test]
async fn without_working_rules_the_graph_still_works() {
    let world = world();
    blank(&world);
    let graph = world.project.join("graphify-out");
    std::fs::create_dir_all(&graph).unwrap();
    let nodes = json!({"directed": false, "nodes": [
        {"id": "a", "label": "AuthService", "source_file": "src/auth.ts", "community": 0},
        {"id": "b", "label": "loginToken", "source_file": "src/login.ts", "community": 0}],
        "links": [{"source": "a", "target": "b", "relation": "calls"}]});
    std::fs::write(graph.join("graph.json"), nodes.to_string()).unwrap();
    std::fs::create_dir_all(world.project.join("src")).unwrap();
    std::fs::write(world.project.join("src/auth.ts"), "export {}\n").unwrap();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "AuthService", "steps": [
            {"tool": "Read", "id": "r1", "input": {"file_path": "$CWD/src/auth.ts"}},
            {"tool": "mcp__marvin-graph__graph_search", "id": "g1",
             "input": {"query": "loginToken"}},
            {"say": "Read."}, {"result": {}}]}]}),
    )
    .await;
    let stream = said(&door, &world, "explain the login token of AuthService").await;
    assert!(stream.contains("marvin.graph.preorient"), "{stream}");
    assert!(
        stream.contains("src/login.ts"),
        "the graph did not answer: {stream}"
    );
    assert!(!stream.contains("graphify-first"), "{stream}");
}

/// Too long is said, not cut: the end of a prompt may be its condition.
#[tokio::test]
async fn a_resume_prompt_is_never_cut() {
    let world = world();
    let hello = json!({"name": "tab", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]});
    let on =
        json!({"name": "on", "match": "and then stop", "steps": [{"say": "Ok."}, {"result": {}}]});
    let door = scripted(&world, json!({"scripts": [on, hello]})).await;
    let turn = door.post("/api/chat", &message(&world, "s", "hello")).await;
    turn.text().await.unwrap();
    let ask = |length: usize| {
        json!({"projectId": "p", "marvinSessionId": "s",
            "prompt": format!("{} and then stop", "a".repeat(length - 14))})
    };
    let long = door.post("/api/sessions/resume", &ask(16_001)).await;
    assert_eq!(long.status(), 400);
    let said = long.text().await.unwrap();
    assert!(said.contains("16001") && said.contains("16000"), "{said}");
    let sent = door.post("/api/sessions/resume", &ask(16_000)).await;
    assert_eq!(sent.status(), 202);
    until("the resumed turn", || {
        transcript(&world, "s")
            .iter()
            .any(|l| l.to_string().contains("and then stop"))
    })
    .await;
}

/// The practice routes and the model routes beside them are answered here.
#[tokio::test]
async fn practice_and_the_commit_message_are_answered() {
    let world = world();
    let program = world.home.join("say.sh");
    std::fs::write(
        &program,
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 2.1.354 && exit\necho '{\"type\":\"result\",\"result\":\"feat: add it\",\"total_cost_usd\":0.5}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    for args in [vec!["init", "-q"], vec!["add", "a.txt"]] {
        std::fs::write(world.project.join("a.txt"), "a\n").unwrap();
        let mut git = Command::new("git");
        git.args(args).current_dir(&world.project);
        assert!(git.env("HOME", &world.home).status().unwrap().success());
    }
    let program = program.display().to_string();
    let ask = json!({"cwd": world.project});

    let door = start_as(
        &world,
        &[("MARVIN_RUST_CLAUDE", &program)],
        Some(user_key::KEY),
    )
    .await;
    let view = door.client.get(door.at("/api/practice?projectId=p"));
    assert_eq!(view.send().await.unwrap().status(), 200);
    let reports = format!("/api/audit?workDir={}", world.project.display());
    let listed = door.client.get(door.at(&reports)).send().await.unwrap();
    assert_eq!(listed.status(), 200);
    let one = json!({"projectId": "p"});
    let own = [(user_key::HEADER, user_key::KEY)];
    let run = user_key::ask(&door, "/api/practice/run", &one, &own).await;
    assert_eq!(run.0, 200, "{}", run.1);
    assert_eq!(
        door.post("/api/git/commit-message", &ask).await.status(),
        403
    );
    let bare = door.client.post(door.at("/api/practice/run")).send().await;
    assert_eq!(bare.unwrap().status(), 403, "no client header");
    drop(door);

    let allowed = [
        ("MARVIN_RUST_CLAUDE", program.as_str()),
        ("MARVIN_RUST_ALLOW_TURNS", "1"),
    ];
    let door = start(&world, &allowed).await;
    let drafted = door.post("/api/git/commit-message", &ask).await;
    let status = drafted.status();
    let body: Value = serde_json::from_str(&drafted.text().await.unwrap()).unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"], "feat: add it", "{body}");
    let body = json!({"workDir": world.project});
    let found = door.post("/api/skills/discover", &body).await;
    assert!(found.status() != 501, "{}", found.status());
}

/// Nothing the original answers is left to it here: the context panel, the
/// Honeycomb settings, a supervisor's role and a body no route can read.
#[tokio::test]
async fn nothing_is_left_to_the_original() {
    let world = world();
    let mut git = Command::new("git");
    git.args(["init", "-q"]).current_dir(&world.project);
    assert!(git.env("HOME", &world.home).status().unwrap().success());
    let door = start(&world, &[]).await;
    let project = world.project.display().to_string();
    let read = |answer: reqwest::Response| async move {
        let status = answer.status().as_u16();
        let body = answer.text().await.unwrap();
        (status, serde_json::from_str::<Value>(&body).unwrap())
    };

    let at = door.at(&format!(
        "/api/context?workDir={project}&model=claude-opus-5"
    ));
    let (status, body) = read(door.client.get(at).send().await.unwrap()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["estimate"]["tools"], 11_000, "{body}");

    let saved = json!({"cwd": project, "apiKey": "hcbik_test_not_a_key", "environment": "dev",
                       "apiUrl": "https://proxy.honeycomb.io"});
    let (status, body) = read(door.post("/api/honeycomb/config", &saved).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"]["telemetry"]["active"], true, "{body}");
    assert!(!body.to_string().contains("hcbik_test_not_a_key"));
    let at = door.at(&format!("/api/honeycomb/config?cwd={project}"));
    let (_, body) = read(door.client.get(&at).send().await.unwrap()).await;
    assert_eq!(body["source"], "workdir", "{body}");
    let gone = door.client.delete(&at).header("x-marvin-client", "1");
    let (_, body) = read(gone.send().await.unwrap()).await;
    assert_eq!(body["removed"], true, "{body}");

    let role = json!({"role": "supervisor", "model": "claude-opus-5"});
    let change = door
        .client
        .patch(door.at("/api/models/roles"))
        .header("x-marvin-client", "1");
    let (status, body) = read(change.body(role.to_string()).send().await.unwrap()).await;
    assert_eq!(status, 200, "{body}");

    let broken = door
        .client
        .post(door.at("/api/plugins"))
        .header("x-marvin-client", "1");
    let (status, body) = read(broken.body("{").send().await.unwrap()).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("invalid JSON body")),
        "{body}"
    );
    let (status, _) = read(
        door.client
            .get(door.at("/api/notices?projectId=p"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, 403);
}

/// The `confirm.request` of the stream so far that was not answered yet.
async fn next_card(stream: &mut reqwest::Response, seen: &mut String, nth: usize) -> Value {
    loop {
        let cards: Vec<&str> = seen
            .split("\n\n")
            .filter(|f| f.starts_with("event: confirm.request\n"))
            .collect();
        if let Some(data) = cards.get(nth).and_then(|f| f.split("data: ").nth(1)) {
            return serde_json::from_str(data.trim()).unwrap();
        }
        let chunk = stream
            .chunk()
            .await
            .unwrap()
            .expect("a card before the end");
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
}

/// A forced removal asks in `auto` and `gated`, not in `full`; a helper starts
/// no job, and is refused before any card.
#[tokio::test]
async fn a_forced_removal_asks_first() {
    let world = world();
    let tree = world.project.join(".marvin/worktrees/impl");
    let remove = |id: &str| {
        json!({"tool": "mcp__marvin-control__worktree_remove", "id": id,
               "input": {"slug": "impl", "force": true}})
    };
    let door = scripted(
        &world,
        json!({"scripts": [
            {"name": "ask", "match": "drop it", "steps": [
                remove("r1"), remove("r2"), {"say": "Done."}, {"result": {}}]},
            {"name": "full", "match": "just do it", "steps": [
                remove("r3"), {"say": "Done."}, {"result": {}}]},
            {"name": "helper", "match": "delegate", "steps": [
                {"tool": "mcp__marvin-control__run_background_job", "id": "j1",
                 "agent": {"id": "task-9", "type": "scout"}, "input": {"command": "ls"}},
                {"say": "Done."}, {"result": {}}]},
        ]}),
    )
    .await;
    let at = tree.display().to_string();
    let register = || {
        git(&world, &["worktree", "add", "-q", "-B", "marvin/impl", &at]);
        std::fs::write(tree.join("unsaved.txt"), "x\n").unwrap();
        let record = json!({"worktrees": [{"slug": "impl", "path": at, "branch": "marvin/impl",
                            "base": "main", "createdAt": "2026-01-01T00:00:00.000Z",
                            "task": "t", "state": "ready"}]});
        let registry = world.project.join(".marvin/worktrees.json");
        std::fs::write(registry, record.to_string()).unwrap();
    };

    for (session, strategy) in [("a", "auto"), ("g", "gated")] {
        register();
        let mut body = message(&world, session, "drop it");
        body["permissionStrategy"] = strategy.into();
        let mut stream = door.post("/api/chat", &body).await;
        let mut seen = String::new();
        for (nth, decision) in ["deny", "allow"].into_iter().enumerate() {
            let card = next_card(&mut stream, &mut seen, nth).await;
            let reason = card["reason"].as_str().unwrap();
            assert!(
                reason.starts_with("Remove the worktree `impl` with force?"),
                "{card}"
            );
            assert!(reason.contains("(1 changed file now)"), "{card}");
            assert!(
                tree.join("unsaved.txt").is_file(),
                "nothing before the answer"
            );
            let answer = json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"],
                                "decision": decision});
            assert_eq!(door.post("/api/confirm", &answer).await.status(), 200);
        }
        seen.push_str(&stream.text().await.unwrap());
        let left: Vec<_> = std::fs::read_dir(&tree)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        assert!(!tree.exists(), "{strategy}: left {left:?}: {seen}");
    }

    register();
    let mut body = message(&world, "f", "just do it");
    body["permissionStrategy"] = "full".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();
    assert!(!stream.contains("confirm.request"), "{stream}");
    assert!(!tree.exists(), "{stream}");

    let mut body = message(&world, "h", "delegate");
    body["permissionStrategy"] = "gated".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();
    assert!(!stream.contains("confirm.request"), "{stream}");
    assert!(
        stream.contains("Sub-agent (task-9) may not call"),
        "{stream}"
    );
    let jobs = door.client.get(door.at("/api/background-jobs?projectId=p"));
    let jobs = jobs.send().await.unwrap().text().await.unwrap();
    assert!(!jobs.contains("\"command\""), "{jobs}");
}

#[tokio::test]
async fn a_model_the_sign_in_lacks_fails_the_turn_and_is_named() {
    let world = world();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"emit": {"type": "assistant", "error": "model_not_found", "parent_tool_use_id": null,
                "message": {"role": "assistant", "content": [{"type": "text", "text": "There's an issue."}]}}},
            {"result": {}}]}]}),
    )
    .await;
    let mut body = message(&world, "s", "hello");
    body["model"] = "claude-opus-9".into();
    let said = door.post("/api/chat", &body).await.text().await.unwrap();
    assert!(
        said.contains("The model claude-opus-9 is not available to this sign-in."),
        "{said}"
    );
}

/// The separate app's engine: its own projects only, and `~/.claude` read-only.
#[tokio::test]
async fn the_apps_engine_marks_its_project_and_refuses_the_others() {
    let world = world();
    let theirs = world.home.join("theirs");
    std::fs::create_dir_all(theirs.join(".marvin")).unwrap();
    let door = start(
        &world,
        &[("MARVIN_RUST_APP", "1"), ("MARVIN_RUST_ALLOW_TURNS", "1")],
    )
    .await;

    let mut body = message(&world, "s", "hello");
    body["cwd"] = json!(theirs);
    let refused = door.post("/api/chat", &body).await;
    assert_eq!(refused.status(), 403);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(refused["code"], "marvin-rust-foreign-project");

    let add = door.post("/api/skills/add", &json!({"url": "x"})).await;
    assert_eq!(add.status(), 403);
    let add: Value = add.json().await.unwrap();
    assert_eq!(add["code"], "marvin-rust-manage-in-marvin");

    let started = door.post("/api/chat", &message(&world, "s", "hello")).await;
    assert_eq!(started.status(), 200);
    assert!(world.project.join(".marvin/marvin-rust-owner").is_file());
    drop(started);
    door.cancel("s").await;
}

/// An engine started by a shell that stands for the app: the shell starts it
/// and waits for a line, so closing its input ends the shell and nothing else.
struct UnderShell {
    shell: Child,
    engine: Pid,
    url: String,
    client: reqwest::Client,
}

impl UnderShell {
    async fn start(world: &World, extra: &[(&str, &str)]) -> Self {
        let port = free_port();
        let as_the_engine = command(world, port, extra);
        let mut shell = Command::new("/bin/sh")
            .args([
                "-c",
                "\"$0\" \"$@\" </dev/null >>\"$LOG\" 2>&1 & echo $!; read line",
            ])
            // The sandboxed engine, which replaces the sandbox in that process.
            .arg(as_the_engine.get_program())
            .args(as_the_engine.get_args())
            .env_clear()
            .envs(
                as_the_engine
                    .get_envs()
                    .filter_map(|(k, v)| v.map(|v| (k, v))),
            )
            .env("LOG", world.home.join("engine.out"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut first = String::new();
        let mut out = std::io::BufReader::new(shell.stdout.take().unwrap());
        std::io::BufRead::read_line(&mut out, &mut first).unwrap();
        let under = Self {
            shell,
            engine: Pid::from_raw(first.trim().parse().unwrap()),
            url: format!("http://127.0.0.1:{port}"),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        let status = format!("{}/api/_rust/status", under.url);
        let deadline = Instant::now() + Duration::from_secs(60);
        while under.client.get(&status).send().await.is_err() {
            assert!(Instant::now() < deadline, "did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        under
    }

    fn end_the_shell(&mut self) {
        drop(self.shell.stdin.take());
        self.shell.wait().unwrap();
    }

    fn runs(&self) -> bool {
        kill(self.engine, None).is_ok()
    }
}

impl Drop for UnderShell {
    fn drop(&mut self) {
        self.end_the_shell();
        if self.runs() {
            let _ = kill(self.engine, Signal::SIGTERM);
        }
    }
}

/// The app that crashes or is force quit sends nothing: its engine sees that
/// whoever started it is gone, and stops as it does when told to.
#[tokio::test]
async fn an_app_engine_left_alone_stops_as_it_does_when_told() {
    let world = world();
    let mark = format!("48.{}", std::process::id());
    let command = format!("sleep {mark} & sleep {mark}; wait");
    let root = world.project.parent().unwrap();
    let (wrapper, pidfile) = (root.join("claude"), root.join("claude.pid"));
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec '{}' \"$@\"\n",
            pidfile.display(),
            stand_in().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let env = script(
        &world,
        &json!({"scripts": [{"name": "q", "match": "hello", "steps": [
            {"tool": "Bash", "id": "b1", "input": {"command": command}}, {"result": {}}]}]}),
    );
    let mut env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let wrapper = wrapper.display().to_string();
    env.push(("MARVIN_RUST_CLAUDE", &wrapper));
    env.push(("MARVIN_RUST_APP", "1"));
    let mut under = UnderShell::start(&world, &env).await;
    let mut body = message(&world, "s", "hello");
    body["permissionStrategy"] = "auto".into();
    let _turn = under
        .client
        .post(format!("{}/api/chat", under.url))
        .header("x-marvin-client", "1")
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    until("the command runs", || running(&mark).len() == 2).await;
    let claude = Pid::from_raw(
        std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap(),
    );

    under.end_the_shell();
    until("the engine, the program and its children end", || {
        !under.runs() && kill(claude, None).is_err() && running(&mark).is_empty()
    })
    .await;
    let log = std::fs::read_to_string(world.home.join("engine.out")).unwrap();
    assert!(
        log.contains("stopping: the app that started it is gone") && log.contains("stopped"),
        "{log}"
    );
    let meta = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(meta).unwrap()).unwrap();
    // What a normal quit records: interrupted, to be resumed.
    assert_eq!(meta["lastTurn"]["outcome"], "interrupted", "{meta}");
    let refs = Command::new("git")
        .args(["for-each-ref", "refs/marvin/rewind"])
        .current_dir(&world.project)
        .output()
        .unwrap();
    let refs = String::from_utf8_lossy(&refs.stdout);
    assert!(refs.contains("-post"), "the closing snapshot: {refs}");
}

/// Started from a terminal or by the bench, the engine stays when that ends.
#[tokio::test]
async fn an_engine_started_without_the_app_stays() {
    let world = world();
    let mut under = UnderShell::start(&world, &[]).await;
    under.end_the_shell();
    // Longer than the app's engine takes to notice.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(under.runs());
}

/// A deeply nested project's id is longer than a session id may be.
#[tokio::test]
async fn a_long_project_id_is_taken_by_the_chat_and_meta_routes() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let project = "p".repeat(200);
    let mut body = message(&world, "s", "hello");
    body["projectId"] = json!(project);
    let answer = door.post("/api/chat", &body).await;
    assert_eq!(answer.status(), 200);
    let read = door
        .client
        .get(door.at(&format!(
            "/api/sessions/meta?projectId={project}&sessionId=s"
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), 200);
    let read: Value = serde_json::from_str(&read.text().await.unwrap()).unwrap();
    assert_eq!(read["meta"]["projectId"], json!(project), "{read}");
    drop(answer);
    assert_eq!(door.cancel("s").await["cancelled"], true);
}

fn found(folder: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(name) {
            return Some(path);
        }
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && let Some(inner) = found(&path, name)
        {
            return Some(inner);
        }
    }
    None
}

fn plugin_commit(world: &World, says: &str) {
    let manifest = world.project.join(".claude-plugin");
    std::fs::create_dir_all(&manifest).unwrap();
    std::fs::write(
        manifest.join("plugin.json"),
        r#"{"name":"big","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::write(world.project.join("says.txt"), says).unwrap();
    git(world, &["add", "-A"]);
    git(world, &["commit", "-q", "-m", says]);
}

/// The engine is killed while it copies a new version over an installed one;
/// then the state between the two renames of the swap is laid down by hand,
/// which no kill can be timed to hit. The next start lists and installs again.
#[tokio::test]
async fn a_plugin_install_cut_off_leaves_a_usable_state() {
    let world = world();
    git(&world, &["init", "-q", "-b", "main"]);
    plugin_commit(&world, "one");
    let body = json!({"url": world.project.display().to_string()});
    let cache = world.home.join(".claude/plugins/cache");
    let install = |door: &Door| {
        let request = door
            .client
            .post(door.at("/api/plugins/install"))
            .header("x-marvin-client", "1")
            .json(&body);
        async move {
            let answer: Value = request.send().await.ok()?.json().await.ok()?;
            Some(answer)
        }
    };

    let list = format!("/api/plugins?workDir={}", world.project.display());
    let mut door = start(&world, &[]).await;
    let answer = install(&door).await.unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let dest = PathBuf::from(answer["installed"]["installPath"].as_str().unwrap());

    let many = world.project.join("many");
    std::fs::create_dir(&many).unwrap();
    for n in 0..1500 {
        std::fs::write(many.join(format!("f{n}")), vec![b'x'; 2048]).unwrap();
    }
    plugin_commit(&world, "two");

    let sending = tokio::spawn(install(&door));
    let deadline = Instant::now() + Duration::from_secs(120);
    while found(&cache, ".installing-").is_none() {
        assert!(Instant::now() < deadline, "the copy was never seen");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    door.child.kill().unwrap();
    door.child.wait().unwrap();
    assert!(
        sending.await.unwrap().is_none(),
        "the install finished first"
    );
    assert!(found(&cache, ".installing-").is_some());
    let says = |folder: &Path| std::fs::read_to_string(folder.join("says.txt")).unwrap();
    assert_eq!(says(&dest), "one");

    let door = start(&world, &[]).await;
    let listed = door.get(&list).await.to_string();
    assert!(listed.contains("big"), "{listed}");
    let answer = install(&door).await.unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(says(&dest), "two");
    drop(door);

    std::fs::rename(&dest, dest.with_file_name(".replaced-cut")).unwrap();
    // The plugin is left out of the list, not shown broken, and installs again.
    let door = start(&world, &[]).await;
    let listed = door.get(&list).await.to_string();
    assert!(!listed.contains("big"), "{listed}");
    let answer = install(&door).await.unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(says(&dest), "two");
    let listed = door.get(&list).await.to_string();
    assert!(listed.contains("big"), "{listed}");
}

/// The app offers "Send with This Account" on the code, not on the words.
#[tokio::test]
async fn a_session_of_another_account_is_refused_with_a_code() {
    let world = world();
    let refuses = |said: &str, why: &str| json!({"name": said, "match": said, "steps": [{"exit": 1, "stderr": why}]});
    let account = "This session was started with an API key, and this run would send its \
                   history using your Claude account. To continue on the current sign-in, add \
                   --allow-account-switch";
    let scripts = json!({"scripts": [refuses("hello", account), refuses("other", "no luck")]});
    let door = scripted(&world, scripts).await;
    for (said, code) in [("hello", json!("account-changed")), ("other", Value::Null)] {
        let stream = door.post("/api/chat", &message(&world, said, said)).await;
        let stream = stream.text().await.unwrap();
        let told = stream.split("event: turn.error\ndata: ").nth(1);
        let told = told.unwrap_or_else(|| panic!("no turn.error: {stream}"));
        let told: Value = serde_json::from_str(told.lines().next().unwrap()).unwrap();
        let kept = turns_of(&world, said, "turn.error").remove(0);
        for error in [told, kept] {
            assert_eq!(error["code"], code, "{error}");
            let sentence = error["error"].as_str().unwrap();
            let known = sentence.starts_with("This session was started with another account");
            assert_eq!(known, !code.is_null(), "{error}");
        }
    }
}

/// The old conversation goes to the account signed in now, so the user has to
/// say so, and for this turn only.
#[tokio::test]
async fn another_account_goes_on_with_a_session_only_at_the_users_word() {
    let world = world();
    let hello = json!({"name": "tab", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]});
    let door = scripted_as(&world, json!({"scripts": [hello]}), Some(user_key::KEY)).await;
    let plain = message(&world, "s", "hello");
    let first = door.post("/api/chat", &plain).await;
    first.text().await.unwrap();
    let before = transcript(&world, "s").len();
    let mut body = plain.clone();
    body["allowAccountSwitch"] = true.into();
    let refused = door.post("/api/chat", &body).await;
    assert_eq!(refused.status(), 403);
    assert_eq!(transcript(&world, "s").len(), before);
    let own = door
        .client
        .post(door.at("/api/chat"))
        .header("x-marvin-client", "1")
        .header(user_key::HEADER, user_key::KEY)
        .body(body.to_string());
    let turn = own.send().await.unwrap();
    assert_eq!(turn.status(), 200);
    turn.text().await.unwrap();
    let next = door.post("/api/chat", &plain).await;
    next.text().await.unwrap();
    let log = world.project.parent().unwrap().join("log");
    let mut starts: Vec<(String, bool)> = std::fs::read_dir(log)
        .unwrap()
        .map(|f| {
            let path = f.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            (
                path.display().to_string(),
                text.contains("--allow-account-switch"),
            )
        })
        .collect();
    starts.sort();
    let given: Vec<bool> = starts.into_iter().map(|(_, given)| given).collect();
    assert_eq!(given, [false, true, false]);
}

/// A tab merges the branch of an implementer it started; another tab's work,
/// and what carries it, is the user's click in every posture (ADR-0081).
#[tokio::test]
async fn a_tab_merges_only_what_its_own_implementer_wrote() {
    let world = world();
    let merge = |id: &str, slug: &str| json!({"tool": "mcp__marvin-control__worktree_merge", "id": id, "input": {"slug": slug}});
    let one = |name: &str, slug: &str| {
        json!({"name": name, "match": format!("take {slug}"), "steps": [
            merge("m1", slug), {"say": "Done."}, {"result": {}}]})
    };
    let shell = |name: &str, command: &str| {
        json!({"name": name, "match": format!("take {name}"), "steps": [
            {"tool": "Bash", "id": "m1", "input": {"command": command}},
            {"say": "Done."}, {"result": {}}]})
    };
    let door = scripted(
        &world,
        json!({"scripts": [
            {"name": "make", "match": "make a tree", "steps": [
                {"tool": "mcp__marvin-control__worktree_create", "id": "c1", "input": {"task": "part one"}},
                {"say": "Done."}, {"result": {}}]},
            one("tab", "tab-a"), one("own", "own"), one("carries", "carries"),
            one("theirs", "theirs"), one("moves", "moves"),
            shell("shell a", "git merge -q --no-edit marvin/tab/a"),
            shell("shell topic", "git merge -q --no-edit topic")]}),
    )
    .await;
    let trees = world.project.join(".marvin/worktrees");
    let row = |slug: &str, branch: &str, extra: Value| {
        let mut row = json!({"slug": slug, "path": trees.join(slug), "branch": branch, "base": "main",
            "createdAt": "2026-01-01T00:00:00.000Z", "task": "t", "state": "ready"});
        for (k, v) in extra.as_object().unwrap() {
            row[k] = v.clone();
        }
        row
    };
    let mut rows = Vec::new();
    for (slug, branch, extra) in [
        (
            "tab-a",
            "marvin/tab/a",
            json!({"kind": "session", "sessionId": "a"}),
        ),
        ("own", "marvin/own", json!({"madeBy": "b"})),
        ("carries", "marvin/carries", json!({"madeBy": "b"})),
        ("theirs", "marvin/theirs", json!({"madeBy": "a"})),
        ("moves", "marvin/moves", json!({})),
    ] {
        let at = trees.join(slug).display().to_string();
        git(&world, &["worktree", "add", "-q", "-b", branch, &at]);
        if slug == "carries" {
            git(
                &world,
                &["-C", &at, "merge", "-q", "--ff-only", "marvin/tab/a"],
            );
        }
        std::fs::write(trees.join(slug).join(format!("{slug}.txt")), "x\n").unwrap();
        git(&world, &["-C", &at, "add", "-A"]);
        git(&world, &["-C", &at, "commit", "-qm", slug]);
        rows.push(row(slug, branch, extra));
    }
    let registry = world.project.join(".marvin/worktrees.json");
    std::fs::write(registry, json!({"worktrees": rows}).to_string()).unwrap();
    let merged = |slug: &str| world.project.join(format!("{slug}.txt")).exists();
    let answer = async |card: &Value, decision: &str| {
        let body = json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"],
                          "decision": decision});
        assert_eq!(door.post("/api/confirm", &body).await.status(), 200);
    };

    // The tree of an implementer names the tab that asked for it.
    let body = message(&world, "b", "make a tree");
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();
    let list = std::fs::read_to_string(world.project.join(".marvin/worktrees.json")).unwrap();
    let list: Value = serde_json::from_str(&list).unwrap();
    let made = list["worktrees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["task"] == "part one");
    assert_eq!(made.unwrap()["madeBy"], "b", "{stream}");

    // Its own implementer's branch: no card.
    let mut body = message(&world, "b", "take own");
    body["permissionStrategy"] = "gated".into();
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();
    assert!(!stream.contains("confirm.request"), "{stream}");
    assert!(merged("own"), "{stream}");

    // Everything else asks, in every posture, and a no merges nothing.
    for (slug, strategy, why) in [
        ("tab-a", "auto", "a chat tab"),
        ("tab-a", "gated", "a chat tab"),
        ("tab-a", "full", "a chat tab"),
        ("carries", "full", "another branch"),
        ("theirs", "auto", "did not make"),
        ("moves", "auto", "did not make"),
    ] {
        let mut body = message(&world, "b", &format!("take {slug}"));
        body["permissionStrategy"] = strategy.into();
        let mut stream = door.post("/api/chat", &body).await;
        let mut seen = String::new();
        let card = next_card(&mut stream, &mut seen, 0).await;
        let reason = card["reason"].as_str().unwrap();
        assert!(reason.contains(why), "{slug}: {card}");
        assert!(!merged(slug), "nothing before the answer");
        if slug == "moves" {
            // What was asked is not what would be merged now.
            let at = trees.join(slug).display().to_string();
            git(
                &world,
                &["-C", &at, "commit", "-q", "--allow-empty", "-m", "later"],
            );
            answer(&card, "allow").await;
        } else {
            answer(&card, "deny").await;
        }
        seen.push_str(&stream.text().await.unwrap());
        assert!(!merged(slug), "{slug} {strategy}: {seen}");
    }

    // The shell gets the same card, and a branch of the user none.
    for strategy in ["auto", "full"] {
        let mut body = message(&world, "b", "take shell a");
        body["permissionStrategy"] = strategy.into();
        let mut stream = door.post("/api/chat", &body).await;
        let mut seen = String::new();
        let card = next_card(&mut stream, &mut seen, 0).await;
        assert!(card["reason"].as_str().unwrap().contains("marvin/tab/a"));
        answer(&card, "deny").await;
        seen.push_str(&stream.text().await.unwrap());
        assert!(!merged("tab-a"), "{seen}");
    }
    git(&world, &["branch", "topic"]);
    let body = message(&world, "b", "take shell topic");
    let stream = door.post("/api/chat", &body).await.text().await.unwrap();
    assert!(!stream.contains("confirm.request"), "{stream}");

    // The user's yes merges it.
    let mut stream = door
        .post("/api/chat", &message(&world, "b", "take tab-a"))
        .await;
    let mut seen = String::new();
    let card = next_card(&mut stream, &mut seen, 0).await;
    answer(&card, "allow").await;
    seen.push_str(&stream.text().await.unwrap());
    assert!(merged("tab-a"), "{seen}");
}
