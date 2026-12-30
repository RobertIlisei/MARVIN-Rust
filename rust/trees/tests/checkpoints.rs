//! `change-checkpoints.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_trees::checkpoints::Key;
use serde_json::Value;

fn key() -> Key {
    Key {
        project_id: "proj-t".into(),
        session_id: "sess-t".into(),
    }
}

struct At {
    repo: Repo,
    _root: tempfile::TempDir,
    cwd: String,
}

fn at() -> At {
    let (_root, cwd) = temp();
    At {
        repo: Repo::new(),
        _root,
        cwd,
    }
}

impl At {
    fn seed(&self, rel: &str, content: &str) {
        write(&self.cwd, rel, content);
    }

    fn abs(&self, rel: &str) -> String {
        format!("{}/{rel}", self.cwd)
    }

    fn record(&self, turn: &str, path: &str) {
        self.repo
            .record_pre_image(&key(), &self.cwd, turn, path)
            .unwrap();
    }

    fn agent_writes(&self, rel: &str, content: &str) {
        self.record("turn-1", &self.abs(rel));
        self.seed(rel, content);
    }

    fn changes(&self) -> Vec<Value> {
        self.repo.list_changes(&key())
    }

    fn paths(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .changes()
            .iter()
            .map(|c| c["path"].as_str().unwrap().into())
            .collect();
        all.sort();
        all
    }

    fn read(&self, rel: &str) -> String {
        read(&self.cwd, rel)
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.cwd, args)
    }

    fn hunks(&self, rel: &str) -> usize {
        self.repo.diff_file(&key(), rel).unwrap()["hunks"]
            .as_array()
            .unwrap()
            .len()
    }
}

#[test]
fn a_modified_file_appears_with_counts_and_the_first_touch_wins() {
    let it = at();
    it.seed("a.txt", "one\ntwo\nthree\n");
    it.agent_writes("a.txt", "one\nTWO\nthree\n");
    it.agent_writes("a.txt", "one\nTWO!\nthree\n");
    let changes = it.changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (&changes[0]["path"], &changes[0]["status"]),
        (&"a.txt".into(), &"modified".into())
    );
    assert_eq!(
        (
            changes[0]["additions"].as_u64(),
            changes[0]["deletions"].as_u64()
        ),
        (Some(1), Some(1))
    );
}

#[tokio::test]
async fn a_committed_change_drops_from_the_review_and_an_uncommitted_one_stays() {
    let it = at();
    init(&it.cwd);
    it.git(&["commit", "--allow-empty", "-q", "-m", "root"]);
    it.seed("kept.txt", "k1\n");
    it.seed("done.txt", "d1\n");
    it.git(&["add", "-A"]);
    it.git(&["commit", "-q", "-m", "seed"]);
    it.agent_writes("kept.txt", "k1\nk2\n");
    it.agent_writes("done.txt", "d1\nd2\n");
    assert_eq!(it.paths(), ["done.txt", "kept.txt"]);
    it.git(&["add", "done.txt"]);
    it.git(&["commit", "-q", "-m", "land done.txt"]);
    assert_eq!(
        it.repo.reconcile_committed(&key(), &it.cwd).await,
        ["done.txt"]
    );
    assert_eq!(it.paths(), ["kept.txt"]);
}

#[tokio::test]
async fn reconcile_does_nothing_outside_a_repository() {
    let it = at();
    it.agent_writes("a.txt", "one\n");
    assert!(
        it.repo
            .reconcile_committed(&key(), &it.cwd)
            .await
            .is_empty()
    );
    assert_eq!(it.changes().len(), 1);
}

#[test]
fn an_agent_created_file_lists_as_added_and_a_deleted_one_as_deleted() {
    let it = at();
    it.agent_writes("new.txt", "hello\n");
    it.seed("old.txt", "bye\n");
    it.record("turn-1", &it.abs("old.txt"));
    fs::remove_file(it.abs("old.txt")).unwrap();
    let found: Vec<(String, String)> = it
        .changes()
        .iter()
        .map(|c| {
            (
                c["path"].as_str().unwrap().into(),
                c["status"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert!(
        found.contains(&("new.txt".into(), "added".into())),
        "{found:?}"
    );
    assert!(
        found.contains(&("old.txt".into(), "deleted".into())),
        "{found:?}"
    );
}

#[test]
fn entries_back_at_their_baseline_are_dropped() {
    let it = at();
    it.seed("a.txt", "same\n");
    it.agent_writes("a.txt", "different\n");
    it.seed("a.txt", "same\n");
    assert!(it.changes().is_empty());
}

#[test]
fn paths_outside_the_workspace_are_ignored() {
    let it = at();
    let _ = it.repo.record_pre_image(&key(), &it.cwd, "t", "/etc/hosts");
    assert!(it.changes().is_empty());
}

#[test]
fn reject_restores_what_was_there_before_the_agent_not_head() {
    let it = at();
    it.seed("a.txt", "user-uncommitted-state\n");
    it.agent_writes("a.txt", "agent-version\n");
    assert!(it.repo.reject_file(&key(), "a.txt"));
    assert_eq!(it.read("a.txt"), "user-uncommitted-state\n");
    assert!(it.changes().is_empty());
}

#[test]
fn reject_of_an_added_file_deletes_it() {
    let it = at();
    it.agent_writes("created.txt", "agent made me\n");
    assert!(it.repo.reject_file(&key(), "created.txt"));
    assert!(!exists(it.abs("created.txt")));
}

#[test]
fn accept_keeps_the_disk_and_clears_the_entry() {
    let it = at();
    it.seed("a.txt", "before\n");
    it.agent_writes("a.txt", "after\n");
    assert!(it.repo.accept_file(&key(), "a.txt"));
    assert_eq!(it.read("a.txt"), "after\n");
    assert!(it.changes().is_empty());
}

fn two_hunks() -> (At, String) {
    let pad = "pad\n".repeat(10);
    let base = format!("line\nalpha\n{pad}omega\n");
    let edited = format!("line\nALPHA\n{pad}OMEGA\n");
    let it = at();
    it.seed("two.txt", &base);
    it.agent_writes("two.txt", &edited);
    (it, edited)
}

#[test]
fn two_separated_edits_are_two_hunks() {
    assert_eq!(two_hunks().0.hunks("two.txt"), 2);
}

#[test]
fn reject_of_a_hunk_reverts_only_that_hunk() {
    let (it, _) = two_hunks();
    assert!(it.repo.reject_hunk(&key(), "two.txt", 0));
    let now = it.read("two.txt");
    assert!(now.contains("alpha") && now.contains("OMEGA"), "{now}");
    assert_eq!(it.hunks("two.txt"), 1);
}

#[test]
fn accept_of_a_hunk_moves_the_baseline_so_reject_all_keeps_it() {
    let (it, _) = two_hunks();
    assert!(it.repo.accept_hunk(&key(), "two.txt", 0));
    assert_eq!(it.repo.reject_all(&key()), 1);
    let now = it.read("two.txt");
    assert!(now.contains("ALPHA") && now.contains("omega"), "{now}");
    assert!(it.changes().is_empty());
}

#[test]
fn accepting_every_hunk_settles_the_file() {
    let (it, edited) = two_hunks();
    assert!(it.repo.accept_hunk(&key(), "two.txt", 0));
    assert!(it.repo.accept_hunk(&key(), "two.txt", 0));
    assert!(it.changes().is_empty());
    assert_eq!(it.read("two.txt"), edited);
}

#[test]
fn a_stale_hunk_index_misses_safely() {
    let (it, edited) = two_hunks();
    assert!(!it.repo.reject_hunk(&key(), "two.txt", 7));
    assert_eq!(it.read("two.txt"), edited);
}

#[test]
fn accept_all_clears_and_reject_all_restores() {
    let it = at();
    it.seed("x.txt", "x0\n");
    it.agent_writes("x.txt", "x1\n");
    it.agent_writes("y.txt", "y1\n");
    assert_eq!(it.repo.accept_all(&key()), 2);
    assert!(it.changes().is_empty());
    assert_eq!(it.read("x.txt"), "x1\n");
    it.agent_writes("x.txt", "x2\n");
    it.agent_writes("z.txt", "z1\n");
    assert_eq!(it.repo.reject_all(&key()), 2);
    assert_eq!(it.read("x.txt"), "x1\n");
    assert!(!exists(it.abs("z.txt")));
}

/// Many turns of one tab record at once: the manifest keeps every entry.
#[test]
fn many_records_at_once_lose_nothing() {
    let it = at();
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let it = &it;
            scope.spawn(move || {
                for n in 0..25 {
                    let name = format!("f-{writer}-{n}.txt");
                    it.seed(&name, "before\n");
                    it.agent_writes(&name, "after\n");
                    it.changes();
                }
            });
        }
    });
    assert_eq!(it.changes().len(), 200);
    assert_eq!(it.repo.reject_all(&key()), 200);
    assert_eq!(it.read("f-7-24.txt"), "before\n");
}

/// What `change` answers while the file cannot be read; it is there as before.
fn unreadable<T>(file: &std::path::Path, change: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let allow = |mode| std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
    let before = std::fs::read(file).unwrap();
    allow(0o000).unwrap();
    let answer = change();
    allow(0o600).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before, "{}", file.display());
    answer
}

#[test]
fn a_manifest_that_cannot_be_read_is_never_replaced() {
    let at = at();
    at.seed("a.txt", "a\n");
    at.agent_writes("a.txt", "b\n");
    let file = format!("{}/checkpoints/proj-t/sess-t/manifest.json", at.repo.data);
    let refused = unreadable(file.as_ref(), || {
        at.repo
            .record_pre_image(&key(), &at.cwd, "turn-2", &at.abs("c.txt"))
    });
    assert!(refused.unwrap_err().contains("cannot be read"));
    assert_eq!(at.paths(), ["a.txt"]);
}
