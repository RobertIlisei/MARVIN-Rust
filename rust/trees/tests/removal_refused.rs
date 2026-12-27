//! `worktree-removal-refused.test.ts`: a removal is reported only when the
//! folder is gone.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::*;
use marvin_trees::Trees;
use marvin_trees::lifecycle::SweepOutcome;
use marvin_trees::worktrees::{Record, list_worktrees, text};

async fn task(repo: &Repo, name: &str) -> Record {
    repo.create_worktree(&repo.dir, name).await.unwrap()
}

async fn closed_tab(repo: &Repo, session: &str) -> Record {
    let made = repo.tab(session, None).await;
    write(text(&made, "path"), "draft.txt", "not committed\n");
    repo.close(session);
    made
}

fn lock(repo: &Repo, made: &Record) {
    repo.git(&[
        "worktree",
        "lock",
        "--reason",
        "keep me",
        text(made, "path"),
    ]);
}

/// What `git worktree prune` leaves of a folder it took for gone: no entry,
/// `.git` still there.
fn forget(made: &Record) {
    let admin = read(text(made, "path"), ".git").replace("gitdir: ", "");
    fs::remove_dir_all(admin.trim()).unwrap();
}

fn record(repo: &Repo, made: &Record) -> Option<Record> {
    list_worktrees(&repo.dir)
        .into_iter()
        .find(|w| text(w, "slug") == text(made, "slug"))
}

/// An engine with a git in front of the real one that runs `script` for
/// `worktree remove`.
fn git_that_refuses(repo: &Repo, script: &str) -> Trees {
    let real = run_in(&repo.dir, "/bin/sh", &["-c", "command -v git"]).unwrap();
    let bin = repo.root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let shim = bin.join("git");
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\nif [ \"$1 $2\" = \"worktree remove\" ]; then {script}; fi\nexec '{real}' \"$@\"\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = environment(&repo.dir);
    for (name, value) in &mut env {
        if name == "PATH" {
            *value = format!("{}:{value}", bin.display());
        }
    }
    repo.restarted(env)
}

fn row<'a>(rows: &'a [SweepOutcome], slug: &str) -> &'a SweepOutcome {
    rows.iter().find(|r| r.slug == slug).unwrap()
}

fn not_removed(made: &Record, at: &str, why: &str) -> String {
    format!(
        "{} was not removed: its checkout is still at {at}. {why}",
        text(made, "slug")
    )
}

#[tokio::test]
async fn a_locked_tree_stays_with_its_record_and_gits_reason() {
    let repo = Repo::new();
    let made = task(&repo, "locked").await;
    write(text(&made, "path"), "draft.txt", "not committed\n");
    lock(&repo, &made);
    let out = repo
        .remove_worktree(&repo.dir, text(&made, "slug"), true)
        .await
        .unwrap();
    assert!(out.removed.is_none());
    let why = "git says: cannot remove a locked working tree, lock reason: keep me";
    assert_eq!(
        out.refused,
        Some(not_removed(&made, text(&made, "path"), why))
    );
    assert_eq!(read(text(&made, "path"), "draft.txt"), "not committed\n");
    assert!(record(&repo, &made).is_some());
}

#[tokio::test]
async fn discarding_a_locked_tree_fails_and_keeps_the_branch() {
    let repo = Repo::new();
    let made = closed_tab(&repo, "s-locked").await;
    lock(&repo, &made);
    let (ok, message) = repo
        .discard_worktree(&repo.dir, text(&made, "slug"))
        .await
        .unwrap();
    assert!(!ok);
    assert!(message.contains("git says: cannot remove a locked working tree"));
    assert!(exists(format!("{}/draft.txt", text(&made, "path"))));
    repo.git(&["rev-parse", "--verify", text(&made, "branch")]);
    assert!(record(&repo, &made).is_some());
}

#[tokio::test]
async fn with_a_pruned_entry_neither_removal_nor_discard_claims_success() {
    let repo = Repo::new();
    let made = closed_tab(&repo, "s-pruned").await;
    forget(&made);
    let removed = repo
        .remove_worktree(&repo.dir, text(&made, "slug"), true)
        .await
        .unwrap();
    let (_, discarded) = repo
        .discard_worktree(&repo.dir, text(&made, "slug"))
        .await
        .unwrap();
    for message in [removed.refused.unwrap(), discarded] {
        let said = not_removed(&made, text(&made, "path"), "git says: ");
        assert!(message.starts_with(&said), "{message}");
        assert!(message.contains("is not a working tree"), "{message}");
    }
    assert!(exists(format!("{}/draft.txt", text(&made, "path"))));
    repo.git(&["rev-parse", "--verify", text(&made, "branch")]);
    assert!(record(&repo, &made).is_some());
}

#[tokio::test]
async fn the_sweep_keeps_a_locked_spent_tree_and_a_pruned_one() {
    let repo = Repo::new();
    let locked = task(&repo, "spent-locked").await;
    let pruned = task(&repo, "spent-pruned").await;
    lock(&repo, &locked);
    forget(&pruned);
    let rows = repo.sweep(&repo.dir, later()).await.unwrap();
    for made in [&locked, &pruned] {
        let row = row(&rows, text(made, "slug"));
        assert!(!row.removed_checkout && !row.deleted_branch);
        assert!(row.reason.starts_with("kept — "), "{}", row.reason);
        assert!(exists(format!("{}/README.md", text(made, "path"))));
        assert!(record(&repo, made).is_some());
    }
}

#[tokio::test]
async fn a_git_that_says_nothing_still_gets_a_reason() {
    for (script, why) in [
        ("kill -TERM $$", "git was stopped by signal SIGTERM"),
        ("exit 3", "git gave no reason (exit code 3)"),
    ] {
        let repo = Repo::new();
        let made = task(&repo, "silent").await;
        let out = git_that_refuses(&repo, script)
            .remove_worktree(&repo.dir, text(&made, "slug"), true)
            .await
            .unwrap();
        assert_eq!(
            out.refused,
            Some(not_removed(&made, text(&made, "path"), why))
        );
        assert!(exists(format!("{}/README.md", text(&made, "path"))));
    }
}

#[tokio::test]
async fn a_folder_recreated_while_git_refused_does_not_cost_the_checkout() {
    let repo = Repo::new();
    let made = task(&repo, "raced").await;
    let path = text(&made, "path").to_string();
    write(&path, "draft.txt", "not committed\n");
    let script =
        format!("mkdir -p '{path}/out' && : > '{path}/out/x'; echo 'fatal: no' >&2; exit 128");
    let out = git_that_refuses(&repo, &script)
        .remove_worktree(&repo.dir, text(&made, "slug"), true)
        .await
        .unwrap();
    let kept = fs::read_dir(repo.path(".marvin/worktrees"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with(".kept-"))
        .unwrap();
    let at = repo.path(&format!(".marvin/worktrees/{kept}"));
    assert_eq!(out.refused, Some(not_removed(&made, &at, "git says: no")));
    for _ in 0..2 {
        let rows = repo.sweep(&repo.dir, later()).await.unwrap();
        assert!(row(&rows, &kept).reason.contains(&at));
    }
    assert_eq!(read(&at, "draft.txt"), "not committed\n");
}

#[tokio::test]
async fn a_normal_removal_still_removes_and_says_so() {
    let repo = Repo::new();
    let made = task(&repo, "plain").await;
    let out = repo
        .remove_worktree(&repo.dir, text(&made, "slug"), true)
        .await
        .unwrap();
    assert_eq!(
        out.removed.map(|r| text(&r, "slug").to_string()),
        Some(text(&made, "slug").to_string())
    );
    assert!(!exists(text(&made, "path")));
    assert!(record(&repo, &made).is_none());
    let tab = closed_tab(&repo, "s-plain").await;
    let (ok, _) = repo
        .discard_worktree(&repo.dir, text(&tab, "slug"))
        .await
        .unwrap();
    assert!(ok);
    assert!(!exists(text(&tab, "path")));
}
