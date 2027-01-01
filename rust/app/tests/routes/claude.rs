//! The Claude Code of the user, found by an engine that is told of none: what
//! the health answer names is what a turn runs.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Door, World, message, script, stand_in, start, turns_of, until, world};

fn root(world: &World) -> &Path {
    world.project.parent().unwrap()
}

/// A version of it, which writes down that it was asked and that it ran.
fn version(world: &World, name: &str, says: &str) -> PathBuf {
    let file = root(world).join("versions").join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo {name} >> '{root}/asked'; echo '{says}'; exit; fi\n\
         echo {name} >> '{root}/ran'\nexec '{}' \"$@\"\n",
        stand_in().display(),
        root = root(world).display(),
    );
    std::fs::write(&file, text).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

/// As the installer leaves it.
fn link(world: &World, to: &Path) -> PathBuf {
    let link = world.home.join(".local/bin/claude");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&link);
    symlink(to, &link).unwrap();
    link
}

fn lines(world: &World, file: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root(world).join(file)).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

async fn open(world: &World, extra: &[(&str, &str)]) -> Door {
    let steps = json!({"scripts": [
        {"name": "held", "match": "hold on", "steps": [{"await": "go"}, {"result": {}}]},
        {"name": "q", "match": "hello", "steps": [{"result": {}}]}]});
    let env = script(world, &steps);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let none = [("MARVIN_RUST_CLAUDE", "")];
    start(world, &[&env[..], &none, extra].concat()).await
}

async fn say(door: &Door, world: &World, session: &str, text: &str) -> String {
    let answer = door.post("/api/chat", &message(world, session, text)).await;
    assert_eq!(answer.status(), 200);
    answer.text().await.unwrap()
}

fn completed(world: &World, session: &str) -> usize {
    let ended = turns_of(world, session, "turn.completed");
    ended.iter().filter(|t| t["error"].is_null()).count()
}

#[tokio::test]
async fn without_it_all_else_works_and_installing_it_is_enough() {
    let world = world();
    let door = open(&world, &[]).await;
    let health = door.get("/api/health").await;
    assert_eq!(health["claudeNeeded"], true, "{health}");
    assert_eq!(health["claudeBinary"], Value::Null, "{health}");
    let page = "https://code.claude.com/docs/en/setup";
    let note = health["binaryNote"].as_str().unwrap();
    assert!(note.contains(page), "{note}");
    assert_eq!(door.get("/api/projects").await["projects"][0]["id"], "p");

    let said = say(&door, &world, "s", "hello").await;
    for words in [page, "claude-needed", note] {
        assert!(said.contains(words), "{words} in {said}");
    }
    let asked = json!({"cwd": world.project});
    std::fs::write(world.project.join("readme.md"), "y\n").unwrap();
    let message = door.post("/api/git/commit-message", &asked).await;
    assert_eq!(message.status(), 503);
    assert!(message.text().await.unwrap().contains(page));

    let shown = link(&world, &version(&world, "2.1.400", "2.1.400 (Claude Code)"));
    let health = door.get("/api/health").await;
    assert_eq!(health["claudeNeeded"], false, "{health}");
    assert_eq!(health["claudeBinary"], json!(shown));
    assert_eq!(health["claudeVersion"], "2.1.400");
    assert_eq!(health["binaryNote"], Value::Null);
    say(&door, &world, "s", "hello").await;
    assert_eq!(lines(&world, "ran"), ["2.1.400"]);
    assert_eq!(completed(&world, "s"), 1);
}

#[tokio::test]
async fn an_update_between_two_turns_lets_the_first_one_finish() {
    let world = world();
    let first = version(&world, "2.1.400", "2.1.400 (Claude Code)");
    link(&world, &first);
    let door = open(&world, &[]).await;
    let held = door
        .post("/api/chat", &message(&world, "a", "hold on"))
        .await;
    until("the first turn runs", || lines(&world, "ran").len() == 1).await;

    link(&world, &version(&world, "2.1.401", "2.1.401 (Claude Code)"));
    std::fs::remove_file(first).unwrap();
    assert_eq!(door.get("/api/health").await["claudeVersion"], "2.1.401");
    for _ in 0..2 {
        say(&door, &world, "b", "hello").await;
    }
    assert_eq!(completed(&world, "a"), 0);
    std::fs::create_dir_all(root(&world).join("marks")).unwrap();
    std::fs::write(root(&world).join("marks/go"), "").unwrap();
    held.text().await.unwrap();
    assert_eq!(completed(&world, "a"), 1);
    assert_eq!(lines(&world, "ran"), ["2.1.400", "2.1.401", "2.1.401"]);
    // Each file was asked once, by whoever came first.
    assert_eq!(lines(&world, "asked"), ["2.1.400", "2.1.401"]);
}

#[tokio::test]
async fn an_old_one_is_named_with_what_to_do() {
    let world = world();
    link(&world, &version(&world, "2.1.300", "2.1.300 (Claude Code)"));
    let door = open(&world, &[]).await;
    let note = door.get("/api/health").await["binaryNote"].clone();
    let said = say(&door, &world, "s", "hello").await;
    for words in ["2.1.300 is too old", "`claude update`", "2.1.354 or newer"] {
        assert!(note.as_str().unwrap().contains(words), "{words} in {note}");
        assert!(said.contains(words), "{words} in {said}");
    }
    assert_eq!(lines(&world, "ran").len(), 0);
}

#[tokio::test]
async fn one_in_the_project_is_neither_named_nor_run() {
    let world = world();
    let planted = version(&world, "planted", "2.1.900 (Claude Code)");
    let bin = world.project.join("node_modules/.bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(&planted, bin.join("claude")).unwrap();
    std::fs::copy(&planted, world.project.join("claude")).unwrap();
    let path = format!(
        ".:node_modules/.bin:{}:{}:{}",
        bin.display(),
        world.project.display(),
        std::env::var("PATH").unwrap()
    );
    let door = open(&world, &[("PATH", &path)]).await;
    assert_eq!(door.get("/api/health").await["claudeNeeded"], true);
    assert!(
        say(&door, &world, "s", "hello")
            .await
            .contains("claude-needed")
    );
    assert_eq!(lines(&world, "asked").len() + lines(&world, "ran").len(), 0);
}
