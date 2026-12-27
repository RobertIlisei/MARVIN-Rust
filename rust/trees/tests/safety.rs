//! The cases of the original's `trees-safety.test.ts`: what a worktree or a
//! reject must never destroy. "Outside" is inside the same temp folder.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use common::*;
use marvin_base::js;
use marvin_trees::Trees;
use marvin_trees::checkpoints::Key;
use marvin_trees::worktrees::{list_worktrees, text};
use serde_json::{Value, json};

fn outside(repo: &Repo) -> String {
    let dir = format!("{}/outside", paths_of(repo));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn paths_of(repo: &Repo) -> String {
    repo.dir.trim_end_matches("/repo").to_string()
}

/// An engine whose `git status` fails, as on a machine too loaded to answer.
fn status_fails(repo: &Repo) -> Trees {
    let top = paths_of(repo);
    let real = run_in(&top, "which", &["git"]).unwrap();
    write(
        &top,
        "shim/git",
        &format!(
            "#!/bin/sh\nfor a in \"$@\"; do if [ \"$a\" = status ]; then echo 'fatal: timed out' >&2; exit 128; fi; done\nexec \"{real}\" \"$@\"\n"
        ),
    );
    fs::set_permissions(format!("{top}/shim/git"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = environment(&top);
    for (name, value) in &mut env {
        if name == "PATH" {
            *value = format!("{top}/shim:{value}");
        }
    }
    repo.restarted(env)
}

fn dead_marker(repo: &Repo, name: &str) {
    write(
        &repo.dir,
        &format!(".marvin/worktrees/{name}"),
        "{\"pid\":999999}",
    );
}

#[tokio::test]
async fn a_marker_beside_a_recorded_tree_takes_nothing_back() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "keep me").await.unwrap();
    write(text(&made, "path"), "work.txt", "unsaved\n");
    dead_marker(&repo, ".creating-keep-me.json");
    let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert!(!exists(
        repo.path(".marvin/worktrees/.creating-keep-me.json")
    ));
    assert!(exists(format!("{}/work.txt", text(&made, "path"))));
    assert_eq!(swept.len(), 1);
    assert_ne!(swept[0].state, "leftover");
}

#[tokio::test]
async fn a_linked_marvin_folder_loses_nothing_and_the_sweep_says_why() {
    for linked in [".marvin", ".marvin/worktrees"] {
        let repo = Repo::new();
        let out = outside(&repo);
        let theirs = if linked == ".marvin" {
            "worktrees/theirs/file"
        } else {
            fs::create_dir_all(repo.path(".marvin")).unwrap();
            "theirs/file"
        };
        write(&out, theirs, "mine\n");
        symlink(&out, repo.path(linked)).unwrap();
        let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
        assert!(
            exists(repo.path(".marvin/worktrees/theirs/file")),
            "{linked}"
        );
        assert_eq!(swept.len(), 1, "{linked}");
        assert_eq!(
            swept[0].reason,
            format!(
                "kept — {linked} is a link, so MARVIN does not delete folders behind it; delete {} yourself if it is not needed",
                repo.path(".marvin/worktrees/theirs")
            )
        );
        assert!(!swept[0].removed_checkout);
    }
}

fn foreign_record(repo: &Repo) -> String {
    let path = format!("{}/mine", outside(repo));
    repo.git(&["worktree", "add", "-q", "-b", "marvin/mine", &path]);
    let epoch = "1970-01-01T00:00:00.000Z";
    let record = json!({"slug": "mine", "path": path, "branch": "marvin/mine",
        "base": repo.git(&["rev-parse", "HEAD"]), "createdAt": epoch, "task": "t",
        "kind": "session", "finishedAt": epoch});
    write(
        &repo.dir,
        ".marvin/worktrees.json",
        &json!({"worktrees": [record]}).to_string(),
    );
    path
}

#[tokio::test]
async fn a_record_that_points_outside_is_kept_and_refused() {
    let repo = Repo::new();
    let path = foreign_record(&repo);
    let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert_eq!(
        swept[0].reason,
        "kept — its checkout is outside .marvin/worktrees; remove it with `git worktree remove`"
    );
    let refusal = format!(
        "{path} is outside .marvin/worktrees, so MARVIN does not delete it. Remove it yourself with `git worktree remove`."
    );
    let dropped = repo.remove_worktree(&repo.dir, "mine", true).await.unwrap();
    assert!(dropped.removed.is_none());
    assert_eq!(dropped.refused.as_deref(), Some(refusal.as_str()));
    let discarded = repo.discard_worktree(&repo.dir, "mine").await.unwrap();
    assert_eq!(discarded, (false, refusal));
    assert!(exists(format!("{path}/README.md")));
    assert_eq!(list_worktrees(&repo.dir).len(), 1);
}

#[tokio::test]
async fn a_status_that_fails_is_not_read_as_clean() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "busy").await.unwrap();
    let path = text(&made, "path").to_string();
    write(&path, "work.txt", "unsaved\n");
    let blind = status_fails(&repo);
    assert!(blind.worktree_has_work(&path).await);
    let all = blind.reconcile(&repo.dir, js::now_ms()).await.unwrap();
    assert_eq!(all[0].get("dirty"), Some(&Value::Bool(true)));
    let swept = blind.sweep(&repo.dir, later()).await.unwrap();
    assert!(exists(format!("{path}/work.txt")));
    assert_eq!(
        swept[0].reason,
        "kept — the checkout holds uncommitted or untracked work, or git could not say"
    );
}

#[tokio::test]
async fn work_written_after_the_reconcile_keeps_the_checkout() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "late").await.unwrap();
    let before = repo.reconcile(&repo.dir, later()).await.unwrap();
    write(text(&made, "path"), "work.txt", "unsaved\n");
    let swept = repo.sweep_reconciled(&repo.dir, &before).await.unwrap();
    assert!(exists(format!("{}/work.txt", text(&made, "path"))));
    assert_eq!(
        swept[0].reason,
        "kept — the checkout holds uncommitted or untracked work"
    );
}

#[tokio::test]
async fn commits_on_a_detached_head_keep_the_checkout() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "loose").await.unwrap();
    let path = text(&made, "path").to_string();
    git_in(&path, &["checkout", "-q", "--detach"]);
    commit_in(&path, "README.md", "two\n");
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(exists(&path));
    assert_eq!(
        swept[0].reason,
        "kept — its HEAD holds commits that no branch has"
    );
}

#[tokio::test]
async fn a_folder_deleted_by_hand_is_still_reclaimed() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "finder").await.unwrap();
    let path = text(&made, "path").to_string();
    fs::remove_dir_all(&path).unwrap();
    assert!(!repo.worktree_has_work(&path).await);
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(swept[0].deleted_branch);
}

#[tokio::test]
async fn drop_refuses_what_nothing_else_has_and_force_still_removes() {
    for what in ["untracked", "edit", "detached", "no status"] {
        let repo = Repo::new();
        let made = repo.create_worktree(&repo.dir, "held").await.unwrap();
        let path = text(&made, "path").to_string();
        let mut engine = repo.restarted(environment(&paths_of(&repo)));
        match what {
            "untracked" => write(&path, "new.txt", "n\n"),
            "edit" => write(&path, "README.md", "two\n"),
            "detached" => {
                git_in(&path, &["checkout", "-q", "--detach"]);
                git_in(&path, &["commit", "-q", "--allow-empty", "-m", "only here"]);
            }
            _ => engine = status_fails(&repo),
        }
        let why = if what == "detached" {
            "commits on a detached HEAD that no branch has"
        } else {
            "uncommitted or untracked work in its checkout (or git could not say)"
        };
        let out = engine
            .remove_worktree(&repo.dir, "held", false)
            .await
            .unwrap();
        assert_eq!(
            out.refused,
            Some(format!(
                "held has {why}, so it was not removed. Commit it on a branch first; to throw it away, remove it with force."
            )),
            "{what}"
        );
        assert!(exists(&path));
        let out = engine
            .remove_worktree(&repo.dir, "held", true)
            .await
            .unwrap();
        assert!(out.removed.is_some(), "{what}");
        assert!(!exists(&path), "{what}");
    }
}

#[tokio::test]
async fn reject_leaves_the_file_when_the_pre_image_cannot_be_read_or_the_path_leads_out() {
    let repo = Repo::new();
    let out = outside(&repo);
    let key = Key {
        project_id: "safety".into(),
        session_id: "s-reject".into(),
    };
    let touch = |rel: &str| {
        repo.record_pre_image(&key, &repo.dir, "t", &repo.path(rel))
            .unwrap();
    };

    // A pre-image that is gone: the file stays, listed with nothing to show.
    write(&repo.dir, "lost.txt", "before\n");
    touch("lost.txt");
    write(&repo.dir, "lost.txt", "agent\n");
    fs::remove_dir_all(format!("{}/checkpoints/safety/s-reject/blobs", repo.data)).unwrap();
    assert_eq!(repo.list_changes(&key)[0]["status"], "modified");
    assert_eq!(
        repo.diff_file(&key, "lost.txt").unwrap()["hunks"],
        json!([])
    );
    assert!(!repo.reject_file(&key, "lost.txt"));
    assert!(!repo.reject_hunk(&key, "lost.txt", 0));
    assert_eq!(
        fs::read_to_string(repo.path("lost.txt")).unwrap(),
        "agent\n"
    );
    assert!(repo.accept_file(&key, "lost.txt"));

    // Two files that decode to the same text still differ.
    fs::write(repo.path("b.bin"), [0xe9]).unwrap();
    touch("b.bin");
    fs::write(repo.path("b.bin"), [0xe8]).unwrap();
    assert_eq!(repo.list_changes(&key).len(), 1);
    assert!(!repo.reject_hunk(&key, "b.bin", 0));
    assert!(repo.reject_file(&key, "b.bin"));
    assert_eq!(fs::read(repo.path("b.bin")).unwrap(), [0xe9]);

    // A link to a file, and to nothing yet, outside the checkout.
    for (name, there) in [("one", true), ("two", false)] {
        let target = format!("{out}/{name}");
        if there {
            fs::write(&target, "theirs\n").unwrap();
        }
        write(&repo.dir, name, "before\n");
        touch(name);
        fs::remove_file(repo.path(name)).unwrap();
        symlink(&target, repo.path(name)).unwrap();
        assert!(!repo.reject_file(&key, name), "{name}");
        assert!(!repo.reject_hunk(&key, name, 0), "{name}");
        assert_eq!(fs::read_to_string(&target).ok().is_some(), there);
    }

    // A link that was not there before is not deleted in place of the write.
    touch("made.txt");
    symlink(repo.path("README.md"), repo.path("made.txt")).unwrap();
    assert!(!repo.reject_file(&key, "made.txt"));
    assert!(fs::symlink_metadata(repo.path("made.txt")).is_ok());

    // A folder that became a link out.
    touch("sub/new.txt");
    write(&out, "new.txt", "theirs\n");
    symlink(&out, repo.path("sub")).unwrap();
    assert!(!repo.reject_file(&key, "sub/new.txt"));
    assert!(exists(format!("{out}/new.txt")));

    // Something that is there and is no regular file: listed, no hunks.
    write(&repo.dir, "was.txt", "before\n");
    touch("was.txt");
    fs::remove_file(repo.path("was.txt")).unwrap();
    fs::create_dir(repo.path("was.txt")).unwrap();
    let listed = repo.list_changes(&key);
    let row = listed.iter().find(|r| r["path"] == "was.txt").unwrap();
    assert_eq!(
        (row["status"].as_str(), row["deletions"].as_u64()),
        (Some("modified"), Some(0))
    );
    assert!(!repo.accept_hunk(&key, "was.txt", 0));
    assert!(!repo.reject_file(&key, "was.txt"));
}

#[tokio::test]
async fn an_oversized_registry_or_config_is_not_read() {
    let repo = Repo::new();
    let pad = " ".repeat(17 * 1024 * 1024);
    write(
        &repo.dir,
        ".marvin/worktrees.json",
        &format!("{{\"worktrees\":[{{\"slug\":\"x\"}}]}}{pad}"),
    );
    write(
        &repo.dir,
        ".marvin/worktree.json",
        &format!(
            "{{\"symlinkDirectories\":[\"dep\"]}}{}",
            " ".repeat(257 * 1024)
        ),
    );
    assert!(list_worktrees(&repo.dir).is_empty());
    assert!(
        marvin_trees::setup::read_setup_config(&repo.dir)
            .symlink_directories
            .is_empty()
    );
}

/// The original makes the folder again and writes the file into it: a
/// directory under `.marvin/worktrees` that is no checkout.
#[tokio::test]
async fn reject_makes_nothing_in_a_checkout_that_is_gone() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "gone").await.unwrap();
    let path = text(&made, "path").to_string();
    let key = Key {
        project_id: "safety".into(),
        session_id: "s-gone".into(),
    };
    repo.record_pre_image(&key, &path, "t", &format!("{path}/README.md"))
        .unwrap();
    fs::remove_dir_all(&path).unwrap();
    assert!(!repo.reject_file(&key, "README.md"));
    assert!(!exists(&path));
}

#[tokio::test]
async fn a_forced_removals_card_says_which_tree_and_what_is_lost() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "try it").await.unwrap();
    let (slug, path) = (text(&made, "slug"), text(&made, "path"));
    let branch = text(&made, "branch");
    let lost = |count: &str| {
        format!(
            "Checkout {path}, branch {branch} (the branch is kept). Its uncommitted work{count} is lost, as are commits on a detached HEAD."
        )
    };
    assert_eq!(
        repo.removal_loses(&repo.dir, slug).await,
        lost(" (0 changed files now)")
    );
    write(path, "new.ts", "x\n");
    assert_eq!(
        repo.removal_loses(&repo.dir, slug).await,
        lost(" (1 changed file now)")
    );
    write(path, "other.ts", "x\n");
    assert_eq!(
        repo.removal_loses(&repo.dir, slug).await,
        lost(" (2 changed files now)")
    );
    assert_eq!(
        status_fails(&repo).removal_loses(&repo.dir, slug).await,
        lost("")
    );
    assert_eq!(
        repo.removal_loses(&repo.dir, "nope").await,
        "No worktree of that name is registered."
    );
}

#[tokio::test]
async fn a_queue_that_cannot_be_read_keeps_every_merged_branch() {
    let repo = Repo::new();
    let made = repo.create_worktree(&repo.dir, "waited for").await.unwrap();
    let branch = text(&made, "branch").to_string();
    commit_in(text(&made, "path"), "work.ts", "x\n");
    repo.git(&["merge", "-q", "--no-ff", "-m", "integrate", &branch]);
    let slug = marvin_base::projects::slugify_work_dir(&repo.dir);
    let queue = format!("supervisor/{slug}/queue.json");
    let here = || !repo.git(&["branch", "--list", &branch]).is_empty();

    for damaged in ["", "{\"entries\":[", "{\"entries\":{}}", "[]"] {
        write(&repo.data, &queue, damaged);
        let swept = repo.sweep(&repo.dir, later()).await.unwrap();
        assert!(here(), "{damaged:?}");
        assert!(swept.iter().all(|s| !s.deleted_branch), "{damaged:?}");
        assert!(
            swept[0]
                .reason
                .ends_with("kept, the supervisor queue cannot be read"),
            "{}",
            swept[0].reason
        );
    }

    write(&repo.data, &queue, "{\"entries\":[]}");
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(swept[0].deleted_branch, "{}", swept[0].reason);
    assert!(!here());
}

#[tokio::test]
async fn a_registry_that_cannot_be_read_removes_nothing() {
    let repo = Repo::new();
    let made = repo
        .create_worktree(&repo.dir, "still going")
        .await
        .unwrap();
    repo.bind_task(&repo.dir, text(&made, "path"), "task-1")
        .unwrap();
    let other = repo.create_worktree(&repo.dir, "half made").await.unwrap();
    repo.bind_task(&repo.dir, text(&other, "path"), "task-2")
        .unwrap();
    write(text(&other, "path"), "work.txt", "unsaved\n");
    dead_marker(&repo, ".creating-half-made.json");
    write(&repo.dir, ".marvin/worktrees.json", "{\"worktrees\":[");

    for _ in 0..2 {
        assert!(repo.sweep(&repo.dir, later()).await.unwrap().is_empty());
        assert!(exists(text(&made, "path")));
        assert!(exists(format!("{}/work.txt", text(&other, "path"))));
        assert!(
            !repo
                .git(&["branch", "--list", text(&made, "branch")])
                .is_empty()
        );
        assert_eq!(
            read(&repo.dir, ".marvin/worktrees.json"),
            "{\"worktrees\":["
        );
    }
}
