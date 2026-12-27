//! `prepare-merge-request.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use marvin_base::js;
use marvin_trees::merge_request::{MergeRequestInput, MergeRequestOutcome};
use marvin_trees::worktrees::{Record, text};

async fn task(repo: &Repo, name: &str) -> Record {
    repo.create_worktree(&repo.dir, name).await.unwrap()
}

fn file(rec: &Record, name: &str, body: &str) {
    commit_in(text(rec, "path"), name, body);
}

fn input<'a>(slugs: &[&Record]) -> MergeRequestInput<'a> {
    MergeRequestInput {
        slugs: slugs.iter().map(|r| text(r, "slug").to_string()).collect(),
        ..MergeRequestInput::default()
    }
}

async fn prepare(repo: &Repo, input: MergeRequestInput<'_>) -> MergeRequestOutcome {
    repo.prepare_merge_request(&repo.dir, input).await.unwrap()
}

fn merged(out: &MergeRequestOutcome) -> Vec<&str> {
    out.merged.iter().map(|m| m.slug.as_str()).collect()
}

/// A bare repository as the `gitlab` remote `main` tracks.
fn remote(repo: &Repo) -> (tempfile::TempDir, String) {
    let (root, bare) = temp();
    git_in(&bare, &["init", "-q", "--bare", "."]);
    repo.git(&["remote", "add", "gitlab", &bare]);
    repo.git(&["push", "-q", "-u", "gitlab", "main"]);
    (root, bare)
}

fn today() -> String {
    js::now_iso()[..10].to_string()
}

#[tokio::test]
async fn squashes_every_chosen_branch_into_one_commit_and_leaves_the_rest() {
    let repo = Repo::new();
    let (a, b) = (
        task(&repo, "first task").await,
        task(&repo, "second task").await,
    );
    file(&a, "a.ts", "x\n");
    file(&a, "a2.ts", "x\n");
    file(&b, "b.ts", "x\n");
    write(&repo.dir, "README.md", "edited\n");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let out = prepare(
        &repo,
        MergeRequestInput {
            name: Some("RLS hardening".into()),
            ..input(&[&a, &b])
        },
    )
    .await;
    assert!(out.ok, "{}", out.summary);
    assert!(
        regex::Regex::new(r"^mr/\d{4}-\d{2}-\d{2}-rls-hardening$")
            .unwrap()
            .is_match(&out.branch),
        "{}",
        out.branch
    );
    let branches: Vec<&str> = out.merged.iter().map(|m| m.branch.as_str()).collect();
    assert_eq!(branches, [text(&a, "branch"), text(&b, "branch")]);
    assert_eq!(
        repo.git(&["rev-list", "--count", &format!("{head}..{}", out.branch)]),
        "1"
    );
    let files = repo.git(&["ls-tree", "--name-only", &out.branch]);
    assert!(files.contains("a2.ts") && files.contains("b.ts"));
    assert!(
        out.message.starts_with("chore: integrate 2 branches"),
        "{}",
        out.message
    );
    assert!(
        repo.git(&["log", "-1", "--format=%B", &out.branch])
            .contains("first task")
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert!(repo.git(&["status", "--porcelain"]).contains("README.md"));
    assert!(!repo.git(&["worktree", "list"]).contains("/mr-"));
    assert_eq!(
        repo.git(&[
            "rev-list",
            "--count",
            &format!("{head}..{}", text(&a, "branch"))
        ]),
        "2"
    );
    assert!(out.summary.contains("Not pushed"), "{}", out.summary);
}

#[tokio::test]
async fn skips_an_open_tab_and_stops_at_a_conflict_naming_it() {
    let repo = Repo::new();
    let a = task(&repo, "clean").await;
    file(&a, "same.ts", "from a\n");
    let c = task(&repo, "clashing").await;
    file(&c, "same.ts", "from c\n");
    let s = repo.tab("s1", Some("open tab")).await;
    file(&s, "tab.ts", "x\n");
    let mut asked = input(&[&a, &c, &s]);
    asked.slugs.push("nope".into());
    let out = prepare(&repo, asked).await;
    assert!(out.ok, "{}", out.summary);
    assert_eq!(merged(&out), [text(&a, "slug")]);
    assert_eq!(out.stopped.as_ref().unwrap().slug, text(&c, "slug"));
    let reason = |slug: &str| {
        out.skipped
            .iter()
            .find(|k| k.slug == slug)
            .unwrap()
            .reason
            .clone()
    };
    assert!(reason(text(&s, "slug")).contains("open tab"));
    assert!(reason("nope").contains("no such"));
    assert!(
        repo.git(&["ls-tree", "--name-only", &out.branch])
            .contains("same.ts")
    );
    assert_eq!(
        repo.git(&["show", &format!("{}:same.ts", out.branch)]),
        "from a"
    );
    assert!(out.summary.contains("Stopped at"));
}

#[tokio::test]
async fn strips_a_typed_prefix_and_lends_the_temporary_tree_its_preparation() {
    let repo = Repo::new();
    let a = task(&repo, "billing replay").await;
    file(&a, "a.ts", "x\n");
    let prepared = Arc::new(Mutex::new(Vec::<String>::new()));
    let told = prepared.clone();
    let out = prepare(
        &repo,
        MergeRequestInput {
            name: Some(format!("mr/{}-billing", today())),
            prepare: Some(Box::new(move |path| {
                told.lock().unwrap().push(path);
                Box::pin(async { Ok(()) })
            })),
            ..input(&[&a])
        },
    )
    .await;
    assert!(out.ok, "{}", out.summary);
    assert_eq!(out.branch, format!("mr/{}-billing", today()));
    let prepared = prepared.lock().unwrap().clone();
    assert_eq!(prepared.len(), 1);
    assert!(
        prepared[0].contains(&format!("mr-{}-billing-", today())),
        "{}",
        prepared[0]
    );
    assert!(!exists(&prepared[0]));
}

#[tokio::test]
async fn registers_a_run_the_panel_can_follow() {
    let repo = Repo::new();
    let a = task(&repo, "billing replay").await;
    file(&a, "a.ts", "x\n");
    let out = prepare(&repo, input(&[&a])).await;
    assert!(out.ok, "{}", out.summary);
    let job = repo.integration_job(&repo.dir).unwrap();
    assert_eq!(job["kind"], "prepare-mr");
    assert_eq!(
        (job["running"].as_bool(), job["ok"].as_bool()),
        (Some(false), Some(true))
    );
    assert_eq!(job["branch"].as_str(), Some(out.branch.as_str()));
    assert_eq!(job["summary"].as_str(), Some(out.summary.as_str()));
}

#[tokio::test]
async fn refuses_while_another_integration_runs() {
    let repo = Repo::new();
    let a = task(&repo, "billing replay").await;
    file(&a, "a.ts", "x\n");
    repo.start_integration_job(&repo.dir, "merge-all", 1);
    let out = prepare(&repo, input(&[&a])).await;
    assert!(
        !out.ok && out.summary.contains("already running") && out.branch.is_empty(),
        "{}",
        out.summary
    );
}

#[tokio::test]
async fn a_run_stopped_by_a_conflict_does_not_push_a_partial_integration() {
    let repo = Repo::new();
    let (_root, bare) = remote(&repo);
    let a = task(&repo, "first task").await;
    file(&a, "same.ts", "from a\n");
    let c = task(&repo, "clashing task").await;
    file(&c, "same.ts", "from c\n");
    let out = prepare(
        &repo,
        MergeRequestInput {
            push: true,
            open_merge_request: true,
            ..input(&[&a, &c])
        },
    )
    .await;
    assert_eq!(merged(&out), [text(&a, "slug")]);
    assert_eq!(out.stopped.as_ref().unwrap().slug, text(&c, "slug"));
    assert_eq!(
        out.message.lines().next(),
        Some("chore: integrate first task")
    );
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s", &out.branch]),
        "chore: integrate first task"
    );
    assert!(out.pushed.is_none());
    assert_eq!(git_in(&bare, &["branch", "--list", "mr/*"]), "");
    assert!(
        out.summary.contains("Not pushed") && out.summary.contains(text(&c, "branch")),
        "{}",
        out.summary
    );
}

#[tokio::test]
async fn keeps_the_users_own_message_when_a_branch_is_dropped() {
    let repo = Repo::new();
    let a = task(&repo, "first task").await;
    file(&a, "same.ts", "from a\n");
    let c = task(&repo, "clashing task").await;
    file(&c, "same.ts", "from c\n");
    let asked = MergeRequestInput {
        message: Some("feat(billing): the wording I typed".into()),
        ..input(&[&a, &c])
    };
    let out = prepare(&repo, asked).await;
    assert_eq!(out.message, "feat(billing): the wording I typed");
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s", &out.branch]),
        "feat(billing): the wording I typed"
    );
}

#[tokio::test]
async fn integrates_nothing_and_leaves_no_branch_when_nothing_was_finished() {
    let repo = Repo::new();
    let s = repo.tab("s1", Some("open tab")).await;
    file(&s, "tab.ts", "x\n");
    let out = prepare(&repo, input(&[&s])).await;
    assert!(!out.ok);
    assert_eq!(repo.git(&["branch", "--list", "mr/*"]), "");
}

#[tokio::test]
async fn pushes_to_the_tracked_remote_and_reports_a_refused_push_option() {
    let repo = Repo::new();
    let (_root, bare) = remote(&repo);
    assert_eq!(
        repo.detect_merge_target(&repo.dir).await,
        Some(("gitlab".into(), "main".into()))
    );
    let a = task(&repo, "ship it").await;
    file(&a, "a.ts", "x\n");
    let pushed = prepare(
        &repo,
        MergeRequestInput {
            push: true,
            ..input(&[&a])
        },
    )
    .await;
    assert!(pushed.ok, "{}", pushed.summary);
    assert_eq!(pushed.pushed.as_ref().unwrap().remote, "gitlab");
    assert!(git_in(&bare, &["branch", "--list", "mr/*"]).contains(&pushed.branch));
    let b = task(&repo, "ship it again").await;
    file(&b, "b.ts", "x\n");
    let asked = MergeRequestInput {
        push: true,
        open_merge_request: true,
        ..input(&[&b])
    };
    let out = prepare(&repo, asked).await;
    assert!(!out.ok);
    assert!(
        out.summary.contains("Push to gitlab failed"),
        "{}",
        out.summary
    );
    assert!(
        repo.git(&["branch", "--list", &out.branch])
            .contains(&out.branch)
    );
}

#[tokio::test]
async fn reconcile_reports_a_tip_date_and_line_counts() {
    let repo = Repo::new();
    let a = task(&repo, "counted").await;
    file(&a, "a.ts", "one\ntwo\n");
    let rows = repo.reconcile(&repo.dir, later()).await.unwrap();
    let row = rows
        .iter()
        .find(|w| text(w, "slug") == text(&a, "slug"))
        .unwrap();
    assert!(text(row, "lastCommitAt").starts_with("20"));
    assert_eq!(
        (row["added"].as_u64(), row["removed"].as_u64()),
        (Some(2), Some(0))
    );
}
