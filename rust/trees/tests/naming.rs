//! `branch-rename-collision.test.ts`, and the worktree side of
//! `session-close-lost-binding.test.ts` (the close route itself is not here:
//! these call what it calls).

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_base::paths::DataDir;
use marvin_base::projects::slugify_work_dir;
use marvin_sessions::meta::{Seed, upsert_session_meta};
use marvin_trees::worktrees::{Record, list_worktrees, set, text};
use serde_json::json;

const ARCHIVE: &str = "refs/marvin/archive/";

fn commit(path: &str, file: &str, subject: &str) -> String {
    write(path, file, &format!("{subject}\n"));
    git_in(path, &["add", file]);
    git_in(path, &["commit", "-qm", subject]);
    git_in(path, &["rev-parse", "HEAD"])
}

fn path(rec: &Record) -> &str {
    text(rec, "path")
}

fn reachable(repo: &Repo, sha: &str) -> bool {
    !repo
        .git(&["for-each-ref", "--contains", sha, "--format=%(refname)"])
        .is_empty()
}

fn of(repo: &Repo, session: &str) -> Record {
    repo.find_session_worktree(&repo.dir, session).unwrap()
}

/// Tab B fast-forwards onto an older tip of tab A, then both go on.
async fn collision(repo: &Repo) -> (Record, Record, [String; 2]) {
    let a = repo.tab("tab-a", Some("supervisor")).await;
    commit(path(&a), "adr.md", "docs(adr): a supervisor session");
    let named = repo.name_session_branch(&repo.dir, "tab-a").await.unwrap();
    assert_eq!(named.1, "marvin/tab/docs-adr-a-supervisor-session");
    commit(path(&a), "m2.ts", "feat: milestone 2");
    let old_tip = git_in(path(&a), &["rev-parse", "HEAD"]);
    let b = repo.tab("tab-b", Some("supervisor-m3")).await;
    git_in(path(&b), &["merge", "-q", "--ff-only", &old_tip]);
    let tail = [
        commit(path(&a), "m2-test.ts", "test: m2 tail"),
        commit(path(&a), "scope.md", "docs: tick the box"),
    ];
    commit(
        path(&b),
        "posture.ts",
        "fix(supervisor): the posture api refuses widening",
    );
    (a, b, tail)
}

#[tokio::test]
async fn names_a_tab_after_its_own_first_commit_never_a_siblings() {
    let repo = Repo::new();
    collision(&repo).await;
    let named = repo.name_session_branch(&repo.dir, "tab-b").await.unwrap();
    assert_eq!(
        named.1,
        "marvin/tab/fix-supervisor-the-posture-api-refuses-w"
    );
}

#[tokio::test]
async fn own_changes_leave_out_a_fast_forwarded_siblings_files() {
    let repo = Repo::new();
    collision(&repo).await;
    let b = of(&repo, "tab-b");
    let own = repo
        .session_own_changes(path(&b), text(&b, "base"), text(&b, "baseRef"))
        .await;
    assert_eq!(own.files, ["posture.ts"]);
}

#[tokio::test]
async fn does_not_name_a_tab_whose_only_commits_are_a_siblings() {
    let repo = Repo::new();
    let a = repo.tab("tab-a", Some("a")).await;
    commit(path(&a), "a.md", "docs: a's first");
    repo.name_session_branch(&repo.dir, "tab-a").await.unwrap();
    let b = repo.tab("tab-b", Some("b")).await;
    let branch = of(&repo, "tab-a");
    git_in(
        path(&b),
        &["merge", "-q", "--ff-only", text(&branch, "branch")],
    );
    assert!(repo.name_session_branch(&repo.dir, "tab-b").await.is_none());
    assert_eq!(text(&of(&repo, "tab-b"), "branch"), text(&b, "branch"));
}

#[tokio::test]
async fn keep_then_discard_pins_the_commits_only_that_tab_held() {
    let repo = Repo::new();
    let (a, _, tail) = collision(&repo).await;
    let branch = text(&of(&repo, "tab-a"), "branch").to_string();
    repo.close("tab-a");
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(!swept.iter().any(|s| s.value()["branch"] == branch.as_str()));
    let (ok, message) = repo
        .discard_worktree(&repo.dir, text(&a, "slug"))
        .await
        .unwrap();
    assert!(ok && message.contains(ARCHIVE), "{message}");
    assert!(tail.iter().all(|sha| reachable(&repo, sha)));
    let archived = repo.git(&[
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        &format!("{ARCHIVE}{branch}/"),
    ]);
    assert!(archived.contains(&tail[1]), "{archived}");
    assert!(
        !repo
            .git(&["branch", "--list", "marvin/*", "--format=%(refname:short)"])
            .contains("archive")
    );
}

#[tokio::test]
async fn a_whole_replay_ends_with_its_own_name_and_every_commit_reachable() {
    let repo = Repo::new();
    let (a, _, tail) = collision(&repo).await;
    let branch = text(&of(&repo, "tab-a"), "branch").to_string();
    repo.close("tab-a");
    repo.discard_worktree(&repo.dir, text(&a, "slug"))
        .await
        .unwrap();
    let named = repo.name_session_branch(&repo.dir, "tab-b").await.unwrap();
    assert_ne!(named.1, branch);
    assert!(tail.iter().all(|sha| reachable(&repo, sha)));
}

#[tokio::test]
async fn a_discard_of_a_branch_held_elsewhere_archives_nothing() {
    let repo = Repo::new();
    let a = repo.tab("tab-a", Some("a")).await;
    commit(path(&a), "a.md", "docs: a");
    repo.git(&["merge", "-q", "--no-edit", text(&a, "branch")]);
    repo.close("tab-a");
    let (_, message) = repo
        .discard_worktree(&repo.dir, text(&a, "slug"))
        .await
        .unwrap();
    assert!(!message.contains(ARCHIVE), "{message}");
    assert_eq!(repo.git(&["for-each-ref", ARCHIVE]), "");
}

#[tokio::test]
async fn the_sweep_pins_a_squash_merged_branch_before_deleting_it() {
    let repo = Repo::new();
    let a = repo.tab("tab-a", Some("a")).await;
    let tip = commit(path(&a), "a.md", "docs: a");
    repo.git(&["merge", "-q", "--squash", text(&a, "branch")]);
    repo.git(&["commit", "-qm", "squash a"]);
    repo.close("tab-a");
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    let row = swept
        .iter()
        .map(|s| s.value())
        .find(|s| s["branch"] == text(&a, "branch"))
        .unwrap();
    assert_eq!(
        (&row["state"], &row["deletedBranch"]),
        (&json!("merged"), &json!(true))
    );
    assert!(reachable(&repo, &tip));
}

#[tokio::test]
async fn never_renames_onto_a_name_a_ref_holds() {
    let repo = Repo::new();
    let a = repo.tab("tab-a", Some("a")).await;
    repo.git(&["branch", "marvin/tab/docs-same-subject"]);
    commit(path(&a), "a.md", "docs: same subject");
    let named = repo.name_session_branch(&repo.dir, "tab-a").await.unwrap();
    assert_eq!(named.1, "marvin/tab/docs-same-subject-2");
}

async fn tab_with_work(repo: &Repo, session: &str) -> Record {
    let rec = repo.tab(session, Some("tool-badge-colours")).await;
    commit(path(&rec), "badge.txt", "tint the badges");
    rec
}

fn tree_of(rec: &Record) -> Record {
    let mut tree = Record::new();
    tree.insert("mode".into(), "worktree".into());
    for key in ["slug", "path", "branch", "base", "baseRef"] {
        if let Some(value) = rec.get(key) {
            tree.insert(key.into(), value.clone());
        }
    }
    tree
}

fn forget_all(repo: &Repo, but: &str) {
    let keep: Vec<Record> = list_worktrees(&repo.dir)
        .into_iter()
        .filter(|w| !but.is_empty() && text(w, "slug") != but)
        .collect();
    fs::write(
        repo.path(".marvin/worktrees.json"),
        json!({ "worktrees": keep }).to_string(),
    )
    .unwrap();
}

/// The record is lost and read back from git, bound to no session.
async fn lose_binding(repo: &Repo, rec: &Record) {
    forget_all(repo, text(rec, "slug"));
    repo.reconcile(&repo.dir, later()).await.unwrap();
    let adopted = list_worktrees(&repo.dir)
        .into_iter()
        .find(|w| text(w, "branch") == text(rec, "branch"))
        .unwrap();
    assert_eq!(text(&adopted, "kind"), "session");
    assert!(!set(&adopted, "sessionId"));
}

#[tokio::test]
async fn an_adopted_unbound_record_is_bound_again_from_the_tabs_record_and_merges() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "d3546ff1").await;
    lose_binding(&repo, &rec).await;
    let found = repo
        .recover_session_worktree(&repo.dir, "d3546ff1", &tree_of(&rec))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text(&found, "branch"), text(&rec, "branch"));
    assert!(
        repo.merge_worktree(&repo.dir, text(&found, "slug"))
            .await
            .ok
    );
    assert!(exists(repo.path("badge.txt")));
}

#[tokio::test]
async fn a_record_that_is_gone_is_recovered_while_the_branch_exists() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "s-norecord").await;
    forget_all(&repo, "");
    let found = repo
        .recover_session_worktree(&repo.dir, "s-norecord", &tree_of(&rec))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text(&found, "branch"), text(&rec, "branch"));
}

#[tokio::test]
async fn nothing_is_recovered_when_tree_and_branch_are_gone() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "s-gone").await;
    forget_all(&repo, "");
    repo.git(&["worktree", "remove", "--force", path(&rec)]);
    repo.git(&["branch", "-D", text(&rec, "branch")]);
    assert!(
        repo.recover_session_worktree(&repo.dir, "s-gone", &tree_of(&rec))
            .await
            .unwrap()
            .is_none()
    );
    assert!(list_worktrees(&repo.dir).is_empty());
}

fn save_meta(repo: &Repo, session: &str, rec: &Record, closed: bool) {
    let posture = json!({"model": "m", "advisorModel": null, "personality": "ultron",
        "permissionStrategy": "auto", "thinkingMode": "high"});
    let seed = Seed {
        work_dir: repo.dir.clone(),
        tree: tree_of(rec).into(),
        posture,
    };
    let patch = [(
        "closedAt",
        closed.then(|| json!("2026-10-31T18:46:32.952Z")),
    )];
    let data = DataDir(repo.data.clone().into());
    upsert_session_meta(
        &data,
        &slugify_work_dir(&repo.dir),
        session,
        seed,
        &patch,
        0,
    )
    .unwrap()
    .unwrap();
}

fn branch_exists(repo: &Repo, rec: &Record) -> bool {
    !repo
        .git(&["branch", "--list", text(rec, "branch")])
        .is_empty()
}

fn listed(repo: &Repo, rec: &Record) -> bool {
    list_worktrees(&repo.dir)
        .iter()
        .any(|w| text(w, "branch") == text(rec, "branch"))
}

#[tokio::test]
async fn an_orphan_is_reclaimed_once_merged_and_no_open_tab_claims_it() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "orphan-merged").await;
    save_meta(&repo, "orphan-merged", &rec, false);
    lose_binding(&repo, &rec).await;
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "merged by hand",
        text(&rec, "branch"),
    ]);
    save_meta(&repo, "orphan-merged", &rec, true);
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    let row = swept
        .iter()
        .map(|s| s.value())
        .find(|s| s["branch"] == text(&rec, "branch"))
        .unwrap();
    assert_eq!(
        (&row["state"], &row["deletedBranch"]),
        (&json!("merged"), &json!(true))
    );
    assert!(!branch_exists(&repo, &rec) && !exists(path(&rec)) && !listed(&repo, &rec));
    repo.reconcile(&repo.dir, later()).await.unwrap();
    assert!(!listed(&repo, &rec));
}

#[tokio::test]
async fn an_orphan_an_open_tab_claims_is_kept() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "orphan-open").await;
    save_meta(&repo, "orphan-open", &rec, false);
    lose_binding(&repo, &rec).await;
    repo.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "merged by hand",
        text(&rec, "branch"),
    ]);
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(branch_exists(&repo, &rec) && exists(path(&rec)));
}

#[tokio::test]
async fn an_orphan_with_unmerged_work_or_none_is_never_reclaimed() {
    let repo = Repo::new();
    let with_work = tab_with_work(&repo, "orphan-unmerged").await;
    lose_binding(&repo, &with_work).await;
    save_meta(&repo, "orphan-unmerged", &with_work, true);
    let empty = repo.tab("orphan-empty", Some("empty tab")).await;
    forget_all(&repo, text(&empty, "slug"));
    repo.reconcile(&repo.dir, later()).await.unwrap();
    repo.sweep(&repo.dir, later()).await.unwrap();
    for rec in [&with_work, &empty] {
        assert!(
            branch_exists(&repo, rec) && exists(path(rec)),
            "{}",
            text(rec, "slug")
        );
    }
}

#[tokio::test]
async fn a_record_bound_to_another_session_is_never_taken() {
    let repo = Repo::new();
    let rec = tab_with_work(&repo, "s-mine").await;
    assert!(
        repo.recover_session_worktree(&repo.dir, "s-other", &tree_of(&rec))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(text(&of(&repo, "s-mine"), "branch"), text(&rec, "branch"));
    assert!(!exists(repo.path("badge.txt")));
}
