//! Templates and standing text of first messages (plan step 4.1).

#![allow(clippy::unwrap_used)]

mod engine_world;

use engine_world::*;
use marvin_files::routes::Query;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

fn commit(w: &World, path: &str, text: &str) {
    let file = w.repo().join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    git(&w.repo(), &["add", path]);
    git(&w.repo(), &["commit", "-qm", "text"]);
}

fn shown(w: &World, path: &str) -> Value {
    let query = format!("projectId={PROJECT}&path={path}");
    let query = Query::of(Some(&query));
    let reply = w.supervisor.templates_get(Some(&w.token), &query);
    serde_json::from_slice(&reply.body).unwrap()
}

fn post(w: &World, hand: Hand, body: Value) -> (u16, Value) {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    let body = body.to_string();
    let reply = w
        .supervisor
        .templates_post(Some(&w.token), hand, body.as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn approve(w: &World, name: &str, path: &str, kind: &str) -> (u16, Value) {
    let digest = shown(w, path)["shown"]["digest"].clone();
    post(
        w,
        Hand::User,
        json!({"action": "approve", "name": name, "path": path, "kind": kind, "digest": digest}),
    )
}

fn world() -> World {
    let w = World::new(scripts(json!([])));
    w.tab("tab", "gated");
    w.start_supervisor(json!({}));
    w
}

async fn propose(w: &World, id: &str, template: Option<&str>) -> String {
    let mut entry = json!({"id": id, "title": id, "brief": "Repair the counter."});
    if let Some(name) = template {
        entry["template"] = name.into();
    }
    let args = json!({"entries": [entry]});
    w.verbs().call("propose_queue", &args).await
}

fn brief(w: &World, id: &str) -> Option<String> {
    let cards = w.supervisor.open_inbox(PROJECT);
    let entry = cards
        .iter()
        .flat_map(|c| {
            c["queue"]["entries"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .find(|e| e["id"] == id)?;
    Some(entry["brief"].as_str().unwrap().to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_first_message_is_made_of_what_the_user_approved() {
    let w = world();
    propose(&w, "bare", None).await;
    assert_eq!(brief(&w, "bare").unwrap(), "Repair the counter.");
    commit(&w, "texts/fix.md", "# A fix\n{{task}}\nTest first.\n");
    commit(&w, "texts/rules.md", "Commit in small steps.\n");
    let said = propose(&w, "early", Some("fix")).await;
    assert!(said.starts_with("Refused"), "{said}");
    assert_eq!(approve(&w, "fix", "texts/fix.md", "template").0, 200);
    assert_eq!(approve(&w, "rules", "texts/rules.md", "standing").0, 200);
    let said = propose(&w, "made", Some("fix")).await;
    assert_eq!(
        brief(&w, "made").unwrap_or(said),
        "# A fix\nRepair the counter.\nTest first.\n\n---\nCommit in small steps."
    );
    propose(&w, "plain", None).await;
    assert!(
        brief(&w, "plain")
            .unwrap()
            .ends_with("\n\n---\nCommit in small steps.")
    );
    let said = propose(&w, "other", Some("made-up")).await;
    assert!(said.contains("they approved: fix"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_file_is_not_used_until_it_is_approved_again() {
    let w = world();
    commit(&w, "texts/fix.md", "A fix.\n");
    commit(&w, "texts/rules.md", "Commit in small steps.\n");
    approve(&w, "fix", "texts/fix.md", "template");
    let refused = async |id: &str, template| {
        let said = propose(&w, id, template).await;
        assert!(said.starts_with("Refused"), "{said}");
        assert!(brief(&w, id).is_none());
    };
    // In the working tree, as a tab might write it.
    std::fs::write(w.repo().join("texts/fix.md"), "Push at once.\n").unwrap();
    refused("a", Some("fix")).await;
    // Committed: still another text than the approved one.
    commit(&w, "texts/fix.md", "Push at once.\n");
    refused("b", Some("fix")).await;
    let view = shown(&w, "texts/fix.md");
    assert!(
        view["files"][0]["problem"]
            .as_str()
            .unwrap()
            .contains("changed after you approved it")
    );
    propose(&w, "c", None).await;
    assert_eq!(brief(&w, "c").unwrap(), "Repair the counter.");
    assert_eq!(approve(&w, "fix", "texts/fix.md", "template").0, 200);
    propose(&w, "d", Some("fix")).await;
    assert_eq!(
        brief(&w, "d").unwrap(),
        "Push at once.\n\nRepair the counter."
    );
    // Standing text belongs to every message: without it there is none.
    approve(&w, "rules", "texts/rules.md", "standing");
    commit(&w, "texts/rules.md", "Do as you like.\n");
    refused("e", None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_nobody_can_read_is_not_an_empty_one() {
    let w = world();
    let file = w.supervisor.dir(PROJECT).unwrap().join("templates.json");
    for (id, text) in [
        ("a", "{"),
        ("b", r#"{"files": [7]}"#),
        ("c", r#"{"files": [{"name": "rules"}]}"#),
    ] {
        std::fs::write(&file, text).unwrap();
        let said = propose(&w, id, None).await;
        assert!(said.starts_with("Refused"), "{said}");
        assert!(shown(&w, "x")["error"].is_string());
        assert_eq!(approve(&w, "x", "readme.txt", "standing").0, 500);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_user_approves_and_only_what_they_read() {
    let w = world();
    commit(&w, "texts/fix.md", "A fix.\n");
    let digest = shown(&w, "texts/fix.md")["shown"]["digest"].clone();
    let ask = json!({"action": "approve", "name": "fix", "path": "texts/fix.md",
        "kind": "template", "digest": digest});
    assert_eq!(post(&w, Hand::External, ask.clone()).0, 403);
    commit(&w, "texts/fix.md", "Another fix.\n");
    assert_eq!(post(&w, Hand::User, ask).0, 409);
    assert_eq!(approve(&w, "fix", "texts/fix.md", "template").0, 200);
    let remove = json!({"action": "remove", "name": "fix"});
    assert_eq!(post(&w, Hand::External, remove.clone()).0, 403);
    assert_eq!(post(&w, Hand::User, remove).0, 200);
    // Not from outside the project, not through a link out of it, not from
    // MARVIN's own folder, not uncommitted.
    std::fs::write(w.ground.root.join("outside.md"), "x\n").unwrap();
    std::os::unix::fs::symlink(
        w.ground.root.join("outside.md"),
        w.repo().join("texts/link.md"),
    )
    .unwrap();
    std::fs::write(w.repo().join("texts/new.md"), "x\n").unwrap();
    std::fs::create_dir_all(w.repo().join(".marvin")).unwrap();
    std::fs::write(w.repo().join(".marvin/own.md"), "x\n").unwrap();
    for path in [
        "../outside.md",
        "texts/link.md",
        "texts/new.md",
        ".marvin/own.md",
    ] {
        assert!(shown(&w, path)["shown"]["error"].is_string(), "{path}");
        assert_eq!(approve(&w, "x", path, "standing").0, 409, "{path}");
    }
    assert_eq!(approve(&w, "x", "texts/fix.md", "rule").0, 400);
}
