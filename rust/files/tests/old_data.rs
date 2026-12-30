//! A project list of older versions, or a damaged one: what can be read is
//! listed, and nothing is written over without being kept.

#![allow(clippy::unwrap_used)]

use std::fs;

use marvin_base::paths::DataDir;
use marvin_files::notices::{add_notice, notices_path, read_notices, retire_notice};
use marvin_files::projects::{
    active_project_id, add_project, list_projects, remove_project, set_active_project_id,
    touch_project,
};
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
fn a_damaged_list_says_so_and_is_kept_when_written() {
    for held in ["{cut", "[1]", r#"{"projects": {"a": 1}}"#] {
        let (dir, data) = data();
        fs::write(data.projects(), held).unwrap();
        fs::write(dir.path().join("active-project.json"), "{cut").unwrap();
        let why = list_projects(&data).unwrap_err().0;
        assert!(why.starts_with("The list of projects is damaged"), "{why}");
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
fn a_project_list_that_cannot_be_read_is_never_replaced() {
    let (_dir, data) = data();
    add_project(&data, None, "/a").unwrap();
    add_project(&data, None, "/b").unwrap();
    let refused = unreadable(&data.projects(), || {
        assert!(remove_project(&data, "a").is_err());
        assert!(touch_project(&data, "a").is_err());
        add_project(&data, None, "/c").unwrap_err().0
    });
    assert!(
        refused.contains("projects.json cannot be read"),
        "{refused}"
    );
    assert!(refused.contains("nothing was changed"), "{refused}");
    add_project(&data, None, "/c").unwrap();
    assert_eq!(list_projects(&data).unwrap().len(), 3);
}

#[test]
fn an_active_project_that_cannot_be_read_is_never_replaced() {
    let (dir, data) = data();
    set_active_project_id(&data, &json!("a")).unwrap();
    let file = dir.path().join("active-project.json");
    unreadable(&file, || set_active_project_id(&data, &json!("b"))).unwrap_err();
    assert_eq!(active_project_id(&data), "a");
}

#[test]
fn notices_that_cannot_be_read_are_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let post = |text| add_notice(root, Some(text), "user", None, 1_800_000_000_000);
    let first = post("one").unwrap().unwrap();
    unreadable(&notices_path(root), || {
        assert!(post("two").is_err());
        assert!(retire_notice(root, &first.id, 1_800_000_000_000).is_err());
    });
    post("two").unwrap().unwrap();
    assert_eq!(read_notices(root, 1_800_000_000_000).len(), 2);
}
