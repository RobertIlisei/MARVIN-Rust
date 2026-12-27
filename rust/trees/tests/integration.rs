//! `integration.test.ts` and `integration-job.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_files::projects::add_project;
use marvin_sessions::meta::{Seed, upsert_session_meta};
use marvin_trees::integration::sync_prompt;
use marvin_trees::worktrees::text;
use serde_json::{Value, json};

fn row<'a>(preview: &'a Value, slug: &str) -> &'a Value {
    preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["slug"] == slug)
        .unwrap()
}

fn has(row: &Value, wanted: Value) {
    for (key, value) in wanted.as_object().unwrap() {
        assert_eq!(&row[key], value, "{key} in {row}");
    }
}

#[tokio::test]
async fn previews_clean_conflict_and_behind_without_touching_the_checkout() {
    let repo = Repo::new();
    repo.commit("shared.ts", "base\n");
    let a = repo.tab("sa", Some("adds a file")).await;
    let b = repo.tab("sb", Some("edits shared")).await;
    commit_in(text(&a, "path"), "new.ts", "a\n");
    commit_in(text(&b, "path"), "shared.ts", "from b\n");
    repo.commit("shared.ts", "from main\n");
    repo.close("sa");
    repo.close("sb");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let preview = repo
        .preview_integration(&repo.dir, None, false)
        .await
        .unwrap();
    assert_eq!(preview["previewAvailable"], true);
    assert_eq!(preview["target"], "main");
    has(
        row(&preview, text(&a, "slug")),
        json!({"state": "ready", "commits": 1, "behind": 1, "verdict": "clean", "conflicts": []}),
    );
    has(
        row(&preview, text(&b, "slug")),
        json!({"state": "ready", "commits": 1, "behind": 1, "verdict": "conflict", "conflicts": ["shared.ts"]}),
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    let status = repo.git(&["status", "--porcelain"]);
    assert!(status.lines().all(|l| l.contains(".marvin/")), "{status}");
}

#[tokio::test]
async fn lists_an_open_tab_with_its_reason_and_an_empty_branch_as_clean() {
    let repo = Repo::new();
    let open = repo.tab("open", Some("still open")).await;
    commit_in(text(&open, "path"), "x.ts", "x\n");
    let preview = repo
        .preview_integration(&repo.dir, None, true)
        .await
        .unwrap();
    let found = row(&preview, text(&open, "slug"));
    has(found, json!({"state": "session", "verdict": "clean"}));
    assert!(
        found["skipReason"]
            .as_str()
            .unwrap()
            .contains("open chat tab"),
        "{found}"
    );
    let empty = repo.tab("empty", Some("nothing")).await;
    repo.close("empty");
    let slugs = [text(&empty, "slug").to_string()];
    let preview = repo
        .preview_integration(&repo.dir, Some(&slugs), false)
        .await
        .unwrap();
    has(
        &preview["rows"][0],
        json!({"commits": 0, "verdict": "clean", "skipReason": "has no commits"}),
    );
}

#[tokio::test]
async fn a_dry_run_names_conflicted_files_as_they_are() {
    let repo = Repo::new();
    repo.git(&["config", "core.quotePath", "true"]);
    let names = ["né \"q\" x.ts", "șt 'u'.ts"];
    let all = |body: &str| {
        for name in names {
            repo.commit(name, body);
        }
    };
    all("base\n");
    repo.git(&["branch", "other"]);
    let clean = repo.dry_run_merge(&repo.dir, "main", "other").await;
    assert_eq!((clean.verdict, clean.conflicts.len()), ("clean", 0));
    all("from main\n");
    repo.git(&["checkout", "-q", "other"]);
    all("from other\n");
    repo.git(&["checkout", "-q", "main"]);
    let out = repo.dry_run_merge(&repo.dir, "main", "other").await;
    assert_eq!(out.verdict, "conflict");
    let mut found = out.conflicts;
    found.sort();
    let mut wanted = names.map(String::from).to_vec();
    wanted.sort();
    assert_eq!(found, wanted);
}

#[tokio::test]
async fn a_dry_run_of_a_ref_that_does_not_exist_is_unknown() {
    let repo = Repo::new();
    assert_eq!(
        repo.dry_run_merge(&repo.dir, "main", "no-such-branch")
            .await
            .verdict,
        "unknown"
    );
}

#[test]
fn the_sync_prompt_names_branch_target_and_files_and_forbids_rebase_and_push() {
    let files = ["a.ts".to_string(), "b.ts".to_string()];
    let prompt = sync_prompt("marvin/tab/x", "main", "abcdef0123", &files);
    for part in [
        "`marvin/tab/x`",
        "`main` (abcdef0)",
        "a.ts, b.ts",
        "Do not rebase, do not push",
    ] {
        assert!(prompt.contains(part), "{part}: {prompt}");
    }
    assert!(sync_prompt("b", "main", "x", &[]).contains("no conflicts, but the branch is behind"));
}

#[tokio::test]
async fn sync_refuses_a_shared_tab_a_live_tab_and_a_missing_tree() {
    let repo = Repo::new();
    let data = DataDir(repo.data.clone().into());
    let project = add_project(&data, None, &repo.dir).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let save = |session: &str, tree: Value| {
        let posture = json!({"model": "m", "advisorModel": null, "personality": "ultron",
            "permissionStrategy": "auto", "thinkingMode": "high"});
        let seed = Seed {
            work_dir: repo.dir.clone(),
            tree,
            posture,
        };
        upsert_session_meta(&data, &project, session, seed, &[], js::now_ms())
            .unwrap()
            .unwrap();
    };
    let refused = async |session: &str| {
        repo.sync_with_target(&project, session, &repo.dir)
            .await
            .unwrap_err()
            .code
    };
    save("shared", json!({"mode": "shared"}));
    assert_eq!(refused("shared").await, "not-isolated");
    let tree = repo.tab("wt", None).await;
    save(
        "wt",
        json!({"mode": "worktree", "slug": text(&tree, "slug"), "path": text(&tree, "path"),
        "branch": text(&tree, "branch"), "base": text(&tree, "base")}),
    );
    repo.world.busy.lock().unwrap().insert("wt".into());
    assert_eq!(refused("wt").await, "turn-live");
    repo.world.busy.lock().unwrap().clear();
    fs::remove_dir_all(text(&tree, "path")).unwrap();
    assert_eq!(refused("wt").await, "worktree-missing");
    assert_eq!(refused("nobody").await, "not-isolated");
    assert!(repo.world.resumed.lock().unwrap().is_empty());
}

#[test]
fn a_job_reports_its_phase_and_counts_what_it_folded() {
    let repo = Repo::new();
    let dir = repo.dir.as_str();
    let job = || repo.integration_job(dir).unwrap();
    repo.start_integration_job(dir, "prepare-mr", 3);
    assert_eq!(job()["phase"], "preparing");
    repo.note_integration_progress(
        dir,
        &[
            ("phase", "squashing".into()),
            ("current", "marvin/tab/a".into()),
            ("done", 0.into()),
            ("branch", "mr/2026-09-11-x".into()),
        ],
    );
    has(
        &job(),
        json!({"phase": "squashing", "current": "marvin/tab/a", "done": 0, "total": 3, "branch": "mr/2026-09-11-x"}),
    );
    repo.note_integration_progress(
        dir,
        &[
            ("phase", "squashing".into()),
            ("current", "marvin/tab/b".into()),
            ("done", 1.into()),
        ],
    );
    assert_eq!(job()["done"], 1);
    repo.note_integration_progress(
        dir,
        &[
            ("phase", "committing".into()),
            ("current", Value::Null),
            ("done", 3.into()),
        ],
    );
    assert_eq!(job().get("current"), None);
    assert_eq!(job()["phase"], "committing");
}

#[test]
fn a_second_run_is_refused_on_one_project_and_allowed_on_another() {
    let repo = Repo::new();
    let (_root, other) = temp();
    assert!(
        repo.start_integration_job(&repo.dir, "prepare-mr", 2)
            .is_some()
    );
    assert!(
        repo.start_integration_job(&repo.dir, "merge-all", 2)
            .is_none()
    );
    assert!(repo.start_integration_job(&other, "merge-all", 1).is_some());
    repo.finish_integration_job(&repo.dir, true, "Squashed 2 branch(es).", None);
    assert!(
        repo.start_integration_job(&repo.dir, "prepare-mr", 1)
            .is_some()
    );
}

#[test]
fn the_outcome_stays_readable_after_the_end() {
    let repo = Repo::new();
    repo.start_integration_job(&repo.dir, "prepare-mr", 1);
    repo.note_integration_progress(
        &repo.dir,
        &[("phase", "pushing".into()), ("current", "gitlab".into())],
    );
    repo.finish_integration_job(
        &repo.dir,
        true,
        "Squashed 1 branch(es) into one commit on mr/x. Pushed to gitlab.",
        Some("mr/x"),
    );
    let job = repo.integration_job(&repo.dir).unwrap();
    has(
        &job,
        json!({"running": false, "ok": true, "branch": "mr/x"}),
    );
    assert!(
        job["summary"]
            .as_str()
            .unwrap()
            .contains("Pushed to gitlab")
    );
    assert!(job["finishedAt"].is_string());
    assert_eq!(job.get("current"), None);
}

#[test]
fn a_finished_run_is_forgotten_once_old() {
    let repo = Repo::new();
    repo.start_integration_job(&repo.dir, "merge-all", 1);
    let start = js::now_ms();
    repo.finish_integration_job(&repo.dir, true, "Merged 1 branch(es).", None);
    assert!(
        repo.integration_job_at(&repo.dir, start + 599_000)
            .is_some()
    );
    assert!(
        repo.integration_job_at(&repo.dir, start + 601_000 + 60_000)
            .is_none()
    );
}

#[test]
fn a_running_job_is_never_aged_out_and_notes_after_the_end_are_ignored() {
    let repo = Repo::new();
    repo.start_integration_job(&repo.dir, "prepare-mr", 1);
    repo.note_integration_progress(&repo.dir, &[("phase", "committing".into())]);
    assert_eq!(
        repo.integration_job_at(&repo.dir, js::now_ms() + 3_600_000)
            .unwrap()["running"],
        true
    );
    repo.finish_integration_job(&repo.dir, false, "The squash commit was refused.", None);
    repo.note_integration_progress(
        &repo.dir,
        &[("phase", "pushing".into()), ("current", "gitlab".into())],
    );
    has(
        &repo.integration_job(&repo.dir).unwrap(),
        json!({"running": false, "ok": false, "phase": "committing"}),
    );
}
