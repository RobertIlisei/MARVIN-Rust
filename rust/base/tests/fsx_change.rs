//! What a change to one of MARVIN's files starts from.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use marvin_base::fsx::{keep_unreadable, read_to_change};
use serde_json::Value;

fn allow(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn a_file_that_cannot_be_read_stops_the_change_and_stays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("list.json");
    fs::write(&file, r#"{"items":[1]}"#).unwrap();
    allow(&file, 0o000);
    let refused = read_to_change(&file, Value::is_object).unwrap_err();
    assert!(refused.contains("list.json cannot be read"), "{refused}");
    assert!(refused.contains("nothing was changed"), "{refused}");
    assert_eq!(keep_unreadable(&file, Value::is_object), Err(refused));
    allow(&file, 0o600);
    assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"items":[1]}"#);
    assert_eq!(names(dir.path()), ["list.json"]);
}

#[test]
fn a_damaged_file_is_kept_beside_and_the_change_goes_on() {
    for held in ["{cut", "[1]"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("list.json");
        fs::write(&file, held).unwrap();
        assert_eq!(read_to_change(&file, Value::is_object), Ok(None));
        let kept = names(dir.path());
        assert!(kept[0].starts_with("list.json.unreadable-"), "{kept:?}");
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(dir.path().join(&kept[0])).unwrap(), held);
    }
}

#[test]
fn a_damaged_file_that_cannot_be_moved_stops_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("list.json");
    fs::write(&file, "{cut").unwrap();
    allow(dir.path(), 0o500);
    let refused = keep_unreadable(&file, Value::is_object);
    allow(dir.path(), 0o700);
    assert!(refused.unwrap_err().contains("could not be moved aside"));
    assert_eq!(names(dir.path()), ["list.json"]);
}

#[test]
fn no_file_and_an_empty_one_are_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("list.json");
    assert_eq!(read_to_change(&file, Value::is_object), Ok(None));
    fs::write(&file, " \n").unwrap();
    assert_eq!(read_to_change(&file, Value::is_object), Ok(None));
    fs::write(&file, "{}").unwrap();
    let held = read_to_change(&file, Value::is_object).unwrap();
    assert_eq!(held, Some(Value::Object(serde_json::Map::new())));
}
