//! `worktree-slow-git.test.ts`: a git call that did not answer is not an
//! answer.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use common::*;
use marvin_trees::Trees;
use marvin_trees::stop;
use marvin_trees::worktrees::{Record, list_worktrees, text};
use tokio::sync::watch;

/// An engine with a git in front of the real one that runs `script` when the
/// arguments match `pattern`.
fn stand_in(repo: &Repo, pattern: &str, script: &str) -> Trees {
    let real = run_in(&repo.dir, "/bin/sh", &["-c", "command -v git"]).unwrap();
    let bin = repo.root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let shim = bin.join("git");
    fs::write(
        &shim,
        format!("#!/bin/sh\ncase \"$*\" in {pattern}) {script};; esac\nexec '{real}' \"$@\"\n"),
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

async fn tree_with_a_draft(repo: &Repo) -> Record {
    let made = repo.create_worktree(&repo.dir, "quiet").await.unwrap();
    write(text(&made, "path"), "draft.txt", "not committed\n");
    made
}

#[tokio::test]
async fn commits_that_could_not_be_counted_are_not_an_empty_tree() {
    let repo = Repo::new();
    let made = repo.tab("s-count", None).await;
    let trees = stand_in(&repo, "*\"rev-list --count\"*", "kill -KILL $$");
    let all = trees.reconcile(&repo.dir, later()).await.unwrap();
    assert_eq!(text(&all[0], "slug"), text(&made, "slug"));
    assert_eq!(all[0]["dirty"], true);
    assert_ne!(text(&all[0], "state"), "empty");
}

#[tokio::test]
async fn a_worktree_list_that_failed_does_not_hide_uncommitted_work() {
    let repo = Repo::new();
    let made = tree_with_a_draft(&repo).await;
    let trees = stand_in(&repo, "*\"worktree list\"*", "exit 1");
    let all = trees.reconcile(&repo.dir, later()).await.unwrap();
    assert_eq!(all[0]["dirty"], true);
    let out = trees
        .remove_worktree(&repo.dir, text(&made, "slug"), false)
        .await
        .unwrap();
    assert!(
        out.refused
            .unwrap()
            .contains("uncommitted or untracked work")
    );
    assert!(exists(format!("{}/draft.txt", text(&made, "path"))));
}

#[tokio::test]
async fn a_branch_check_and_a_list_that_failed_keep_the_record() {
    let repo = Repo::new();
    let made = tree_with_a_draft(&repo).await;
    let trees = stand_in(
        &repo,
        "*\"worktree list\"*|*\"rev-parse --verify\"*",
        "kill -KILL $$",
    );
    trees.reconcile(&repo.dir, later()).await.unwrap();
    let kept = list_worktrees(&repo.dir)
        .into_iter()
        .find(|w| text(w, "slug") == text(&made, "slug"))
        .unwrap();
    // The record itself, not a second one adopted from the branch name.
    assert_eq!(kept.get("task"), made.get("task"));
}

/// The user merges a finished branch while git cannot say what is uncommitted.
#[tokio::test]
async fn a_status_or_a_diff_that_failed_is_not_a_free_checkout() {
    let repo = Repo::new();
    let made = repo.tab("s-merge", None).await;
    commit_in(text(&made, "path"), "new.txt", "new\n");
    repo.close("s-merge");
    write(&repo.dir, "README.md", "not committed\n");
    let head = repo.git(&["rev-parse", "HEAD"]);
    for (pattern, said) in [
        (
            "*\"status --porcelain --no-renames\"*",
            "uncommitted changes",
        ),
        ("*\"diff --name-only --no-renames\"*", "that branch changes"),
    ] {
        let trees = stand_in(&repo, pattern, "exit 128");
        let out = trees.merge_worktree(&repo.dir, text(&made, "slug")).await;
        assert!(!out.ok, "{}", out.message);
        assert!(out.message.contains(said), "{}", out.message);
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    }
    assert!(repo.merge_worktree(&repo.dir, text(&made, "slug")).await.ok);
}

#[tokio::test]
async fn a_rollback_does_not_delete_a_branch_git_could_not_look_up() {
    let repo = Repo::new();
    repo.git(&["branch", "marvin/task-kept"]);
    let trees = stand_in(
        &repo,
        "*\"show-ref\"*|*\"rev-parse --verify --quiet marvin/\"*",
        "kill -KILL $$",
    );
    assert!(trees.create_worktree(&repo.dir, "task-kept").await.is_err());
    repo.git(&["rev-parse", "--verify", "marvin/task-kept"]);
}

/// A repository with something to detect.
fn with_ignored_files() -> Repo {
    let repo = Repo::new();
    repo.commit(".gitignore", "node_modules/\n.env\n");
    write(&repo.dir, "node_modules/x/i.js", "");
    write(&repo.dir, ".env", "SECRET=1\n");
    repo
}

const SETUP: &str = ".marvin/worktree.json";

/// An empty detection as it was written before `gitAnswered`.
fn old(later: &str) -> String {
    format!(
        "{{\n  \"symlinkDirectories\": [],\n  \"copyIgnored\": [],\n  \"honorWorktreeInclude\": true,\n{later}  \"detected\": true\n}}\n"
    )
}

const LATER: [&str; 3] = [
    "",
    "  \"env\": {},\n",
    "  \"env\": {},\n  \"sparseExclude\": [],\n",
];

#[tokio::test]
async fn ignored_files_git_could_not_list_are_not_written_down_as_none() {
    for script in ["kill -KILL $$", "exit 128", "exec sleep 30"] {
        let repo = with_ignored_files();
        let trees = stand_in(&repo, "*\"--others --ignored\"*", script);
        let (config, detected, unanswered) = trees.read_or_detect_setup(&repo.dir).await;
        assert!(!detected && unanswered, "{script}");
        assert!(config.symlink_directories.is_empty() && config.copy_ignored.is_empty());
        assert!(!exists(repo.path(SETUP)));
        let (config, ..) = repo.read_or_detect_setup(&repo.dir).await;
        assert_eq!(config.symlink_directories, ["node_modules"]);
        assert!(read(&repo.dir, SETUP).ends_with("\"gitAnswered\": true\n}\n"));
    }
}

#[tokio::test]
async fn the_tabs_setup_says_that_git_did_not_answer() {
    let repo = with_ignored_files();
    let trees = stand_in(&repo, "*\"--others --ignored\"*", "exit 128");
    let made = trees
        .create_prepared_session_worktree(&repo.dir, "s-deaf", None, false)
        .await
        .unwrap();
    assert!(made.setup.git_unanswered && !made.detected);
    assert!(made.setup.symlinked.is_empty() && made.setup.copied.is_empty());
    assert_eq!(made.setup.value()["gitUnanswered"], true);
}

#[tokio::test]
async fn an_untouched_empty_detection_is_made_again_once() {
    for later in LATER {
        let repo = with_ignored_files();
        write(&repo.dir, SETUP, &old(later));
        let trees = stand_in(&repo, "*\"--others --ignored\"*", "exit 128");
        assert!(trees.read_or_detect_setup(&repo.dir).await.2);
        assert_eq!(read(&repo.dir, SETUP), old(later));
        let (config, detected, _) = repo.read_or_detect_setup(&repo.dir).await;
        assert!(detected);
        assert_eq!(config.symlink_directories, ["node_modules"]);
    }
}

#[tokio::test]
async fn an_empty_answer_is_saved_once_and_believed() {
    let repo = Repo::new();
    write(&repo.dir, SETUP, &old(""));
    assert!(repo.read_or_detect_setup(&repo.dir).await.1);
    assert!(!repo.read_or_detect_setup(&repo.dir).await.1);
}

#[tokio::test]
async fn an_edited_file_is_never_touched() {
    let other_bytes = old(LATER[1]).replace("true,", "false,");
    let unmarked = "{\"symlinkDirectories\":[],\"copyIgnored\":[]}".to_string();
    for (text, saved_again) in [(other_bytes, false), (unmarked, false), (old(""), true)] {
        let repo = with_ignored_files();
        write(&repo.dir, SETUP, &text);
        if saved_again {
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
            fs::File::options()
                .write(true)
                .open(repo.path(SETUP))
                .unwrap()
                .set_modified(later)
                .unwrap();
        }
        assert!(!repo.read_or_detect_setup(&repo.dir).await.1);
        assert_eq!(read(&repo.dir, SETUP), text);
    }
}

/// What a program that does not want to end does, with a child of its own.
fn stubborn(repo: &Repo) -> String {
    let root = repo.root.path().display();
    format!(
        "trap '' TERM; /bin/sh -c 'trap \"\" TERM; echo $$ > {root}/child; sleep 60' & sleep 60"
    )
}

async fn appears(path: &std::path::Path) {
    for _ in 0..400 {
        if fs::read_to_string(path).is_ok_and(|t| t.ends_with('\n')) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{} never came", path.display());
}

fn runs(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// ADR-0151: at whatever step a stop finds it, a tree that is being made is
/// taken back, and what ignores the polite end is killed with its children.
#[tokio::test]
async fn a_stop_takes_back_a_tree_that_is_being_made() {
    let repo = Repo::new();
    for step in [
        "*\"rev-parse HEAD\"*",
        "*\"worktree add\"*",
        "*read-tree*",
        "*update-index*",
        "*\"hook run\"*",
    ] {
        let trees = stand_in(&repo, step, &stubborn(&repo));
        let child = repo.root.path().join("child");
        let _ = fs::remove_file(&child);
        let stop = watch::Sender::new(false);
        let making = stop::until_stopped(
            stop.subscribe(),
            trees.create_prepared_session_worktree(&repo.dir, "s-stop", None, false),
        );
        let (made, since) = tokio::join!(making, async {
            appears(&child).await;
            stop.send_replace(true);
            Instant::now()
        });
        assert!(made.is_err(), "{step}");
        assert!(since.elapsed() < Duration::from_secs(5), "{step}");
        let pid = fs::read_to_string(&child).unwrap();
        assert!(!runs(pid.trim()), "{step}: its child still runs");
        assert_eq!(repo.git(&["branch", "--list", "marvin/*"]), "", "{step}");
        assert_eq!(repo.git(&["worktree", "list"]).lines().count(), 1, "{step}");
        assert!(list_worktrees(&repo.dir).is_empty(), "{step}");
        let left: Vec<_> = fs::read_dir(format!("{}/.marvin/worktrees", repo.dir))
            .map(|d| d.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        assert!(
            !left.iter().any(|n: &std::ffi::OsString| {
                let n = n.to_string_lossy();
                n.starts_with("tab-") || n.contains("creating")
            }),
            "{step}: {left:?}"
        );
    }
    repo.tab("s-stop", None).await;
}

#[tokio::test]
async fn a_whole_step_is_not_ended_and_nothing_starts_after_a_stop() {
    let repo = Repo::new();
    let trees = stand_in(&repo, "*symbolic-ref*", "sleep 1; echo done; exit 0");
    let stop = watch::Sender::new(false);
    let begun = Instant::now();
    let (whole, after) = stop::until_stopped(stop.subscribe(), async {
        let one = trees.git().run(&repo.dir, &["symbolic-ref", "HEAD"]);
        let (whole, ()) = tokio::join!(stop::whole(one), async {
            stop.send_replace(true);
        });
        (
            whole,
            trees.git().run(&repo.dir, &["rev-parse", "HEAD"]).await,
        )
    })
    .await;
    assert_eq!(whole.unwrap(), "done");
    assert!(begun.elapsed() >= Duration::from_secs(1));
    assert!(after.unwrap_err().message.starts_with("stopped"));
}
