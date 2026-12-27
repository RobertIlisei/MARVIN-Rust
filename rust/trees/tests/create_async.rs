//! `worktree-create-async.test.ts`: a creation that runs while other things
//! happen to the same project.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use marvin_base::paths::DataDir;
use marvin_base::projects::slugify_work_dir;
use marvin_sessions::meta::{Seed, upsert_session_meta};
use marvin_trees::worktrees::{SessionInput, list_worktrees, text};
use serde_json::json;

fn input<'a>(session: &'a str, title: &'a str) -> SessionInput<'a> {
    SessionInput {
        session_id: session,
        title: Some(title),
        ..SessionInput::default()
    }
}

/// The same project, with a `git worktree add` that takes a second.
fn slow_add(mut repo: Repo) -> Repo {
    let bin = format!("{}/shim", repo.root.path().display());
    let real = run_in("/", "/usr/bin/which", &["git"]).unwrap();
    write(
        &bin,
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" worktree add \"*) \"{real}\" \"$@\"; c=$?; sleep 1; exit $c;; esac\nexec \"{real}\" \"$@\"\n"
        ),
    );
    fs::set_permissions(format!("{bin}/git"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = environment(&format!("{}/home", repo.root.path().display()));
    for (name, value) in &mut env {
        if name == "PATH" {
            *value = format!("{bin}:{value}");
        }
    }
    repo.trees = repo.restarted(env);
    repo
}

fn tree(repo: &Repo, slug: &str) -> String {
    repo.path(&format!(".marvin/worktrees/tab-{slug}"))
}

fn markers(repo: &Repo) -> Vec<String> {
    fs::read_dir(repo.path(".marvin/worktrees"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".creating-"))
        .collect()
}

async fn until(cond: impl Fn() -> bool) {
    for _ in 0..1000 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("did not happen");
}

fn sessions(repo: &Repo) -> Vec<String> {
    let mut all: Vec<String> = list_worktrees(&repo.dir)
        .iter()
        .map(|w| text(w, "sessionId").to_string())
        .collect();
    all.sort();
    all
}

#[tokio::test]
async fn leaves_the_thread_free_while_git_checks_the_tree_out() {
    let repo = slow_add(Repo::new());
    let tick = tokio::spawn(async {
        let (mut last, mut worst) = (Instant::now(), Duration::ZERO);
        for _ in 0..150 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            worst = worst.max(last.elapsed());
            last = Instant::now();
        }
        worst
    });
    repo.create_prepared_session_worktree(&repo.dir, "s1", Some("free"), false)
        .await
        .unwrap();
    let worst = tick.await.unwrap();
    assert!(worst < Duration::from_millis(800), "{worst:?}");
    assert!(markers(&repo).is_empty());
}

#[tokio::test]
async fn two_tabs_with_one_title_at_once_get_two_trees() {
    let repo = Repo::new();
    let (a, b) = tokio::join!(
        repo.create_prepared_session_worktree(&repo.dir, "s1", Some("same title"), false),
        repo.create_prepared_session_worktree(&repo.dir, "s2", Some("same title"), false),
    );
    let (a, b) = (a.unwrap().record, b.unwrap().record);
    assert_ne!(text(&a, "slug"), text(&b, "slug"));
    assert_ne!(text(&a, "branch"), text(&b, "branch"));
    assert_eq!(sessions(&repo), ["s1", "s2"]);
    for r in [&a, &b] {
        assert!(exists(format!("{}/README.md", text(r, "path"))));
    }
}

#[tokio::test]
async fn one_session_asked_for_twice_at_once_gets_one_tree() {
    let repo = Repo::new();
    let (a, b) = tokio::join!(
        repo.create_session_worktree(&repo.dir, input("s1", "one")),
        repo.create_session_worktree(&repo.dir, input("s1", "one")),
    );
    assert_eq!(text(&a.unwrap(), "path"), text(&b.unwrap(), "path"));
    assert_eq!(list_worktrees(&repo.dir).len(), 1);
}

#[tokio::test]
async fn one_that_fails_does_not_take_the_next_with_it() {
    let repo = Repo::new();
    let greedy = SessionInput {
        min_free_bytes: Some(9_007_199_254_740_991.0),
        ..input("s1", "x")
    };
    let (bad, good) = tokio::join!(
        repo.create_session_worktree(&repo.dir, greedy),
        repo.create_session_worktree(&repo.dir, input("s2", "x")),
    );
    assert!(bad.unwrap_err().contains("not enough free disk space"));
    assert_eq!(text(&good.unwrap(), "sessionId"), "s2");
}

#[tokio::test]
async fn a_reconcile_and_a_sweep_neither_adopt_nor_reap_a_half_made_tree() {
    let repo = slow_add(Repo::new());
    let making = repo.create_prepared_session_worktree(&repo.dir, "s1", Some("half"), false);
    let meanwhile = async {
        // Git has added the tree and has not yet returned.
        until(|| exists(format!("{}/.git", tree(&repo, "half")))).await;
        assert!(repo.reconcile(&repo.dir, later()).await.unwrap().is_empty());
        assert!(repo.sweep(&repo.dir, later()).await.unwrap().is_empty());
        assert!(list_worktrees(&repo.dir).is_empty());
    };
    let (made, ()) = tokio::join!(making, meanwhile);
    assert!(exists(format!(
        "{}/README.md",
        text(&made.unwrap().record, "path")
    )));
    assert_eq!(list_worktrees(&repo.dir).len(), 1);
    assert_eq!(
        text(
            &repo.find_session_worktree(&repo.dir, "s1").unwrap(),
            "slug"
        ),
        "half"
    );
}

#[tokio::test]
async fn a_registry_write_made_during_a_creation_is_kept() {
    let repo = Repo::new();
    repo.create_session_worktree(&repo.dir, input("old", "old"))
        .await
        .unwrap();
    let repo = slow_add(repo);
    let making = repo.create_session_worktree(&repo.dir, input("s1", "new"));
    let meanwhile = async {
        // Git has added the tree and has not yet returned.
        until(|| exists(format!("{}/.git", tree(&repo, "new")))).await;
        let old = repo.find_session_worktree(&repo.dir, "old").unwrap();
        repo.discard_fresh_session_worktree(&repo.dir, &old).await;
    };
    let (made, ()) = tokio::join!(making, meanwhile);
    made.unwrap();
    assert_eq!(sessions(&repo), ["s1"]);
}

#[tokio::test]
async fn records_the_commit_the_branch_was_cut_from_though_head_moved() {
    let repo = slow_add(Repo::new());
    let cut = repo.git(&["rev-parse", "HEAD"]);
    let making = repo.create_session_worktree(&repo.dir, input("s1", "moving"));
    let meanwhile = async {
        // Git has added the tree and has not yet returned.
        until(|| exists(format!("{}/.git", tree(&repo, "moving")))).await;
        repo.git(&["commit", "-q", "--allow-empty", "-m", "main moves on"]);
    };
    let (rec, ()) = tokio::join!(making, meanwhile);
    let rec = rec.unwrap();
    assert_eq!(text(&rec, "base"), cut);
    assert_eq!(repo.git(&["rev-parse", text(&rec, "branch")]), cut);
}

/// A tree whose maker left a marker behind.
fn half_made(repo: &Repo, slug: &str, pid: u32) {
    fs::create_dir_all(repo.path(".marvin/worktrees")).unwrap();
    let branch = format!("marvin/tab/{slug}");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "--lock",
        "-b",
        &branch,
        &tree(repo, slug),
        "HEAD",
    ]);
    write(
        &repo.dir,
        &format!(".marvin/worktrees/.creating-tab-{slug}.json"),
        &json!({ "pid": pid }).to_string(),
    );
}

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

#[tokio::test]
async fn the_next_sweep_takes_back_what_a_dead_process_left() {
    let repo = Repo::new();
    half_made(&repo, "dead", dead_pid());
    repo.reconcile(&repo.dir, later()).await.unwrap();
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(!exists(tree(&repo, "dead")));
    assert_eq!(repo.git(&["branch", "--list", "marvin/*"]), "");
    assert!(
        !repo
            .git(&["worktree", "list", "--porcelain"])
            .contains("tab-dead")
    );
    assert!(list_worktrees(&repo.dir).is_empty());
    assert!(markers(&repo).is_empty());
}

#[tokio::test]
async fn another_live_process_still_making_it_is_left_alone() {
    let repo = Repo::new();
    half_made(&repo, "theirs", std::os::unix::process::parent_id());
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(exists(format!("{}/README.md", tree(&repo, "theirs"))));
    assert_eq!(markers(&repo).len(), 1);
}

#[tokio::test]
async fn a_tree_a_session_runs_in_is_never_taken_back() {
    let repo = Repo::new();
    half_made(&repo, "lived", dead_pid());
    let seed = Seed {
        work_dir: repo.dir.clone(),
        tree: json!({"mode": "worktree", "slug": "lived", "path": tree(&repo, "lived"),
            "branch": "marvin/tab/lived", "base": repo.git(&["rev-parse", "HEAD"])}),
        posture: json!({"model": "m", "advisorModel": null, "personality": "ultron",
            "permissionStrategy": "auto", "thinkingMode": "high"}),
    };
    upsert_session_meta(
        &DataDir(repo.data.clone().into()),
        &slugify_work_dir(&repo.dir),
        "s1",
        seed,
        &[],
        0,
    )
    .unwrap()
    .unwrap();
    write(&tree(&repo, "lived"), "work.txt", "unsaved\n");
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(exists(format!("{}/work.txt", tree(&repo, "lived"))));
    assert!(markers(&repo).is_empty());
}

#[tokio::test]
async fn a_marker_can_name_no_branch_and_no_path_of_its_own() {
    let repo = Repo::new();
    fs::create_dir_all(repo.path(".marvin/worktrees")).unwrap();
    repo.git(&["branch", "precious"]);
    write(
        &repo.dir,
        ".marvin/worktrees/.creating-x.json",
        &json!({"pid": dead_pid(), "branch": "precious", "path": repo.dir}).to_string(),
    );
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(
        repo.git(&["branch", "--list", "precious"])
            .contains("precious")
    );
    assert!(Path::new(&repo.path("README.md")).exists());
}

#[tokio::test]
async fn an_implementers_tree_takes_the_same_path() {
    let repo = slow_add(Repo::new());
    let making = repo.create_worktree(&repo.dir, "build a thing");
    let meanwhile = async {
        until(|| exists(repo.path(".marvin/worktrees/build-a-thing/.git"))).await;
        assert!(repo.reconcile(&repo.dir, later()).await.unwrap().is_empty());
    };
    let (made, ()) = tokio::join!(making, meanwhile);
    assert_eq!(text(&made.unwrap(), "state"), "running");
}

#[tokio::test]
async fn removing_a_tree_leaves_nothing_behind() {
    let repo = Repo::new();
    let rec = repo
        .create_session_worktree(&repo.dir, input("s1", "gone"))
        .await
        .unwrap();
    repo.discard_fresh_session_worktree(&repo.dir, &rec).await;
    assert!(!exists(text(&rec, "path")));
    assert!(
        !repo
            .git(&["worktree", "list", "--porcelain"])
            .contains("tab-gone")
    );
    until(|| {
        fs::read_dir(repo.path(".marvin/worktrees"))
            .unwrap()
            .count()
            == 0
    })
    .await;
}

#[tokio::test]
async fn files_a_crash_left_half_deleted_go_with_the_next_sweep_without_a_line() {
    let repo = Repo::new();
    let trash = repo.path(".marvin/worktrees/.trash-tab-old-1");
    write(&trash, ".git", "gitdir: nowhere\n");
    assert!(repo.sweep(&repo.dir, later()).await.unwrap().is_empty());
    until(|| !exists(&trash)).await;
}

#[tokio::test]
async fn a_setup_that_fails_takes_the_whole_tree_back_before_any_record() {
    let repo = Repo::new();
    let failing = SessionInput {
        prepare: Some(Box::new(|_| Box::pin(async { Err("ENOSPC".to_string()) }))),
        ..input("s1", "no setup")
    };
    let why = repo
        .create_session_worktree(&repo.dir, failing)
        .await
        .unwrap_err();
    assert!(why.contains("ENOSPC"), "{why}");
    assert!(list_worktrees(&repo.dir).is_empty());
    assert_eq!(repo.git(&["branch", "--list", "marvin/*"]), "");
    assert!(!exists(tree(&repo, "no-setup")));
    assert!(markers(&repo).is_empty());
}
