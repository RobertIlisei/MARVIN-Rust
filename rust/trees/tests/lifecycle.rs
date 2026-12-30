//! `worktree-lifecycle.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::Duration;

use common::*;
use marvin_base::js;
use marvin_trees::lifecycle::SweepOutcome;
use marvin_trees::worktrees::{Record, list_worktrees, set, text};

async fn task(repo: &Repo, task: &str) -> Record {
    repo.create_worktree(&repo.dir, task).await.unwrap()
}

fn path(rec: &Record) -> &str {
    text(rec, "path")
}

fn file(rec: &Record, name: &str) {
    commit_in(path(rec), name, "x\n");
}

async fn reconciled(repo: &Repo) -> Vec<Record> {
    repo.reconcile(&repo.dir, later()).await.unwrap()
}

async fn swept(repo: &Repo) -> Vec<SweepOutcome> {
    repo.sweep(&repo.dir, later()).await.unwrap()
}

async fn now(repo: &Repo) -> Vec<Record> {
    repo.reconcile(&repo.dir, js::now_ms()).await.unwrap()
}

fn marvin_branches(repo: &Repo) -> String {
    repo.git(&["branch", "--list", "marvin/*"])
}

fn hook(repo: &Repo, name: &str, body: &str) {
    write(&repo.dir, &format!(".githooks/{name}"), body);
    let at = repo.path(&format!(".githooks/{name}"));
    fs::set_permissions(&at, fs::Permissions::from_mode(0o755)).unwrap();
    repo.git(&["add", &format!(".githooks/{name}")]);
    repo.git(&["commit", "-qm", "chore(hooks): add hook"]);
    repo.git(&["config", "core.hooksPath", ".githooks"]);
}

#[tokio::test]
async fn merges_every_ready_branch_in_one_pass_oldest_first() {
    let repo = Repo::new();
    let (a, b, c) = (
        task(&repo, "first task").await,
        task(&repo, "second task").await,
        task(&repo, "third task").await,
    );
    file(&a, "a.ts");
    file(&b, "b.ts");
    file(&c, "c.ts");
    let out = repo.merge_all(&repo.dir).await.unwrap();
    assert!(out.stopped.is_none());
    let merged: Vec<&str> = out.merged.iter().map(|m| m.branch.as_str()).collect();
    assert_eq!(
        merged,
        [text(&a, "branch"), text(&b, "branch"), text(&c, "branch")]
    );
    for f in ["a.ts", "b.ts", "c.ts"] {
        assert!(exists(repo.path(f)), "{f}");
    }
    assert!(out.message.contains("Not pushed"), "{}", out.message);
}

#[tokio::test]
async fn says_so_plainly_when_there_is_nothing_to_merge() {
    let repo = Repo::new();
    let out = repo.merge_all(&repo.dir).await.unwrap();
    assert!(out.merged.is_empty());
    assert!(out.message.contains("No finished branches"));
}

#[tokio::test]
async fn never_touches_a_branch_that_is_not_finished_and_says_why() {
    let repo = Repo::new();
    let ready = task(&repo, "done").await;
    file(&ready, "done.ts");
    let session = repo.tab("s1", Some("an open tab")).await;
    file(&session, "tab.ts");
    let running = task(&repo, "in flight").await;
    file(&running, "wip.ts");
    repo.bind_task(&repo.dir, path(&running), "task-1").unwrap();
    let out = repo.merge_all(&repo.dir).await.unwrap();
    assert_eq!(out.merged.len(), 1);
    assert_eq!(out.merged[0].branch, text(&ready, "branch"));
    let reason = |rec: &Record| {
        out.skipped
            .iter()
            .find(|s| s.slug == text(rec, "slug"))
            .unwrap()
            .reason
            .clone()
    };
    assert!(reason(&session).contains("open chat tab"));
    assert!(reason(&running).contains("implementer"));
    assert!(!exists(repo.path("tab.ts")));
}

#[tokio::test]
async fn stops_at_the_first_conflict_instead_of_half_integrating() {
    let repo = Repo::new();
    let (a, b) = (task(&repo, "first").await, task(&repo, "second").await);
    commit_in(path(&a), "shared.ts", "from a\n");
    commit_in(path(&b), "shared.ts", "from b\n");
    let out = repo.merge_all(&repo.dir).await.unwrap();
    assert_eq!(out.merged.len(), 1);
    assert_eq!(out.stopped.as_ref().unwrap().branch, text(&b, "branch"));
    let status = repo.git(&["status", "--porcelain"]);
    assert!(status.lines().all(|l| l.contains(".marvin/")), "{status}");
    assert!(!exists(repo.path(".git/MERGE_HEAD")));
    assert!(
        !repo
            .git(&["branch", "--list", text(&b, "branch")])
            .is_empty()
    );
    assert!(out.message.contains("Stopped at"), "{}", out.message);
}

#[tokio::test]
async fn an_untracked_file_in_the_main_tree_does_not_block_a_merge() {
    let repo = Repo::new();
    let a = task(&repo, "ready work").await;
    file(&a, "feature.ts");
    write(&repo.dir, "NOTES.md", "a stray file\n");
    assert!(repo.merge_worktree(&repo.dir, text(&a, "slug")).await.ok);
    assert!(exists(repo.path("feature.ts")) && exists(repo.path("NOTES.md")));
}

#[tokio::test]
async fn names_the_conflicting_files_instead_of_the_command() {
    let repo = Repo::new();
    let a = task(&repo, "theirs").await;
    commit_in(path(&a), "same.ts", "from the branch\n");
    repo.commit("same.ts", "from main\n");
    let out = repo.merge_worktree(&repo.dir, text(&a, "slug")).await;
    assert!(!out.ok);
    assert!(
        out.message.contains("same.ts") && out.message.contains("Nothing changed"),
        "{}",
        out.message
    );
    assert!(!out.message.contains("Command failed"));
    assert!(!exists(repo.path(".git/MERGE_HEAD")));
    assert_eq!(read(&repo.dir, "same.ts"), "from main\n");
}

#[tokio::test]
async fn merges_past_a_modified_file_the_branch_does_not_touch_and_keeps_the_edit() {
    let repo = Repo::new();
    let a = task(&repo, "ready work").await;
    file(&a, "feature.ts");
    write(&repo.dir, "README.md", "edited, not committed\n");
    assert!(repo.merge_worktree(&repo.dir, text(&a, "slug")).await.ok);
    assert!(exists(repo.path("feature.ts")));
    assert_eq!(read(&repo.dir, "README.md"), "edited, not committed\n");
}

#[tokio::test]
async fn reads_the_status_columns_when_the_first_dirty_file_is_marvins_own() {
    let repo = Repo::new();
    repo.commit(".marvin/memory.md", "tracked\n");
    let a = task(&repo, "ready work").await;
    file(&a, "feature.ts");
    write(&repo.dir, ".marvin/memory.md", "edited by MARVIN\n");
    let out = repo.merge_worktree(&repo.dir, text(&a, "slug")).await;
    assert!(out.ok, "{}", out.message);
    assert!(exists(repo.path("feature.ts")));
}

#[tokio::test]
async fn refuses_when_a_modified_file_is_one_the_branch_changes_naming_it() {
    let repo = Repo::new();
    let a = task(&repo, "ready work").await;
    commit_in(path(&a), "README.md", "the branch's README\n");
    write(&repo.dir, "README.md", "edited, not committed\n");
    let out = repo.merge_worktree(&repo.dir, text(&a, "slug")).await;
    assert!(!out.ok);
    assert!(
        out.message.contains("README.md") && out.message.contains("would be overwritten"),
        "{}",
        out.message
    );
    assert_eq!(read(&repo.dir, "README.md"), "edited, not committed\n");
    assert!(!exists(repo.path(".git/MERGE_HEAD")));
}

#[tokio::test]
async fn merge_all_folds_what_an_edit_does_not_overlap_and_stops_at_what_it_does() {
    let repo = Repo::new();
    let a = task(&repo, "ready one").await;
    file(&a, "x.ts");
    let b = task(&repo, "ready two").await;
    commit_in(path(&b), "README.md", "b's README\n");
    write(&repo.dir, "README.md", "edited but not committed\n");
    let out = repo.merge_all(&repo.dir).await.unwrap();
    assert_eq!(out.merged.len(), 1);
    assert_eq!(out.merged[0].branch, text(&a, "branch"));
    let stopped = out.stopped.unwrap();
    assert_eq!(stopped.branch, text(&b, "branch"));
    assert!(stopped.message.contains("README.md"), "{}", stopped.message);
}

#[tokio::test]
async fn merges_past_a_conventional_commits_hook() {
    let repo = Repo::new();
    hook(
        &repo,
        "commit-msg",
        "#!/usr/bin/env bash\nSUBJECT=$(head -1 \"$1\")\nif echo \"$SUBJECT\" | grep -qE '^(Merge |fixup! |squash! |Revert \")'; then exit 0; fi\nif ! echo \"$SUBJECT\" | grep -qE '^(feat|fix|chore|docs|refactor|test)([(][A-Za-z][A-Za-z0-9-]*[)])?: .+'; then exit 1; fi\n",
    );
    let rec = task(&repo, "wire RealShippingAdapter health recorder calls").await;
    write(path(&rec), "adapter.ts", "x\n");
    git_in(path(&rec), &["add", "adapter.ts"]);
    git_in(
        path(&rec),
        &["commit", "-qm", "fix(shipping): record health outcomes"],
    );
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(out.ok, "{}", out.message);
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s"]),
        format!("Merge branch '{}'", text(&rec, "branch"))
    );
    assert!(
        repo.git(&["log", "-1", "--format=%b"])
            .contains("wire RealShippingAdapter health recorder calls")
    );
}

#[tokio::test]
async fn refuses_to_remove_a_running_implementers_checkout_unless_forced() {
    let repo = Repo::new();
    let rec = task(&repo, "still building").await;
    repo.bind_task(&repo.dir, path(&rec), "task-live").unwrap();
    assert_eq!(text(&now(&repo).await[0], "state"), "running");
    let refused = repo
        .remove_worktree(&repo.dir, text(&rec, "slug"), false)
        .await
        .unwrap();
    assert!(refused.removed.is_none());
    assert!(refused.refused.unwrap().contains("still being built"));
    assert!(exists(path(&rec)));
    assert_eq!(list_worktrees(&repo.dir).len(), 1);
    let forced = repo
        .remove_worktree(&repo.dir, text(&rec, "slug"), true)
        .await
        .unwrap();
    assert_eq!(text(&forced.removed.unwrap(), "slug"), text(&rec, "slug"));
    assert!(!exists(path(&rec)));
    assert!(marvin_branches(&repo).contains(text(&rec, "branch")));
}

#[tokio::test]
async fn is_running_until_the_implementer_finishes_and_is_not_swept() {
    let repo = Repo::new();
    let rec = task(&repo, "build the thing").await;
    repo.bind_task(&repo.dir, path(&rec), "task-1").unwrap();
    assert_eq!(text(&now(&repo).await[0], "state"), "running");
    assert!(
        repo.sweep(&repo.dir, js::now_ms())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(exists(path(&rec)));
}

#[tokio::test]
async fn reports_empty_and_reclaims_checkout_and_branch() {
    let repo = Repo::new();
    let rec = task(&repo, "produce nothing").await;
    let all = reconciled(&repo).await;
    assert_eq!(text(&all[0], "state"), "empty");
    assert_eq!(all[0]["commits"], 0);
    let out = swept(&repo).await;
    assert!(out[0].removed_checkout && out[0].deleted_branch);
    assert!(!exists(path(&rec)));
    assert_eq!(marvin_branches(&repo), "");
    assert!(list_worktrees(&repo.dir).is_empty());
}

#[tokio::test]
async fn reports_ready_for_unmerged_commits_and_never_sweeps_it() {
    let repo = Repo::new();
    let rec = task(&repo, "real work").await;
    file(&rec, "feature.ts");
    let all = reconciled(&repo).await;
    assert_eq!(text(&all[0], "state"), "ready");
    assert_eq!(all[0]["commits"], 1);
    assert_eq!(all[0]["filesChanged"], 1);
    assert!(swept(&repo).await.is_empty());
    assert!(exists(path(&rec)));
    assert!(marvin_branches(&repo).contains("marvin/real-work"));
}

#[tokio::test]
async fn detects_a_merge_into_a_branch_that_is_not_head() {
    let repo = Repo::new();
    let rec = task(&repo, "merged elsewhere").await;
    file(&rec, "feature.ts");
    repo.git(&["checkout", "-q", "-b", "integration"]);
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "integrate",
        "marvin/merged-elsewhere",
    ]);
    repo.git(&["checkout", "-q", "main"]);
    let all = reconciled(&repo).await;
    assert_eq!(
        (text(&all[0], "state"), text(&all[0], "mergedInto")),
        ("merged", "integration")
    );
    let out = swept(&repo).await;
    assert!(out[0].deleted_branch);
    assert!(
        out[0].reason.contains("already merged into integration"),
        "{}",
        out[0].reason
    );
    assert!(!exists(path(&rec)));
}

#[tokio::test]
async fn detects_a_squash_merge() {
    let repo = Repo::new();
    let rec = task(&repo, "squashed").await;
    file(&rec, "a.ts");
    file(&rec, "b.ts");
    repo.git(&["merge", "-q", "--squash", "marvin/squashed"]);
    repo.git(&["commit", "-qm", "squash it"]);
    let all = reconciled(&repo).await;
    assert_eq!(
        (text(&all[0], "state"), text(&all[0], "mergedInto")),
        ("merged", "main")
    );
    assert!(swept(&repo).await[0].deleted_branch);
    assert!(!exists(path(&rec)));
}

#[tokio::test]
async fn a_branch_partly_cherry_picked_stays_ready() {
    let repo = Repo::new();
    let rec = task(&repo, "partly").await;
    file(&rec, "a.ts");
    file(&rec, "b.ts");
    let first = repo.git(&["rev-parse", "marvin/partly~1"]);
    repo.git(&["cherry-pick", &first]);
    assert_eq!(text(&reconciled(&repo).await[0], "state"), "ready");
    assert!(swept(&repo).await.is_empty());
    assert!(exists(path(&rec)));
}

#[tokio::test]
async fn an_open_tab_whose_branch_is_merged_stays_session_and_says_where() {
    let repo = Repo::new();
    let rec = repo.tab("s-merged", Some("merged tab")).await;
    file(&rec, "a.ts");
    repo.git(&["merge", "-q", "--squash", text(&rec, "branch")]);
    repo.git(&["commit", "-qm", "squash tab"]);
    let all = reconciled(&repo).await;
    assert_eq!(
        (text(&all[0], "state"), text(&all[0], "mergedInto")),
        ("session", "main")
    );
    assert!(swept(&repo).await.is_empty());
    assert!(exists(path(&rec)));
}

#[tokio::test]
async fn reclaims_a_leftover_directory_and_leaves_a_real_checkout_alone() {
    let repo = Repo::new();
    let leftover = repo.path(".marvin/worktrees/tab-gone");
    write(&leftover, "graphify-out/graph.json", "{}");
    let live = task(&repo, "live one").await;
    file(&live, "feature.ts");
    let out = swept(&repo).await;
    assert!(!exists(&leftover));
    assert!(
        out.iter()
            .find(|o| o.slug == "tab-gone")
            .unwrap()
            .reason
            .contains("leftover")
    );
    assert!(exists(path(&live)));
}

#[tokio::test]
async fn follows_a_switched_checkout_and_never_deletes_a_branch_it_did_not_create() {
    let repo = Repo::new();
    let rec = task(&repo, "switched").await;
    git_in(path(&rec), &["checkout", "-q", "-b", "test/users-own"]);
    file(&rec, "mine.ts");
    repo.git(&["branch", "-D", "marvin/switched"]);
    let all = reconciled(&repo).await;
    assert_eq!(all.len(), 1);
    assert_eq!(
        (text(&all[0], "branch"), text(&all[0], "state")),
        ("test/users-own", "ready")
    );
    assert_eq!(all[0]["checkoutPresent"], true);
    repo.git(&["merge", "-q", "--no-ff", "-m", "take it", "test/users-own"]);
    let out = swept(&repo).await;
    assert!(out[0].removed_checkout && !out[0].deleted_branch);
    assert!(!exists(path(&rec)));
    assert!(
        repo.git(&["branch", "--list", "test/users-own"])
            .contains("test/users-own")
    );
    assert!(list_worktrees(&repo.dir).is_empty());
}

#[tokio::test]
async fn adopts_an_unregistered_checkout_on_a_foreign_branch() {
    let repo = Repo::new();
    let at = repo.path(".marvin/worktrees/tab-lost");
    repo.git(&["worktree", "add", "-q", "-b", "feature/lost", &at]);
    commit_in(&at, "x.ts", "x\n");
    let all = reconciled(&repo).await;
    assert_eq!(all.len(), 1);
    assert_eq!(
        (text(&all[0], "branch"), text(&all[0], "state")),
        ("feature/lost", "ready")
    );
}

#[tokio::test]
async fn keeps_anything_dirty_in_every_state() {
    let repo = Repo::new();
    let rec = task(&repo, "left dirty").await;
    write(path(&rec), "scratch.txt", "unsaved\n");
    let all = reconciled(&repo).await;
    assert_eq!(text(&all[0], "state"), "empty");
    assert!(set(&all[0], "dirty"));
    let out = swept(&repo).await;
    assert!(!out[0].removed_checkout && !out[0].deleted_branch);
    assert!(out[0].reason.contains("uncommitted"));
    assert!(exists(format!("{}/scratch.txt", path(&rec))));
}

#[tokio::test]
async fn adopts_a_branch_the_registry_lost() {
    let repo = Repo::new();
    let rec = task(&repo, "orphan me").await;
    file(&rec, "feature.ts");
    repo.remove_worktree(&repo.dir, text(&rec, "slug"), false)
        .await
        .unwrap();
    assert!(list_worktrees(&repo.dir).is_empty());
    let all = reconciled(&repo).await;
    assert_eq!(all.len(), 1);
    assert_eq!(
        (text(&all[0], "branch"), text(&all[0], "state")),
        ("marvin/orphan-me", "ready")
    );
    assert_eq!(all[0]["checkoutPresent"], false);
}

#[tokio::test]
async fn drops_a_record_whose_branch_was_deleted_outside() {
    let repo = Repo::new();
    let rec = task(&repo, "deleted branch").await;
    repo.git(&["worktree", "remove", "--force", path(&rec)]);
    repo.git(&["branch", "-D", text(&rec, "branch")]);
    assert!(reconciled(&repo).await.is_empty());
}

#[tokio::test]
async fn reuses_a_slug_only_when_nothing_holds_it() {
    let repo = Repo::new();
    let a = task(&repo, "same name").await;
    assert_eq!(text(&task(&repo, "same name").await, "slug"), "same-name-2");
    repo.remove_worktree(&repo.dir, text(&a, "slug"), true)
        .await
        .unwrap();
    assert_eq!(text(&task(&repo, "same name").await, "slug"), "same-name-3");
}

#[tokio::test]
async fn binds_a_task_id_and_finishing_takes_it_out_of_running() {
    let repo = Repo::new();
    let rec = task(&repo, "bound task").await;
    repo.bind_task(&repo.dir, path(&rec), "task-42").unwrap();
    assert_eq!(text(&list_worktrees(&repo.dir)[0], "taskId"), "task-42");
    assert_eq!(text(&now(&repo).await[0], "state"), "running");
    let finished = repo
        .mark_finished(&repo.dir, "task-42", js::now_ms())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text(&finished, "state"), "empty");
    assert!(set(&list_worktrees(&repo.dir)[0], "finishedAt"));
}

#[tokio::test]
async fn merges_locally_and_does_not_push() {
    let repo = Repo::new();
    let rec = task(&repo, "to merge").await;
    file(&rec, "feature.ts");
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(
        out.ok && out.message.contains("Not pushed"),
        "{}",
        out.message
    );
    assert!(exists(repo.path("feature.ts")));
    assert_eq!(text(&reconciled(&repo).await[0], "state"), "merged");
}

#[tokio::test]
async fn refuses_a_dirty_main_tree_and_an_empty_branch() {
    let repo = Repo::new();
    let rec = task(&repo, "to merge").await;
    file(&rec, "feature.ts");
    commit_in(path(&rec), "README.md", "the branch's README\n");
    write(&repo.dir, "README.md", "uncommitted edit\n");
    assert!(
        repo.merge_worktree(&repo.dir, text(&rec, "slug"))
            .await
            .message
            .contains("README.md")
    );
    repo.git(&["checkout", "--", "README.md"]);
    let empty = task(&repo, "nothing here").await;
    let out = repo.merge_worktree(&repo.dir, text(&empty, "slug")).await;
    assert!(out.message.contains("no commits"), "{}", out.message);
}

#[tokio::test]
async fn commits_work_in_progress_through_a_slow_hook() {
    let repo = Repo::new();
    hook(&repo, "pre-commit", "#!/bin/sh\nsleep 1; exit 0\n");
    let rec = repo.tab("s-slow", None).await;
    write(path(&rec), "wip.ts", "export const x = 1;\n");
    assert!(repo.worktree_has_work(path(&rec)).await);
    let out = repo
        .commit_work_in_progress(path(&rec), text(&rec, "slug"), None)
        .await;
    assert!(out.0, "{}", out.1);
    assert!(!repo.worktree_has_work(path(&rec)).await);
    let subject = git_in(path(&rec), &["log", "-1", "--format=%s"]);
    assert_eq!(
        subject,
        format!("chore: work in progress from tab {}", text(&rec, "slug"))
    );
}

#[tokio::test]
async fn a_rejecting_hook_is_quoted_and_a_stuck_one_cut_off() {
    let repo = Repo::new();
    hook(
        &repo,
        "pre-commit",
        "#!/bin/sh\necho \"policy: no wip commits\" >&2; exit 1\n",
    );
    let rec = repo.tab("s-reject", None).await;
    write(path(&rec), "wip.ts", "x\n");
    let rejected = repo
        .commit_work_in_progress(path(&rec), text(&rec, "slug"), None)
        .await;
    assert!(
        !rejected.0 && rejected.1.contains("policy: no wip commits"),
        "{}",
        rejected.1
    );
    assert!(repo.worktree_has_work(path(&rec)).await);
    write(path(&rec), ".githooks/pre-commit", "#!/bin/sh\nsleep 5\n");
    let limit = Some(Duration::from_millis(500));
    let stuck = repo
        .commit_work_in_progress(path(&rec), text(&rec, "slug"), limit)
        .await;
    assert!(!stuck.0);
    assert!(
        stuck.1.contains("did not finish within 1 s") && stuck.1.contains("hook"),
        "{}",
        stuck.1
    );
}

#[tokio::test]
async fn a_symlink_staged_by_a_failed_attempt_is_unstaged() {
    let repo = Repo::new();
    let rec = repo.tab("s-link", None).await;
    symlink(&repo.dir, format!("{}/node_modules", path(&rec))).unwrap();
    git_in(path(&rec), &["add", "-A"]);
    assert!(git_in(path(&rec), &["status", "--porcelain"]).contains("A  node_modules"));
    let dirs = [
        "node_modules".to_string(),
        "apps/web/node_modules".to_string(),
    ];
    repo.unstage_symlinked_dirs(path(&rec), &dirs).await;
    assert_eq!(
        git_in(path(&rec), &["status", "--porcelain"]),
        "?? node_modules"
    );
}

#[tokio::test]
async fn a_squash_that_only_a_program_of_the_project_can_judge_is_left_open() {
    let repo = Repo::new();
    repo.commit(".gitattributes", "*.lock merge=own\n");
    repo.commit("gen.lock", "base\n");
    repo.git(&["config", "merge.own.driver", "cat %B >> %A"]);
    let rec = task(&repo, "squashed").await;
    commit_in(path(&rec), "gen.lock", "from the branch\n");
    file(&rec, "a.ts");
    repo.commit("gen.lock", "from main\n");
    // Nothing of it is there yet.
    assert!(!set(&reconciled(&repo).await[0], "mergeNote"));
    repo.git(&["merge", "-q", "--squash", "marvin/squashed"]);
    repo.git(&["commit", "-qm", "squash it"]);
    let all = reconciled(&repo).await;
    assert_eq!(text(&all[0], "state"), "ready");
    let note = text(&all[0], "mergeNote");
    assert!(
        note.starts_with("It may be merged into main already"),
        "{note}"
    );
    assert!(note.contains("gen.lock"), "{note}");
    // What nobody can say reclaims nothing.
    assert!(swept(&repo).await.is_empty());
    assert!(exists(path(&rec)));
    // The note goes when it no longer holds.
    file(&rec, "b.ts");
    assert!(!set(&reconciled(&repo).await[0], "mergeNote"));
}
