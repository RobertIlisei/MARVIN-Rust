//! The user's Continue on a tab that stopped at the limit of automatic turns
//! (ADR-0130): one turn, as a message of the user's, and nobody else's to press.

use std::time::Duration;

use serde_json::{Value, json};

use super::user_key::{HEADER, KEY, ask};
use super::{
    Door, World, message, script, scripted_as, start_as, transcript, turns_of, until, world,
};

const SINCE: &str = "2027-01-01T08:00:00.000Z";
const PATH: &str = "/api/sessions/continue";
const OWN: &[(&str, &str)] = &[(HEADER, KEY)];

fn scripts() -> Value {
    json!({"scripts": [
        {"name": "on", "match": "Go on with the open work", "steps": [
            {"tool": "mcp__marvin-control__schedule_wakeup", "id": "w1",
             "input": {"delaySeconds": 600, "reason": "look again", "prompt": "look"}},
            {"say": "On it."}, {"result": {}}]},
        {"name": "long", "match": "take long", "steps": [{"say": "…"}, {"sleep_ms": 20_000}, {"result": {}}]},
        {"name": "hello", "match": "hello", "steps": [{"say": "Hi."}, {"result": {}}]},
    ]})
}

fn meta_file(world: &World, session: &str) -> std::path::PathBuf {
    let name = format!(".marvin-rust/sessions/p/{session}.meta.json");
    world.home.join(name)
}

fn meta(world: &World, session: &str) -> Value {
    let text = std::fs::read_to_string(meta_file(world, session)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// As the engine leaves it when it refused a job.
fn pause(world: &World, session: &str, more: &[(&str, Value)]) {
    let mut record = meta(world, session);
    record["attention"] = json!({"kind": "chain-cap", "reason": "refused", "turnId": "t",
        "excerpt": "Not started: the background job “make check”", "since": SINCE});
    for (key, value) in more {
        record[key] = value.clone();
    }
    std::fs::write(meta_file(world, session), record.to_string()).unwrap();
}

fn click(session: &str) -> Value {
    json!({"projectId": "p", "marvinSessionId": session, "since": SINCE})
}

/// A tab that has had a turn with a posture of its own and then stopped.
async fn paused(world: &World) -> Door {
    let door = scripted_as(world, scripts(), Some(KEY)).await;
    let mut body = message(world, "s", "hello");
    body["permissionStrategy"] = "gated".into();
    body["thinkingMode"] = "low".into();
    body["tree"] = "worktree".into();
    let (status, said) = ask(&door, "/api/chat", &body, OWN).await;
    assert_eq!(status, 200, "{said}");
    pause(world, "s", &[]);
    door
}

fn said(world: &World) -> Vec<Value> {
    turns_of(world, "s", "turn.user")
}

async fn over(world: &World, turns: usize) {
    until("the turn", || {
        turns_of(world, "s", "turn.completed").len() == turns
    })
    .await;
}

#[tokio::test]
async fn one_click_starts_one_turn_as_the_users_with_the_tab_as_it_is() {
    let world = world();
    let door = paused(&world).await;
    let before = meta(&world, "s");
    let request = click("s");
    // A double click, and the same row in a second window.
    let (one, two, three) = tokio::join!(
        ask(&door, PATH, &request, OWN),
        ask(&door, PATH, &request, OWN),
        ask(&door, PATH, &request, OWN)
    );
    let mut all = [one, two, three];
    all.sort_by_key(|(status, _)| *status);
    assert_eq!(all[0].0, 202, "{all:?}");
    assert!(all[0].1["turnId"].is_string(), "{all:?}");
    for (status, said) in &all[1..] {
        let code = said["code"].as_str().unwrap();
        assert_eq!(*status, 409, "{said}");
        assert!(["already-running", "not-paused"].contains(&code), "{said}");
    }
    over(&world, 2).await;
    let words = said(&world);
    assert_eq!(words.len(), 2, "one message more");
    assert!(words[1].get("author").is_none_or(|a| a == "user"));
    let text = words[1].to_string();
    assert!(text.contains("Go on with the open work"), "{text}");
    assert!(
        !text.contains("make check"),
        "the tab's words are not the user's"
    );

    let after = meta(&world, "s");
    assert_eq!(after["posture"], before["posture"]);
    assert_eq!(after["tree"], before["tree"]);
    assert!(after.get("attention").is_none_or(Value::is_null), "{after}");
    assert!(after["lastUserTurnAt"].is_string());

    // The model hears what was refused, and may ask for turns again.
    let log = world.project.parent().unwrap().join("log");
    let told: String = std::fs::read_dir(log)
        .unwrap()
        .map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap())
        .collect();
    assert!(told.contains("make check"), "{told}");
    let file = world.home.join(".marvin-rust/wakeups/p.json");
    let armed: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(armed["wakeups"][0]["depth"], 1, "{armed}");
}

#[tokio::test]
async fn nobody_but_the_user_can_press_it() {
    let world = world();
    let door = paused(&world).await;
    let wrong = KEY.replace('5', "6");
    let token = std::fs::read_to_string(world.home.join(".marvin-rust/supervisor/token"));
    let token = token.unwrap_or_else(|_| "t".into());
    for headers in [
        &[][..],
        &[(HEADER, wrong.as_str())],
        &[("x-marvin-supervisor-token", token.trim())],
    ] {
        let (status, said) = ask(&door, PATH, &click("s"), headers).await;
        assert_eq!(
            (status, &said["code"]),
            (403, &json!("user-only")),
            "{said}"
        );
    }
    let bare = door.client.post(door.at(PATH)).header(HEADER, KEY);
    let bare = bare.body(click("s").to_string()).send().await.unwrap();
    assert!(bare.status().is_client_error(), "without the client header");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(said(&world).len(), 1, "nothing was started");
    assert_eq!(meta(&world, "s")["attention"]["since"], SINCE);
}

/// Without a key nothing shows who asks.
#[tokio::test]
async fn an_engine_without_a_key_takes_it_from_nobody() {
    let world = world();
    let env = script(&world, &scripts());
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let door = start_as(&world, &env, None).await;
    let hello = door.post("/api/chat", &message(&world, "s", "hello")).await;
    hello.text().await.unwrap();
    pause(&world, "s", &[]);
    assert_eq!(ask(&door, PATH, &click("s"), OWN).await.0, 403);
}

#[tokio::test]
async fn a_tab_that_cannot_go_on_is_said_and_keeps_its_item() {
    let world = world();
    let door = paused(&world).await;
    let refused = async |body: &Value| {
        let (status, said) = ask(&door, PATH, body, OWN).await;
        assert!(said["error"].is_string(), "{said}");
        (
            status,
            said["code"].as_str().unwrap_or_default().to_string(),
        )
    };
    let mut older = click("s");
    older["since"] = "2026-12-31T08:00:00.000Z".into();
    assert_eq!(refused(&older).await, (409, "not-paused".into()));
    assert_eq!(refused(&click("nope")).await.0, 404);
    assert_eq!(refused(&json!({"projectId": "p"})).await.0, 400);
    let mut out = click("s");
    out["marvinSessionId"] = "../s".into();
    assert_eq!(refused(&out).await.0, 400);

    pause(&world, "s", &[("closedAt", SINCE.into())]);
    assert_eq!(refused(&click("s")).await, (409, "tab-closed".into()));
    pause(&world, "s", &[("closedAt", Value::Null)]);

    let tree = meta(&world, "s")["tree"]["path"].clone();
    let tree = std::path::PathBuf::from(tree.as_str().unwrap());
    let away = tree.with_extension("away");
    std::fs::rename(&tree, &away).unwrap();
    assert_eq!(refused(&click("s")).await, (409, "worktree-missing".into()));
    assert_eq!(meta(&world, "s")["attention"]["since"], SINCE);
    assert_eq!(said(&world).len(), 1, "nothing was started");
    std::fs::rename(&away, &tree).unwrap();
    assert_eq!(ask(&door, PATH, &click("s"), OWN).await.0, 202);
}

#[tokio::test]
async fn a_tab_that_runs_already_gets_no_second_turn() {
    let world = world();
    let door = paused(&world).await;
    let body = message(&world, "s", "take long");
    let running = door.client.post(door.at("/api/chat"));
    let running = running.header("x-marvin-client", "1").header(HEADER, KEY);
    let _stream = running.body(body.to_string()).send().await.unwrap();
    pause(&world, "s", &[]);
    let (status, told) = ask(&door, PATH, &click("s"), OWN).await;
    assert_eq!((status, &told["code"]), (409, &json!("already-running")));
    assert_eq!(said(&world).len(), 2, "{:?}", transcript(&world, "s"));
    door.cancel("s").await;
}
