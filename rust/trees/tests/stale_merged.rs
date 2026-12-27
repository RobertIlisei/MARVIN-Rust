//! `worktree-stale-merged-into.test.ts`: a stored `mergedInto` never outlives
//! its derivation, and a removal is looked at again.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::js;
use marvin_trees::worktrees::{Record, list_worktrees, registry_path, text};

const BRANCH: &str = "marvin/tab/retry-tests-last-batch";
const TREE: &str = ".marvin/worktrees/tab-retry-tests-last-batch";

fn repo() -> Repo {
    let repo = Repo::new();
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.commit("other.txt", "o\n");
    repo.git(&["checkout", "-q", "main"]);
    repo
}

/// A tab's checkout on a branch the registry does not know.
fn lost_tree(repo: &Repo) -> String {
    let path = repo.path(TREE);
    std::fs::create_dir_all(repo.path(".marvin/worktrees")).unwrap();
    repo.git(&["worktree", "add", "-q", "-b", BRANCH, &path, "main"]);
    path
}

fn lost_on_others_tip(repo: &Repo) -> String {
    let path = lost_tree(repo);
    git_in(&path, &["reset", "-q", "--hard", "other"]);
    path
}

async fn derived(repo: &Repo) -> Record {
    let all = repo.reconcile(&repo.dir, js::now_ms()).await.unwrap();
    all.into_iter()
        .find(|w| text(w, "branch") == BRANCH)
        .unwrap()
}

fn stored() -> impl Fn(&Repo) -> Record {
    |repo| {
        list_worktrees(&repo.dir)
            .into_iter()
            .find(|w| text(w, "branch") == BRANCH)
            .unwrap()
    }
}

fn branch_exists(repo: &Repo) -> bool {
    !repo.git(&["branch", "--list", BRANCH]).is_empty()
}

#[tokio::test]
async fn the_incident_the_branch_survives() {
    let repo = repo();
    let path = lost_on_others_tip(&repo);
    let first = derived(&repo).await;
    assert_eq!(
        (text(&first, "kind"), text(&first, "mergedInto")),
        ("session", "other")
    );
    assert!(first.get("sessionId").is_none());
    assert_eq!(text(&stored()(&repo), "mergedInto"), "other");
    commit_in(&path, "work.txt", "real work\n");
    git_in(&path, &["switch", "-q", "other"]);
    let out = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert!(!out.iter().any(|o| o.branch == BRANCH && o.deleted_branch));
    assert!(branch_exists(&repo));
    let record = derived(&repo).await;
    assert!(record.get("mergedInto").is_none());
    assert_ne!(text(&record, "state"), "merged");
    assert!(stored()(&repo).get("mergedInto").is_none());
}

#[tokio::test]
async fn a_saved_merged_into_is_dropped_when_not_derived_again() {
    let repo = repo();
    lost_on_others_tip(&repo);
    derived(&repo).await;
    repo.git(&["branch", "-q", "-D", "other"]);
    assert!(derived(&repo).await.get("mergedInto").is_none());
    assert!(stored()(&repo).get("mergedInto").is_none());
}

#[tokio::test]
async fn an_adopted_branch_with_commits_of_its_own_is_never_swept() {
    let repo = repo();
    let path = lost_tree(&repo);
    commit_in(&path, "work.txt", "real work\n");
    git_in(&path, &["switch", "-q", "other"]);
    let w = derived(&repo).await;
    assert!(w.get("mergedInto").is_none());
    assert_eq!(w["commits"], 1);
    repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert!(branch_exists(&repo));
}

#[tokio::test]
async fn a_truly_merged_unbound_branch_is_still_swept() {
    let repo = repo();
    let path = lost_on_others_tip(&repo);
    git_in(&path, &["switch", "-q", "other"]);
    let out = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    let o = out.iter().find(|o| o.branch == BRANCH).unwrap();
    assert_eq!((o.state.as_str(), o.deleted_branch), ("merged", true));
    assert!(!branch_exists(&repo));
}

#[tokio::test]
async fn the_delete_looks_again_and_refuses_a_stale_snapshot() {
    let repo = repo();
    let path = lost_on_others_tip(&repo);
    let mut stale = derived(&repo).await;
    assert_eq!(text(&stale, "mergedInto"), "other");
    commit_in(&path, "work.txt", "real work\n");
    git_in(&path, &["switch", "-q", "other"]);
    stale.insert("state".into(), "merged".into());
    stale.shift_remove("kind");
    stale.insert("dirty".into(), false.into());
    stale.insert("checkoutPresent".into(), true.into());
    let out = repo.sweep_reconciled(&repo.dir, &[stale]).await.unwrap();
    assert!(branch_exists(&repo));
    assert!(exists(&path));
    let o = out.iter().find(|o| o.branch == BRANCH).unwrap();
    assert!(!o.deleted_branch && !o.removed_checkout);
    let told = repo.world.told.lock().unwrap();
    let lines: Vec<_> = told
        .iter()
        .filter(|t| t["kind"] == "worktree.sweep.refused")
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["branch"], BRANCH);
    assert!(lines[0]["reason"].is_string());
    assert!(exists(registry_path(&repo.dir)));
}
