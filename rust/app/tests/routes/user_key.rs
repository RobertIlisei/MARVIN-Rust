//! Who a request is from: the app hands the engine a key at its start, and
//! only a request with that key is the user's (ADR-0151).

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Door, World, command, free_port, message, next_card, script, start_as, world};

pub const KEY: &str = "5e1f0c7a9b3d4826a1c0e2f4968b7d3051627384a9bacbdcedfe0f1a2b3c4d5e";
pub const HEADER: &str = "x-marvin-user-key";

pub async fn ask(door: &Door, path: &str, body: &Value, headers: &[(&str, &str)]) -> (u16, Value) {
    let mut request = door
        .client
        .post(door.at(path))
        .header("x-marvin-client", "1")
        .body(body.to_string());
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    let text = answer.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(text.into()))
}

async fn asking(world: &World, key: Option<&str>) -> Door {
    let question = |id: &str| {
        json!({"tool": "AskUserQuestion", "id": id, "input": {"questions": [
            {"question": "Which?", "header": "Pick", "multiSelect": false,
             "options": [{"label": "A", "description": "a"}, {"label": "B", "description": "b"}]}]}})
    };
    let scripts = json!({"scripts": [{"name": "ask", "match": "ask me", "steps": [
        question("q0"), question("q1"), question("q2"), question("q3"),
        {"say": "Done."}, {"result": {}}]}]});
    let env = script(world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    start_as(world, &env, key).await
}

/// Answers the turn's four questions, each with its headers, and says who the
/// transcript names.
async fn answered_by(world: &World, door: &Door, headers: [&[(&str, &str)]; 4]) -> Vec<Value> {
    let mut stream = door.post("/api/chat", &message(world, "s", "ask me")).await;
    let mut seen = String::new();
    for (nth, headers) in headers.into_iter().enumerate() {
        let card = next_card(&mut stream, &mut seen, nth).await;
        let (path, body) = if nth % 2 == 0 {
            let body = json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"],
                "decision": "allow", "updatedInput": {"answers": {"Which?": "A"}}});
            ("/api/confirm", body)
        } else {
            let body = json!({"marvinSessionId": "s", "toolUseId": card["toolUseId"],
                "answers": {"Which?": "B"}});
            ("/api/confirm/answer", body)
        };
        let (status, said) = ask(door, path, &body, headers).await;
        assert_eq!(status, 200, "{said}");
    }
    stream.text().await.unwrap();
    super::transcript(world, "s")
        .iter()
        .filter(|l| l["type"] == "confirm.decision")
        .map(|l| l["answeredBy"].clone())
        .collect()
}

#[tokio::test]
async fn an_answer_without_the_key_is_not_the_users() {
    let world = world();
    let door = asking(&world, Some(KEY)).await;
    let wrong = KEY.replace('5', "6");
    let given = [
        &[(HEADER, KEY)][..],
        &[(HEADER, KEY)],
        &[],
        &[(HEADER, wrong.as_str())],
    ];
    let by = answered_by(&world, &door, given).await;
    assert_eq!(by, ["user", "user", "external", "external"]);
}

#[tokio::test]
async fn an_engine_without_a_key_records_what_it_always_did() {
    let world = world();
    let door = asking(&world, None).await;
    let given = [&[][..], &[], &[(HEADER, KEY)], &[(HEADER, "")]];
    let by = answered_by(&world, &door, given).await;
    assert_eq!(by, ["user", "user", "user", "user"]);
}

/// All that the stand-in program was told, as one text.
fn told(world: &World) -> String {
    let log = world.project.parent().unwrap().join("log");
    let files = std::fs::read_dir(log).unwrap();
    let texts = files.map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap());
    let all = texts.collect::<String>();
    let lines = all.lines().filter(|l| l.contains(r#""ev":"in""#));
    lines.collect::<Vec<_>>().join("\n")
}

/// A merge, a way out of the tab's tree, a discard and a boundary path are the
/// user's to allow (ADR-0127 §4). Everybody may say no, and an ordinary card
/// stays open to a program with only the client header.
#[tokio::test]
async fn a_card_only_the_user_may_allow_is_not_allowed_from_outside() {
    let reserved = json!([
        {"tool": "Bash", "input": {"command": "git push origin main"}},
        {"tool": "Bash", "input": {"command": "git checkout -b other"}},
        {"tool": "Bash", "input": {"command": "git restore readme.md"}},
        {"tool": "Bash", "input": {"command": "echo x > .github/workflows/a.yml"}},
        {"tool": "mcp__marvin-control__worktree_remove", "input": {"slug": "impl", "force": true}},
        {"tool": "mcp__marvin-memory__remember", "input": {"name": "a", "hook": "b"},
            "mcp_server": {"name": "marvin-memory", "source": "user"}},
        {"tool": "mcp__playwright__browser_click", "input": {"element": "Buy"},
            "mcp_server": {"name": "playwright", "source": "project"}},
    ]);
    let reserved = reserved.as_array().unwrap();
    let ordinary = json!({"tool": "Write", "id": "w",
        "input": {"file_path": "$CWD/notes.txt", "content": "x"}});
    let mut steps = vec![ordinary];
    for (n, step) in reserved.iter().enumerate() {
        let mut step = step.clone();
        step["id"] = format!("r{n}").into();
        steps.push(step);
    }
    steps.extend([json!({"say": "Done."}), json!({"result": {}})]);
    let scripts = json!({"scripts": [{"name": "act", "match": "act", "steps": steps}]});
    for key in [Some(KEY), None] {
        let world = world();
        let env = script(&world, &scripts);
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let door = start_as(&world, &env, key).await;
        let mut body = message(&world, "s", "act");
        body["permissionStrategy"] = "gated".into();
        let mut stream = door.post("/api/chat", &body).await;
        let mut seen = String::new();

        let card = next_card(&mut stream, &mut seen, 0).await;
        let of = |card: &Value, decision: &str| json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"], "decision": decision});
        if key.is_some() {
            // Not through an ordinary card either.
            let mut other = of(&card, "allow");
            other["updatedInput"] = json!({"file_path": "x/.env", "content": "x"});
            let (status, said) = ask(&door, "/api/confirm", &other, &[]).await;
            assert_eq!((status, &said["code"]), (403, &json!("user-only")));
        }
        let mut same = of(&card, "allow");
        same["updatedInput"] = card["input"].clone();
        let (status, said) = ask(&door, "/api/confirm", &same, &[]).await;
        assert_eq!(status, 200, "{said}");

        for (nth, step) in reserved.iter().enumerate() {
            let card = next_card(&mut stream, &mut seen, nth + 1).await;
            if key.is_some() {
                let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
                assert_eq!(
                    (status, &said["code"]),
                    (403, &json!("user-only")),
                    "{step}"
                );
            }
            // The card is still there, and a no is open to all.
            let mut no = of(&card, "deny");
            if nth == 0 {
                no["message"] = "not today".into();
            }
            let (status, said) = ask(&door, "/api/confirm", &no, &[]).await;
            assert_eq!(status, 200, "{step} {said}");
        }
        stream.text().await.unwrap();
        let told = told(&world);
        assert!(told.contains("not today"), "{told}");
        // Who said no, as the model reads it.
        assert_eq!(told.contains("user denied"), key.is_none());
        let outside = told.matches("another program, not").count();
        assert_eq!(outside, if key.is_some() { reserved.len() } else { 0 });
    }
}

/// The first message of a tab, one into its running turn, and the plan a
/// checklist becomes, each with whose words it is.
#[tokio::test]
async fn a_message_from_outside_is_not_the_users_words() {
    const BRIEF: &str = "Do this.\n\n## Steps\n1. the first thing\n2. the second thing";
    let (own, outside) = (&[(HEADER, KEY)][..], &[][..]);
    for (key, first, second, by) in [
        (Some(KEY), outside, own, [json!("external"), Value::Null]),
        (Some(KEY), own, outside, [Value::Null, json!("external")]),
        (None, outside, outside, [Value::Null, Value::Null]),
    ] {
        let world = world();
        let door = start_as(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")], key).await;
        let send = |text: &str, headers: &[(&str, &str)]| {
            let mut request = door.client.post(door.at("/api/chat"));
            request = request.header("x-marvin-client", "1");
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            request.body(message(&world, "s", text).to_string()).send()
        };
        let stream = send(BRIEF, first).await.unwrap();
        assert_eq!(stream.status(), 200);
        let watch = door.at("/api/sessions/watch?projectId=p");
        let deadline = Instant::now() + Duration::from_secs(30);
        let plan = loop {
            let rows = door.client.get(&watch).header("x-marvin-client", "1");
            let rows: Value = rows.send().await.unwrap().json().await.unwrap();
            let plan = &rows["rows"][0]["plan"];
            if plan.is_object() {
                break plan.clone();
            }
            assert!(Instant::now() < deadline, "no plan: {rows}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(plan["seeded"], true, "{plan}");
        assert_eq!(plan["seededBy"], by[0], "{plan}");

        assert_eq!(send("and this", second).await.unwrap().status(), 202);
        let said = super::transcript(&world, "s");
        let said = said.iter().filter(|l| l["type"] == "turn.user");
        let authors: Vec<Value> = said.map(|l| l["author"].clone()).collect();
        assert_eq!(authors, by);
        door.cancel("s").await;
    }
}

/// An answer that is not the user's reaches the model with its origin.
#[tokio::test]
async fn an_answer_from_outside_says_so_to_the_model() {
    for (key, marked) in [(Some(KEY), 2), (None, 0)] {
        let world = world();
        let door = asking(&world, key).await;
        let own = &[(HEADER, KEY)][..];
        answered_by(&world, &door, [own, own, &[], &[]]).await;
        let told = told(&world);
        assert_eq!(
            told.matches("answered by another program, not by the user")
                .count(),
            marked
        );
    }
}

/// A mandate begins and ends at the user's own hand, over the real routes. An
/// engine without a key has none at all.
#[tokio::test]
async fn a_mandate_is_given_over_the_routes_by_the_user_only() {
    let token_header = "x-marvin-supervisor-token";
    for key in [Some(KEY), None] {
        let world = world();
        let door = start_as(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")], key).await;
        let token_file = world.home.join(".marvin-rust/supervisor/token");
        let token = std::fs::read_to_string(token_file).unwrap();
        let token = (token_header, token.trim());
        let until = marvin_base::js::iso(marvin_base::js::now_ms() + 3_600_000);
        let wanted = json!({"projectId": "p", "action": "propose", "category": "model",
            "mode": "shadow", "tabs": "watched", "perDay": 5, "expiresAt": until});
        let route = "/api/supervisor/mandates";
        let (status, said) = ask(&door, route, &wanted, &[token]).await;
        assert_eq!((status, &said["code"]), (403, &json!("user-only")));
        let own = [token, (HEADER, KEY)];
        let (status, asked) = ask(&door, route, &wanted, &own).await;
        assert_eq!(status, if key.is_some() { 200 } else { 403 }, "{asked}");
        if key.is_some() {
            let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
            let inbox = "/api/supervisor/inbox";
            assert_eq!(ask(&door, inbox, &yes, &[token]).await.0, 403);
            let (status, said) = ask(&door, inbox, &yes, &own).await;
            assert_eq!(status, 200, "{said}");
        }
        let view = async || -> Value {
            let get = door
                .client
                .get(door.at("/api/supervisor/mandates?projectId=p"));
            let get = get.header("x-marvin-client", "1").header(token.0, token.1);
            get.send().await.unwrap().json().await.unwrap()
        };
        let seen = view().await;
        assert_eq!(seen["categories"].as_array().unwrap().len(), 8, "{seen}");
        let given = seen["mandates"].as_array().unwrap().clone();
        assert_eq!(given.len(), usize::from(key.is_some()), "{seen}");
        for one in given {
            assert_eq!(one["state"], "active", "{one}");
            let back = json!({"projectId": "p", "action": "withdraw", "id": one["id"]});
            assert_eq!(ask(&door, route, &back, &[token]).await.0, 200);
            assert_eq!(view().await["mandates"][0]["state"], "withdrawn");
        }
    }
}

/// The user allows one act of a tab ahead. Another program that has the tab
/// ask for it gets the user's card and no more.
#[tokio::test]
async fn a_one_time_permission_is_not_for_a_program_from_outside() {
    let world = world();
    std::fs::write(world.project.join("Makefile"), "all:\n\ttouch made.txt\n").unwrap();
    let act = json!({"command": format!("cd {} && make all", world.project.display())});
    let one = |name: &str| {
        json!({"name": name, "match": name, "steps": [
            {"tool": "Bash", "id": name, "input": act}, {"say": "Done."}, {"result": {}}]})
    };
    let hello = json!({"name": "hello", "match": "hello", "steps": [
        {"say": "Hello."}, {"result": {}}]});
    let env = script(
        &world,
        &json!({"scripts": [one("first go"), one("then go"), hello]}),
    );
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let door = start_as(&world, &env, Some(KEY)).await;
    let token = door.token(&world);
    let token = ("x-marvin-supervisor-token", token.as_str());
    let own = [token, (HEADER, KEY)];
    door.post("/api/chat", &message(&world, "s", "hello"))
        .await
        .text()
        .await
        .unwrap();
    let start = json!({"projectId": "p", "action": "start"});
    let (status, said) = ask(&door, "/api/supervisor", &start, &own).await;
    assert_eq!(status, 200, "{said}");

    let route = "/api/supervisor/grants";
    let until = marvin_base::js::iso(marvin_base::js::now_ms() + 3_600_000);
    let wanted = json!({"projectId": "p", "action": "propose", "marvinSessionId": "s",
        "toolName": "Bash", "input": act, "expiresAt": until});
    assert_eq!(ask(&door, route, &wanted, &[token]).await.0, 403);
    let (status, asked) = ask(&door, route, &wanted, &own).await;
    assert_eq!(status, 200, "{asked}");
    let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
    let inbox = "/api/supervisor/inbox";
    assert_eq!(ask(&door, inbox, &yes, &[token]).await.0, 403);
    assert_eq!(ask(&door, inbox, &yes, &own).await.0, 200);

    let made = world.project.join("made.txt");
    let say = |text: &str, headers: &[(&str, &str)]| {
        let mut body = message(&world, "s", text);
        body["permissionStrategy"] = "gated".into();
        let mut request = door.client.post(door.at("/api/chat"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.header("x-marvin-client", "1");
        request.body(body.to_string()).send()
    };
    let mut stream = say("first go", &[]).await.unwrap();
    let card = next_card(&mut stream, &mut String::new(), 0).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let no = json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"],
        "decision": "deny"});
    let (status, said) = ask(&door, "/api/confirm", &no, &[]).await;
    assert_eq!(status, 200, "still a card: {said}");
    stream.text().await.unwrap();
    assert!(!made.exists());

    say("then go", &[(HEADER, KEY)])
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(made.exists(), "the user's own turn has it");
    let decided = super::transcript(&world, "s");
    let decided = decided.iter().rfind(|l| l["type"] == "confirm.decision");
    assert!(decided.unwrap()["grantId"].is_string());
}

/// The user lets another program allow one kind of reserved card: under the
/// same rule as a mandate, so many a day, and never as the user.
#[tokio::test]
async fn another_program_answers_under_the_users_switch_only() {
    let world = world();
    let sql = |n: usize, text: &str| {
        json!({"tool": "Write", "id": format!("m{n}"), "input": {"content": text,
            "file_path": format!("$CWD/db/migrations/000{n}_x.sql")}})
    };
    let note = |n: usize| {
        json!({"tool": "Write", "id": format!("n{n}"), "input": {"content": "made up\n",
            "file_path": format!("$CWD/note{n}.txt")}})
    };
    let adds = "CREATE TABLE b (id int);\n";
    let steps = json!([
        {"tool": "Agent", "id": "a1", "input": {"subagent_type": "advisor",
            "description": "advisor: tables", "prompt": "Some scripts.",
            "run_in_background": false}},
        sql(0, adds), sql(1, adds), sql(2, "DROP TABLE a;\n"), sql(3, adds), sql(4, adds),
        note(5), note(6),
        {"say": "Done."}, {"result": {}}]);
    let scripts = json!({"scripts": [{"name": "act", "match": "act", "steps": steps}]});
    let env = script(&world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let door = start_as(&world, &env, Some(KEY)).await;
    let token = door.token(&world);
    let token = ("x-marvin-supervisor-token", token.as_str());
    let own = [token, (HEADER, KEY)];
    let (mandates, inbox) = ("/api/supervisor/mandates", "/api/supervisor/inbox");
    let until = marvin_base::js::iso(marvin_base::js::now_ms() + 3_600_000);
    let wanted = |more: Value| {
        let mut body = json!({"projectId": "p", "action": "propose", "category": "migrations",
            "mode": "on", "perDay": 2, "expiresAt": until, "program": "my script"});
        let more = more.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(more);
        body
    };
    for bad in [
        json!({"category": "plans"}),
        json!({"mode": "shadow"}),
        json!({"program": ""}),
        json!({"tabs": "opened"}),
    ] {
        let (status, said) = ask(&door, mandates, &wanted(bad), &own).await;
        assert_eq!(status, 400, "{said}");
    }

    let mut body = message(&world, "s", "act");
    body["permissionStrategy"] = "gated".into();
    let mut stream = door.post("/api/chat", &body).await;
    let mut seen = String::new();
    let of = |card: &Value, decision: &str| json!({"turnId": card["turnId"], "toolUseId": card["toolUseId"], "decision": decision});
    let made = |n: usize| world.project.join(format!("db/migrations/000{n}_x.sql"));

    let card = next_card(&mut stream, &mut seen, 0).await;
    let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
    assert_eq!(status, 403, "no switch yet: {said}");
    let (status, _) = ask(&door, mandates, &wanted(json!({})), &[token]).await;
    assert_eq!(status, 403, "not for the program to ask");
    let (_, asked) = ask(&door, mandates, &wanted(json!({})), &own).await;
    let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
    assert_eq!(ask(&door, inbox, &yes, &[token]).await.0, 403);
    let (status, _) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
    assert_eq!(status, 403, "a card nobody clicked");
    let (status, said) = ask(&door, inbox, &yes, &own).await;
    assert_eq!(status, 200, "{said}");

    // The card as it stands, and no other act through it.
    let mut other = of(&card, "allow");
    other["updatedInput"] = json!({"file_path": made(0), "content": "DROP TABLE a;\n"});
    assert_eq!(ask(&door, "/api/confirm", &other, &[]).await.0, 403);
    let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
    assert_eq!(status, 200, "{said}");
    let card = next_card(&mut stream, &mut seen, 1).await;
    assert!(made(0).exists());

    // With the switch on, what else is the user's stays the user's.
    let grant = json!({"projectId": "p", "action": "propose", "marvinSessionId": "s",
        "toolName": "Write", "input": card["input"], "expiresAt": until});
    let grants = "/api/supervisor/grants";
    assert_eq!(ask(&door, grants, &grant, &[token]).await.0, 403);
    let commands = "/api/supervisor/commands";
    let command = json!({"projectId": "p", "action": "propose", "name": "day", "command": "date",
        "limitSeconds": 5, "startedBy": ["supervisor"], "perDay": 1});
    assert_eq!(ask(&door, commands, &command, &[token]).await.0, 403);
    for (route, body) in [
        (
            "/api/supervisor/machine",
            json!({"limits": {"maxSwapGb": 500}}),
        ),
        (
            "/api/supervisor/reminders",
            json!({"reminders": {"afterMinutes": 90}}),
        ),
        (
            "/api/supervisor/web",
            json!({"projectId": "p", "sources": {"domains": ["docs.example.com"]}}),
        ),
        (
            "/api/supervisor/report",
            json!({"projectId": "p", "at": {"at": "18:00"}}),
        ),
    ] {
        assert_eq!(ask(&door, route, &body, &[token]).await.0, 403);
        let (status, said) = ask(&door, route, &body, &own).await;
        assert_eq!(status, 200, "{said}");
    }
    for (route, body) in [
        (grants, &grant),
        (mandates, &wanted(json!({"perDay": 9}))),
        (commands, &command),
    ] {
        let (status, asked) = ask(&door, route, body, &own).await;
        assert_eq!(status, 200, "{asked}");
        let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
        assert_eq!(ask(&door, inbox, &yes, &[token]).await.0, 403);
    }
    // The second of the day, and then none.
    let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
    assert_eq!(status, 200, "{said}");
    for n in [2, 3, 4] {
        let card = next_card(&mut stream, &mut seen, n).await;
        if n == 4 {
            let get = door
                .client
                .get(door.at("/api/supervisor/mandates?projectId=p"));
            let get = get.header("x-marvin-client", "1").header(token.0, token.1);
            let view: Value = get.send().await.unwrap().json().await.unwrap();
            let one = &view["mandates"][0];
            assert_eq!(
                (&one["program"], &one["state"]),
                (&json!("my script"), &json!("active"))
            );
            let back = json!({"projectId": "p", "action": "withdraw", "id": one["id"]});
            assert_eq!(ask(&door, mandates, &back, &[token]).await.0, 200);
        }
        let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
        assert_eq!((status, &said["code"]), (403, &json!("user-only")), "{n}");
        let why = ["", "", "DB migration", "a day", "no switch"][n];
        assert!(
            said["error"].as_str().unwrap().contains(why),
            "{why}: {said}"
        );
        assert_eq!(
            ask(&door, "/api/confirm", &of(&card, "deny"), &[]).await.0,
            200
        );
    }
    // An ordinary card needs no switch. With one, its answer is listed, and
    // after the day's number all is as without one.
    let mut ordinary = wanted(json!({"category": "confirms", "perDay": 1}));
    ordinary["rules"] = json!(["gated"]);
    let (_, asked) = ask(&door, mandates, &ordinary, &own).await;
    let yes = json!({"projectId": "p", "id": asked["itemId"], "actionId": "approve"});
    assert_eq!(ask(&door, inbox, &yes, &own).await.0, 200);
    for n in [5, 6] {
        let card = next_card(&mut stream, &mut seen, n).await;
        let (status, said) = ask(&door, "/api/confirm", &of(&card, "allow"), &[]).await;
        assert_eq!(status, 200, "{said}");
    }
    stream.text().await.unwrap();
    assert!(made(1).exists() && ![2, 3, 4].iter().any(|n| made(*n).exists()));

    let told = super::transcript(&world, "s");
    let answers: Vec<&Value> = told
        .iter()
        .filter(|l| l["type"] == "confirm.decision")
        .collect();
    assert_eq!(answers.len(), 7);
    for (n, a) in answers.iter().enumerate() {
        assert_eq!(a["answeredBy"], "external", "{a}");
        assert_eq!(a["mandateId"].is_string(), n < 2 || n == 5, "{a}");
    }
    let get = door
        .client
        .get(door.at("/api/supervisor/decided?projectId=p"));
    let get = get.header("x-marvin-client", "1").header(token.0, token.1);
    let list: Value = get.send().await.unwrap().json().await.unwrap();
    let rows = list["decided"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{list}");
    assert!(
        rows.iter()
            .all(|r| r["by"] == "external" && r["outcome"] == "done")
    );
}

/// What a tab's code can read or ask for without reading a process's memory.
#[tokio::test]
async fn the_key_is_nowhere_a_tab_can_look() {
    let world = world();
    let door = asking(&world, Some(KEY)).await;
    let mut stream = door
        .post("/api/chat", &message(&world, "s", "ask me"))
        .await;
    next_card(&mut stream, &mut String::new(), 0).await;
    let (status, _) = ask(&door, "/api/not/here", &json!({}), &[(HEADER, KEY)]).await;
    assert_eq!(status, 404);

    let output = |program: &str, args: &[&str]| {
        let out = Command::new(program).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // Arguments and environment of the engine and of the program it runs.
    let all = output("/bin/ps", &["-Eww", "-ax", "-o", "pid=,command="]);
    let home = world.home.display().to_string();
    let ours: Vec<&str> = all.lines().filter(|l| l.contains(&home)).collect();
    assert!(ours.len() >= 2, "the engine and its program: {ours:?}");
    assert!(!ours.iter().any(|l| l.contains(KEY)));
    // The pipe is gone, so nothing the engine starts can inherit it.
    let pid = door.child.id().to_string();
    let input = output("/usr/sbin/lsof", &["-a", "-p", &pid, "-d", "0", "-Fn"]);
    assert!(input.contains("n/dev/null"), "{input}");

    for path in ["/api/_rust/status", "/api/health", "/api/not/ported"] {
        let answer = door.client.get(door.at(path)).header(HEADER, KEY);
        let answer = answer.send().await.unwrap();
        assert!(!format!("{:?}", answer.headers()).contains(KEY), "{path}");
        assert!(!answer.text().await.unwrap().contains(KEY), "{path}");
    }
    // The data folder, the project, and what the engine and its program wrote.
    let root = world.home.parent().unwrap().display().to_string();
    assert_eq!(output("/usr/bin/grep", &["-rl", KEY, &root]), "");
    let found = output("/usr/bin/grep", &["-rl", "turn.started", &root]);
    assert!(found.contains("s.jsonl"), "the search reads the folder");
}

/// What the engine says when it is told to expect a key and gets none.
#[test]
fn it_does_not_start_as_if_no_key_was_meant() {
    let half = &KEY[..32];
    for given in ["", "\n", half, &format!("{KEY}x\n"), &format!("{half}\n")] {
        let world = world();
        let mut child = command(&world, free_port(), &[])
            .arg("--user-key-stdin")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(given.as_bytes()).unwrap();
        drop(pipe);
        let deadline = Instant::now() + Duration::from_secs(30);
        let ended = loop {
            if let Some(ended) = child.try_wait().unwrap() {
                break ended;
            }
            if Instant::now() > deadline {
                child.kill().unwrap();
                panic!("it started: {given:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(!ended.success(), "{given:?}");
        let mut said = String::new();
        child.stderr.unwrap().read_to_string(&mut said).unwrap();
        assert!(said.contains("key"), "{said}");
        assert!(!said.contains(half), "{said}");
    }
}

/// Raising a cap, autonomy and a card's approval are the user's, once a key
/// says who that is. Lowering and stopping stay open to the token.
#[tokio::test]
async fn with_a_key_only_the_user_widens_the_supervisor() {
    let world = world();
    let env = [("MARVIN_RUST_ALLOW_TURNS", "1")];
    let door = start_as(&world, &env, Some(KEY)).await;
    let token = door.token(&world);
    let external = [("x-marvin-supervisor-token", token.as_str())];
    let user = [external[0], (HEADER, KEY)];
    let supervisor = |body: Value, by: &'static str| {
        let (door, external, user) = (&door, &external, &user);
        async move {
            let mut body = body;
            body["projectId"] = "p".into();
            let path = body.as_object_mut().unwrap().remove("path");
            let path = path.map_or("/api/supervisor".into(), |p| {
                p.as_str().unwrap().to_string()
            });
            let headers = if by == "user" { &user[..] } else { external };
            ask(door, &path, &body, headers).await
        }
    };
    let queue = |cap: u64| json!({"path": "/api/supervisor/queue", "action": "cap", "cap": cap});
    let cap = |usd: u64| json!({"action": "cap", "capUsd": usd});
    let autonomy = |v: &str| json!({"action": "autonomy", "category": "questions", "value": v});

    let refused = supervisor(json!({"action": "start", "capUsd": 21}), "external").await;
    assert_eq!(refused.0, 403, "{refused:?}");
    assert_eq!(refused.1["code"], "user-only", "{refused:?}");
    for (body, by, status) in [
        (json!({"action": "start"}), "external", 403),
        (json!({"action": "start"}), "user", 200),
        (json!({"action": "charter", "text": "x"}), "external", 403),
        (cap(5), "external", 200),
        (cap(6), "external", 403),
        (cap(6), "user", 200),
        (autonomy("autonomous"), "external", 403),
        (autonomy("autonomous"), "user", 200),
        (autonomy("shadow"), "external", 200),
        (queue(1), "external", 200),
        (queue(2), "external", 403),
        (queue(2), "user", 200),
        (json!({"action": "pause"}), "external", 200),
        (json!({"action": "resume"}), "external", 403),
        (json!({"action": "stop"}), "external", 200),
    ] {
        let said = format!("{body} by {by}");
        let (got, answer) = supervisor(body, by).await;
        assert_eq!(got, status, "{said}: {answer}");
    }
}

/// Status and answer of a message with these fields; null leaves one out. The
/// stream of a started turn is left alone.
async fn say(
    world: &World,
    door: &Door,
    text: &str,
    fields: &Value,
    headers: &[(&str, &str)],
) -> (u16, Value) {
    let mut body = message(world, "s", text);
    for (field, value) in fields.as_object().unwrap() {
        body[field] = value.clone();
    }
    body.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    let mut request = door.client.post(door.at("/api/chat"));
    request = request.header("x-marvin-client", "1");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = request.body(body.to_string()).send().await.unwrap();
    match answer.status().as_u16() {
        200 => (200, Value::Null),
        status => (status, answer.json().await.unwrap()),
    }
}

fn posture(world: &World) -> Value {
    let file = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let meta: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    meta["posture"].clone()
}

fn waiting(world: &World) -> String {
    let file = world.home.join(".marvin-rust/sessions/p/s.pending.json");
    std::fs::read_to_string(file).unwrap_or_default()
}

/// A message that starts a turn sets the tab's posture, so a wider one needs
/// the user's own hand (ADR-0108).
#[tokio::test]
async fn only_the_user_widens_a_posture_with_a_message() {
    let own = &[(HEADER, KEY)][..];
    let narrow = json!({"permissionStrategy": "gated", "thinkingMode": "low", "mode": "agent",
                        "model": "claude-sonnet-5-6"});
    let silent = json!({"model": null});
    let turns = [("MARVIN_RUST_ALLOW_TURNS", "1")];

    let world = world();
    let door = start_as(&world, &turns, Some(KEY)).await;
    assert_eq!(say(&world, &door, "first", &narrow, &[]).await.0, 200);
    door.cancel("s").await;
    let before = posture(&world);
    for wider in [
        json!({"permissionStrategy": "auto"}),
        json!({"thinkingMode": "high"}),
        json!({"model": "claude-opus-5-6"}),
        json!({"advisorModel": "claude-haiku-5-5"}),
        json!({"advisorThinkingMode": "medium"}),
        json!({"playwrightEnabled": true}),
    ] {
        let mut fields = narrow.clone();
        for (field, value) in wider.as_object().unwrap() {
            fields[field] = value.clone();
        }
        let (status, said) = say(&world, &door, "wider", &fields, &[]).await;
        assert_eq!(
            (status, &said["code"]),
            (403, &json!("posture-widening")),
            "{wider} {said}"
        );
    }
    // Plan runs on the advisor's model.
    let mut plan = narrow.clone();
    plan["mode"] = "plan".into();
    plan["advisorModel"] = "claude-opus-5-6".into();
    let (status, said) = say(&world, &door, "wider", &plan, &[]).await;
    let why = said["error"].as_str().unwrap_or_default();
    let named = why.contains(" model claude-sonnet-5-6 → claude-opus-5-6");
    assert!(status == 403 && named, "{said}");
    assert_eq!(posture(&world), before);
    assert_eq!(super::turns_of(&world, "s", "turn.user").len(), 1);
    assert_eq!(waiting(&world), "");

    // Equal, narrower, and nothing said about it.
    assert_eq!(say(&world, &door, "equal", &narrow, &[]).await.0, 200);
    door.cancel("s").await;
    let mut narrower = narrow.clone();
    narrower["mode"] = "ask".into();
    // A style, not a freedom.
    narrower["personality"] = "neutral".into();
    assert_eq!(say(&world, &door, "narrower", &narrower, &[]).await.0, 200);
    door.cancel("s").await;
    let before = posture(&world);
    assert_eq!(before["mode"], "ask");
    for headers in [&[][..], own] {
        assert_eq!(say(&world, &door, "plain", &silent, headers).await.0, 200);
        door.cancel("s").await;
        assert_eq!(posture(&world), before);
    }

    // The user's own hand.
    let mut wide = narrow.clone();
    wide["permissionStrategy"] = "full".into();
    assert_eq!(say(&world, &door, "wide", &wide, own).await.0, 200);
    door.cancel("s").await;
    assert_eq!(posture(&world)["permissionStrategy"], "full");

    // A tab in Plan runs on the advisor's model and stays there.
    assert_eq!(say(&world, &door, "plan", &plan, own).await.0, 200);
    door.cancel("s").await;
    assert_eq!(posture(&world)["model"], "claude-opus-5-6");
    for same in [&plan, &silent] {
        let (status, said) = say(&world, &door, "still plan", same, &[]).await;
        assert_eq!(status, 200, "{said}");
        door.cancel("s").await;
        assert_eq!(posture(&world)["model"], "claude-opus-5-6");
    }

    // A running turn that takes a message keeps its own. Last, because the
    // engine gives a message that a stopped turn has not read its own turn.
    assert_eq!(say(&world, &door, "again", &narrow, own).await.0, 200);
    let (status, said) = say(&world, &door, "and this", &wide, &[]).await;
    assert_eq!((status, &said["injected"]), (202, &json!(true)), "{said}");
    door.cancel("s").await;
    assert_eq!(posture(&world)["permissionStrategy"], "gated");
}

const PLANNER: &str = "claude-opus-5-6";
const OWN: &str = "claude-sonnet-5-6";

fn models_of(world: &World) -> [Value; 2] {
    let posture = posture(world);
    ["model", "executorModel"].map(|key| posture[key].clone())
}

/// The record of a tab in Plan as an engine left it that did not keep the
/// tab's own model. The engine writes a stopped turn's end after the stop is
/// answered, so that is waited for.
async fn forget_the_own_model(world: &World, planner: &str) {
    let file = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    let read = || -> Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
    let started = super::turns_of(world, "s", "turn.started");
    let last = &started.last().unwrap()["turnId"];
    super::until("the turn's end", || read()["lastTurn"]["turnId"] == *last).await;
    let mut meta = read();
    let posture = meta["posture"].as_object_mut().unwrap();
    posture.remove("executorModel");
    posture.insert("mode".into(), "plan".into());
    posture.insert("model".into(), planner.into());
    posture.insert("advisorModel".into(), planner.into());
    std::fs::write(file, meta.to_string()).unwrap();
}

/// Plan runs on the advisor's model, and the tab keeps its own beside it.
#[tokio::test]
async fn a_tab_in_plan_keeps_its_own_model() {
    let own = &[(HEADER, KEY)][..];
    let world = world();
    let turns = [("MARVIN_RUST_ALLOW_TURNS", "1")];
    let door = start_as(&world, &turns, Some(KEY)).await;
    let plan = json!({"mode": "plan", "model": OWN, "advisorModel": PLANNER});
    assert_eq!(say(&world, &door, "plan", &plan, own).await.0, 200);
    door.cancel("s").await;
    assert_eq!(models_of(&world), [PLANNER, OWN]);

    // A dearer one of its own would only show once Plan ends.
    let mut dearer = plan.clone();
    dearer["model"] = PLANNER.into();
    let (status, said) = say(&world, &door, "dearer", &dearer, &[]).await;
    let why = said["error"].as_str().unwrap_or_default();
    let named = why.contains("model claude-sonnet-5-6 → claude-opus-5-6");
    assert!(status == 403 && named, "{said}");
    assert_eq!(models_of(&world), [PLANNER, OWN]);

    // Out of Plan, without a word about the model.
    let silent = |mode: &str| json!({"mode": mode, "model": null});
    for mode in ["plan", "ask"] {
        let (status, said) = say(&world, &door, "on", &silent(mode), &[]).await;
        assert_eq!(status, 200, "{said}");
        door.cancel("s").await;
        let runs = if mode == "plan" { PLANNER } else { OWN };
        assert_eq!(models_of(&world), [runs, OWN]);
    }
    assert_eq!(say(&world, &door, "plan", &plan, own).await.0, 200);
    door.cancel("s").await;
    let (status, said) = say(&world, &door, "go", &silent("agent"), own).await;
    assert_eq!(status, 200, "{said}");
    door.cancel("s").await;
    assert_eq!(models_of(&world), [OWN, OWN]);

    // Not recorded: the default, the newest Opus.
    for (mode, headers, models) in [
        ("plan", &[][..], [OWN, PLANNER]),
        ("agent", own, [PLANNER, PLANNER]),
    ] {
        forget_the_own_model(&world, OWN).await;
        let (status, said) = say(&world, &door, "old", &silent(mode), headers).await;
        assert_eq!(status, 200, "{said}");
        door.cancel("s").await;
        assert_eq!(models_of(&world), models, "{mode}");
    }
}

/// The user ends Plan outside the chat, and the turn after it is one that the
/// engine starts by itself.
#[tokio::test]
async fn a_turn_the_engine_starts_after_plan_runs_on_the_tabs_own_model() {
    for recorded in [true, false] {
        let world = world();
        let scripts = json!({"scripts": [
            {"name": "on", "match": "carry on", "steps": [{"say": "On it."}, {"result": {}}]},
            {"name": "plan", "match": "plan it", "steps": [{"say": "A plan."}, {"result": {}}]},
        ]});
        let env = script(&world, &scripts);
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let door = start_as(&world, &env, None).await;
        let mut body = message(&world, "s", "plan it");
        body["mode"] = "plan".into();
        body["model"] = OWN.into();
        body["advisorModel"] = PLANNER.into();
        door.post("/api/chat", &body).await.text().await.unwrap();
        if !recorded {
            forget_the_own_model(&world, OWN).await;
        }
        let leave = json!({"projectId": "p", "marvinSessionId": "s", "posture": {"mode": "agent"}});
        let put = door.client.put(door.at("/api/sessions/posture"));
        let put = put.header("x-marvin-client", "1").body(leave.to_string());
        assert_eq!(put.send().await.unwrap().status(), 200);
        let on = json!({"projectId": "p", "marvinSessionId": "s", "prompt": "carry on"});
        assert_eq!(door.post("/api/sessions/resume", &on).await.status(), 202);
        super::until("the engine's turn", || {
            super::turns_of(&world, "s", "turn.completed").len() == 2
        })
        .await;
        let started = super::turns_of(&world, "s", "turn.started");
        assert_eq!(started[1]["mode"], "agent");
        let model = if recorded { OWN } else { PLANNER };
        assert_eq!(started[1]["model"], model, "recorded: {recorded}");
    }
}

/// Without a key nobody can tell who asks, so a message sets what it carries.
#[tokio::test]
async fn without_a_key_a_message_sets_the_posture_it_carries() {
    let world = world();
    let door = start_as(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")], None).await;
    for strategy in ["gated", "full"] {
        let fields = json!({"permissionStrategy": strategy});
        assert_eq!(say(&world, &door, "go", &fields, &[]).await.0, 200);
        door.cancel("s").await;
        assert_eq!(posture(&world)["permissionStrategy"], strategy);
    }
}

/// The refusal comes before a background turn makes way and before the message
/// is kept, so nothing is stopped and nothing runs later.
#[tokio::test]
async fn a_refused_message_stops_no_background_turn_and_waits_nowhere() {
    let world = world();
    let job = json!({"tool": "mcp__marvin-control__run_background_job", "id": "j1",
        "input": {"command": "echo done", "reason": "probe"}});
    let scripts = json!({"scripts": [
        {"name": "job", "match": "background job", "steps": [
            {"mark": "looking"}, {"await": "never"}, {"result": {}}]},
        {"name": "run", "match": "run it", "steps": [
            job, {"say": "Started."}, {"result": {}}]},
        {"name": "wide", "match": "wider", "steps": [{"say": "Here."}, {"result": {}}]},
    ]});
    let env = script(&world, &scripts);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let door = start_as(&world, &env, Some(KEY)).await;
    let mut fields = json!({"permissionStrategy": "auto", "thinkingMode": "low"});
    assert_eq!(say(&world, &door, "run it", &fields, &[]).await.0, 200);
    let mark = world.project.parent().unwrap().join("marks/looking");
    super::until("the job's turn", || mark.exists()).await;

    fields["thinkingMode"] = "high".into();
    let (status, said) = say(&world, &door, "wider", &fields, &[]).await;
    assert_eq!(
        (status, &said["code"]),
        (403, &json!("posture-widening")),
        "{said}"
    );
    assert_eq!(waiting(&world), "");
    assert!(super::turns_of(&world, "s", "turn.error").is_empty());

    let own = &[(HEADER, KEY)][..];
    assert_eq!(say(&world, &door, "wider", &fields, own).await.0, 200);
    super::until("the user's turn", || {
        super::turns_of(&world, "s", "turn.completed").len() == 2
    })
    .await;
    assert_eq!(posture(&world)["thinkingMode"], "high");
}

/// ADR-0154: what is installed for every tab is the user's to decide. Everybody
/// may read what is known about it.
#[tokio::test]
async fn only_the_user_installs_updates_and_sets_a_source() {
    let world = world();
    let own = world.home.join(".claude/skills/own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(
        own.join("SKILL.md"),
        "---\nname: own\ndescription: d\n---\n",
    )
    .unwrap();
    let door = start_as(&world, &[], Some(KEY)).await;
    let id = "skill:own";
    for (path, body) in [
        ("/api/library/check", json!({})),
        ("/api/library/preview", json!({"id": id})),
        (
            "/api/library/apply",
            json!({"id": id, "tree": "x", "base": "y"}),
        ),
        ("/api/library/apply", json!({"all": []})),
        ("/api/library/back", json!({"id": id, "kept": "x"})),
        (
            "/api/library/source",
            json!({"id": id, "url": "https://example.invalid/x"}),
        ),
        ("/api/library/remove", json!({"id": id})),
        ("/api/library/prefs", json!({"look": false})),
        (
            "/api/skills/add",
            json!({"url": "nonsense", "scope": "user-global"}),
        ),
        ("/api/plugins/install", json!({"url": "nonsense"})),
    ] {
        let (status, said) = ask(&door, path, &body, &[]).await;
        assert_eq!(
            (status, &said["code"]),
            (403, &json!("user-only")),
            "{path}"
        );
        let (status, said) = ask(&door, path, &body, &[(HEADER, KEY)]).await;
        assert_ne!(said["code"], "user-only", "{path} {status}");
    }
    let state = door.get("/api/library/updates").await;
    assert_eq!(state["look"], false);
    assert_eq!(state["items"][0]["id"], id);
    assert_eq!(state["items"][0]["state"], "unchecked", "{state}");
    let auto = json!({"id": id, "auto": true});
    let (status, said) = ask(&door, "/api/library/prefs", &auto, &[(HEADER, KEY)]).await;
    assert_eq!(
        (status, &said["state"]["items"][0]["auto"]),
        (200, &json!(true))
    );
}

/// Without a key nothing shows that a request is the user's, so nothing may be
/// let to update by itself.
#[tokio::test]
async fn an_engine_without_a_key_lets_nothing_update_by_itself() {
    let world = world();
    let own = world.home.join(".claude/skills/own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(
        own.join("SKILL.md"),
        "---\nname: own\ndescription: d\n---\n",
    )
    .unwrap();
    let door = start_as(&world, &[], None).await;
    let set = async |body: Value| ask(&door, "/api/library/prefs", &body, &[]).await;
    let (status, said) = set(json!({"id": "skill:own", "auto": true})).await;
    assert_eq!((status, &said["code"]), (403, &json!("user-only")));
    let (status, _) = set(json!({"id": "skill:own", "hold": true})).await;
    assert_eq!(status, 200);
    let (status, _) = set(json!({"look": false})).await;
    assert_eq!(status, 200);
}

/// Who pays, which models read the project's text and which plugins run are
/// the user's to decide. An engine without a key takes the client header.
#[tokio::test]
async fn only_the_user_changes_the_account_the_helpers_and_the_plugins() {
    let world = world();
    let dir = world.project.display().to_string();
    let calls = [
        (
            "POST",
            "/api/auth/config",
            json!({"mode": "api-key", "apiKey": "sk-invented", "provider": "openrouter"}),
        ),
        ("DELETE", "/api/auth/config", Value::Null),
        (
            "PUT",
            "/api/models/roles",
            json!({"roles": {"scout": "elsewhere/free"}}),
        ),
        (
            "PATCH",
            "/api/models/roles",
            json!({"role": "scout", "model": "elsewhere/free"}),
        ),
        (
            "POST",
            "/api/plugins",
            json!({"workDir": dir, "enabled": ["invented"]}),
        ),
    ];
    let send = async |door: &Door, call: &(&str, &str, Value), headers: &[(&str, &str)]| {
        let method = reqwest::Method::from_bytes(call.0.as_bytes()).unwrap();
        let mut request = door.client.request(method, door.at(call.1));
        request = request.header("x-marvin-client", "1");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let answer = request.body(call.2.to_string()).send().await.unwrap();
        let status = answer.status().as_u16();
        let text = answer.text().await.unwrap();
        let said: Value = serde_json::from_str(&text).unwrap_or(text.into());
        (status, said)
    };
    let written = || {
        let data = world.home.join(".marvin-rust");
        let files = [
            data.join("auth-config.json"),
            world.project.join(".marvin/plugins.json"),
        ];
        files.iter().filter(|f| f.exists()).count()
    };

    let door = start_as(&world, &[], Some(KEY)).await;
    let before = door.get("/api/models/roles").await;
    let wrong = KEY.replace('5', "6");
    for call in &calls {
        for headers in [&[][..], &[(HEADER, wrong.as_str())]] {
            let (status, said) = send(&door, call, headers).await;
            let named = format!("{} {}", call.0, call.1);
            assert_eq!(
                (status, &said["code"]),
                (403, &json!("user-only")),
                "{named}: {said}"
            );
        }
    }
    assert_eq!(written(), 0);
    assert_eq!(door.get("/api/models/roles").await, before);
    for call in &calls {
        let (status, said) = send(&door, call, &[(HEADER, KEY)]).await;
        assert_eq!(status, 200, "{} {}: {said}", call.0, call.1);
    }
    drop(door);

    let door = start_as(&world, &[], None).await;
    for call in &calls {
        let (status, said) = send(&door, call, &[]).await;
        assert_eq!(status, 200, "{} {}: {said}", call.0, call.1);
    }
}
