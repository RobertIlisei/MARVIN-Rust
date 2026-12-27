//! `backlog-concurrency.test.ts` and `memory-concurrency.test.ts`, case by
//! case, and the two-process case the engine adds.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use marvin_claude::ToolResult;
use marvin_notes::backlog::index::{CLOSED_INDEX_FILE, scan_store};
use marvin_notes::backlog::*;
use marvin_notes::tools::ToolSet;
use marvin_notes::tools::memory::{MemoryTools, rewrite_memory_index};
use serde_json::{Value, json};

const WORDS: [&str; 10] = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
];

/// Run every job on its own thread, started together.
fn together<T: Send, F: FnOnce() -> T + Send>(jobs: impl IntoIterator<Item = F>) -> Vec<T> {
    std::thread::scope(|s| {
        let running: Vec<_> = jobs.into_iter().map(|job| s.spawn(job)).collect();
        running
            .into_iter()
            .map(|t| t.join().expect("thread"))
            .collect()
    })
}

fn claim(dir: &Path, id: &str, session: &str) -> Result<(BacklogItem, bool), ClaimRefusal> {
    let claim = Claim {
        session_id: session.into(),
        branch: None,
    };
    claim_backlog_item(dir, id, &claim, "2026-12-27T00:00:00.000Z")
}

fn update(dir: &Path, id: &str, fields: UpdateFields) -> bool {
    update_backlog_item(dir, id, &fields, 1_800_000_000_000).is_ok()
}

fn note(text: String) -> UpdateFields {
    UpdateFields {
        note: Some(text),
        ..UpdateFields::default()
    }
}

fn high() -> UpdateFields {
    UpdateFields {
        severity: Some(json!("high")),
        ..UpdateFields::default()
    }
}

fn item(dir: &Path, id: &str) -> BacklogItem {
    get_backlog_item(dir, id).expect("item")
}

/// Both indexes as they are, against the same two built again from the files.
fn expect_indexes_fresh(p: &Project) {
    let closed_path = p.dir().join(".marvin").join(CLOSED_INDEX_FILE);
    let open = p.index();
    let closed = std::fs::read_to_string(&closed_path).unwrap_or_default();
    let _ = std::fs::remove_file(&closed_path);
    scan_store(p.dir());
    rewrite_backlog_index(p.dir()).expect("index");
    assert_eq!(open, p.index());
    if !closed.is_empty() {
        assert_eq!(closed, read(&closed_path));
    }
}

fn one_item() -> Project {
    let p = project();
    add_backlog_item(p.dir(), &input("One item")).expect("add");
    p
}

#[test]
fn gives_an_item_to_one_of_two_claimers_and_names_the_holder() {
    for _ in 0..20 {
        let p = one_item();
        let dir = p.dir();
        let results = together(["tab-a", "tab-b"].map(|tab| move || claim(dir, "one-item", tab)));
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        let holder = item(p.dir(), "one-item").claimed_by;
        for result in results {
            match result {
                Ok((item, _)) => assert_eq!(item.claimed_by, holder),
                Err(ClaimRefusal::Held {
                    error,
                    holder_session_id,
                    ..
                }) => {
                    assert!(error.contains("already being worked"));
                    assert_eq!(holder_session_id, holder);
                }
                Err(other) => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn lets_the_same_tab_claim_twice_at_once() {
    let p = one_item();
    let dir = p.dir();
    let held = together((0..2).map(|_| move || claim(dir, "one-item", "tab-a").expect("claim").1));
    assert_eq!(held.iter().filter(|h| **h).count(), 1);
}

#[test]
fn keeps_both_of_two_field_edits_made_at_once() {
    for _ in 0..20 {
        let p = one_item();
        let dir = p.dir();
        let body = UpdateFields {
            body: Some("new body".into()),
            ..UpdateFields::default()
        };
        together(vec![
            Box::new(move || update(dir, "one-item", body)) as Box<dyn FnOnce() -> bool + Send>,
            Box::new(move || update(dir, "one-item", high())),
        ]);
        let item = item(dir, "one-item");
        assert!(item.body.contains("new body"));
        assert_eq!(item.severity, Severity::High);
        expect_indexes_fresh(&p);
    }
}

#[test]
fn loses_nothing_in_50_mixed_operations_on_one_item() {
    let p = one_item();
    let dir = p.dir();
    together((0..50).map(|i| {
        move || {
            let marker = format!("marker-{i};");
            match i % 5 {
                0 => assert!(update(dir, "one-item", note(marker))),
                1 => {
                    set_backlog_status(dir, "one-item", Status::Open, Some(&marker), None)
                        .expect("status");
                }
                2 => {
                    append_backlog_note(dir, "one-item", &marker).expect("note");
                }
                3 => {
                    let _ = claim(dir, "one-item", &format!("tab-{i}"));
                }
                _ => {
                    let fields = UpdateFields {
                        severity: Some(json!("high")),
                        ..note(marker)
                    };
                    assert!(update(dir, "one-item", fields));
                }
            }
        }
    }));
    let item = item(dir, "one-item");
    for i in (0..50).filter(|i| i % 5 != 3) {
        assert!(item.body.contains(&format!("marker-{i};")), "{i}");
    }
    assert_eq!(item.severity, Severity::High);
    expect_indexes_fresh(&p);
}

#[test]
fn appends_an_export_note_without_undoing_a_claim() {
    let p = one_item();
    claim(p.dir(), "one-item", "tab-a").expect("claim");
    let item = append_backlog_note(p.dir(), "one-item", "exported").expect("note");
    assert_eq!(item.status, Status::Doing);
    assert_eq!(item.claimed_by, "tab-a");
    assert!(item.body.contains("> doing \u{2014} exported"));
}

#[test]
fn does_not_close_from_git_when_the_guard_no_longer_holds() {
    let p = one_item();
    let res = resolve_derived_backlog_item(p.dir(), "one-item", "abc", "s", "main", |_| false);
    assert!(res.is_err());
    assert_eq!(item(p.dir(), "one-item").status, Status::Open);
}

#[test]
fn releases_the_lock_when_a_write_fails() {
    let p = one_item();
    let dir = p.dir().join(".marvin/backlog");
    let mode =
        |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).expect("mode");
    let low = || UpdateFields {
        severity: Some(json!("low")),
        ..UpdateFields::default()
    };
    mode(0o500);
    let failed = update(p.dir(), "one-item", low());
    mode(0o700);
    assert!(!failed);
    assert!(update(p.dir(), "one-item", low()));
    let left: Vec<_> = std::fs::read_dir(&dir)
        .expect("dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(left, ["one-item.md"]);
}

#[test]
fn adds_one_item_when_the_same_title_arrives_many_times() {
    let p = project();
    let dir = p.dir();
    let created = together((0..10).map(|_| {
        move || {
            add_backlog_item(dir, &input("Same title"))
                .expect("add")
                .created
        }
    }));
    assert_eq!(created.iter().filter(|c| **c).count(), 1);
    assert_eq!(p.list().len(), 1);
}

#[test]
fn loses_nothing_in_50_mixed_operations_over_many_items() {
    let p = project();
    let dir = p.dir();
    for w in WORDS {
        add_backlog_item(dir, &input(&format!("{w} {w}work {w}case"))).expect("add");
    }
    let id = |w: &str| format!("{w}-{w}work-{w}case");
    let mut jobs: Vec<Box<dyn FnOnce() + Send + '_>> = Vec::new();
    for (i, w) in WORDS.into_iter().enumerate() {
        jobs.push(Box::new(move || {
            assert!(update(dir, &id(w), note(format!("note-{w}"))));
        }));
        // The claim comes before the resolve or the edit of the same item.
        jobs.push(Box::new(move || {
            claim(dir, &id(w), "tab-a").expect("claim");
            if i < 5 {
                resolve_backlog_item(dir, &id(w), Status::Done, None).expect("resolve");
            } else {
                assert!(update(dir, &id(w), high()));
            }
        }));
        jobs.push(Box::new(move || {
            let added = add_backlog_item(dir, &input(&format!("new{w} extra{w} thing{w}")));
            added.expect("add");
        }));
        jobs.push(Box::new(move || match i % 3 {
            0 => {
                relink_backlog_notes(dir);
            }
            1 => {
                note_claim_branch(dir, "tab-a", "br");
            }
            _ => {
                list_backlog(dir, Some("done"));
            }
        }));
    }
    together(jobs);
    for (i, w) in WORDS.into_iter().enumerate() {
        let found = item(dir, &id(w));
        assert!(found.body.contains(&format!("note-{w}")));
        let status = if i < 5 { Status::Done } else { Status::Doing };
        assert_eq!(found.status, status);
        if i >= 5 {
            assert_eq!(found.severity, Severity::High);
            assert_eq!(found.claimed_by, "tab-a");
        }
        assert!(get_backlog_item(dir, &format!("new{w}-extra{w}-thing{w}")).is_some());
    }
    expect_indexes_fresh(&p);
}

fn memory(p: &Project) -> MemoryTools {
    MemoryTools {
        work_dir: p.dir().to_path_buf(),
    }
}

fn remember(tools: &MemoryTools, name: &str, hook: &str) -> String {
    let result: ToolResult = tools.call("remember", &json!({ "name": name, "hook": hook }));
    let said = serde_json::to_value(&result.content).expect("json");
    said.pointer("/0/text")
        .and_then(Value::as_str)
        .expect("text")
        .to_string()
}

#[test]
fn lists_every_fact_in_the_index() {
    let p = project();
    let tools = memory(&p);
    let tools = &tools;
    for round in 0..2 {
        together(
            (0..50).map(|i| {
                move || remember(tools, &format!("fact {round} {i}"), &format!("hook {i}"))
            }),
        );
        let written = read(&p.dir().join(".marvin/memory.md"));
        rewrite_memory_index(p.dir()).expect("index");
        assert_eq!(written, read(&p.dir().join(".marvin/memory.md")));
    }
}

#[test]
fn says_once_that_a_new_fact_was_saved() {
    let p = project();
    let tools = memory(&p);
    let tools = &tools;
    let said = together((0..5).map(|_| move || remember(tools, "same fact", "h")));
    assert_eq!(said.iter().filter(|s| s.starts_with("Saved")).count(), 1);
}

/// A named pipe holds the first rebuild between listing the folder and writing
/// the index, so the order that loses a fact happens every time.
#[test]
fn does_not_let_an_older_rebuild_be_written_last() {
    let p = project();
    let dir = p.dir().join(".marvin/memory");
    std::fs::create_dir_all(&dir).expect("dirs");
    let slow = dir.join("zz-slow.md");
    assert!(
        Command::new("mkfifo")
            .arg(&slow)
            .status()
            .expect("mkfifo")
            .success()
    );
    let held = p.dir().join("held");
    std::fs::hard_link(&slow, &held).expect("link");
    p.write(".marvin/memory/a-fact.md", "name: a\ndescription: a\n");
    let pause = || std::thread::sleep(Duration::from_millis(100));
    std::thread::scope(|s| {
        s.spawn(|| rewrite_memory_index(p.dir()).expect("first"));
        pause();
        p.write("plain", "name: slow\ndescription: s\n");
        std::fs::rename(p.dir().join("plain"), &slow).expect("rename");
        p.write(".marvin/memory/b-fact.md", "name: b\ndescription: b\n");
        s.spawn(|| rewrite_memory_index(p.dir()).expect("second"));
        pause();
        std::fs::write(&held, "name: slow\ndescription: s\n").expect("release");
    });
    assert!(read(&p.dir().join(".marvin/memory.md")).contains("b-fact"));
}

const CHILD: &str = "MARVIN_TEST_CHILD_DIR";

/// One writer's work on the shared item, checking after every write that each
/// file it reads is whole.
fn hammer(dir: &Path, marker: &str, reads: &AtomicUsize) {
    for i in 0..150 {
        // Lengths that differ a lot: a torn write would leave a longer tail.
        let body = format!("{marker} {}\nend-of-body", "x".repeat((i * 37) % 1500));
        let fields = UpdateFields {
            body: Some(body),
            ..UpdateFields::default()
        };
        update(dir, "one-item", fields);
        let text = read(&dir.join(".marvin/backlog/one-item.md"));
        assert!(
            text.starts_with("---\nid: one-item\n") && text.contains("end-of-body"),
            "damaged item: {text:?}"
        );
        assert_eq!(text.matches("\n---\n").count(), 1, "mixed item: {text:?}");
        let index = read(&dir.join(".marvin/backlog.md"));
        assert!(index.ends_with("[[backlog/one-item]]\n"), "{index:?}");
        reads.fetch_add(1, Ordering::Relaxed);
    }
}

/// The second process of the test below; nothing on its own.
#[test]
fn child_writer() {
    if let Ok(dir) = std::env::var(CHILD) {
        hammer(Path::new(&dir), "child", &AtomicUsize::new(0));
    }
}

#[test]
fn two_processes_writing_one_item_never_damage_it() {
    let p = one_item();
    let first = UpdateFields {
        body: Some("start\nend-of-body".into()),
        ..UpdateFields::default()
    };
    assert!(update(p.dir(), "one-item", first));
    let mut child = Command::new(std::env::current_exe().expect("exe"))
        .args(["--exact", "child_writer", "--nocapture"])
        .env(CHILD, p.dir())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("child");
    let reads = AtomicUsize::new(0);
    hammer(p.dir(), "parent", &reads);
    assert!(child.wait().expect("wait").success());
    assert_eq!(reads.load(Ordering::Relaxed), 150);
}
