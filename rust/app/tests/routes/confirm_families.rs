//! Confirm tokens: a family is issued and redeemed on one side only.

use serde_json::{Value, json};

use crate::{Door, World, start, world};

const GIT: [&str; 12] = [
    "CONFIRM",
    "COMMIT",
    "STAGE",
    "UNSTAGE",
    "DISCARD",
    "BRANCH_CREATE",
    "BRANCH_SWITCH",
    "BRANCH_DELETE",
    "PUSH",
    "PULL",
    "FETCH",
    "STASH",
];
const FILES: [&str; 7] = [
    "CONFIRM", "CREATE", "SAVE", "RENAME", "MOVE", "DELETE", "UPLOAD",
];

async fn post(door: &Door, path: &str, token: Option<&str>, body: &Value) -> (u16, Value) {
    let mut request = door
        .client
        .post(door.at(path))
        .header("x-marvin-client", "1")
        .header("content-type", "application/json")
        .body(body.to_string());
    if let Some(token) = token {
        request = request.header("x-marvin-confirmed", token);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.json().await.unwrap())
}

/// A repository with one untracked file, registered through the front door.
async fn project(world: &World, door: &Door) -> String {
    let dir = world.free.to_str().unwrap().to_string();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .env("HOME", &world.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(init.success());
    std::fs::write(world.free.join("f"), "x").unwrap();
    let (status, _) = post(door, "/api/projects", None, &json!({"workDir": dir})).await;
    assert_eq!(status, 200);
    dir
}

async fn answered_by(door: &Door, family: &str, members: &[&str], by: &str) {
    let status = door.get("/api/_rust/status").await;
    for member in members {
        let route = &status["routes"][format!("{family}_{member}")];
        assert_eq!(route["answeredBy"], by, "{family}_{member}");
    }
}

/// Ask for a token and use it twice.
async fn one_use(door: &Door, confirm: &str, run: &str, ask: &Value, body: &Value) {
    let (status, minted) = post(door, confirm, None, ask).await;
    assert_eq!(status, 200, "{minted}");
    let token = minted["token"].as_str().unwrap();
    let (status, done) = post(door, run, Some(token), body).await;
    assert_eq!(status, 200, "{done}");
    let (status, again) = post(door, run, Some(token), body).await;
    assert_ne!(status, 200, "{again}");
}

fn discard(dir: &str) -> (Value, Value) {
    let op = json!({"kind": "discard", "paths": ["f"], "mode": "untracked"});
    let body = json!({"cwd": dir, "paths": ["f"], "mode": "untracked"});
    (json!({"cwd": dir, "op": op}), body)
}

fn delete(dir: &str) -> (Value, Value) {
    let op = json!({"kind": "delete-permanent", "paths": ["f"]});
    let body = json!({"cwd": dir, "paths": ["f"], "mode": "permanent"});
    (json!({"cwd": dir, "op": op}), body)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_issued_here_is_redeemed_here_once() {
    let world = world();
    let door = start(&world, &[]).await;
    let dir = project(&world, &door).await;
    answered_by(&door, "GIT_WRITE", &GIT, "rust").await;
    answered_by(&door, "FILES_WRITE", &FILES, "rust").await;
    let (ask, body) = discard(&dir);
    one_use(&door, "/api/git/confirm", "/api/git/discard", &ask, &body).await;
    assert!(!world.free.join("f").exists());
    std::fs::write(world.free.join("f"), "x").unwrap();
    let (ask, body) = delete(&dir);
    let confirm = "/api/files/write/confirm";
    one_use(&door, confirm, "/api/files/write/delete", &ask, &body).await;
    assert!(!world.free.join("f").exists());
}

/// Both halves of a switched family reach the original, whoever asks and with
/// whatever headers: this side mints nothing, redeems nothing, refuses nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_switch_moves_a_whole_family() {
    for (family, members, confirm, run, ask_and_body) in [
        (
            "GIT_WRITE",
            &GIT[..],
            "/api/git/confirm",
            "/api/git/discard",
            discard as fn(&str) -> (Value, Value),
        ),
        (
            "FILES_WRITE",
            &FILES[..],
            "/api/files/write/confirm",
            "/api/files/write/delete",
            delete,
        ),
    ] {
        let world = world();
        let switch = format!("MARVIN_RUST_ROUTE_{family}");
        let door = start(&world, &[(switch.as_str(), "original")]).await;
        let dir = project(&world, &door).await;
        answered_by(&door, family, members, "original").await;
        let (ask, body) = ask_and_body(&dir);
        for path in [confirm, run] {
            let (status, answer) = post(&door, path, Some("t"), &body).await;
            assert_eq!((status, answer), (200, json!({"ok": true})), "{path}");
            let bare = door.client.post(door.at(path)).body(ask.to_string());
            let answer: Value = bare.send().await.unwrap().json().await.unwrap();
            assert_eq!(answer, json!({"ok": true}), "{path}");
        }
        assert!(world.free.join("f").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_cannot_be_split_from_its_family() {
    let world = world();
    let door = start(
        &world,
        &[("MARVIN_RUST_ROUTE_GIT_WRITE_CONFIRM", "original")],
    )
    .await;
    answered_by(&door, "GIT_WRITE", &GIT, "rust").await;
}

/// The original's turns hold the captures a save has to tell about.
#[tokio::test(flavor = "multi_thread")]
async fn file_writes_stay_with_the_original_when_it_may_run_turns() {
    let world = world();
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    answered_by(&door, "FILES_WRITE", &FILES, "original").await;
    answered_by(&door, "GIT_WRITE", &GIT, "rust").await;
}
