//! `plan-state.test.ts`, case by case.

#![allow(clippy::unwrap_used)]

use marvin_base::paths::DataDir;
use marvin_notes::plans::state::*;
use serde_json::{Value, json};

fn data() -> (tempfile::TempDir, DataDir) {
    let dir = tempfile::tempdir().expect("temp");
    let data = DataDir(dir.path().to_path_buf());
    (dir, data)
}

fn state() -> Value {
    json!({
        "activePlanId": "fix-the-widget",
        "plans": [{
            "id": "fix-the-widget",
            "title": "Fix the widget",
            "text": "# Plan \u{2014} Fix the widget\n1. step one",
            "steps": [{"id": "step one", "content": "step one", "status": "in_progress", "subtasks": []}]
        }]
    })
}

#[test]
fn round_trips_a_plan_spine() {
    let (_d, data) = data();
    write_plan_state(&data, "proj-a", "sess-1", &state()).expect("write");
    assert_eq!(read_plan_state(&data, "proj-a", "sess-1"), Ok(state()));
}

#[test]
fn answers_null_when_nothing_was_saved() {
    let (_d, data) = data();
    assert_eq!(
        read_plan_state(&data, "proj-a", "never-saved"),
        Ok(Value::Null)
    );
}

#[test]
fn rejects_path_traversal_ids_on_read_and_write() {
    let (_d, data) = data();
    for bad in ["../escape", "a/b", "a\\b", "..", ""] {
        assert!(
            write_plan_state(&data, bad, "sess-1", &state()).is_err(),
            "{bad}"
        );
        assert!(
            write_plan_state(&data, "proj-a", bad, &state()).is_err(),
            "{bad}"
        );
        assert!(read_plan_state(&data, bad, "sess-1").is_err(), "{bad}");
        assert!(read_plan_state(&data, "proj-a", bad).is_err(), "{bad}");
    }
}

#[test]
fn rejects_an_over_cap_payload() {
    let (_d, data) = data();
    let huge = json!({"blob": "x".repeat(PLAN_STATE_MAX_BYTES)});
    assert!(write_plan_state(&data, "proj-a", "sess-2", &huge).is_err());
}

#[test]
fn rejects_a_null_state() {
    let (_d, data) = data();
    assert!(write_plan_state(&data, "proj-a", "sess-3", &Value::Null).is_err());
}

#[test]
fn treats_a_corrupt_file_as_nothing_stored() {
    let (_d, data) = data();
    write_plan_state(&data, "proj-a", "sess-4", &state()).expect("write");
    std::fs::write(
        plan_state_path(&data, "proj-a", "sess-4").unwrap(),
        "{not json",
    )
    .expect("corrupt");
    assert_eq!(read_plan_state(&data, "proj-a", "sess-4"), Ok(Value::Null));
}

#[test]
fn stores_one_file_per_session_next_to_the_transcript() {
    let (_d, data) = data();
    write_plan_state(&data, "proj-b", "sess-9", &state()).expect("write");
    let path = plan_state_path(&data, "proj-b", "sess-9").unwrap();
    assert!(path.ends_with("sessions/proj-b/sess-9.plans.json"));
    let text = std::fs::read_to_string(path).expect("read");
    assert_eq!(marvin_base::json::parse(&text), Some(state()));
}

#[test]
fn a_long_project_id_has_a_plan_state_but_a_long_session_id_does_not() {
    let (_d, data) = data();
    let long = "p".repeat(200);
    assert!(plan_state_path(&data, &long, "sess-1").is_some());
    assert!(plan_state_path(&data, "proj-a", &long).is_none());
}
