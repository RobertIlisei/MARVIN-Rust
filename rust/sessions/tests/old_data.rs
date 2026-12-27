//! Data of older versions and damaged data: read what can be read, skip and
//! name the rest, and never write over what was not understood.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_sessions::cost::{CostFile, Filter, cost_path};
use marvin_sessions::transcript::{load_session, load_session_tail};
use serde_json::{Value, json};

fn data() -> (tempfile::TempDir, DataDir) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    (dir, data)
}

fn kept_aside(of: &std::path::Path) -> Vec<String> {
    let name = of.file_name().unwrap().to_str().unwrap();
    fs::read_dir(of.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| {
            e.file_name()
                .to_str()
                .unwrap()
                .starts_with(&format!("{name}."))
        })
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect()
}

#[test]
fn a_ledger_of_every_shape_is_summed_and_nothing_throws() {
    let (_dir, data) = data();
    let now = js::now_ms();
    let at = js::iso(now);
    let first = json!({"at": at, "projectId": "p", "costUsd": 1.0, "inputTokens": 1,
        "outputTokens": 1, "cacheCreationTokens": 1, "cacheReadTokens": 1});
    // `NaN` is written as `null`, and then adds nothing.
    let mut nulls = first.clone();
    nulls["v"] = 2.into();
    nulls["costUsd"] = Value::Null;
    let mut odd = first.clone();
    odd["v"] = 2.into();
    odd["authMode"] = 7.into();
    odd["models"] = json!([{"costUsd": 1}, {"model": "m"}, 3]);
    let text = serde_json::to_string(&json!({
        "entries": [first, nulls, odd, null, "text", {"v": 2, "projectId": "p"},
                    {"v": 2, "at": 12, "costUsd": "1"}],
        "claudeRateLimits": {"a": 1, "b": {}, "c": {"type": "five_hour", "resetsAt": 1, "at": 5}},
        "claudeRateLimitsLatestSet": {"types": "five_hour"},
        "accounts": [],
        "openRouter": "?",
    }))
    .unwrap();
    fs::write(cost_path(&data), &text).unwrap();
    let file = CostFile::default();
    let filter = Filter {
        project_id: Some("p"),
        session_id: None,
    };
    let summary = file.summarize(&data, filter, now).unwrap();
    assert_eq!(summary["today"]["turns"], 2);
    assert_eq!(summary["legacy"]["turns"], 1);
    assert_eq!(file.session_totals(&data, "p").unwrap(), Vec::new());
    assert_eq!(fs::read_to_string(cost_path(&data)).unwrap(), text);
}

#[test]
fn a_ledger_that_is_not_one_is_kept_beside_the_new_one() {
    for held in [
        r#"{"entries": {"2026-01-01": 4}}"#,
        "[{\"costUsd\": 1}]",
        "{cut",
    ] {
        let (_dir, data) = data();
        fs::write(cost_path(&data), held).unwrap();
        let file = CostFile::default();
        let input = json!({"projectId": "p", "costUsd": 1,
            "sdk": {"modelUsage": [1], "sessionId": 4}, "authMode": 3});
        file.record_turn_cost(&data, &input, "id", js::now_ms())
            .unwrap()
            .unwrap();
        assert_eq!(kept_aside(&cost_path(&data)), [held], "{held}");
    }
}

#[test]
fn a_transcript_with_bad_lines_is_read_around_them() {
    let (_dir, data) = data();
    let path: PathBuf = data.session_file("p", "s").unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let deep = format!("{}1{}", "[".repeat(400), "]".repeat(400));
    let lines = [
        r#"{"type":"turn.user","message":"one"}"#.to_string(),
        r#"{"type":"turn.user","message":"half \ud83d","n":1e999}"#.to_string(),
        format!(r#"{{"type":"cli.event","event":{deep}}}"#),
        "{cut".to_string(),
        String::new(),
        r#"{"type":"turn.completed","sessionId":"sdk"}"#.to_string(),
    ];
    fs::write(&path, lines.join("\n")).unwrap();
    let turns = load_session(&data, "p", "s").unwrap().unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[1].value()["message"], "half \u{fffd}");
    assert_eq!(
        load_session_tail(&data, "p", "s", 40.0)
            .unwrap()
            .unwrap()
            .turns
            .len(),
        3
    );
}
