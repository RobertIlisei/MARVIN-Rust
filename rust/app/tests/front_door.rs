//! The binary against a stand-in original, with `HOME` in a temporary folder.
#![allow(clippy::unwrap_used)]

mod guard;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};
use tempfile::TempDir;

#[path = "routes/backlog_pane.rs"]
mod backlog_pane;
#[path = "routes/confirm_families.rs"]
mod confirm_families;
#[path = "routes/graph.rs"]
mod graph;

struct World {
    _temp: TempDir,
    home: PathBuf,
    listed: PathBuf,
    free: PathBuf,
}

fn world() -> World {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let home = root.join("home");
    let listed = root.join("work/listed");
    let free = root.join("work2/free");
    for dir in [&home.join(".marvin"), &listed.join("sub"), &free] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let list = json!({"projects": [{"id": "listed-id", "workDir": listed}]});
    std::fs::write(home.join(".marvin/projects.json"), list.to_string()).unwrap();
    World {
        _temp: temp,
        home,
        listed,
        free,
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn command(world: &World, port: u16, original: u16, extra: &[(&str, &str)]) -> Command {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-original.js");
    let mut command = guard::engine();
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", &world.home)
        .env("MARVIN_PORT", port.to_string())
        .env("MARVIN_ORIGINAL_PORT", original.to_string())
        .env("MARVIN_ORIGINAL_SERVER", script)
        .env("MARVIN_USE_HOST_CREDENTIALS", "0")
        .env("MARVIN_RUST_CLAUDE", "/nonexistent")
        .env("MARVIN_TEST_STANDINS_ONLY", "1")
        .envs(extra.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    command
}

/// What the binary says when it refuses to start.
fn refusal(mut command: Command) -> String {
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let status = wait(&mut child);
    assert!(!status.success(), "it started");
    let mut text = String::new();
    child.stderr.unwrap().read_to_string(&mut text).unwrap();
    text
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

struct Door {
    child: Child,
    url: String,
    client: reqwest::Client,
}

impl Drop for Door {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            let _ = kill(pid(self.child.id()), Signal::SIGTERM);
            wait(&mut self.child);
        }
    }
}

fn pid(id: u32) -> Pid {
    Pid::from_raw(i32::try_from(id).unwrap())
}

/// Ports are picked by asking for a free one and letting it go, so another
/// test can take one first. The engine then refuses to start; try again.
async fn start(world: &World, extra: &[(&str, &str)]) -> Door {
    start_as(world, extra, None).await
}

/// The same, with the key an app hands over.
async fn start_as(world: &World, extra: &[(&str, &str)], key: Option<&str>) -> Door {
    for _ in 0..5 {
        let (port, original) = (free_port(), free_port());
        let mut command = command(world, port, original, extra);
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
            assert!(Instant::now() < deadline, "did not start");
            if let Ok(answer) = door.client.get(door.at("/api/_rust/status")).send().await {
                let status: Value = answer.json().await.unwrap();
                // Not another test's front door on a port we both picked.
                if status["engine"]["port"] == original {
                    return door;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    panic!("did not start");
}

impl Door {
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    async fn get(&self, path: &str) -> Value {
        let response = self.client.get(self.at(path)).send().await.unwrap();
        response.json().await.unwrap()
    }
}

/// Alive, and not merely waiting to be collected.
fn alive(id: u64) -> bool {
    let out = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", &id.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout).trim().to_string();
    !state.is_empty() && !state.starts_with('Z')
}

async fn gone(id: u64) -> bool {
    for _ in 0..200 {
        if !alive(id) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[test]
fn refuses_port_3030() {
    let world = world();
    let text = refusal(command(&world, 3030, free_port(), &[]));
    assert!(text.contains("3030"), "{text}");
    let text = refusal(command(&world, free_port(), 3030, &[]));
    assert!(text.contains("3030"), "{text}");
}

#[test]
fn refuses_the_original_data_folder_however_it_is_named() {
    let world = world();
    let original = world.home.join(".marvin");
    let link = world.home.join("innocent");
    std::os::unix::fs::symlink(&original, &link).unwrap();
    let holds_a_link = world.home.join("holds-a-link");
    std::fs::create_dir(&holds_a_link).unwrap();
    std::os::unix::fs::symlink(original.join("sessions"), holds_a_link.join("sessions")).unwrap();
    for dir in [
        original.clone(),
        original.join("inside"),
        link.clone(),
        link.join("deeper"),
        world.home.clone(),
        world.home.join("x/../.marvin"),
        world.home.join(".MARVIN"),
        holds_a_link,
    ] {
        let data = dir.to_str().unwrap().to_string();
        let text = refusal(command(
            &world,
            free_port(),
            free_port(),
            &[("MARVIN_RUST_DATA_DIR", &data)],
        ));
        assert!(text.contains("refuses to use it"), "{data}: {text}");
    }
    assert!(!original.join("inside").exists());
}

#[test]
fn refuses_to_start_on_a_project_the_original_lists() {
    let world = world();
    let data = world.home.join(".marvin-rust");
    std::fs::create_dir(&data).unwrap();
    let mine = json!({"projects": [{"id": "mine", "workDir": world.listed.join("sub")}]});
    std::fs::write(data.join("projects.json"), mine.to_string()).unwrap();
    let text = refusal(command(&world, free_port(), free_port(), &[]));
    assert!(text.contains("original MARVIN"), "{text}");
}

#[tokio::test]
async fn refuses_requests_that_name_a_listed_project() {
    let world = world();
    let alias = world.free.join("alias");
    std::os::unix::fs::symlink(&world.listed, &alias).unwrap();
    let extra_list = world.home.join("more.json");
    let other = world.free.parent().unwrap().join("other");
    let more = json!({"projects": [{"id": "other-id", "workDir": other}]});
    std::fs::write(&extra_list, more.to_string()).unwrap();
    let door = start(
        &world,
        &[(
            "MARVIN_ORIGINAL_PROJECTS_FILE",
            extra_list.to_str().unwrap(),
        )],
    )
    .await;

    let listed = world.listed.to_str().unwrap();
    let parent = world.listed.parent().unwrap().to_str().unwrap();
    let free = world.free.to_str().unwrap();
    let upper = listed.to_uppercase();
    let bodies = [
        json!({"workDir": listed}),
        json!({"workDir": format!("{listed}/sub")}),
        json!({"workDir": parent}),
        json!({"workDir": "/"}),
        json!({"workDir": alias}),
        json!({"workDir": format!("  {listed}  ")}),
        json!({"workDir": other}),
        json!({"cwd": free, "path": "alias/sub"}),
        json!({"cwd": free, "paths": ["fine", "../../work/listed/x"]}),
        json!({"projectId": "listed-id"}),
        json!({"projectId": "other-id"}),
        json!({"nested": [{"cwd": listed}]}),
    ];
    let mut sent: Vec<String> = bodies.iter().map(Value::to_string).collect();
    // Bodies a strict parser would give up on but the original would not.
    sent.push(format!("\u{feff}{{\"workDir\":\"{listed}\"}}"));
    sent.push(format!(r#"{{"note":"\ud800","c\u0077d":"{listed}"}}"#));
    sent.push(format!(
        r#"{{"deep":{}{},"cwd":"{listed}"}}"#,
        "[".repeat(5000),
        "]".repeat(5000)
    ));
    // macOS file systems ignore letter case.
    sent.push(json!({"cwd": upper}).to_string());
    for body in &sent {
        for kind in [
            "application/json",
            "multipart/form-data; boundary=x",
            "text/plain",
        ] {
            let response = door
                .client
                .post(door.at("/api/anything"))
                .header("content-type", kind)
                .body(body.clone())
                .send()
                .await
                .unwrap();
            let status = response.status().as_u16();
            // As multipart it has no parts: refused either way.
            assert!(status == 403 || status == 400, "{kind} {body}: {status}");
        }
    }
    for query in [
        format!("cwd={listed}"),
        format!("workDir={}", parent.replace('/', "%2F")),
        "projectId=listed-id".to_string(),
        format!("cwd={free}&path=alias"),
    ] {
        let response = door
            .client
            .get(door.at(&format!("/api/files/tree?{query}")))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403, "{query}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "marvin-rust-protected-project");
    }
    let form =
        format!("--x\r\nContent-Disposition: form-data; name=\"cwd\"\r\n\r\n{listed}\r\n--x--\r\n");
    for (kind, body) in [
        ("multipart/form-data; boundary=x", form),
        ("application/x-www-form-urlencoded", format!("cwd={listed}")),
    ] {
        let response = door
            .client
            .post(door.at("/api/files/write/upload"))
            .header("content-type", kind)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403, "{kind}");
    }
    let seen = door.get("/seen").await;
    assert_eq!(
        seen["seen"],
        json!([]),
        "a refused request reached the original"
    );

    // A project of its own goes through, and so does a relative path inside it.
    let response = door
        .client
        .post(door.at("/api/projects"))
        .header("x-marvin-client", "1")
        .body(json!({"workDir": free, "path": "src/a", "message": listed}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    // A list that cannot be read stops requests that name a folder.
    std::fs::write(&extra_list, "{broken").unwrap();
    let response = door
        .client
        .get(door.at(&format!("/api/files/tree?cwd={free}")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
}

#[tokio::test]
async fn proxies_methods_headers_status_and_big_bodies() {
    let world = world();
    let door = start(&world, &[]).await;
    let body: Vec<u8> = (0..20_000_000_u32).map(|i| (i % 251) as u8).collect();
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let response = door
            .client
            .request(method.parse().unwrap(), door.at("/echo?q=%C3%BC&q=2"))
            .header("x-test", "kept")
            .header("x-marvin-user-key", "ab".repeat(32))
            .body(body.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 418);
        assert_eq!(response.headers()["x-echo-method"], method);
        assert_eq!(response.headers()["x-echo-header"], "kept");
        assert_eq!(response.headers()["x-echo-key"], "none", "{method}");
        assert_eq!(response.headers().get_all("set-cookie").iter().count(), 2);
        assert!(response.bytes().await.unwrap() == body, "{method} body");
    }
    let seen = door.get("/seen").await;
    assert_eq!(seen["seen"][0], "POST /echo?q=%C3%BC&q=2");
    assert_eq!(seen["env"]["HOSTNAME"], "127.0.0.1");
    assert_eq!(seen["env"]["NODE_ENV"], "production");
}

#[tokio::test]
async fn streams_events_one_by_one_and_cancels_upstream() {
    let world = world();
    let door = start(&world, &[]).await;
    let mut stream = door.client.get(door.at("/events")).send().await.unwrap();
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    let timeout = Duration::from_secs(10);
    // The original has not written the second event yet: a proxy that waited
    // for the end of the answer would give us nothing here.
    let first = tokio::time::timeout(timeout, stream.chunk()).await.unwrap();
    assert_eq!(&first.unwrap().unwrap()[..], b"event: one\ndata: 1\n\n");
    door.get("/next").await;
    let second = tokio::time::timeout(timeout, stream.chunk()).await.unwrap();
    assert_eq!(&second.unwrap().unwrap()[..], b"event: two\ndata: 2\n\n");
    drop(stream);
    for _ in 0..100 {
        if door.get("/seen").await["closed"] == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the original never saw the client leave");
}

#[tokio::test]
async fn cancels_upstream_when_the_client_leaves_before_the_answer() {
    let world = world();
    let door = start(&world, &[]).await;
    let gave_up = door
        .client
        .post(door.at("/silent"))
        .timeout(Duration::from_millis(500))
        .send()
        .await;
    assert!(gave_up.unwrap_err().is_timeout());
    for _ in 0..100 {
        if door.get("/seen").await["closed"] == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the original never saw the client leave");
}

#[tokio::test]
async fn answers_health_itself_unless_switched_off() {
    let world = world();
    let door = start(&world, &[]).await;
    let health = door.get("/api/health").await;
    let keys: Vec<&String> = health.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "ok",
            "auth",
            "claudeBinary",
            "claudeVersion",
            "claudeNeeded",
            "binaryNote",
            "model",
            "modelIsLive",
            "dataDir",
            "version",
            "memory"
        ]
    );
    assert_eq!(health["dataDir"], json!(world.home.join(".marvin-rust")));
    assert_eq!(health["memory"], json!({"level": "ok"}));
    door.get("/api/other").await;
    let status = door.get("/api/_rust/status").await;
    assert_eq!(
        (&status["rust"], &status["original"]),
        (&json!(1), &json!(1))
    );

    let rebound = door
        .client
        .get(door.at("/api/_rust/status"))
        .header("host", "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(rebound.status(), 403);
    drop(door);

    let door = start(&world, &[("MARVIN_RUST_ROUTE_HEALTH", "original")]).await;
    assert_eq!(door.get("/api/health").await.get("model"), None);
    let status = door.get("/api/_rust/status").await;
    assert_eq!(
        (&status["rust"], &status["original"]),
        (&json!(0), &json!(1))
    );
}

async fn children(door: &Door) -> (u64, u64) {
    let seen = door.get("/seen").await;
    let ids = (
        seen["pid"].as_u64().unwrap(),
        seen["helper"].as_u64().unwrap(),
    );
    assert!(alive(ids.0) && alive(ids.1));
    ids
}

#[tokio::test]
async fn no_child_survives_a_stop() {
    for signal in [Signal::SIGTERM, Signal::SIGINT, Signal::SIGKILL] {
        let world = world();
        let mut door = start(&world, &[]).await;
        let (engine, helper) = children(&door).await;
        kill(pid(door.child.id()), signal).unwrap();
        wait(&mut door.child);
        assert!(gone(engine).await, "{signal}: the original survived");
        assert!(gone(helper).await, "{signal}: its helper survived");
    }
}

#[tokio::test]
async fn reports_an_original_that_dies() {
    let world = world();
    let door = start(&world, &[]).await;
    let (engine, helper) = children(&door).await;
    door.get("/die").await;
    assert!(gone(engine).await && gone(helper).await);
    let mut status = Value::Null;
    for _ in 0..100 {
        status = door.get("/api/_rust/status").await;
        if !status["engine"]["ended"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        status["engine"]["ended"].as_str().unwrap().contains('3'),
        "{status}"
    );
    let response = door.client.get(door.at("/api/other")).send().await.unwrap();
    assert_eq!(response.status(), 502);
    let health = door.get("/api/health").await;
    assert_eq!(health["memory"], Value::Null);
}

#[test]
fn refuses_a_port_someone_else_holds() {
    let world = world();
    let holder = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = holder.local_addr().unwrap().port();
    let text = refusal(command(&world, free_port(), taken, &[]));
    assert!(text.contains("already in use"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn turns_are_refused_unless_allowed() {
    let world = world();
    let door = start(&world, &[]).await;
    let post = |door: &Door, path: &str| door.client.post(door.at(path)).body("{}").send();
    for path in [
        "/api/chat",
        "/api/confirm/answer",
        "/api/sessions/continue",
        "/api/sessions/resume",
        "/api/%63hat",
    ] {
        let answer = post(&door, path).await.unwrap();
        assert_eq!(answer.status(), 403, "{path}");
        let body: Value = answer.json().await.unwrap();
        assert_eq!(body["code"], "marvin-rust-turns-off", "{path}");
    }
    assert_eq!(door.get("/seen").await["seen"], json!([]));
    assert_eq!(post(&door, "/api/chat/cancel").await.unwrap().status(), 200);
    drop(door);

    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    assert_eq!(post(&door, "/api/chat").await.unwrap().status(), 200);
    assert_eq!(door.get("/seen").await["seen"], json!(["POST /api/chat"]));
}

/// The original knows of no key and would record every answer and every
/// supervisor setting as the user's, so those of another program stop here.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_key_the_original_takes_answers_and_settings_from_the_user_only() {
    const KEY: &str = "5e1f0c7a9b3d4826a1c0e2f4968b7d3051627384a9bacbdcedfe0f1a2b3c4d5e";
    let paths = [
        "/api/confirm",
        "/api/confirm/answer",
        "/api/%63onfirm",
        "/api//confirm/",
        "/api/supervisor",
        "/api/supervisor/inbox",
        "/api/supervisor/anything",
    ];
    let world = world();
    let allow = [("MARVIN_RUST_ALLOW_TURNS", "1")];
    let door = start_as(&world, &allow, Some(KEY)).await;
    for path in paths {
        let sent = door.client.post(door.at(path)).body("{}");
        let answer = sent.send().await.unwrap();
        assert_eq!(answer.status(), 403, "{path}");
        let body: Value = answer.json().await.unwrap();
        assert_eq!(body["code"], "user-only", "{path}");
    }
    assert_eq!(door.get("/seen").await["seen"], json!([]));
    for path in paths {
        let sent = door.client.post(door.at(path)).body("{}");
        let sent = sent.header("x-marvin-user-key", KEY);
        assert_eq!(sent.send().await.unwrap().status(), 200, "{path}");
    }
    // Reading, and a message, are open as before.
    for sent in [
        door.client.get(door.at("/api/supervisor/inbox")),
        door.client.post(door.at("/api/chat")).body("{}"),
    ] {
        assert_eq!(sent.send().await.unwrap().status(), 200);
    }
    drop(door);

    let door = start(&world, &allow).await;
    let sent = door.client.post(door.at("/api/confirm")).body("{}");
    assert_eq!(sent.send().await.unwrap().status(), 200, "without a key");
}

#[test]
fn does_not_start_over_a_pending_wakeup_unless_turns_are_allowed() {
    let world = world();
    let data = world.home.join(".marvin-rust");
    std::fs::create_dir_all(data.join("wakeups")).unwrap();
    let wakeup = data.join("wakeups/p.json");
    let text = json!({"wakeups": [{"id": "w", "fireAt": 0}]}).to_string();
    std::fs::write(&wakeup, &text).unwrap();
    let said = refusal(command(&world, free_port(), free_port(), &[]));
    assert!(said.contains("a scheduled wakeup"), "{said}");
    assert_eq!(std::fs::read_to_string(&wakeup).unwrap(), text);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ported_route_can_be_switched_back_or_leave_a_request_to_the_original() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ROUTE_BACKLOG", "original")]).await;
    assert_eq!(
        door.get("/api/backlog?workDir=x").await,
        json!({"ok": true})
    );
    // A body of a shape only the original answers, and a real `gh` export.
    for body in [r#"{"title": 7}"#, "not json"] {
        let answer = door
            .client
            .post(door.at("/api/backlog"))
            .header("x-marvin-client", "1")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.json::<Value>().await.unwrap(), json!({"ok": true}));
    }
    let status = door.get("/api/_rust/status").await;
    assert_eq!(status["routes"]["BACKLOG"]["answeredBy"], "original");
    assert_eq!(status["routes"]["BACKLOG_ADD"]["count"], 0);
    assert_eq!(status["original"], 3);
    assert_eq!(status["rust"], 0);
}

/// Session ids from a query never leave the data folder: the answers of the
/// original, given here.
#[tokio::test]
async fn an_unsafe_session_id_is_refused_by_the_ported_routes() {
    let world = world();
    let door = start(&world, &[]).await;
    for bad in ["..", "..%2Fsessions", "a%2Fb"] {
        let answer = door.get(&format!("/api/sessions?projectId={bad}")).await;
        assert_eq!(answer, json!({"error": "invalid projectId"}), "{bad}");
        let answer = door.get(&format!("/api/sessions/s?projectId={bad}")).await;
        assert_eq!(
            answer,
            json!({"error": marvin_base::projects::NO_CONVERSATION}),
            "{bad}"
        );
    }
    assert_eq!(door.get("/api/_rust/status").await["original"], 0);
}
