//! A quit while a first snapshot is running (ADR-0144): the engine waits for it
//! within its quit limit, or drops it; nothing panics, and the manifest is
//! whole or untouched.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use marvin_trees::rewind::Tab;
use marvin_trees::rewind_git::Limits;
use serde_json::{Value, json};

/// The manifest of the one tab, if one was written.
fn manifest(dir: &std::path::Path) -> Option<Value> {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = manifest(&path) {
                return Some(found);
            }
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if path.to_string_lossy().contains("rewind") && !path.to_string_lossy().ends_with(".tmp") {
            return Some(serde_json::from_str(&text).expect("half a manifest"));
        }
    }
    None
}

/// Begins a capture that takes a second, then quits as the engine does: waits
/// `limit` for the captures and drops the runtime.
fn quit_after(turn_ended: bool, pause: Duration, limit: Duration) -> Option<Value> {
    let repo = Repo::new();
    repo.commit("a.txt", "a0\n");
    write(&repo.dir, ".git/info/attributes", "*.slow filter=slow\n");
    repo.git(&["config", "filter.slow.clean", "sleep 1; cat"]);
    write(&repo.dir, "big.slow", "x\n");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let tab = Tab {
            project_id: "proj-q".into(),
            session_id: "s-quit".into(),
        };
        let id = repo
            .begin_turn_capture(&tab, "t1", &repo.dir, Limits::default())
            .await
            .unwrap();
        tokio::time::sleep(pause).await;
        if turn_ended {
            drop(repo.end_turn_capture(id));
        }
        let _ = tokio::time::timeout(limit, repo.captures_settled()).await;
    });
    drop(runtime);
    manifest(std::path::Path::new(&repo.data))
}

#[test]
fn a_quit_while_a_first_snapshot_runs_waits_for_it_or_leaves_the_manifest_whole() {
    let panics = Arc::new(AtomicUsize::new(0));
    let seen = panics.clone();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        seen.fetch_add(1, Ordering::SeqCst);
        eprintln!("{info}");
    }));
    // Within the limit: waited for, whether or not the turn had ended.
    for turn_ended in [true, false] {
        for _ in 0..3 {
            let m = quit_after(turn_ended, Duration::ZERO, Duration::from_secs(10))
                .expect("the first snapshot was not waited for");
            let interval = &m["intervals"][0];
            assert!(interval["pre"]["tree"].is_string(), "{m}");
            assert_eq!(interval["post"].is_object(), turn_ended, "{m}");
        }
    }
    // Past the limit, at different points of the capture: whole or untouched.
    for step in 0..20 {
        let pause = Duration::from_millis(step * 70);
        if let Some(m) = quit_after(step % 2 == 0, pause, Duration::from_millis(1)) {
            assert_eq!(m["intervals"][0]["id"], json!("t1"), "{m}");
            assert!(m["intervals"][0]["pre"]["tree"].is_string(), "{m}");
        }
    }
    std::panic::set_hook(before);
    assert_eq!(panics.load(Ordering::SeqCst), 0);
}
