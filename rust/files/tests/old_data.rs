//! A project list of older versions, or a damaged one: what can be read is
//! listed, and nothing is written over without being kept.

#![allow(clippy::unwrap_used)]

use std::fs;

use marvin_base::paths::DataDir;
use marvin_files::projects::{active_project_id, add_project, list_projects, remove_project};
use serde_json::json;

fn data() -> (tempfile::TempDir, DataDir) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    (dir, data)
}

#[test]
fn records_that_are_not_projects_are_skipped_and_stay_in_the_file() {
    let (_dir, data) = data();
    let held = json!({"projects": [null, 4, {"id": "x"},
        {"id": "a", "name": "A \u{fffd}", "workDir": "/a"},
        {"id": "b", "workDir": "/b", "createdAt": 3, "lastUsedAt": "2026-01-01"}]});
    fs::write(data.projects(), held.to_string()).unwrap();
    let listed = list_projects(&data).unwrap();
    let ids: Vec<&str> = listed.iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["b", "a"]);
    assert!(remove_project(&data, "a").unwrap());
    let after = fs::read_to_string(data.projects()).unwrap();
    assert!(after.contains("\"id\": \"x\"") && after.contains("null"));
}

#[test]
fn a_list_that_cannot_be_read_is_empty_and_is_kept_when_written() {
    for held in ["{cut", "[1]", r#"{"projects": {"a": 1}}"#] {
        let (dir, data) = data();
        fs::write(data.projects(), held).unwrap();
        fs::write(dir.path().join("active-project.json"), "{cut").unwrap();
        assert!(list_projects(&data).unwrap().is_empty(), "{held}");
        assert!(active_project_id(&data).is_null());
        add_project(&data, None, "/p").unwrap();
        let kept: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .contains("projects.json.unreadable")
            })
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect();
        assert_eq!(kept, [held], "{held}");
    }
}
