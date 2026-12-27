//! A project in a temp folder, and the graph tools over it.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use marvin_graph::Graph;
use marvin_graph::mcp::Session;
use serde_json::{Value, json};

pub struct Project {
    dir: tempfile::TempDir,
    pub root: PathBuf,
    env: Vec<(String, String)>,
}

pub fn project() -> Project {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = fs::canonicalize(dir.path()).expect("real path");
    let root = base.join("project");
    let home = base.join("home");
    let tmp = base.join("tmp");
    for d in [&root, &home, &tmp] {
        fs::create_dir_all(d).expect("dir");
    }
    let env = [
        ("HOME", home.display().to_string()),
        ("TMPDIR", tmp.display().to_string()),
        ("PATH", std::env::var("PATH").unwrap_or_default()),
        // A busy machine must not fail a test about something else.
        ("MARVIN_GRAPH_REFRESH_MIN_FREE_PCT", "5".into()),
        // Never the machine's own graphify.
        ("GRAPHIFY_BIN", home.join("none").display().to_string()),
    ]
    .map(|(k, v)| (k.to_string(), v))
    .to_vec();
    Project { dir, root, env }
}

impl Project {
    pub fn base(&self) -> PathBuf {
        self.root.parent().expect("parent").to_path_buf()
    }

    pub fn path(&self, rel: &str) -> String {
        self.root.join(rel).display().to_string()
    }

    pub fn dir(&self) -> String {
        self.root.display().to_string()
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.env.retain(|(k, _)| k != key);
        self.env.push((key.into(), value.into()));
    }

    pub fn env(&self) -> Vec<(String, String)> {
        self.env.clone()
    }

    pub fn write(&self, rel: &str, text: &str) -> String {
        write(&self.root.join(rel), text)
    }

    pub fn graph_file(&self) -> String {
        self.path("graphify-out/graph.json")
    }

    pub fn graph(&self, value: &Value) -> String {
        self.write("graphify-out/graph.json", &value.to_string())
    }

    pub fn engine(&self) -> Arc<Graph> {
        let home = self.base().join("home").display().to_string();
        Arc::new(Graph::new(self.env(), home, self.dir()))
    }

    /// A shell script standing in for graphify, and pointed at by the env.
    pub fn graphify(&mut self, body: &str) -> String {
        let bin = script(&self.base().join("graphify"), body);
        self.set("GRAPHIFY_BIN", &bin);
        bin
    }

    /// A stand-in with a version, logging the other calls' arguments.
    pub fn versioned_graphify(&mut self, version: &str, body: &str) -> PathBuf {
        let log = self.base().join("argv.log");
        self.graphify(&format!(
            "if [ \"$1\" = \"--version\" ]; then echo \"graphify {version}\"; exit 0; fi\n\
             printf '%s\\n' \"$*\" >> '{}'\n{body}",
            log.display()
        ));
        log
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(&self.root, args)
    }

    pub fn git_init(&self) {
        self.git(&["init", "-q", "-b", "main"]);
    }

    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message, "--allow-empty"]);
    }
}

pub fn write(path: &Path, text: &str) -> String {
    fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    fs::write(path, text).expect("write");
    path.display().to_string()
}

pub fn script(path: &Path, body: &str) -> String {
    write(path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path.display().to_string()
}

pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub struct Said {
    pub text: String,
    pub is_error: bool,
}

pub async fn call_in(graph: &Arc<Graph>, root: &str, cwd: &str, name: &str, args: Value) -> Said {
    let session = Arc::new(Session {
        graph: graph.clone(),
        work_dir: root.into(),
        cwd: cwd.into(),
    });
    match session.call(name, &args).await {
        Ok(result) => Said {
            text: result
                .content
                .iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            is_error: result.is_error,
        },
        Err(text) => Said {
            text,
            is_error: true,
        },
    }
}

impl Project {
    pub async fn call(&self, name: &str, args: Value) -> Said {
        call_in(&self.engine(), &self.dir(), &self.dir(), name, args).await
    }
}

pub fn node(id: &str, label: &str, file: &str) -> Value {
    json!({"id": id, "label": label, "source_file": file, "file_type": "code"})
}

pub fn calls(source: &str, target: &str, file: &str, location: &str) -> Value {
    json!({"source": source, "target": target, "relation": "calls", "source_file": file, "source_location": location})
}
