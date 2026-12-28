//! `MARVIN_RUST_REPLACES=1`: the build that takes the normal MARVIN's place.
//! `HOME` is a temporary folder and the port is a free one, through the
//! override only a debug build honours.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod guard;

use std::collections::BTreeMap;
use std::io::Read;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tempfile::TempDir;

const SHARED: [&str; 6] = [
    "/api/skills/park",
    "/api/skills/scaffold",
    "/api/skills/add",
    "/api/skills/update",
    "/api/plugins/install",
    "/api/plugins/update",
];

struct World {
    _temp: TempDir,
    home: PathBuf,
    project: PathBuf,
}

/// A home as the normal MARVIN leaves it, with one project in its list that
/// MARVIN Rust has also marked as its own.
fn world() -> World {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let (home, project) = (root.join("home"), root.join("work"));
    std::fs::create_dir_all(home.join(".marvin")).unwrap();
    std::fs::create_dir_all(project.join(".marvin")).unwrap();
    std::fs::write(project.join(".marvin/marvin-rust-owner"), "ours").unwrap();
    let list = json!({"projects": [{"id": "p", "name": "p", "workDir": project}]});
    std::fs::write(home.join(".marvin/projects.json"), list.to_string()).unwrap();
    World {
        _temp: temp,
        home,
        project,
    }
}

fn stand_in() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_marvin-engine")).with_file_name("fake-claude")
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The environment the replacing app gives its engine, without a port.
fn bare(world: &World) -> Command {
    let mut command = guard::engine();
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", &world.home)
        .env("MARVIN_RUST_REPLACES", "1")
        .env("MARVIN_RUST_APP", "1")
        .env("MARVIN_RUST_TURNS", "rust")
        .env("MARVIN_RUST_ALLOW_TURNS", "1")
        .env("MARVIN_RUST_CLAUDE", stand_in())
        .env("MARVIN_USE_HOST_CREDENTIALS", "0")
        .env("MARVIN_CLAUDE_BIN", "/nonexistent")
        .env("MARVIN_TEST_STANDINS_ONLY", "1")
        .env("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key")
        .env("FAKE_CLAUDE_MODE", "silent")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    command
}

fn command(world: &World, port: u16) -> Command {
    let mut command = bare(world);
    command.env("MARVIN_RUST_TEST_PORT", port.to_string());
    command
}

fn wait(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("marvin-engine did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn refusal(mut command: Command) -> String {
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let status = wait(&mut child);
    assert!(!status.success(), "it started");
    let mut text = String::new();
    child.stderr.unwrap().read_to_string(&mut text).unwrap();
    text
}

/// Every file and folder under `root`, with its permissions and content.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    use std::os::unix::fs::PermissionsExt;
    let mut all = BTreeMap::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(path) = open.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let content = if meta.is_dir() {
            open.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            Vec::new()
        } else {
            std::fs::read(&path).unwrap()
        };
        all.insert(path, (meta.permissions().mode(), content));
    }
    all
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
            wait(&mut self.child);
        }
    }
}

impl Door {
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    async fn status_of(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let method = method.parse().unwrap();
        let answer = self
            .client
            .request(method, self.at(path))
            .header("x-marvin-client", "1")
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or(Value::Null))
    }
}

async fn start(mut make: impl FnMut(u16) -> Command) -> Door {
    for _ in 0..5 {
        let port = free_port();
        let mut door = Door {
            child: make(port).spawn().unwrap(),
            url: format!("http://127.0.0.1:{port}"),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while door.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "did not start");
            if door.client.get(door.at("/api/health")).send().await.is_ok() {
                return door;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    panic!("did not start");
}

#[test]
fn the_switch_needs_the_app_and_the_rust_turns() {
    let world = world();
    let before = snapshot(&world.home);
    for (name, value) in [("MARVIN_RUST_APP", "0"), ("MARVIN_RUST_TURNS", "original")] {
        let mut command = command(&world, free_port());
        command.env(name, value);
        let text = refusal(command);
        assert!(
            text.contains("MARVIN_RUST_REPLACES=1 needs"),
            "{name}: {text}"
        );
    }
    assert_eq!(snapshot(&world.home), before);
}

#[test]
fn it_has_one_port_and_one_data_folder() {
    let world = world();
    let before = snapshot(&world.home);
    let elsewhere = world.home.join("elsewhere").display().to_string();
    let other = free_port().to_string();
    for (name, value, says) in [
        ("MARVIN_PORT", other.as_str(), "MARVIN_PORT"),
        ("MARVIN_DATA_DIR", "relative/folder", "MARVIN_DATA_DIR"),
        (
            "MARVIN_RUST_DATA_DIR",
            elsewhere.as_str(),
            "MARVIN_RUST_DATA_DIR",
        ),
    ] {
        let mut command = command(&world, free_port());
        command.env(name, value);
        let text = refusal(command);
        assert!(text.contains(says), "{name}: {text}");
    }
    // A test that forgot the override never reaches the real port.
    let text = refusal(bare(&world));
    assert!(text.contains("MARVIN_RUST_TEST_PORT"), "{text}");
    assert_eq!(snapshot(&world.home), before);
}

/// As the normal app: the folder the owner named.
#[tokio::test(flavor = "multi_thread")]
async fn a_named_data_folder_is_used_as_marvin_uses_it() {
    let world = world();
    let named = world.home.join("named-data");
    let door = start(|port| {
        let mut command = command(&world, port);
        command.env("MARVIN_DATA_DIR", &named);
        command
    })
    .await;
    let (_, health) = door.status_of("GET", "/api/health", json!({})).await;
    assert_eq!(health["dataDir"], named.display().to_string());
    assert!(named.join("engine.lock").is_file());
    assert!(!world.home.join(".marvin/engine.lock").exists());
}

/// The layout `build-rust-app.sh` makes, or a built bundle's own `Resources`
/// (`MARVIN_BUNDLE_RESOURCES`): the engine is started there, as the app does,
/// and a turn gets the skills the commit gate asks for.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_in_the_bundle_gets_the_adopted_skills() {
    let world = world();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let resources = std::env::var_os("MARVIN_BUNDLE_RESOURCES").map_or_else(
        || lay_out(&world.home.join("Resources"), &repo),
        PathBuf::from,
    );
    assert!(
        !resources.join("sidecar").exists(),
        "a bundle without Node's engine"
    );
    let door = start(|port| {
        let mut command = command(&world, port);
        command.current_dir(&resources);
        command
    })
    .await;
    let body = json!({"cwd": world.project, "projectRoot": world.project, "message": "hello",
        "sessionId": "11111111-1111-4111-8111-111111111111"});
    let answer = door
        .client
        .post(door.at("/api/chat"))
        .header("x-marvin-client", "1")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    let data = world.home.join(".marvin");
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let found = ["pr-review", "security-audit"].iter().all(|skill| {
            std::fs::read_dir(&data).unwrap().flatten().any(|d| {
                d.path()
                    .join("skills")
                    .join(skill)
                    .join("SKILL.md")
                    .is_file()
            })
        });
        if found {
            break;
        }
        assert!(Instant::now() < deadline, "{:?}", snapshot(&data).keys());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the script puts beside the engine, read from the script itself.
fn lay_out(resources: &Path, repo: &Path) -> PathBuf {
    let script = std::fs::read_to_string(repo.join("scripts/bundle-sidecar.sh")).unwrap();
    let skills = script
        .lines()
        .find_map(|l| l.strip_prefix("for skill in ")?.strip_suffix("; do"))
        .unwrap();
    std::fs::create_dir_all(resources.join("scripts")).unwrap();
    std::fs::copy(
        repo.join("scripts/build-knowledge-graph.py"),
        resources.join("scripts/build-knowledge-graph.py"),
    )
    .unwrap();
    for skill in skills.split_whitespace() {
        let target = resources.join("skills").join(skill);
        std::fs::create_dir_all(&target).unwrap();
        let source = repo.join(".claude/skills").join(skill).join("SKILL.md");
        std::fs::copy(source, target.join("SKILL.md")).unwrap();
    }
    resources.to_path_buf()
}

#[test]
fn without_the_switch_the_refusals_stay() {
    let world = world();
    let original = world.home.join(".marvin").display().to_string();
    for switch in ["0", "true", ""] {
        let mut port = bare(&world);
        port.env("MARVIN_RUST_REPLACES", switch)
            .env("MARVIN_PORT", "3030");
        let text = refusal(port);
        assert!(text.contains("refuses to use it"), "{switch}: {text}");

        let mut folder = bare(&world);
        folder
            .env("MARVIN_RUST_REPLACES", switch)
            .env("MARVIN_PORT", free_port().to_string())
            .env("MARVIN_RUST_DATA_DIR", &original);
        let text = refusal(folder);
        assert!(text.contains("refuses to use it"), "{switch}: {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_serves_the_normal_data_folder_and_its_projects() {
    let world = world();
    let door = start(|port| command(&world, port)).await;

    let (status, health) = door.status_of("GET", "/api/health", json!({})).await;
    assert_eq!(status, 200);
    let data = world.home.join(".marvin");
    assert_eq!(health["dataDir"], data.display().to_string());
    let (status, list) = door.status_of("GET", "/api/projects", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(list["projects"][0]["id"], "p", "{list}");

    // A project of that list, marked by MARVIN Rust, and one without any mark.
    let unmarked = world.home.join("plain");
    std::fs::create_dir_all(unmarked.join(".marvin")).unwrap();
    for folder in [&world.project, &unmarked] {
        let body = json!({"workDir": folder, "name": "n"});
        let (status, answer) = door.status_of("POST", "/api/projects", body).await;
        assert!(status < 300, "{folder:?}: {status} {answer}");
    }
    assert!(!unmarked.join(".marvin/marvin-rust-owner").exists());

    // Skills and plugins are its own again.
    for path in SHARED {
        let (_, answer) = door.status_of("POST", path, json!({})).await;
        let code = answer["code"].as_str().unwrap_or_default();
        assert!(!code.starts_with("marvin-rust-"), "{path}: {answer}");
        assert_ne!(answer["error"], "csrf-guard", "{path}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_switch_skills_and_plugins_stay_the_normal_marvins() {
    let world = world();
    let door = start(|port| {
        let mut command = bare(&world);
        command
            .env_remove("MARVIN_RUST_REPLACES")
            .env("MARVIN_PORT", port.to_string());
        command
    })
    .await;
    for path in SHARED {
        let (status, answer) = door.status_of("POST", path, json!({})).await;
        assert_eq!(status, 403, "{path}");
        assert_eq!(answer["code"], "marvin-rust-manage-in-marvin", "{path}");
    }
    // And the normal MARVIN's project is still not its to open.
    let body = json!({"workDir": world.project, "name": "n"});
    let (status, answer) = door.status_of("POST", "/api/projects", body).await;
    assert_eq!(status, 403, "{answer}");
}

#[test]
fn an_engine_on_the_port_stops_it_before_it_writes() {
    for (address, fresh) in [
        ("127.0.0.1:0", false),
        ("0.0.0.0:0", false),
        ("[::1]:0", false),
        ("[::]:0", false),
        ("127.0.0.1:0", true),
    ] {
        let world = world();
        if fresh {
            std::fs::remove_dir_all(world.home.join(".marvin")).unwrap();
        }
        let before = snapshot(&world.home);
        let holder = TcpListener::bind(address.parse::<SocketAddr>().unwrap()).unwrap();
        let port = holder.local_addr().unwrap().port();
        let text = refusal(command(&world, port));
        assert!(text.contains("Another MARVIN"), "{address}: {text}");
        assert_eq!(snapshot(&world.home), before, "{address}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_engine_over_the_folder_is_refused_without_a_write() {
    let world = world();
    let door = start(|port| command(&world, port)).await;
    let lock = world.home.join(".marvin/engine.lock");
    assert!(lock.is_file());
    let text = refusal(command(&world, free_port()));
    assert!(text.contains("Another engine"), "{text}");
    drop(door);
}
