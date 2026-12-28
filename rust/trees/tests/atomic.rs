//! `worktree-atomic.test.ts`: a tab gets its whole tree or none.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::*;
use marvin_trees::Trees;
use marvin_trees::clone::is_disk_full;
use marvin_trees::setup::{read_setup_config, safe_sparse_path};
use marvin_trees::worktrees::{list_worktrees, text};
use serde_json::{Value, json};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

fn repo() -> Repo {
    let repo = Repo::new();
    write(&repo.dir, "docs/large-samples/big.pdf", "pdf\n");
    write(&repo.dir, "docs/guide.md", "guide\n");
    write(&repo.dir, "src/a.ts", "a\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "files"]);
    repo
}

/// An engine whose `git` is the script, with `$REAL` the real one.
fn shimmed(repo: &Repo, script: &str, floor: &str) -> Trees {
    let real = run_in(&repo.dir, "which", &["git"]).unwrap();
    let dir = format!(
        "{}/shim",
        fs::canonicalize(repo.root.path()).unwrap().display()
    );
    fs::create_dir_all(&dir).unwrap();
    let shim = format!("{dir}/git");
    fs::write(
        &shim,
        format!("#!/bin/sh\nREAL=\"{real}\"\n{script}\nexec \"$REAL\" \"$@\"\n"),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = environment(&repo.dir);
    for (key, value) in &mut env {
        if key == "PATH" {
            *value = format!("{dir}:{value}");
        }
    }
    env.push(("MARVIN_WORKTREE_MIN_FREE_GB".into(), floor.into()));
    repo.restarted(env)
}

fn failing(subcommand: &str) -> String {
    format!(
        "for a in \"$@\"; do if [ \"$a\" = \"{subcommand}\" ]; then echo 'fatal: could not write: No space left on device' >&2; exit 128; fi; done"
    )
}

async fn prepared(
    trees: &Trees,
    dir: &str,
    session: &str,
    title: &str,
) -> Result<marvin_trees::setup::Prepared, String> {
    trees
        .create_prepared_session_worktree(dir, session, Some(title), false)
        .await
}

fn branches(repo: &Repo, pattern: &str) -> String {
    repo.git(&["branch", "--list", pattern])
}

fn main_is_untouched(repo: &Repo) {
    assert_eq!(
        repo.git(&[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            ".",
            ":!.marvin"
        ]),
        ""
    );
    assert_eq!(repo.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
}

fn nothing_left(repo: &Repo, slug: &str) {
    assert!(list_worktrees(&repo.dir).is_empty());
    assert_eq!(branches(repo, "marvin/*"), "");
    assert!(!exists(repo.path(&format!(".marvin/worktrees/{slug}"))));
    let listed = repo.git(&["worktree", "list", "--porcelain"]);
    assert_eq!(
        listed
            .lines()
            .filter(|l| l.starts_with("worktree "))
            .count(),
        1
    );
    main_is_untouched(repo);
}

#[tokio::test]
async fn a_failing_worktree_add_says_why_and_leaves_nothing() {
    let repo = repo();
    let trees = shimmed(&repo, &failing("worktree"), "0");
    let why = prepared(&trees, &repo.dir, "s-full", "full disk")
        .await
        .err()
        .unwrap();
    assert!(why.contains("No space left on device"), "{why}");
    nothing_left(&repo, "tab-full-disk");
}

#[tokio::test]
async fn a_failure_after_the_add_rolls_the_whole_tree_back() {
    let repo = repo();
    write(
        &repo.dir,
        ".marvin/worktree.json",
        r#"{"sparseExclude":["docs/large-samples"]}"#,
    );
    let trees = shimmed(&repo, &failing("sparse-checkout"), "0");
    let why = prepared(&trees, &repo.dir, "s-mid", "mid failure")
        .await
        .err()
        .unwrap();
    assert!(why.contains("No space left"), "{why}");
    nothing_left(&repo, "tab-mid-failure");
}

#[tokio::test]
async fn refuses_below_the_free_space_floor_naming_both_numbers_and_the_knobs() {
    let repo = repo();
    let trees = shimmed(&repo, "", "999999");
    let why = prepared(&trees, &repo.dir, "s-low", "low disk")
        .await
        .err()
        .unwrap();
    for part in [
        "not enough free disk space",
        "GB free, at least 999999.0 GB required",
        "MARVIN_WORKTREE_MIN_FREE_GB",
    ] {
        assert!(why.contains(part), "{why}");
    }
    assert!(list_worktrees(&repo.dir).is_empty());
    assert_eq!(branches(&repo, "marvin/*"), "");
}

#[tokio::test]
async fn an_implementers_worktree_is_atomic_and_floor_checked_too() {
    let repo = repo();
    let why = shimmed(&repo, &failing("worktree"), "0")
        .create_worktree(&repo.dir, "do a thing")
        .await
        .unwrap_err();
    assert!(why.contains("No space left"), "{why}");
    assert!(list_worktrees(&repo.dir).is_empty());
    assert_eq!(branches(&repo, "marvin/*"), "");
    let why = shimmed(&repo, "", "999999")
        .create_worktree(&repo.dir, "do a thing")
        .await
        .unwrap_err();
    assert!(why.contains("not enough free disk space"), "{why}");
    let made = shimmed(&repo, "", "0")
        .create_worktree(&repo.dir, "do a thing")
        .await
        .unwrap();
    assert_eq!(text(&made, "state"), "running");
}

#[test]
fn the_floor_env_wins_over_the_project_the_project_over_the_default() {
    let repo = Repo::new();
    let with = |value: Option<&str>| {
        let mut env = environment(&repo.dir);
        env.extend(value.map(|v| ("MARVIN_WORKTREE_MIN_FREE_GB".to_string(), v.to_string())));
        repo.restarted(env)
    };
    let bare = with(None);
    assert_eq!(bare.min_free_bytes(None), 10.0 * GB);
    assert_eq!(bare.min_free_bytes(Some(2.0)), 2.0 * GB);
    assert_eq!(bare.min_free_bytes(Some(f64::NAN)), 10.0 * GB);
    assert_eq!(with(Some("1")).min_free_bytes(Some(2.0)), GB);
    assert_eq!(with(Some("garbage")).min_free_bytes(Some(2.0)), 2.0 * GB);
    assert_eq!(with(Some("")).min_free_bytes(None), 10.0 * GB);
}

#[tokio::test]
async fn setup_is_best_effort_per_entry_except_a_full_disk() {
    assert!(is_disk_full("ENOSPC: no space left on device"));
    assert!(is_disk_full("EDQUOT"));
    assert!(!is_disk_full("EACCES: permission denied"));
    let repo = repo();
    fs::create_dir(repo.path("deps")).unwrap();
    let mut config = read_setup_config(&repo.dir);
    config.symlink_directories = vec!["deps".into(), "nope".into()];
    let report = repo
        .prepare_setup(&repo.dir, &repo.path("missing-wt"), &config)
        .await
        .unwrap();
    assert!(
        report.skipped.iter().any(|(path, _)| path == "nope"),
        "{report:?}"
    );
}

fn configured(repo: &Repo, config: Value) {
    write(&repo.dir, ".marvin/worktree.json", &config.to_string());
}

#[tokio::test]
async fn sparse_exclude_leaves_the_directory_out_and_the_tree_is_clean() {
    let repo = repo();
    configured(&repo, json!({"sparseExclude": ["docs/large-samples"]}));
    let made = prepared(&repo, &repo.dir, "s-sparse", "sparse tab")
        .await
        .unwrap();
    assert_eq!(made.sparse_exclude, ["docs/large-samples"]);
    let path = text(&made.record, "path");
    assert!(!exists(format!("{path}/docs/large-samples")));
    assert!(exists(format!("{path}/docs/guide.md")));
    assert!(exists(format!("{path}/src/a.ts")));
    assert_eq!(git_in(path, &["status", "--porcelain"]), "");
    assert!(exists(repo.path("docs/large-samples/big.pdf")));
    assert!(
        !repo
            .git(&["status", "--porcelain"])
            .contains("large-samples")
    );
}

#[tokio::test]
async fn sparse_commits_and_merges_still_work() {
    let repo = repo();
    configured(&repo, json!({"sparseExclude": ["docs/large-samples"]}));
    let made = prepared(&repo, &repo.dir, "s-merge", "merge tab")
        .await
        .unwrap();
    let path = text(&made.record, "path");
    write(path, "src/b.ts", "b\n");
    git_in(path, &["add", "-A"]);
    git_in(path, &["commit", "-qm", "add b"]);
    assert!(
        git_in(path, &["ls-tree", "-r", "--name-only", "HEAD"])
            .contains("docs/large-samples/big.pdf")
    );
    let out = repo
        .merge_worktree(&repo.dir, text(&made.record, "slug"))
        .await;
    assert!(out.ok, "{}", out.message);
    assert_eq!(read(&repo.dir, "src/b.ts"), "b\n");
    assert_eq!(read(&repo.dir, "docs/large-samples/big.pdf"), "pdf\n");
    assert_eq!(
        repo.git(&["status", "--porcelain", "--", ".", ":!.marvin"]),
        ""
    );
}

#[tokio::test]
async fn sparse_main_moving_inside_the_excluded_path_does_not_break_the_catch_up() {
    let repo = repo();
    configured(&repo, json!({"sparseExclude": ["docs/large-samples"]}));
    let made = prepared(&repo, &repo.dir, "s-sync", "sync tab")
        .await
        .unwrap();
    let path = text(&made.record, "path");
    repo.commit("docs/large-samples/new.pdf", "n\n");
    git_in(path, &["merge", "-q", "--no-edit", "main"]);
    assert!(!exists(format!("{path}/docs/large-samples")));
    assert_eq!(git_in(path, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn sparse_an_old_git_is_refused_by_name() {
    let repo = repo();
    configured(&repo, json!({"sparseExclude": ["docs/large-samples"]}));
    let trees = shimmed(
        &repo,
        "if [ \"$1\" = \"--version\" ]; then echo 'git version 2.30.0'; exit 0; fi",
        "0",
    );
    let why = prepared(&trees, &repo.dir, "s-old", "old git")
        .await
        .err()
        .unwrap();
    assert!(why.contains("needs git 2.36"), "{why}");
    assert!(list_worktrees(&repo.dir).is_empty());
}

#[test]
fn accepts_plain_relative_directories_and_drops_pattern_or_path_syntax() {
    let repo = Repo::new();
    let good = [
        "docs/large-samples",
        "docs/my ref",
        "a/b.c/d@1+2",
        "x/",
        ".github",
    ];
    let long = "x".repeat(201);
    let bad = json!([
        "",
        "/abs",
        "../up",
        "a/../b",
        "a/./b",
        "a//b",
        ".",
        "..",
        ".git",
        "a/.GIT/b",
        "a/*",
        "a?b",
        "a[1]",
        "!neg",
        "#c",
        "a\\b",
        "a\nb",
        " lead",
        "trail ",
        "a/ b /c",
        "a/b\u{0}",
        "~/x",
        "$HOME/x",
        long,
        5,
        null,
        {}
    ]);
    for g in good {
        assert!(safe_sparse_path(&g.into()).is_some(), "{g}");
    }
    let mut all: Vec<Value> = good.iter().map(|g| Value::from(*g)).collect();
    for b in bad.as_array().unwrap() {
        assert!(safe_sparse_path(b).is_none(), "{b}");
        all.push(b.clone());
    }
    all.push("docs/large-samples".into());
    configured(&repo, json!({"sparseExclude": all}));
    assert_eq!(
        read_setup_config(&repo.dir).sparse_exclude,
        [
            "docs/large-samples",
            "docs/my ref",
            "a/b.c/d@1+2",
            "x",
            ".github"
        ]
    );
}

#[test]
fn caps_the_list_tolerates_a_non_array_defaults_to_none() {
    let repo = Repo::new();
    let many: Vec<String> = (0..200).map(|i| format!("d{i}")).collect();
    configured(&repo, json!({"sparseExclude": many}));
    assert_eq!(read_setup_config(&repo.dir).sparse_exclude.len(), 64);
    configured(&repo, json!({"sparseExclude": "docs"}));
    assert!(read_setup_config(&repo.dir).sparse_exclude.is_empty());
    configured(&repo, json!({}));
    assert!(read_setup_config(&repo.dir).sparse_exclude.is_empty());
}

#[test]
fn min_free_gb_is_a_number_in_range_or_nothing() {
    let repo = Repo::new();
    configured(&repo, json!({"minFreeGb": 3}));
    assert_eq!(read_setup_config(&repo.dir).min_free_gb, Some(3.0));
    configured(&repo, json!({"minFreeGb": 0}));
    assert_eq!(read_setup_config(&repo.dir).min_free_gb, Some(0.0));
    for value in [json!(-1), json!("3"), json!(null), json!(1e9)] {
        configured(&repo, json!({"minFreeGb": value}));
        assert_eq!(read_setup_config(&repo.dir).min_free_gb, None, "{value}");
    }
}

/// An engine-wide limit, as the original's `git-slots.ts`.
#[tokio::test]
async fn at_most_two_git_processes_run_at_once() {
    let (_temp, dir) = temp();
    let log = format!("{dir}/log");
    let shim = format!("{dir}/git");
    fs::write(
        &shim,
        format!("#!/bin/sh\necho start >> '{log}'\nsleep 0.3\necho end >> '{log}'\n"),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let git = marvin_trees::git::Git::new(vec![("PATH".into(), format!("{dir}:/usr/bin:/bin"))]);
    let one = || git.raw(&dir, &["status"], marvin_trees::git::Opts::default());
    let all = tokio::join!(one(), one(), one(), one(), one());
    assert!(all.0.is_ok() && all.4.is_ok());
    let (mut running, mut most) = (0, 0);
    for line in fs::read_to_string(&log).unwrap().lines() {
        running += if line == "start" { 1 } else { -1 };
        most = most.max(running);
    }
    assert_eq!(most, 2);
}

#[tokio::test]
async fn the_probe_time_limit_can_be_set_in_the_environment() {
    let repo = repo();
    let slow = "case \"$*\" in *--ignored*) exec sleep 4;; esac";
    let _ = shimmed(&repo, slow, "0");
    let dir = format!(
        "{}/shim",
        fs::canonicalize(repo.root.path()).unwrap().display()
    );
    let mut env = environment(&repo.dir);
    for (key, value) in &mut env {
        if key == "PATH" {
            *value = format!("{dir}:{value}");
        }
    }
    env.push(("MARVIN_GIT_PROBE_TIMEOUT_MS".into(), "200".into()));
    let trees = repo.restarted(env);
    let started = std::time::Instant::now();
    assert!(trees.detect_setup(&repo.dir).await.is_none());
    // The usual limit is five seconds.
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}
