//! `session-files.test.ts`: ids checked where a path is built, the cache
//! replaced by a rename, damaged ids, a reopen by another process, and a cost
//! ledger that more than one process writes.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use std::time::{Duration, SystemTime};

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_sessions::cost::CostFile;
use marvin_sessions::listing::{list_session_summaries, session_preview};
use marvin_sessions::meta::*;
use marvin_sessions::transcript::*;
use serde_json::{Value, json};

const P: &str = "proj";
const TURN: &str = r#"{"type":"turn.user","at":"2026-01-01T00:00:00.000Z","message":"hello"}"#;

fn data() -> (tempfile::TempDir, DataDir) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    (dir, data)
}

fn put(data: &DataDir, project: &str, name: &str, body: &str) {
    let dir = data.sessions_dir(project).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), body).unwrap();
}

fn turn() -> Value {
    serde_json::from_str(TURN).unwrap()
}

fn seed() -> Seed {
    Seed {
        work_dir: "/w".into(),
        tree: json!({"mode": "shared"}),
        posture: json!({"model": "m"}),
    }
}

#[test]
fn no_path_is_built_from_an_unsafe_id() {
    let (_d, data) = data();
    let long = "x".repeat(129);
    for id in [
        "",
        "..",
        "../x",
        "a/b",
        "/etc/passwd",
        "a..b",
        &long,
        "bad id!",
        "a\0b",
    ] {
        assert_eq!(data.session_file(P, id), None, "{id:?}");
        assert_eq!(data.session_meta_file(P, id), None, "{id:?}");
    }
    for id in ["", ".", "..", "../x", "a/b", "a..b"] {
        assert_eq!(data.sessions_dir(id), None, "{id:?}");
    }
}

#[test]
fn readers_answer_as_for_a_session_that_does_not_exist() {
    let (_d, data) = data();
    put(&data, "other", "secret.jsonl", &format!("{TURN}\n"));
    put(&data, P, "s.jsonl", "");
    for (project, id) in [
        (P, "../other/secret"),
        ("..", "x"),
        (P, ".."),
        ("proj/../other", "secret"),
    ] {
        assert!(load_session(&data, project, id).unwrap().is_none());
        assert!(
            load_session_tail(&data, project, id, 5.0)
                .unwrap()
                .is_none()
        );
        assert!(session_preview(&data, project, id).unwrap().is_none());
        assert_eq!(
            session_tool_counts(&data, project, id).unwrap().graph_calls,
            0
        );
    }
    assert!(
        list_session_summaries(&data, "../sessions/other")
            .unwrap()
            .is_empty()
    );
    assert!(
        !data
            .sessions_dir("other")
            .unwrap()
            .join(".summaries.json")
            .exists()
    );
    for (project, id) in [(P, "../../escape"), ("../escape", "s"), (P, "new file")] {
        assert!(append_session_turn(&data, project, id, &turn()).is_err());
    }
    assert!(!data.0.join("escape.jsonl").exists());
}

#[test]
fn a_long_slug_and_an_odd_name_already_there_keep_working() {
    let (_d, data) = data();
    let slug = "deeply-nested-folder-".repeat(9);
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    append_session_turn(&data, &slug, id, &turn()).unwrap();
    assert_eq!(list_session_summaries(&data, &slug).unwrap().len(), 1);

    let long = "x".repeat(200);
    let names = [
        "abc 2",
        "copy (1)",
        "a..b",
        long.as_str(),
        "été",
        "back\\slash",
    ];
    for name in names {
        put(&data, P, &format!("{name}.jsonl"), &format!("{TURN}\n"));
    }
    assert_eq!(list_session_summaries(&data, P).unwrap().len(), names.len());
    for name in names {
        append_session_turn(&data, P, name, &turn()).unwrap();
        assert_eq!(load_session(&data, P, name).unwrap().unwrap().len(), 2);
    }
}

#[test]
fn the_summary_cache_is_replaced_in_one_step() {
    let (_d, data) = data();
    put(&data, P, "a.jsonl", &format!("{TURN}\n"));
    list_session_summaries(&data, P).unwrap();
    let dir = data.sessions_dir(P).unwrap();
    let cache = dir.join(".summaries.json");
    let before = fs::metadata(&cache).unwrap().ino();
    put(&data, P, "b.jsonl", &format!("{TURN}\n"));
    list_session_summaries(&data, P).unwrap();
    assert_ne!(fs::metadata(&cache).unwrap().ino(), before);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}

#[test]
fn a_stored_id_that_is_no_string_is_a_damaged_meta() {
    let (_d, data) = data();
    for (key, bad) in [
        ("marvinSessionId", json!(null)),
        ("marvinSessionId", json!(5)),
        ("projectId", json!(null)),
        ("projectId", json!([])),
    ] {
        let mut meta = json!({"version": 1, "marvinSessionId": "s", "projectId": P,
            "workDir": "/w", "tree": {"mode": "shared"}, "posture": {}});
        meta[key] = bad;
        put(&data, P, "s.meta.json", &meta.to_string());
        assert!(read_session_meta(&data, P, "s").unwrap().is_none());
        assert!(list_session_metas(&data, P).unwrap().is_empty());
        let made = upsert_session_meta(&data, P, "s", seed(), &[], js::now_ms()).unwrap();
        assert_eq!(made.unwrap()["marvinSessionId"], "s");
    }
}

#[test]
fn a_long_closed_session_another_process_reopened_is_seen() {
    let (_d, data) = data();
    let week = 7 * 86_400_000;
    let closed = js::iso(js::now_ms() - week - 60_000);
    upsert_session_meta(
        &data,
        P,
        "s",
        seed(),
        &[("closedAt", Some(closed.into()))],
        js::now_ms(),
    )
    .unwrap();
    let options = ListOptions {
        skip_closed_older_than_ms: Some(week),
        ..ListOptions::default()
    };
    let list = || MetaCache.list(&data, P, &options, js::now_ms()).unwrap();
    assert!(list().is_empty());
    assert!(list().is_empty());
    let file = data.session_meta_file(P, "s").unwrap();
    let mut meta: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    meta.as_object_mut().unwrap().remove("closedAt");
    // As another process writes it: a new file renamed over the old one.
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, meta.to_string()).unwrap();
    fs::rename(&tmp, &file).unwrap();
    assert_eq!(list().len(), 1);
}

const CHILD: &str = "MARVIN_TEST_COST_WRITER";

fn book(data: &DataDir, project: &str) {
    let input = json!({"projectId": project, "costUsd": 1});
    CostFile::default()
        .record_turn_cost(data, &input, "id", js::now_ms())
        .unwrap();
}

/// Run by the test below, in processes of its own; nothing otherwise.
#[test]
fn cost_writer_child() {
    let Ok(dir) = std::env::var(CHILD) else {
        return;
    };
    for _ in 0..40 {
        book(&DataDir(dir.clone().into()), "p");
    }
}

#[test]
fn the_cost_ledger_keeps_every_entry_of_several_processes() {
    let (_d, data) = data();
    let writers: Vec<_> = (0..4)
        .map(|_| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "cost_writer_child"])
                .env(CHILD, &data.0)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut writer in writers {
        assert!(writer.wait().unwrap().success());
    }
    let ledger = fs::read_to_string(data.0.join("cost-tracker.json")).unwrap();
    let ledger: Value = serde_json::from_str(&ledger).unwrap();
    assert_eq!(ledger["entries"].as_array().unwrap().len(), 160);
    assert_eq!(fs::read_dir(&data.0).unwrap().count(), 1);
}

#[test]
fn the_lock_of_a_writer_that_died_is_taken_over() {
    let (_d, data) = data();
    let lock = data.0.join("cost-tracker.json.lock");
    fs::write(&lock, "1").unwrap();
    let old = SystemTime::now() - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(old)
        .unwrap();
    book(&data, P);
    assert!(!lock.exists());
}
