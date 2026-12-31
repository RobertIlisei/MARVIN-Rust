//! The separate app "MARVIN Rust": whose `.marvin/` a folder has.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use marvin_engine::guard::{Guard, Refusal};
use marvin_engine::ownership::{MARKER, claim, foreign};
use marvin_engine::turns::is_shared_write;
use serde_json::json;

struct World {
    _temp: tempfile::TempDir,
    home: PathBuf,
}

fn world() -> World {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap().join("home");
    std::fs::create_dir_all(home.join(".marvin-rust")).unwrap();
    World { _temp: temp, home }
}

impl World {
    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.home.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn guard(&self) -> Guard {
        Guard::new(
            &self.home,
            &self.home.join(".marvin-rust"),
            self.home.clone(),
        )
        .in_app(&self.home)
    }

    fn git(&self, at: &Path, args: &[&str]) {
        let ran = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(at)
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(ran.status.success(), "{args:?}: {ran:?}");
    }

    fn list_in_original(&self, folder: &Path) {
        std::fs::create_dir_all(self.home.join(".marvin")).unwrap();
        let list = json!({"projects": [{"id": "o", "workDir": folder}]});
        std::fs::write(self.home.join(".marvin/projects.json"), list.to_string()).unwrap();
    }
}

async fn chat(guard: &Guard, cwd: &Path) -> Result<(), Refusal> {
    let body = json!({"cwd": cwd, "message": "hello"}).to_string();
    guard
        .check("/api/chat", None, "application/json", &body.into())
        .await
}

#[test]
fn a_marvin_folder_without_the_mark_is_foreign() {
    let w = world();
    let theirs = w.folder("theirs");
    std::fs::create_dir_all(theirs.join(".marvin")).unwrap();
    std::fs::create_dir_all(theirs.join("src/deep")).unwrap();
    assert_eq!(foreign(&theirs, &w.home), Some(theirs.clone()));
    assert_eq!(
        foreign(&theirs.join("src/deep"), &w.home),
        Some(theirs.clone())
    );
    assert_eq!(foreign(&w.folder("plain"), &w.home), None);

    let link = w.home.join("link");
    std::os::unix::fs::symlink(&theirs, &link).unwrap();
    assert_eq!(foreign(&link.join("src"), &w.home), Some(theirs.clone()));

    // Our own folder whose `.marvin` is a link into theirs.
    let borrowed = w.folder("borrowed");
    std::os::unix::fs::symlink(theirs.join(".marvin"), borrowed.join(".marvin")).unwrap();
    assert_eq!(foreign(&borrowed, &w.home), Some(borrowed.clone()));
}

#[test]
fn the_home_folder_and_the_original_data_folder_are_foreign() {
    let w = world();
    let data = w.folder(".marvin/sessions");
    assert!(foreign(&w.home, &w.home).is_some());
    assert!(foreign(&data, &w.home).is_some());
    // And `~/.marvin` above a project does not make the project theirs.
    assert_eq!(foreign(&w.folder("work"), &w.home), None);
}

#[test]
fn a_linked_worktree_is_judged_by_its_repository() {
    let w = world();
    let repo = w.folder("repo");
    w.git(&repo, &["init", "-q"]);
    w.git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
    std::fs::create_dir_all(repo.join(".marvin")).unwrap();
    w.git(&repo, &["worktree", "add", "-q", "../side", "-b", "side"]);
    assert_eq!(foreign(&w.home.join("side"), &w.home), Some(repo.clone()));

    std::fs::write(repo.join(".marvin").join(MARKER), "ours").unwrap();
    assert_eq!(foreign(&w.home.join("side"), &w.home), None);
}

#[test]
fn a_claim_marks_a_new_folder_only_and_stays_out_of_git() {
    let w = world();
    let repo = w.folder("repo");
    w.git(&repo, &["init", "-q"]);
    claim(&repo).unwrap();
    assert!(repo.join(".marvin").join(MARKER).is_file());
    assert_eq!(foreign(&repo, &w.home), None);
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&repo)
        .env("HOME", &w.home)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");

    // Tracked files under `.marvin/` come along into a tab's worktree, without
    // the mark: the tree is judged at the project it hangs off.
    std::fs::create_dir_all(repo.join(".marvin/worktrees/tab-a/.marvin")).unwrap();
    assert_eq!(
        foreign(&repo.join(".marvin/worktrees/tab-a"), &w.home),
        None
    );

    let theirs = w.folder("theirs");
    std::fs::create_dir_all(theirs.join(".marvin")).unwrap();
    claim(&theirs).unwrap();
    assert!(!theirs.join(".marvin").join(MARKER).exists());
}

#[tokio::test]
async fn requests_are_refused_by_mark_and_by_the_original_list() {
    let w = world();
    let theirs = w.folder("theirs");
    std::fs::create_dir_all(theirs.join(".marvin")).unwrap();
    let mine = w.folder("mine");
    let guard = w.guard();
    assert_eq!(chat(&guard, &theirs).await, Err(Refusal::Foreign));
    assert_eq!(chat(&guard, &mine).await, Ok(()));

    let body = json!({"cwd": mine, "message": "hello"}).to_string();
    guard.claim("/api/chat", body.as_bytes());
    assert!(mine.join(".marvin").join(MARKER).is_file());
    assert_eq!(chat(&guard, &mine).await, Ok(()));

    // The normal MARVIN takes it up later: the next request and the next turn
    // are refused, and nothing on disk is touched.
    w.list_in_original(&mine);
    assert_eq!(chat(&guard, &mine).await, Err(Refusal::Protected));
    assert!(guard.refused(&mine).is_some());
    assert!(mine.join(".marvin").join(MARKER).is_file());
}

/// A switch in a pane can be the first thing that writes `.marvin/`.
#[test]
fn every_route_that_may_make_the_folder_marks_it_first() {
    let w = world();
    let guard = w.guard();
    for (n, path) in [
        "/api/projects",
        "/api/chat",
        "/api/plugins",
        "/api/skills/enable",
        "/api/skills/discover",
    ]
    .iter()
    .enumerate()
    {
        let folder = w.folder(&format!("p{n}"));
        guard.claim(path, json!({"workDir": folder}).to_string().as_bytes());
        assert!(folder.join(".marvin").join(MARKER).is_file(), "{path}");
    }
}

#[tokio::test]
async fn an_unreadable_original_list_leaves_the_mark_to_judge() {
    let w = world();
    std::fs::create_dir_all(w.home.join(".marvin")).unwrap();
    std::fs::write(w.home.join(".marvin/projects.json"), "not json").unwrap();
    let theirs = w.folder("theirs");
    std::fs::create_dir_all(theirs.join(".marvin")).unwrap();
    assert_eq!(chat(&w.guard(), &w.folder("mine")).await, Ok(()));
    assert_eq!(chat(&w.guard(), &theirs).await, Err(Refusal::Foreign));
}

#[test]
fn writes_under_the_claude_folder_are_off() {
    use axum::http::Method;
    for path in [
        "/api/skills/add",
        "/api/skills/park",
        "//api/Skills/%61dd/",
        "/api/plugins/install",
        "/api/library/check",
        "/api/library/preview",
        "/api/library/apply",
        "/api/library/back",
        "/api/library/remove",
        "/api/library/source",
        "/api/library/prefs",
    ] {
        assert!(is_shared_write(&Method::POST, path), "{path}");
    }
    assert!(is_shared_write(&Method::DELETE, "/api/skills/park"));
    assert!(!is_shared_write(&Method::GET, "/api/skills"));
    assert!(!is_shared_write(&Method::GET, "/api/library/updates"));
    // These write the project's own `.marvin/`.
    assert!(!is_shared_write(&Method::POST, "/api/skills/enable"));
    assert!(!is_shared_write(&Method::POST, "/api/plugins"));
}
