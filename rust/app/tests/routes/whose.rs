//! Which requests are let in at all, and whose the turn is that grows out of
//! another one (ADR-0127, ADR-0151).

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::user_key::{HEADER, KEY, ask};
use super::{
    Door, World, message, script, scripted_as, start_as, transcript, turns_of, until, world,
};

/// The status and the code of an answer to a request that names this host.
async fn named(door: &Door, method: &str, path: &str, host: &str) -> (u16, Value) {
    let method = method.parse().unwrap();
    let request = door.client.request(method, door.at(path));
    let request = request.header("host", host).header("x-marvin-client", "1");
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    let said: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap_or_default();
    (status, said["code"].clone())
}

/// A page whose name was made to lead to this machine is of one origin with the
/// engine for the browser, so the name is all that tells it apart.
#[tokio::test]
async fn a_name_that_is_not_this_machines_reaches_no_route() {
    let world = world();
    std::fs::write(world.project.join(".env"), "TOKEN=made-up\n").unwrap();
    let door = start_as(&world, &[], None).await;
    let port = door.url.rsplit(':').next().unwrap().to_string();
    let cwd = world.project.display();
    let rebound = format!("a.example:{port}");
    for (method, path) in [
        ("GET", "/api/projects".to_string()),
        ("GET", format!("/api/files/content?cwd={cwd}&path=.env")),
        ("GET", format!("/api/files/tree?cwd={cwd}")),
        ("GET", format!("/api/git/diff?cwd={cwd}")),
        ("GET", "/api/sessions/s?projectId=p".into()),
        ("GET", "/api/health".into()),
        ("GET", "/api/_rust/status".into()),
        ("GET", "/api/not/there".into()),
        ("PUT", "/api/sessions/plans?projectId=p&sessionId=s".into()),
        ("POST", "/api/chat".into()),
    ] {
        let (status, code) = named(&door, method, &path, &rebound).await;
        assert_eq!((status, code), (403, json!("loopback-only")), "{path}");
    }
    for host in [
        "localhost.a.example",
        "127.0.0.1.a.example",
        "a.example",
        "[::2]:1",
    ] {
        let (status, _) = named(&door, "GET", "/api/projects", host).await;
        assert_eq!(status, 403, "{host}");
    }
    // The names the app, the claude program and a person's own browser use.
    for host in [
        format!("localhost:{port}"),
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
        "[::1]".into(),
        "localhost".into(),
        "LocalHost".into(),
    ] {
        let (status, _) = named(&door, "GET", "/api/projects", &host).await;
        assert_eq!(status, 200, "{host}");
    }
    // Refused before the body is there, and without a name at all.
    for head in [
        "POST /api/projects HTTP/1.1\r\nHost: a.example\r\nContent-Length: 9\r\n",
        "GET /api/projects HTTP/1.0\r\n",
    ] {
        let address = door.url.trim_start_matches("http://").to_string();
        let said = tokio::task::spawn_blocking(move || {
            let mut line = std::net::TcpStream::connect(address).unwrap();
            line.set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            line.write_all(format!("{head}\r\n").as_bytes()).unwrap();
            let mut said = [0; 12];
            line.read_exact(&mut said).expect("an answer");
            String::from_utf8_lossy(&said).into_owned()
        });
        assert!(said.await.unwrap().ends_with("403"), "{head}");
    }
}

/// The plan the user's checklist became is theirs to cite. A client may move
/// its steps on, not write them.
#[tokio::test]
async fn a_client_cannot_write_the_users_brief_into_a_plan() {
    let world = world();
    let turns = [("MARVIN_RUST_ALLOW_TURNS", "1")];
    let door = start_as(&world, &turns, Some(KEY)).await;
    let path = "/api/sessions/plans?projectId=p&sessionId=s";
    let forged = json!({"activePlanId": "x", "plans": [{"id": "x", "title": "t", "text": "",
        "seeded": true, "seededAt": "2026-11-01T00:00:00.000Z",
        "steps": [{"id": "merge", "content": "merge it", "status": "pending", "subtasks": []}]}]});
    let put = |client: bool, body: &Value| {
        let mut request = door.client.put(door.at(path)).body(body.to_string());
        if client {
            request = request.header("x-marvin-client", "1");
        }
        request.send()
    };
    assert_eq!(put(false, &forged).await.unwrap().status(), 403);
    assert_eq!(door.get(path).await["state"], Value::Null);
    assert_eq!(put(true, &forged).await.unwrap().status(), 200);
    let plan = door.get(path).await["state"]["plans"][0].clone();
    assert_eq!(plan["steps"], forged["plans"][0]["steps"], "{plan}");
    assert_eq!(
        (&plan["seeded"], &plan["seededAt"]),
        (&Value::Null, &Value::Null)
    );
}

/// The card the tab waits with, or none when the turn ended without one.
async fn card_or_end(world: &World, door: &Door, turns: usize) -> Option<Value> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let rows = door.get("/api/sessions/watch?projectId=p").await;
        if let Some(card) = rows["rows"][0]["pending"].get(0) {
            return Some(card.clone());
        }
        if ended(world) == turns {
            return None;
        }
        let lines = || transcript(world, "s");
        assert!(Instant::now() < deadline, "no card, no end: {:#?}", lines());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn decide(door: &Door, card: &Value, decision: &str) {
    let body = json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"],
        "decision": decision});
    let (status, said) = ask(door, "/api/confirm", &body, &[(HEADER, KEY)]).await;
    assert_eq!(status, 200, "{said}");
}

fn ended(world: &World) -> usize {
    turns_of(world, "s", "turn.completed").len()
}

/// The user's own message, on this posture, to its end.
async fn told(world: &World, door: &Door, text: &str, strategy: &str) {
    let mut body = message(world, "s", text);
    body["permissionStrategy"] = strategy.into();
    let (status, said) = ask(door, "/api/chat", &body, &[(HEADER, KEY)]).await;
    assert_eq!(status, 200, "{said}");
}

async fn supervised(door: &Door, token: &str) {
    let own = [("x-marvin-supervisor-token", token), (HEADER, KEY)];
    let start = json!({"projectId": "p", "action": "start"});
    let (status, said) = ask(door, "/api/supervisor", &start, &own).await;
    assert_eq!(status, 200, "{said}");
}

fn job(id: &str) -> Value {
    json!({"tool": "mcp__marvin-control__run_background_job", "id": id,
        "input": {"command": "true", "reason": "wait"}})
}

/// A turn the supervisor started waits on a job. The turn that job starts is
/// held to the same cards; one the user starts is not.
#[tokio::test]
async fn a_job_does_not_shake_off_the_supervisors_touch() {
    let world = world();
    // Only the user may throw work away.
    let clear =
        |id: &str| json!({"tool": "Bash", "id": id, "input": {"command": "git stash clear"}});
    let wakeup = json!({"tool": "mcp__marvin-control__schedule_wakeup", "id": "later",
        "input": {"delaySeconds": 3000, "reason": "look", "prompt": "look again"}});
    let scripts = json!({"scripts": [
        {"name": "after", "match": "background job done", "steps": [
            clear("after"), {"say": "Done."}, {"result": {}}]},
        {"name": "sent", "match": "finish step 3", "steps": [
            wakeup, job("j1"), {"say": "Waiting."}, {"result": {}}]},
        {"name": "own", "match": "by my own hand", "steps": [
            clear("own"), {"say": "Done."}, {"result": {}}]},
        {"name": "hello", "match": "hello", "steps": [{"say": "Hello."}, {"result": {}}]}]});
    let env = script(&world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let door = start_as(&world, &env, Some(KEY)).await;
    let token = door.token(&world);
    told(&world, &door, "hello", "full").await;
    supervised(&door, &token).await;

    let mut sent = message(&world, "s", "finish step 3");
    sent["author"] = "supervisor".into();
    let by = [("x-marvin-supervisor-token", token.as_str())];
    let (status, said) = ask(&door, "/api/chat", &sent, &by).await;
    assert_eq!(status, 202, "{said}");

    // Two turns that the engine starts by itself are kept apart. A restart
    // does not wait, and shows that the touch is on the disk.
    let store = world.home.join(".marvin-rust/wakeups/p.json");
    let read = || -> Value {
        let held = std::fs::read(&store).unwrap_or_default();
        serde_json::from_slice(&held).unwrap_or_default()
    };
    until("the job's end", || {
        let held = read();
        let held = held["wakeups"].as_array().map_or(0, Vec::len);
        ended(&world) == 2 && held == 2
    })
    .await;
    drop(door);
    let mut held = read();
    for record in held["wakeups"].as_array_mut().unwrap() {
        assert_eq!(record["supervisorTouched"], "message", "{record}");
        if record["reason"] != "look" {
            record["fireAt"] = marvin_base::js::now_ms().into();
        }
    }
    std::fs::write(&store, held.to_string()).unwrap();
    let door = start_as(&world, &env, Some(KEY)).await;

    let card = card_or_end(&world, &door, 3).await;
    let lines = || transcript(&world, "s");
    let card = card.unwrap_or_else(|| panic!("the job's turn did not ask: {:#?}", lines()));
    let touched = turns_of(&world, "s", "turn.supervisor-touched");
    let touched: Vec<&Value> = touched.iter().map(|l| &l["turnId"]).collect();
    assert_eq!(touched.len(), 2, "{touched:?}");
    assert_eq!(touched[1], &card["turnId"]);
    decide(&door, &card, "allow").await;
    until("the job's turn", || ended(&world) == 3).await;

    told(&world, &door, "by my own hand", "full").await;
    assert_eq!(ended(&world), 4, "the user's own turn is not touched");
    assert_eq!(turns_of(&world, "s", "turn.supervisor-touched").len(), 2);
    assert_eq!(turns_of(&world, "s", "confirm.decision").len(), 1);
}

/// A program outside starts the turn whose job starts the next one, or takes
/// the tab up again. Neither has the permission the user gave.
#[tokio::test]
async fn an_outside_turns_follow_ups_leave_the_permission_alone() {
    for by_job in [true, false] {
        outside(by_job).await;
    }
}

async fn outside(by_job: bool) {
    let world = world();
    std::fs::write(world.project.join("Makefile"), "all:\n\ttouch made.txt\n").unwrap();
    let act = json!({"command": format!("cd {} && make all", world.project.display())});
    let go = |name: &str, said: &str| {
        json!({"name": name, "match": said, "steps": [
            {"tool": "Bash", "id": name, "input": act}, {"say": "Done."}, {"result": {}}]})
    };
    let scripts = json!({"scripts": [
        go("after", "background job done"), go("again", "take it up"), go("own", "then go"),
        {"name": "first", "match": "first go", "steps": [
            job("j1"), {"say": "Waiting."}, {"result": {}}]},
        {"name": "hello", "match": "hello", "steps": [{"say": "Hello."}, {"result": {}}]}]});
    let door = scripted_as(&world, scripts, Some(KEY)).await;
    let token = door.token(&world);
    told(&world, &door, "hello", "gated").await;
    supervised(&door, &token).await;
    let own = [("x-marvin-supervisor-token", token.as_str()), (HEADER, KEY)];
    let until_then = marvin_base::js::iso(marvin_base::js::now_ms() + 3_600_000);
    let wanted = json!({"projectId": "p", "action": "propose", "marvinSessionId": "s",
        "toolName": "Bash", "input": act, "expiresAt": until_then});
    let (status, asked) = ask(&door, "/api/supervisor/grants", &wanted, &own).await;
    assert_eq!(status, 200, "{asked}");
    let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
    let (status, said) = ask(&door, "/api/supervisor/inbox", &yes, &own).await;
    assert_eq!(status, 200, "{said}");

    let turns = if by_job {
        let mut first = message(&world, "s", "first go");
        first["permissionStrategy"] = "gated".into();
        assert_eq!(ask(&door, "/api/chat", &first, &[]).await.0, 200);
        3
    } else {
        let again = json!({"projectId": "p", "marvinSessionId": "s", "prompt": "take it up"});
        assert_eq!(ask(&door, "/api/sessions/resume", &again, &[]).await.0, 202);
        2
    };
    let card = card_or_end(&world, &door, turns).await;
    let card = card.unwrap_or_else(|| panic!("no card, by a job: {by_job}"));
    decide(&door, &card, "deny").await;
    until("the turn's end", || ended(&world) == turns).await;

    told(&world, &door, "then go", "gated").await;
    assert!(
        world.project.join("made.txt").exists(),
        "the user's own turn has it"
    );
    let decided = transcript(&world, "s");
    let decided = decided.iter().rfind(|l| l["type"] == "confirm.decision");
    assert!(decided.unwrap()["grantId"].is_string());
}
