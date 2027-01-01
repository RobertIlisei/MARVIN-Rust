//! The decisions of `session-watch*.test.ts` that need no running turn, and
//! the branches of `session-close.ts` over a stand-in for the worktrees.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_notes::plans::state::write_plan_state;
use marvin_sessions::close::*;
use marvin_sessions::meta::{Seed, read_session_meta, upsert_session_meta};
use marvin_sessions::wait_stretch::WaitStretch;
use marvin_sessions::watch::*;
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000_000;

fn state(set: impl FnOnce(&mut StateFacts<'static>)) -> &'static str {
    let mut facts = StateFacts::default();
    set(&mut facts);
    derive_session_state(&facts, js::date_parse("2026-11-11T12:00:00Z").unwrap())
}

#[test]
fn needs_you_beats_working_beats_interrupted_beats_failed_beats_idle() {
    assert_eq!(state(|f| (f.live, f.pending) = (true, 1)), "awaiting-you");
    assert_eq!(
        state(|f| (f.live, f.last_outcome) = (true, Some("error"))),
        "working"
    );
    assert_eq!(
        state(|f| f.last_outcome = Some("interrupted")),
        "interrupted"
    );
    assert_eq!(state(|f| f.last_outcome = Some("error")), "failed");
    assert_eq!(state(|f| f.last_outcome = Some("completed")), "idle");
    assert_eq!(state(|_| {}), "idle");
    assert_eq!(state(|f| f.pending = 3), "idle");
}

#[test]
fn an_old_interruption_reads_idle() {
    let interrupted =
        |at| state(move |f| (f.last_outcome, f.last_started_at) = (Some("interrupted"), at));
    assert_eq!(interrupted(Some("2026-11-11T11:00:00.000Z")), "interrupted");
    assert_eq!(interrupted(Some("2026-10-12T12:00:00.000Z")), "idle");
    assert_eq!(interrupted(None), "interrupted");
    let live = state(|f| {
        (f.live, f.pending) = (true, 1);
        f.last_outcome = Some("interrupted");
        f.last_started_at = Some("2026-10-12T12:00:00.000Z");
    });
    assert_eq!(live, "awaiting-you");
}

#[test]
fn waiting_and_done() {
    assert_eq!(state(|f| f.waiting = true), "waiting");
    assert_eq!(state(|f| f.scope_met = true), "done");
    assert_eq!(
        state(|f| (f.waiting, f.scope_met) = (true, true)),
        "waiting"
    );
}

#[test]
fn attention_outranks_everything_but_a_live_turn() {
    assert_eq!(state(|f| f.attention = true), "awaiting-you");
    let all = state(|f| {
        (f.attention, f.waiting, f.scope_met) = (true, true, true);
        f.last_outcome = Some("error");
    });
    assert_eq!(all, "awaiting-you");
    assert_eq!(
        state(|f| (f.live, f.attention, f.waiting, f.scope_met) = (true, true, true, true)),
        "working"
    );
}

#[test]
fn failed_and_interrupted_outrank_waiting_and_done() {
    assert_eq!(
        state(|f| (f.last_outcome, f.waiting) = (Some("error"), true)),
        "failed"
    );
    assert_eq!(
        state(|f| (f.last_outcome, f.scope_met) = (Some("error"), true)),
        "failed"
    );
    assert_eq!(
        state(|f| (f.last_outcome, f.waiting) = (Some("interrupted"), true)),
        "interrupted"
    );
}

#[test]
fn a_stale_interruption_falls_through() {
    let stale = |waiting, scope_met| {
        state(move |f| {
            f.last_outcome = Some("interrupted");
            f.last_started_at = Some("2026-10-01T12:00:00Z");
            (f.waiting, f.scope_met) = (waiting, scope_met);
        })
    };
    assert_eq!(stale(true, false), "waiting");
    assert_eq!(stale(false, true), "done");
    assert_eq!(stale(false, false), "idle");
}

fn ago(minutes: i64) -> String {
    js::iso(NOW - minutes * 60_000)
}

fn stretch(since: String, restart: bool) -> WaitStretch {
    WaitStretch { since, restart }
}

fn wakeup<'a>(reason: &'a str, created_at: &'a str, restart: bool) -> Wakeup<'a> {
    Wakeup {
        reason,
        created_at,
        restart,
    }
}

/// Twenty-five turns ran since the first job of this tab was started; the last
/// one ended 14 minutes ago.
#[test]
fn a_wait_is_counted_from_the_end_of_the_last_turn() {
    let (started, ended) = (ago(283), ago(14));
    let job = Job {
        reason: "gated commit",
        command: "make gate",
        started_at: &started,
    };
    let row = watch_waiting_on(
        Some(&job),
        None,
        1,
        Some(&ended),
        Some(&stretch(started.clone(), false)),
    )
    .unwrap();
    assert_eq!(
        row,
        json!({"kind": "job", "label": "gated commit", "since": started, "waitingSince": ended, "jobs": 1})
    );
}

#[test]
fn a_wait_that_began_after_the_last_turn_is_counted_from_its_own_start() {
    let (created, ended) = (ago(3), ago(13));
    for ended in [Some(ended.as_str()), Some("not a date"), None] {
        let wakeup = wakeup("gate", &created, false);
        let row = watch_waiting_on(None, Some(&wakeup), 0, ended, None).unwrap();
        assert_eq!(
            (&row["waitingSince"], &row["jobs"]),
            (&json!(created), &json!(1))
        );
    }
}

#[test]
fn a_job_comes_before_a_wakeup_and_counts_all() {
    let started = ago(1);
    let job = Job {
        reason: "",
        command: &"sleep 30 ".repeat(20),
        started_at: &started,
    };
    let row = watch_waiting_on(
        Some(&job),
        Some(&wakeup("check back", &started, false)),
        3,
        None,
        None,
    )
    .unwrap();
    assert_eq!((&row["kind"], &row["jobs"]), (&json!("job"), &json!(3)));
    assert_eq!(row["label"].as_str().unwrap().len(), 60);
}

#[test]
fn a_restart_cause_comes_from_the_wakeup_or_the_stretch() {
    let created = ago(3);
    let row = watch_waiting_on(None, Some(&wakeup("r", &created, true)), 1, None, None).unwrap();
    assert_eq!(row["cause"], "restart");
    let row = watch_waiting_on(
        None,
        Some(&wakeup("r", &created, false)),
        1,
        None,
        Some(&stretch(ago(20), true)),
    )
    .unwrap();
    assert_eq!(row["cause"], "restart");
}

#[test]
fn waiting_on_nothing() {
    assert_eq!(watch_waiting_on(None, None, 0, None, None), None);
}

#[test]
fn own_waits_count_and_name_the_earliest() {
    let (early, late) = (ago(40), ago(5));
    assert_eq!(
        own_waits([late.as_str(), early.as_str(), "not a date"]),
        (2, Some(early.as_str()))
    );
    assert_eq!(own_waits([]), (0, None));
}

#[test]
fn a_rows_plan_and_skills() {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    assert_eq!(plan_progress(&data, "p", "s"), None);
    let steps: Vec<Value> = ["completed", "superseded", "pending"]
        .iter()
        .map(|s| json!({"status": s}))
        .collect();
    let state = json!({"plans": [{"id": "old", "steps": []}, {"id": "a", "steps": steps, "seeded": true}], "activePlanId": "a", "lastTodoAt": "2026-01-01T00:00:00.000Z"});
    write_plan_state(&data, "p", "s", &state).unwrap();
    let mut want = json!({"done": 1, "total": 3, "open": 1, "lastTodoAt": "2026-01-01T00:00:00.000Z", "seeded": true});
    assert_eq!(plan_progress(&data, "p", "s"), Some(want.clone()));
    let mut state = state;
    state["plans"][1]["seededBy"] = "supervisor".into();
    write_plan_state(&data, "p", "s", &state).unwrap();
    want["seededBy"] = "supervisor".into();
    assert_eq!(plan_progress(&data, "p", "s"), Some(want));
    let names = |all: &[&str]| all.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let got = skill_progress(
        &names(&["a", "b"]),
        &names(&["b", "c"]),
        &names(&["a"]),
        true,
    );
    assert_eq!(
        got,
        json!({"required": ["a", "b"], "used": ["b"], "missing": ["a"], "first": ["a"], "strict": true})
    );
}

#[test]
fn numstat_and_when_to_ask_git_again() {
    assert_eq!(
        parse_numstat("3\t1\ta.rs\n-\t-\tlogo.png\n\n10\t0\tb.rs\n"),
        (13, 1, 3)
    );
    assert!(!out_of_date(0, BUSY_MS - 1, 0));
    assert!(out_of_date(0, BUSY_MS, 0));
    assert!(!out_of_date(BUSY_MS * 2, BUSY_MS * 3, 0));
    assert!(out_of_date(0, IDLE_MS, -IDLE_MS));
}

#[derive(Default)]
struct Fake {
    tree: bool,
    work: bool,
    commit: Option<&'static str>,
    merge: Option<&'static str>,
    discard: Option<&'static str>,
    did: Vec<&'static str>,
}

fn outcome(failure: Option<&str>, ok: &str) -> Result<String, String> {
    failure.map_or_else(|| Ok(ok.to_string()), |e| Err(e.to_string()))
}

impl Trees for Fake {
    fn find(&mut self, _: &str, _: Option<&Value>) -> Option<Tree> {
        self.tree.then(|| Tree {
            slug: "x".into(),
            branch: "marvin/tab/x".into(),
            path: "/w/x".into(),
        })
    }
    fn mark_closed(&mut self, _: &str) {
        self.did.push("closed");
    }
    fn reopen(&mut self, _: &str) {
        self.did.push("reopen");
    }
    fn exclude_symlinks(&mut self, _: &Tree) {
        self.did.push("exclude");
    }
    fn has_work(&mut self, _: &Tree) -> bool {
        self.work
    }
    fn commit_work(&mut self, _: &Tree) -> Result<(), String> {
        self.did.push("commit");
        outcome(self.commit, "").map(|_| ())
    }
    fn merge(&mut self, _: &Tree) -> Result<String, String> {
        self.did.push("merge");
        outcome(self.merge, "merged")
    }
    fn discard(&mut self, _: &Tree) -> Result<String, String> {
        self.did.push("discard");
        outcome(self.discard, "discarded")
    }
}

/// Closes a worktree tab; answers status, code or message, what was done and
/// whether the meta is closed.
fn close(
    mut trees: Fake,
    action: CloseAction,
    commit_first: bool,
    live: bool,
) -> (u16, String, Vec<&'static str>, bool) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    let seed = Seed {
        work_dir: "/w".into(),
        tree: json!({"mode": "worktree", "branch": "marvin/tab/x"}),
        posture: json!({"model": "m"}),
    };
    upsert_session_meta(&data, "p", "s", seed, &[], NOW).unwrap();
    let request = Close {
        project_id: "p",
        session_id: "s",
        action,
        commit_first,
    };
    let got = close_session(&data, request, live, &mut trees, NOW).unwrap();
    let text = got
        .body
        .get("code")
        .or_else(|| got.body.get("message"))
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let closed = read_session_meta(&data, "p", "s")
        .unwrap()
        .unwrap()
        .contains_key("closedAt");
    (got.status, text, trees.did, closed)
}

#[test]
fn every_way_a_close_can_go() {
    use CloseAction::{Discard, Keep, Merge};
    let tree = || Fake {
        tree: true,
        ..Fake::default()
    };
    let dirty = || Fake {
        work: true,
        ..tree()
    };
    let want = |status, text: &str, did: &[&'static str], closed| {
        (status, text.to_string(), did.to_vec(), closed)
    };
    assert_eq!(
        close(tree(), Keep, false, true),
        want(409, "turn-live", &[], false)
    );
    assert_eq!(
        close(Fake::default(), Merge, false, false),
        want(409, "worktree-lost", &[], false)
    );
    assert_eq!(
        close(Fake::default(), Discard, false, false),
        want(200, "closed", &[], true)
    );
    assert_eq!(
        close(tree(), Keep, false, false),
        want(200, "kept marvin/tab/x", &["closed"], true)
    );
    assert_eq!(
        close(dirty(), Keep, true, false),
        want(
            200,
            "kept marvin/tab/x with its changes committed",
            &["closed", "exclude", "commit"],
            true
        )
    );
    assert_eq!(
        close(tree(), Merge, false, false),
        want(200, "merged", &["closed", "exclude", "merge"], true)
    );
    assert_eq!(
        close(dirty(), Merge, false, false),
        want(
            409,
            "worktree-dirty",
            &["closed", "exclude", "reopen"],
            false
        )
    );
    assert_eq!(
        close(dirty(), Merge, true, false),
        want(
            200,
            "merged",
            &["closed", "exclude", "commit", "merge"],
            true
        )
    );
    let locked = Fake {
        commit: Some("locked"),
        ..dirty()
    };
    assert_eq!(
        close(locked, Merge, true, false),
        want(
            409,
            "commit-failed",
            &["closed", "exclude", "commit", "reopen"],
            false
        )
    );
    let conflict = Fake {
        merge: Some("conflict"),
        ..tree()
    };
    assert_eq!(
        close(conflict, Merge, false, false),
        want(
            409,
            "merge-failed",
            &["closed", "exclude", "merge", "reopen"],
            false
        )
    );
    assert_eq!(
        close(tree(), Discard, false, false),
        want(200, "discarded", &["closed", "discard"], true)
    );
    let stuck = Fake {
        discard: Some("busy"),
        ..tree()
    };
    assert_eq!(
        close(stuck, Discard, false, false),
        want(
            409,
            "discard-failed",
            &["closed", "discard", "reopen"],
            false
        )
    );
}
