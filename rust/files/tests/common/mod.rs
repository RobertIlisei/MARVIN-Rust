//! A temporary home, data folder and project list for one test.

#![allow(dead_code, clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::projects::add_project;
use marvin_files::reply::Reply;
use serde_json::Value;
use tempfile::TempDir;

pub struct Env {
    pub home: TempDir,
}

impl Env {
    pub fn new() -> Self {
        Env {
            home: tempfile::tempdir().unwrap(),
        }
    }

    pub fn ctx(&self) -> Ctx {
        let home = canonical(self.home.path());
        let pairs = [
            ("HOME", home.clone()),
            ("PATH", "/usr/bin:/bin".to_string()),
            ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
            (
                "TMPDIR",
                std::env::temp_dir().to_string_lossy().into_owned(),
            ),
        ];
        Ctx {
            data_dir: DataDir(Path::new(&home).join("data")),
            server_dir: home.clone(),
            home: home.clone(),
            env: pairs.map(|(k, v)| (k.to_string(), v)).to_vec(),
            trash: format!("{home}/trash-stub"),
        }
    }

    pub fn arc(&self) -> Arc<Ctx> {
        Arc::new(self.ctx())
    }

    pub fn register(&self, work_dir: &str) {
        add_project(&self.ctx().data_dir, None, work_dir).unwrap();
    }
}

pub fn canonical(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// A temporary folder and its canonical name.
pub fn folder() -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = canonical(dir.path());
    (dir, path)
}

pub fn put(root: &str, name: &str, data: impl AsRef<[u8]>) -> String {
    let path = Path::new(root).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path.to_string_lossy().into_owned()
}

pub fn git(env: &Env, cwd: &str, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .envs(env.ctx().env)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn body(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}
