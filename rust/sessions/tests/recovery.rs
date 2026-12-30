//! `session-recovery.test.ts`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::collections::HashSet;
use std::fs;

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_policy::PolicyEnv;
use marvin_sessions::meta::{Seed, read_session_meta, upsert_session_meta};
use marvin_sessions::recovery::*;
use serde_json::{Value, json};

const P: &str = "proj";

fn now() -> i64 {
    js::now_ms()
}

fn started(turn: &str, at: i64) -> String {
    json!({"type": "turn.started", "at": js::iso(at), "marvinSessionId": "s", "projectId": "p", "model": "claude-sonnet-5", "advisorModel": "claude-fable-5-1", "runtimeMode": "opus", "personality": "ultron", "permissionStrategy": "auto", "thinkingMode": "max", "turnId": turn}).to_string()
}

fn recent(turn: &str) -> String {
    started(turn, now() - 60_000)
}

fn completed() -> String {
    json!({"type": "turn.completed", "at": "2026-09-08T23:11:36.111Z", "durationMs": 1, "costUsd": 0.1, "tokenUsage": null, "sessionId": "sdk"}).to_string()
}

fn user(message: &str) -> String {
    json!({"type": "turn.user", "at": "2026-09-08T23:10:00.000Z", "message": message}).to_string()
}

const NOISE: &str =
    r#"{"type":"cli.event","at":"2026-09-08T23:10:08.000Z","event":{"type":"assistant"}}"#;

#[test]
fn a_trailing_start_with_no_terminal_is_a_cut_off_turn() {
    let text = [
        user("do the thing"),
        recent("t1"),
        NOISE.into(),
        NOISE.into(),
    ]
    .join("\n")
        + "\n";
    let scan = scan_tail(&text);
    assert_eq!(scan.newest, Some("turn.started"));
    assert_eq!(scan.started.unwrap()["turnId"], "t1");
    assert_eq!(scan.last_user_message.as_deref(), Some("do the thing"));
    assert!(!scan.marked_interrupted);
}

#[test]
fn a_terminal_after_the_start_is_a_finished_turn() {
    let done = [recent("t1"), completed()].join("\n");
    assert_eq!(scan_tail(&done).newest, Some("turn.completed"));
    let cut = [recent("t1"), completed(), "{\"type\":\"turn.sta".into()].join("\n");
    assert_eq!(scan_tail(&cut).newest, Some("turn.completed"));
    let error =
        json!({"type": "turn.error", "at": "x", "error": "interrupted", "interrupted": true})
            .to_string();
    let marked = scan_tail(&[recent("t1"), error].join("\n"));
    assert_eq!(marked.newest, Some("turn.error"));
    assert!(marked.marked_interrupted);
}

fn failure(error: &str, interrupted: bool, cancelled: bool) -> Failure {
    Failure {
        error: error.into(),
        interrupted,
        cancelled,
    }
}

const SIGTERM: &str = "Turn cancelled (subprocess received SIGTERM — usually Stop / ⌘.).";

#[test]
fn an_external_sigterm_is_an_interruption() {
    assert_eq!(
        classify_turn_failure(SIGTERM, false),
        failure(INTERRUPTED_BY_SHUTDOWN_MESSAGE, true, false)
    );
    assert!(classify_turn_failure("claude exited with code 143", false).interrupted);
    assert_eq!(
        classify_turn_failure("socket hang up", false),
        failure("socket hang up", false, false)
    );
}

#[test]
fn a_turn_the_runner_cut_is_an_interruption_unless_stopped() {
    assert_eq!(
        classify_turn_failure(TURN_CUT_SHORT_MESSAGE, false),
        failure(TURN_CUT_SHORT_MESSAGE, true, false)
    );
    assert!(classify_turn_failure(TURN_CUT_SHORT_MESSAGE, true).cancelled);
}

#[test]
fn a_stopped_turn_is_cancelled_and_not_interrupted() {
    for error in ["Claude Code process aborted by user", SIGTERM] {
        assert_eq!(
            classify_turn_failure(error, true),
            failure(STOPPED_BY_USER_MESSAGE, false, true)
        );
    }
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn transcript(&self, id: &str, lines: &[String]) {
        let path = self
            .data()
            .sessions_dir(P)
            .unwrap()
            .join(format!("{id}.jsonl"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }
    fn read(&self, id: &str) -> String {
        fs::read_to_string(self.data().session_file(P, id).unwrap()).unwrap()
    }
    fn found(&self, find: Find, live: &str) -> Vec<Interrupted> {
        find_interrupted_sessions(&self.data(), P, find, &|id| id == live).unwrap()
    }
    fn mark(&self) -> usize {
        let projects = [(P.to_string(), "/work".to_string())];
        mark_interrupted_at_boot(&self.data(), &projects, now(), &HashSet::new()).unwrap()
    }
}

fn ids(found: &[Interrupted]) -> Vec<&str> {
    let mut ids: Vec<&str> = found.iter().map(|s| s.session_id.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn finds_cut_off_sessions_and_marks_them_once() {
    let env = Env::new();
    env.transcript("cut", &[user("resume me"), recent("t-cut")]);
    env.transcript("done", &[user("x"), recent("t-done"), completed()]);
    env.transcript("live", &[user("y"), recent("t-live")]);
    let found = env.found(Find::at(now()), "live");
    assert_eq!(ids(&found), ["cut"]);
    assert_eq!(found[0].turn_id, "t-cut");
    assert_eq!(found[0].last_user_message.as_deref(), Some("resume me"));
    assert_eq!(
        found[0].posture.as_ref().unwrap()["model"],
        "claude-sonnet-5"
    );

    // At boot nothing is live: take the live one away first.
    fs::remove_file(env.data().session_file(P, "live").unwrap()).unwrap();
    assert_eq!(env.mark(), 1);
    assert!(env.read("cut").contains("\"interrupted\":true"));
    let meta = read_session_meta(&env.data(), P, "cut").unwrap().unwrap();
    assert_eq!(meta["lastTurn"]["outcome"], "interrupted");
    assert!(meta["closedAt"].is_string());
    assert_eq!(env.mark(), 0);
    let marked = Find {
        include_marked: true,
        ..Find::at(now())
    };
    assert_eq!(ids(&env.found(marked, "")), ["cut"]);
    assert!(env.found(Find::at(now()), "").is_empty());
}

#[test]
fn old_cut_off_turns_are_left_alone() {
    let env = Env::new();
    let month = 30 * 24 * 3600 * 1000;
    env.transcript(
        "ancient",
        &[user("long ago"), started("t-old", now() - month)],
    );
    env.transcript("fresh", &[user("just now"), recent("t-fresh")]);
    assert_eq!(ids(&env.found(Find::at(now()), "")), ["fresh"]);
    let year = Find {
        max_age_ms: 365 * 24 * 3600 * 1000,
        ..Find::at(now())
    };
    assert_eq!(ids(&env.found(year, "")), ["ancient", "fresh"]);
    assert_eq!(env.mark(), 1);
    assert!(!env.read("ancient").contains("\"interrupted\":true"));
}

#[test]
fn builds_a_resume_record_from_posture_and_tree() {
    let env = Env::new();
    let seed = Seed {
        work_dir: "/work".into(),
        tree: json!({"mode": "shared"}),
        posture: json!({"model": "m", "advisorModel": "a", "personality": "ultron", "permissionStrategy": "gated", "thinkingMode": "high", "playwrightEnabled": true}),
    };
    let last = json!({"turnId": "t-abc12345", "startedAt": "2026-09-08T23:10:07.205Z", "outcome": "interrupted"});
    let meta = upsert_session_meta(
        &env.data(),
        P,
        "r",
        seed,
        &[("lastTurn", Some(last))],
        now(),
    )
    .unwrap()
    .unwrap();
    let home = env.dir.path().to_string_lossy().into_owned();
    let policy = PolicyEnv {
        home: home.clone(),
        cwd: home.clone(),
        sidecar_port: "3131".into(),
        data_dir: home.clone(),
    };
    let record = build_resume_record(&policy, &env.data(), &meta, None, 1000).unwrap();
    let want = json!({"marvinSessionId": "r", "projectId": P, "cwd": "/work", "workDir": "/work", "model": "m", "advisorModel": "a", "permissionStrategy": "gated", "playwrightEnabled": true, "reason": "resume after restart", "depth": 0, "fireAt": 1000});
    for (k, v) in want.as_object().unwrap() {
        assert_eq!(&record[k], v, "{k}");
    }
    let prompt: &str = record["prompt"].as_str().unwrap();
    assert!(prompt.contains("t-abc123") && prompt.contains("git status"));
    assert_ne!(record["id"], Value::Null);
    assert_eq!(record.get("external"), None);
    // Another program's turn goes on as that; a later one is not held to it.
    for (turn, external) in [("t-abc12345", Some(&Value::Bool(true))), ("older", None)] {
        let mut theirs = meta.clone();
        theirs.insert("externalTurn".into(), turn.into());
        let record = build_resume_record(&policy, &env.data(), &theirs, None, 1000).unwrap();
        assert_eq!(record.get("external"), external, "{turn}");
    }
}

#[test]
fn a_process_ended_from_outside_is_an_interrupted_turn() {
    for error in [
        "Claude Code process terminated by signal SIGTERM",
        "Claude Code process terminated by signal SIGKILL",
    ] {
        let got = classify_turn_failure(error, false);
        assert!(got.interrupted, "{error}");
        assert_eq!(got.error, INTERRUPTED_BY_SHUTDOWN_MESSAGE);
    }
    for error in [
        "Turn killed (subprocess received SIGKILL — likely out-of-memory).",
        "Claude Code process exited with code 137",
    ] {
        let got = classify_turn_failure(error, false);
        assert!(got.interrupted, "{error}");
        assert_eq!(got.error, error);
    }
    for error in [
        "Claude Code process terminated by signal SIGSEGV",
        "Claude Code process exited with code 1370",
    ] {
        assert!(!classify_turn_failure(error, false).interrupted, "{error}");
    }
}
