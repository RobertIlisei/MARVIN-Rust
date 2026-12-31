//! What a turn starts with, and what the user is told when a part of it cannot
//! be used.

use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use super::{Door, World, git, message, scripted, scripted_with, turns_of, until, world};

fn hello() -> Value {
    json!({"scripts": [{"name": "q", "match": "hello", "steps": [{"result": {}}]}]})
}

/// Everything the stand-in wrote down, of all its starts.
fn log(world: &World) -> Vec<Value> {
    let folder = world.project.parent().unwrap().join("log");
    let files = std::fs::read_dir(folder).unwrap();
    files
        .flat_map(|f| {
            let text = std::fs::read_to_string(f.unwrap().path()).unwrap();
            let lines = text.lines().filter_map(|l| serde_json::from_str(l).ok());
            lines.collect::<Vec<Value>>()
        })
        .collect()
}

/// The models of the program's starts, sorted.
fn models(world: &World) -> Vec<String> {
    let log = log(world).into_iter().filter(|e| e["ev"] == "start");
    let mut all: Vec<String> = log
        .map(|e| {
            let argv: Vec<String> = serde_json::from_value(e["argv"].clone()).unwrap();
            let line = argv.join("=");
            let (_, after) = line.split_once("--model=").expect("a model");
            after.split('=').next().unwrap().to_string()
        })
        .collect();
    all.sort();
    all
}

async fn say(door: &Door, body: &Value) -> String {
    door.post("/api/chat", body).await.text().await.unwrap()
}

#[tokio::test]
async fn a_turn_without_a_choice_runs_the_model_the_status_shows() {
    let world = world();
    let door = scripted_with(&world, hello(), &[("MARVIN_MODEL", "claude-opus-5-1")]).await;
    let health = door.client.get(door.at("/api/health"));
    let health = health.send().await.unwrap().text().await.unwrap();
    let health: Value = serde_json::from_str(&health).unwrap();
    assert_eq!(health["model"], "claude-opus-5-1");
    let mut body = message(&world, "s", "hello");
    body.as_object_mut().unwrap().remove("model");
    say(&door, &body).await;
    // A choice of the user's still wins.
    say(&door, &message(&world, "t", "hello")).await;
    assert_eq!(models(&world), ["claude-opus-5", "claude-opus-5-1"]);
}

/// The same model under the name the provider has for it, never another one.
#[tokio::test]
async fn a_short_id_is_put_in_the_providers_form_or_refused() {
    let world = world();
    let data = world.home.join(".marvin-rust");
    let key = json!({"version": 1, "mode": "api-key", "provider": "openrouter",
                     "apiKey": format!("sk-or-v1-{}", "0".repeat(64))});
    std::fs::write(data.join("auth-config.json"), key.to_string()).unwrap();
    let listed =
        |id: &str| json!({"id": id, "displayName": "x", "tier": "opus", "createdAt": null});
    let list = json!({"version": 1, "fetchedAt": "2026-01-01T00:00:00.000Z", "models": [
        listed("anthropic/claude-opus-5.6"), listed("anthropic/claude-opus-5.5")]});
    std::fs::write(data.join("model-list.json"), list.to_string()).unwrap();
    let door = scripted_with(&world, hello(), &[]).await;
    let mut body = message(&world, "s", "hello");
    body["model"] = "claude-opus-5-5".into();
    say(&door, &body).await;
    assert_eq!(models(&world), ["anthropic/claude-opus-5.5"]);

    body["model"] = "claude-opus-4-1-20250805".into();
    let said = say(&door, &body).await;
    assert!(
        said.contains("OpenRouter does not list the model claude-opus-4-1-20250805")
            && said.contains("Pick another model"),
        "{said}"
    );
    assert_eq!(models(&world).len(), 1, "nothing was started");
}

#[tokio::test]
async fn a_plugin_that_is_left_out_is_named_with_the_reason() {
    let world = world();
    std::fs::create_dir_all(world.project.join(".marvin")).unwrap();
    let chosen = json!({"enabled": ["ghost", "a/b"]});
    let file = world.project.join(".marvin/plugins.json");
    std::fs::write(file, chosen.to_string()).unwrap();
    let door = scripted_with(&world, hello(), &[]).await;
    let said = say(&door, &message(&world, "s", "hello")).await;
    let told = said.split("\n\n").find(|f| f.contains("informational"));
    let told = told.unwrap_or_else(|| panic!("nothing is said: {said}"));
    for words in ["ghost", "not installed in ~/.claude/plugins", "a/b"] {
        assert!(told.contains(words), "{words} in {told}");
    }
    // Once, not with every turn.
    let again = say(&door, &message(&world, "s", "hello")).await;
    assert!(!again.contains("ghost"), "{again}");
}

/// The program is a part of the app, so what helps is the app.
#[tokio::test]
async fn a_missing_program_is_answered_with_what_helps() {
    let world = world();
    let gone = [("MARVIN_RUST_CLAUDE", "/nonexistent/claude")];
    let door = scripted_with(&world, hello(), &gone).await;
    let said = say(&door, &message(&world, "s", "hello")).await;
    assert!(said.contains("install it again"), "{said}");
    assert!(!said.contains("MARVIN_CLAUDE_BIN"), "{said}");
}

/// The model must not have a message that the transcript lacks.
#[tokio::test]
async fn a_message_that_cannot_be_written_does_not_go_into_the_turn() {
    let world = world();
    let steps = json!({"scripts": [{"name": "q", "match": "hello", "steps": [{"hang": true}]}]});
    let door = scripted_with(&world, steps, &[]).await;
    let _turn = door.post("/api/chat", &message(&world, "s", "hello")).await;
    until("the program runs", || {
        log(&world)
            .iter()
            .any(|e| e["ev"] == "in" && e["line"]["type"] == "user")
    })
    .await;
    let file = world.home.join(".marvin-rust/sessions/p/s.jsonl");
    // The turn writes there as well, and ends when it cannot: first it is quiet.
    let mut before = 0;
    loop {
        let now = std::fs::metadata(&file).unwrap().len();
        if now == before {
            break;
        }
        before = now;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    let allow = |mode| {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o400);
    let refused = door
        .post("/api/chat", &message(&world, "s", "turn left"))
        .await;
    let status = refused.status().as_u16();
    allow(0o600);
    let said = refused.text().await.unwrap();
    assert_eq!(status, 500, "{said}");
    assert!(said.contains("could not be written"), "{said}");

    // It can be sent again, and both sides have it once.
    let taken = door
        .post("/api/chat", &message(&world, "s", "turn left"))
        .await;
    assert_eq!(taken.status().as_u16(), 202);
    let count = || {
        let log = log(&world).into_iter().filter(|e| e["ev"] == "in");
        log.filter(|e| e["line"].to_string().contains("turn left"))
            .count()
    };
    until("the program has it", || count() > 0).await;
    let mut kept = turns_of(&world, "s", "turn.user");
    kept.retain(|t| t["message"] == "turn left");
    assert_eq!((count(), kept.len()), (1, 1));
}

/// MARVIN's skills folder has a name of its own where the user has one of its
/// skills, and the sandbox opens that folder and no other of its kind.
#[tokio::test]
async fn a_sandboxed_turn_and_its_job_read_the_skills_folder_of_this_turn() {
    let world = world();
    let own = world.home.join(".claude/skills/pr-review");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("SKILL.md"), "mine\n").unwrap();
    let data = world.home.join(".marvin-rust");
    std::fs::write(data.join("sandbox.json"), r#"{"enabled":true}"#).unwrap();
    let door = scripted_with(&world, hello(), &[]).await;
    let mut body = message(&world, "s", "hello");
    body["permissionStrategy"] = "auto".into();
    say(&door, &body).await;

    let started = log(&world).into_iter().find(|e| e["ev"] == "start");
    let argv: Vec<String> = serde_json::from_value(started.unwrap()["argv"].clone()).unwrap();
    let folder = argv
        .iter()
        .find_map(|a| {
            a.find('/')
                .map(|at| &a[at..])
                .filter(|p| p.contains("/core-skills-"))
        })
        .expect("the skills are loaded");
    let sandbox = argv
        .iter()
        .filter_map(|a| serde_json::from_str::<Value>(a.split_once('=').map_or(a, |p| p.1)).ok())
        .find_map(|settings| settings.get("sandbox").cloned())
        .expect("the sandbox");
    let open: Vec<&str> = sandbox["filesystem"]["allowRead"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|p| p.contains("core-skills"))
        .collect();
    assert_eq!(open, [folder]);

    // A job gets a profile of its own, from the folder it is told of here. The
    // engine of a test runs in a sandbox, where no second one starts.
    std::fs::write(data.join("sandbox.json"), r#"{"enabled":false}"#).unwrap();
    let scripts = json!({"scripts": [
        {"name": "done", "match": "background job", "steps": [{"result": {}}]},
        {"name": "q", "match": "hello", "steps": [
            {"tool": "mcp__marvin-control__run_background_job", "id": "j1",
             "input": {"command": "sleep 3", "reason": "probe"}},
            {"say": "Started."}, {"result": {}}]}]});
    let script = world.project.parent().unwrap().join("script.json");
    std::fs::write(script, scripts.to_string()).unwrap();
    say(&door, &body).await;
    let jobs = std::fs::read_to_string(data.join("background-jobs.json")).unwrap();
    let jobs: Value = serde_json::from_str(&jobs).unwrap();
    assert_eq!(jobs["jobs"][0]["ctx"]["skillsDir"], folder);
    until("the job's turn", || {
        turns_of(&world, "s", "turn.completed").len() == 3
    })
    .await;
}

/// Each call of such a tool waits for the user, so the engine says that the
/// program brought one: once, and not for the tools it does know.
#[tokio::test]
async fn a_tool_the_program_brings_and_nobody_knows_is_told_once() {
    let world = world();
    let door = scripted(
        &world,
        json!({"scripts": [{"name": "q", "match": "", "tools":
            ["Bash", "Yield", "InventedTool", "mcp__other__thing"],
            "steps": [{"say": "Hi."}, {"result": {}}]}]}),
    )
    .await;
    for _ in 0..2 {
        super::said(&door, &world, "hello").await;
    }
    let log = std::fs::read_to_string(world.home.join("engine.out")).unwrap();
    let told: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("program.unknown_tool"))
        .collect();
    assert_eq!(told.len(), 1, "{told:#?}");
    for line in told {
        assert!(
            line.contains("InventedTool") && line.contains("2.1.354"),
            "{line}"
        );
    }
}

/// A closed tab in its own worktree, after one turn that wrote and committed.
async fn closed_tab(door: &Door, world: &World) -> Value {
    let mut body = message(world, "s", "write it");
    body.as_object_mut().unwrap().remove("tree");
    body["permissionStrategy"] = "auto".into();
    say(door, &body).await;
    let tree = record(world)["tree"].clone();
    let path = std::path::Path::new(tree["path"].as_str().expect("its own tree"));
    std::fs::write(path.join("work.txt"), "mine\n").unwrap();
    git_in(path, &["add", "work.txt"]);
    git_in(path, &["commit", "-qm", "work"]);
    let close = json!({"projectId": "p", "marvinSessionId": "s", "worktree": "keep"});
    let closed = door.post("/api/sessions/close", &close).await;
    assert_eq!(closed.status(), 200, "{}", closed.text().await.unwrap());
    let kept = record(world);
    assert!(kept["closedAt"].is_string(), "{kept}");
    kept["tree"].clone()
}

fn record(world: &World) -> Value {
    let meta = world.home.join(".marvin-rust/sessions/p/s.meta.json");
    serde_json::from_str(&std::fs::read_to_string(meta).unwrap()).unwrap()
}

fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@x"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().into()
}

async fn answers(door: &Door, world: &World, text: &str) -> (u16, String) {
    let mut body = message(world, "s", text);
    body.as_object_mut().unwrap().remove("tree");
    let answer = door.post("/api/chat", &body).await;
    (answer.status().as_u16(), answer.text().await.unwrap())
}

#[tokio::test]
async fn a_closed_tab_whose_folder_is_gone_gets_its_branch_back_or_no_turn() {
    let world = world();
    let any = json!({"scripts": [{"name": "q", "match": "", "steps": [{"result": {}}]}]});
    let door = scripted(&world, any).await;
    let tree = closed_tab(&door, &world).await;
    let (path, branch) = (
        tree["path"].as_str().unwrap(),
        tree["branch"].as_str().unwrap(),
    );
    std::fs::remove_dir_all(path).unwrap();

    // Checked out elsewhere, git refuses it: no turn, and no new branch.
    git_in(&world.project, &["worktree", "prune"]);
    let elsewhere = world.home.join("elsewhere");
    let there = elsewhere.display().to_string();
    git_in(&world.project, &["worktree", "add", "-q", &there, branch]);
    let turns = turns_of(&world, "s", "turn.started").len();
    let (status, why) = answers(&door, &world, "go on").await;
    assert_eq!(status, 409, "{why}");
    let why: Value = serde_json::from_str(&why).unwrap();
    assert_eq!(why["code"], "worktree-failed");
    let said = why["error"].as_str().unwrap();
    assert!(
        said.starts_with("the tab could not be reopened") && said.contains(branch),
        "{said}"
    );
    assert_eq!(turns_of(&world, "s", "turn.started").len(), turns);
    assert!(record(&world)["closedAt"].is_string());
    assert!(!std::path::Path::new(path).exists());

    git_in(&world.project, &["worktree", "remove", "--force", &there]);
    let (status, said) = answers(&door, &world, "go on").await;
    assert_eq!(status, 200, "{said}");
    let open = record(&world);
    // Its own branch, which a finished turn may have named after the commit.
    let own = [
        "branch",
        "--list",
        "marvin/tab/*",
        "--format=%(refname:short)",
    ];
    assert_eq!(
        git_in(&world.project, &own),
        open["tree"]["branch"].as_str().unwrap()
    );
    assert!(open["closedAt"].is_null());
    let work = std::fs::read_to_string(std::path::Path::new(path).join("work.txt"));
    assert_eq!(work.unwrap(), "mine\n");
    assert_eq!(turns_of(&world, "s", "turn.started").len(), turns + 1);
    assert!(!prompts(&world).contains("Say so in the first line"));
}

/// The branch is gone too, as after a merge and the clean-up behind it.
#[tokio::test]
async fn a_closed_tab_without_its_branch_goes_on_from_the_current_state_and_says_so() {
    let world = world();
    let any = json!({"scripts": [{"name": "q", "match": "", "steps": [{"result": {}}]}]});
    let door = scripted(&world, any).await;
    let tree = closed_tab(&door, &world).await;
    let path = tree["path"].as_str().unwrap();
    git_in(&world.project, &["worktree", "remove", "--force", path]);
    git_in(
        &world.project,
        &["branch", "-D", tree["branch"].as_str().unwrap()],
    );
    let (status, said) = answers(&door, &world, "go on").await;
    assert_eq!(status, 200, "{said}");
    let open = record(&world);
    assert!(open["closedAt"].is_null(), "{open}");
    let now = std::path::Path::new(open["tree"]["path"].as_str().unwrap());
    assert!(now.is_dir() && !now.join("work.txt").exists());
    let told = "It goes on in a new worktree";
    assert_eq!(prompts(&world).matches(told).count(), 1);
    answers(&door, &world, "and on").await;
    assert_eq!(prompts(&world).matches(told).count(), 1);
}

/// Everything the program was sent.
fn prompts(world: &World) -> String {
    log(world)
        .iter()
        .filter(|l| l["ev"] == "in" && l["line"]["type"] == "user")
        .map(Value::to_string)
        .collect()
}

/// The folder a message names is looked at before the message has its session.
/// A tab that is taken back in between is not started in a folder that is gone.
#[tokio::test]
async fn a_folder_that_goes_while_the_message_waits_is_not_used() {
    let world = world();
    git(&world, &["init", "-q", "-b", "main"]);
    git(&world, &["commit", "-q", "--allow-empty", "-m", "start"]);
    let door = scripted_with(&world, hello(), &[("MARVIN_WORKTREE_MIN_FREE_GB", "0")]).await;
    let mut other = message(&world, "other", "hello");
    other["tree"] = "worktree".into();
    say(&door, &other).await;
    say(&door, &message(&world, "s", "hello")).await;
    let folder = world.project.join(".marvin/worktrees");
    let trees = std::fs::read_dir(folder).unwrap().flatten();
    let gone = trees
        .map(|e| e.path())
        .find(|p| p.join(".git").exists())
        .unwrap();
    // While it gets a tree of its own, the tab's session is held.
    let hook = world.project.join(".git/hooks/post-checkout");
    std::fs::write(&hook, "#!/bin/sh\nsleep 4\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let moved = async {
        let body = json!({"projectId": "p", "sessionId": "s", "tree": "worktree"});
        let request = door.client.put(door.at("/api/sessions/meta"));
        let request = request
            .header("x-marvin-client", "1")
            .body(body.to_string());
        request.send().await.unwrap().status().as_u16()
    };
    let written = async {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        let mut body = message(&world, "s", "hello");
        body["cwd"] = json!(gone);
        say(&door, &body).await
    };
    let removed = async {
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        git(
            &world,
            &["worktree", "remove", "--force", gone.to_str().unwrap()],
        );
    };
    let (moved, said, ()) = tokio::join!(moved, written, removed);
    assert_eq!(moved, 200);
    assert!(said.contains("turn.completed"), "{said}");
    assert_eq!(models(&world).len(), 3, "{said}");
}
