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
