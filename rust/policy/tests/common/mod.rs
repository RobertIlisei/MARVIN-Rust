//! What the hand-written test files share. Each uses its own part.

#![allow(dead_code, clippy::unwrap_used, clippy::indexing_slicing)] // Tests.

use std::fs;
use std::path::PathBuf;

use marvin_policy::PolicyEnv;
use serde_json::Value;

pub const HOME: &str = "/Users/nobody-x";

/// A temporary folder under its real name, removed on drop.
pub struct Temp(PathBuf);

impl Temp {
    pub fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("marvin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Temp(fs::canonicalize(dir).unwrap())
    }

    pub fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn dirs(path: &str) {
    fs::create_dir_all(path).unwrap();
}

pub fn file(path: &str, text: &str) {
    fs::write(path, text).unwrap();
}

pub fn env() -> PolicyEnv {
    PolicyEnv {
        home: HOME.into(),
        cwd: "/repo".into(),
        sidecar_port: "3030".into(),
        data_dir: format!("{HOME}/.marvin"),
    }
}

/// One `it.each` table, with the folders filled in.
pub fn table(file: &str, index: usize, names: &[(&str, &str)]) -> Vec<String> {
    let tables: Value =
        serde_json::from_str(include_str!("../fixtures/hardening-tables.json")).unwrap();
    tables[file][index]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            names
                .iter()
                .fold(v.as_str().unwrap().to_string(), |s, (from, to)| {
                    s.replace(from, to)
                })
        })
        .collect()
}
