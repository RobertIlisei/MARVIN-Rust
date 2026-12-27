//! The gate records a pre-image before the write runs. Until the turn ends, an
//! entry whose file still equals it may be waiting for that write.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_trees::Trees;
use marvin_trees::checkpoints::Key;
use serde_json::Value;

fn key() -> Key {
    Key {
        project_id: "proj-p".into(),
        session_id: "sess-p".into(),
    }
}

fn record(repo: &Repo, rel: &str) {
    repo.record_pre_image(&key(), &repo.dir, "turn-1", &repo.path(rel))
        .unwrap();
}

fn listed(engine: &Trees) -> Vec<String> {
    engine
        .list_changes(&key())
        .iter()
        .filter_map(|r| r["path"].as_str().map(str::to_string))
        .collect()
}

fn busy(repo: &Repo, on: bool) {
    let mut held = repo.world.busy.lock().unwrap();
    if on {
        held.insert(key().session_id);
    } else {
        held.remove(&key().session_id);
    }
}

#[test]
fn a_listing_between_the_record_and_the_write_forgets_nothing() {
    for listings in [1, 2] {
        let repo = Repo::new();
        write(&repo.dir, "a.txt", "before\n");
        record(&repo, "a.txt");
        for _ in 0..listings {
            assert!(listed(&repo).is_empty());
        }
        write(&repo.dir, "a.txt", "agent\n");
        assert_eq!(listed(&repo), ["a.txt"], "{listings}");
        // The next edit must not take the agent's text for the pre-image.
        record(&repo, "a.txt");
        write(&repo.dir, "a.txt", "agent again\n");
        assert!(repo.reject_file(&key(), "a.txt"));
        assert_eq!(read(&repo.dir, "a.txt"), "before\n");
    }
}

#[test]
fn neither_does_accept_or_reject_of_one_file_or_of_all() {
    let repo = Repo::new();
    write(&repo.dir, "a.txt", "before\n");
    write(&repo.dir, "b.txt", "before\n");
    record(&repo, "a.txt");
    record(&repo, "b.txt");
    write(&repo.dir, "b.txt", "agent\n");
    assert!(!repo.accept_file(&key(), "a.txt"));
    assert!(!repo.reject_file(&key(), "a.txt"));
    assert_eq!(repo.accept_all(&key()), 1);
    assert_eq!(repo.reject_all(&key()), 0);
    assert!(repo.diff_file(&key(), "a.txt").is_none());
    write(&repo.dir, "a.txt", "agent\n");
    assert_eq!(listed(&repo), ["a.txt"]);
}

#[tokio::test]
async fn nor_does_a_commit_seen_while_the_turn_runs() {
    let repo = Repo::new();
    repo.commit("clean.txt", "c\n");
    repo.commit("twice.txt", "1\n");
    busy(&repo, true);
    record(&repo, "clean.txt");
    record(&repo, "twice.txt");
    write(&repo.dir, "twice.txt", "2\n");
    repo.git(&["commit", "-qam", "land"]);
    record(&repo, "twice.txt");
    repo.reconcile_committed(&key(), &repo.dir).await;
    assert!(listed(&repo).is_empty());
    write(&repo.dir, "clean.txt", "agent\n");
    write(&repo.dir, "twice.txt", "3\n");
    assert_eq!(listed(&repo), ["clean.txt", "twice.txt"]);
    assert!(repo.reject_file(&key(), "twice.txt"));
    assert!(
        repo.git(&["status", "--porcelain", "--", "twice.txt"])
            .is_empty()
    );
}

fn entries(repo: &Repo) -> usize {
    let raw = fs::read_to_string(format!(
        "{}/checkpoints/proj-p/sess-p/manifest.json",
        repo.data
    ));
    let manifest: Value = serde_json::from_str(&raw.unwrap()).unwrap();
    manifest["files"].as_object().unwrap().len()
}

#[test]
fn what_was_never_written_is_forgotten_when_the_turn_ends() {
    let repo = Repo::new();
    write(&repo.dir, "a.txt", "before\n");
    record(&repo, "a.txt");
    listed(&repo);
    assert_eq!(entries(&repo), 1);
    repo.forget_unchanged(&key());
    assert_eq!(entries(&repo), 0);
    // The user's own later edit is not the agent's.
    write(&repo.dir, "a.txt", "mine\n");
    assert!(listed(&repo).is_empty());
}

#[test]
fn a_restarted_engine_forgets_it_at_its_first_look() {
    let repo = Repo::new();
    write(&repo.dir, "a.txt", "before\n");
    write(&repo.dir, "b.txt", "before\n");
    record(&repo, "a.txt");
    record(&repo, "b.txt");
    write(&repo.dir, "b.txt", "agent\n");
    let restarted = repo.restarted(environment(&repo.dir));
    assert_eq!(listed(&restarted), ["b.txt"]);
    assert_eq!(entries(&repo), 1);
    write(&repo.dir, "a.txt", "mine\n");
    assert_eq!(listed(&restarted), ["b.txt"]);
}
