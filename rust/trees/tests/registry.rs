//! `worktree-registry-race.test.ts`, and the registry lock under load.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_trees::worktrees::{list_worktrees, registry_path, set, text};

#[tokio::test]
async fn a_tab_created_while_a_reconcile_is_in_flight_keeps_its_session() {
    let repo = Repo::new();
    repo.tab("first", Some("first")).await;
    let (flight, rec) = tokio::join!(
        repo.reconcile(&repo.dir, marvin_base::js::now_ms()),
        repo.tab("second", Some("tool-badge-colours"))
    );
    flight.unwrap();
    let found = repo.find_session_worktree(&repo.dir, "second").unwrap();
    assert_eq!(text(&found, "slug"), text(&rec, "slug"));
    repo.states(marvin_base::js::now_ms()).await;
    let stored: Vec<_> = list_worktrees(&repo.dir)
        .into_iter()
        .filter(|w| text(w, "branch") == text(&rec, "branch"))
        .collect();
    assert_eq!(stored.len(), 1);
    assert_eq!(text(&stored[0], "sessionId"), "second");
    assert_eq!(text(&stored[0], "task"), "tool-badge-colours");
}

#[tokio::test]
async fn a_close_written_while_a_reconcile_is_in_flight_is_not_undone() {
    let repo = Repo::new();
    repo.tab("s1", Some("one")).await;
    let (flight, ()) = tokio::join!(
        repo.reconcile(&repo.dir, marvin_base::js::now_ms()),
        async {
            repo.close("s1");
        }
    );
    flight.unwrap();
    assert!(set(
        &repo.find_session_worktree(&repo.dir, "s1").unwrap(),
        "finishedAt"
    ));
}

#[tokio::test]
async fn a_reconcile_keeps_fields_it_does_not_derive() {
    let repo = Repo::new();
    let rec = repo.tab("s1", Some("one")).await;
    commit_in(text(&rec, "path"), "a.txt", "a\n");
    assert!(repo.name_session_branch(&repo.dir, "s1").await.is_some());
    repo.states(marvin_base::js::now_ms()).await;
    assert_eq!(
        repo.find_session_worktree(&repo.dir, "s1").unwrap()["named"],
        true
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_writers_at_once_lose_nothing() {
    let repo = Repo::new();
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..8 {
        let (trees, dir) = (repo.trees.clone(), repo.dir.clone());
        tasks.spawn(async move {
            let session = format!("s{i}");
            let input = marvin_trees::worktrees::SessionInput {
                session_id: &session,
                title: Some(&session),
                ..Default::default()
            };
            trees.create_session_worktree(&dir, input).await.unwrap();
        });
        let (trees, dir) = (repo.trees.clone(), repo.dir.clone());
        tasks.spawn(async move {
            for _ in 0..3 {
                trees
                    .reconcile(&dir, marvin_base::js::now_ms())
                    .await
                    .unwrap();
                trees.bind_task(&dir, "/nowhere", "task").unwrap();
            }
        });
    }
    // Binding and closing from plain threads, against the same file.
    let writers: Vec<_> = (0..4)
        .map(|_| {
            let (trees, dir) = (repo.trees.clone(), repo.dir.clone());
            std::thread::spawn(move || {
                for i in 0..200 {
                    trees
                        .mark_session_closed(&dir, &format!("s{}", i % 8), 1)
                        .unwrap();
                    trees
                        .reopen_session_record(&dir, &format!("s{}", i % 8))
                        .unwrap();
                    let raw = std::fs::read_to_string(registry_path(&dir)).unwrap_or_default();
                    assert!(
                        raw.is_empty() || serde_json::from_str::<serde_json::Value>(&raw).is_ok()
                    );
                }
            })
        })
        .collect();
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    for w in writers {
        w.join().unwrap();
    }
    let stored = list_worktrees(&repo.dir);
    let mut sessions: Vec<&str> = stored.iter().map(|w| text(w, "sessionId")).collect();
    sessions.sort_unstable();
    assert_eq!(sessions, ["s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7"]);
}

fn plant(repo: &Repo, row: &str) -> String {
    let path = registry_path(&repo.dir);
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen('[', &format!("[{row},"), 1);
    std::fs::write(&path, &text).unwrap();
    text
}

#[tokio::test]
async fn a_row_without_a_branch_stops_a_reconcile_and_a_new_tab() {
    for row in ["{\"zzJunk\": 1}", "7", "null"] {
        let repo = Repo::new();
        repo.tab("s1", Some("one")).await;
        let held = plant(&repo, row);
        let now = marvin_base::js::now_ms();
        assert!(repo.trees.reconcile(&repo.dir, now).await.is_err(), "{row}");
        let input = marvin_trees::worktrees::SessionInput {
            session_id: "s2",
            ..Default::default()
        };
        let made = repo.trees.create_session_worktree(&repo.dir, input).await;
        assert!(made.is_err(), "{row}");
        let after = std::fs::read_to_string(registry_path(&repo.dir)).unwrap();
        assert_eq!(after, held, "{row}");
    }
}

#[tokio::test]
async fn closing_a_tab_keeps_a_row_that_is_not_a_record_and_refuses_over_a_null() {
    let repo = Repo::new();
    repo.tab("s1", Some("one")).await;
    plant(&repo, "7");
    repo.close("s1");
    let after = std::fs::read_to_string(registry_path(&repo.dir)).unwrap();
    assert!(
        after.contains("\n    7") && after.contains("finishedAt"),
        "{after}"
    );

    let repo = Repo::new();
    repo.tab("s1", Some("one")).await;
    let held = plant(&repo, "null");
    let _ = repo
        .trees
        .mark_session_closed(&repo.dir, "s1", marvin_base::js::now_ms());
    let after = std::fs::read_to_string(registry_path(&repo.dir)).unwrap();
    assert_eq!(after, held);
}

#[tokio::test]
async fn a_registry_that_cannot_be_read_is_never_replaced() {
    let repo = Repo::new();
    repo.tab("s1", Some("one")).await;
    let file = registry_path(&repo.dir);
    let before = std::fs::read(&file).unwrap();
    let allow = |mode| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    let refused = repo.try_tab("s2", Some("two")).await.unwrap_err();
    allow(0o600);
    assert!(refused.contains("cannot be read"), "{refused}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let trees = list_worktrees(&repo.dir);
    assert_eq!(trees.len(), 1);
    // Nothing is left of the tree that was refused.
    assert!(!std::path::Path::new(&repo.path(".marvin/worktrees/tab-two")).exists());
}
