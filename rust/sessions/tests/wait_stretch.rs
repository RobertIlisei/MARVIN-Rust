//! `wait-stretch.test.ts`, without its last case: the flag on a live turn is
//! the turn engine's.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::fs;

use marvin_base::paths::DataDir;
use marvin_sessions::meta::{Seed, TurnStart, read_session_meta, upsert_session_meta};
use marvin_sessions::wait_stretch::{
    Event, WaitStretch, is_file_edit_tool_call, mark_restart_rearmed, next_wait_stretch,
    read_wait_stretch, settle, waiting_since_of,
};
use serde_json::{Value, json};

const T0: &str = "2026-11-24T20:00:00.000Z";
const T1: &str = "2026-11-24T20:05:00.000Z";
const T2: &str = "2026-11-24T20:09:00.000Z";
const NOW: i64 = 1_800_000_000_000;

fn at(since: &str) -> WaitStretch {
    WaitStretch {
        since: since.into(),
        restart: false,
    }
}

fn restart(since: &str) -> WaitStretch {
    WaitStretch {
        since: since.into(),
        restart: true,
    }
}

fn end(files_edited: bool, wait_start: Option<&str>) -> Event<'_> {
    Event::End {
        files_edited,
        wait_start,
    }
}

fn start(human: bool, by_supervisor: bool, pending: bool) -> Event<'static> {
    Event::Start {
        start: TurnStart {
            human,
            by_supervisor,
        },
        pending,
    }
}

#[test]
fn a_turn_that_ends_with_nothing_pending_clears_the_stretch() {
    assert_eq!(next_wait_stretch(Some(&at(T0)), end(false, None)), None);
}

#[test]
fn a_turn_that_only_re_arms_keeps_the_stretch_and_its_start() {
    let next = next_wait_stretch(Some(&at(T0)), end(false, Some(T2)));
    assert_eq!(next, Some(at(T0)));
}

#[test]
fn a_turn_that_edited_files_starts_a_new_stretch_dropping_the_cause() {
    let next = next_wait_stretch(Some(&restart(T0)), end(true, Some(T2)));
    assert_eq!(next, Some(at(T2)));
}

#[test]
fn the_first_turn_that_ends_waiting_starts_the_stretch() {
    let next = next_wait_stretch(None, end(false, Some(T1)));
    assert_eq!(next, Some(at(T1)));
}

#[test]
fn a_kept_stretch_keeps_its_cause_and_never_starts_after_its_wait() {
    let next = next_wait_stretch(Some(&restart(T2)), end(false, Some(T0)));
    assert_eq!(next, Some(restart(T0)));
}

#[test]
fn a_person_or_the_supervisor_on_an_idle_tab_drops_a_stale_stretch() {
    let prev = at(T0);
    let next = |e| next_wait_stretch(Some(&prev), e);
    assert_eq!(next(start(true, false, false)), None);
    assert_eq!(next(start(false, true, false)), None);
    assert_eq!(next(start(true, false, true)), Some(at(T0)));
    assert_eq!(next(start(false, false, false)), Some(at(T0)));
}

fn meta_with(stretch: Value) -> serde_json::Map<String, Value> {
    json!({ "waitStretch": stretch })
        .as_object()
        .unwrap()
        .clone()
}

#[test]
fn a_well_formed_stretch_is_read_and_an_unknown_cause_dropped() {
    let known = meta_with(json!({"since": T0, "cause": "restart"}));
    assert_eq!(read_wait_stretch(&known), Some(restart(T0)));
    let unknown = meta_with(json!({"since": T0, "cause": "bogus"}));
    assert_eq!(read_wait_stretch(&unknown), Some(at(T0)));
}

#[test]
fn anything_else_is_no_stretch() {
    assert_eq!(read_wait_stretch(&serde_json::Map::new()), None);
    for bad in [
        json!({"since": "yesterday"}),
        json!({"since": 5}),
        json!("x"),
    ] {
        assert_eq!(read_wait_stretch(&meta_with(bad)), None);
    }
}

#[test]
fn waiting_since_is_the_earlier_of_the_stretch_and_this_wait() {
    assert_eq!(waiting_since_of(Some(&at(T0)), T1), T0);
    assert_eq!(waiting_since_of(Some(&at(T2)), T1), T1);
    assert_eq!(waiting_since_of(None, T1), T1);
}

#[test]
fn the_file_edit_tools_and_nothing_else() {
    for name in ["Edit", "Write", "NotebookEdit", "MultiEdit"] {
        assert!(is_file_edit_tool_call(name));
    }
    for name in [
        "Bash",
        "Read",
        "mcp__marvin-control__run_background_job",
        "mcp__marvin-control__schedule_wakeup",
        "TodoWrite",
    ] {
        assert!(!is_file_edit_tool_call(name));
    }
}

struct Tab {
    dir: tempfile::TempDir,
}

impl Tab {
    fn new() -> Self {
        let tab = Tab {
            dir: tempfile::tempdir().unwrap(),
        };
        let seed = Seed {
            work_dir: tab.dir.path().to_string_lossy().into_owned(),
            tree: json!({"mode": "shared"}),
            posture: json!({"model": "m"}),
        };
        upsert_session_meta(&tab.data(), "p", "s1", seed, &[], NOW).unwrap();
        tab
    }
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn end(&self, files_edited: bool, wait_start: Option<&str>) {
        settle(&self.data(), "p", "s1", end(files_edited, wait_start), NOW);
    }
    fn stretch(&self) -> Option<WaitStretch> {
        read_wait_stretch(&read_session_meta(&self.data(), "p", "s1").unwrap().unwrap())
    }
}

#[test]
fn the_stretch_survives_a_read_from_disk() {
    let tab = Tab::new();
    tab.end(false, Some(T0));
    tab.end(false, Some(T2));
    assert_eq!(tab.stretch(), Some(at(T0)));
    tab.end(true, Some(T2));
    assert_eq!(tab.stretch(), Some(at(T2)));
    tab.end(false, None);
    let meta = read_session_meta(&tab.data(), "p", "s1").unwrap().unwrap();
    assert!(!meta.contains_key("waitStretch"));
}

#[test]
fn a_persons_turn_on_an_idle_tab_clears_what_a_cancelled_job_left() {
    let tab = Tab::new();
    tab.end(false, Some(T0));
    settle(&tab.data(), "p", "s1", start(true, false, false), NOW);
    assert_eq!(tab.stretch(), None);
}

#[test]
fn restart_recovery_marks_the_stretch() {
    let tab = Tab::new();
    mark_restart_rearmed(&tab.data(), "p", "s1", T1, NOW);
    assert_eq!(tab.stretch(), Some(restart(T1)));
    tab.end(false, Some(T2));
    assert_eq!(tab.stretch(), Some(restart(T1)));
    mark_restart_rearmed(&tab.data(), "p", "s1", T0, NOW);
    assert_eq!(tab.stretch(), Some(restart(T0)));
}

#[test]
fn a_session_without_a_meta_is_left_without_one() {
    let tab = Tab::new();
    mark_restart_rearmed(&tab.data(), "p", "nobody", T1, NOW);
    let meta = read_session_meta(&tab.data(), "p", "nobody").unwrap();
    assert!(meta.is_none());
}

#[test]
fn a_corrupt_value_on_disk_reads_as_no_stretch() {
    let tab = Tab::new();
    let path = tab.data().session_meta_file("p", "s1").unwrap();
    let mut meta = read_session_meta(&tab.data(), "p", "s1").unwrap().unwrap();
    meta.insert("waitStretch".into(), json!({"since": {"x": 1}, "cause": 7}));
    fs::write(path, Value::Object(meta).to_string()).unwrap();
    assert_eq!(tab.stretch(), None);
}
