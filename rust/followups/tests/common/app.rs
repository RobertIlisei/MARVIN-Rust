//! The package with an engine around it, on its own data folder and repository.

#![allow(clippy::unwrap_used, dead_code)]

use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::Followups;
use marvin_followups::clock::SystemClock;
use marvin_policy::PolicyEnv;
use marvin_trees::worktrees::SessionInput;
use marvin_trees::{Trees, World};
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};
use serde_json::{Value, json};

pub const PROJECT: &str = "proj";

struct NoRunner;
impl Runner for NoRunner {
    fn run(&self, _: RunInput, _: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        Box::pin(async { RunResult::default() })
    }
}

#[derive(Default)]
struct Glue(OnceLock<Weak<Followups>>);

impl World for Glue {
    fn job_running(&self, session: &str) -> Option<String> {
        self.0.get()?.upgrade()?.job_running(session)
    }
}

pub struct App {
    pub dir: tempfile::TempDir,
    pub data: DataDir,
    pub repo: String,
    pub followups: Arc<Followups>,
    pub engine: Arc<Engine>,
    pub trees: Trees,
}

pub fn git(dir: &str, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.email=t@x", "-c", "user.name=t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().into()
}

pub fn write(path: impl AsRef<Path>, text: &str) {
    std::fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub fn body(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
}

pub fn query(text: &str) -> Query {
    Query::of(Some(text))
}

impl App {
    /// Inside a tokio runtime.
    pub fn new() -> Self {
        Self::with_path(None)
    }

    /// `bin` goes before PATH for the trees' git.
    pub fn with_path(bin: Option<&Path>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let data = DataDir(root.join("data"));
        let repo = root.join("repo").display().to_string();
        let home = root.join("home").display().to_string();
        std::fs::create_dir_all(&home).unwrap();
        write(format!("{repo}/README.md"), "hi\n");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@x"]);
        git(&repo, &["config", "user.name", "t"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "init"]);
        write(
            data.0.join("projects.json"),
            &json!({"projects": [{"id": PROJECT, "name": "p", "workDir": repo}]}).to_string(),
        );
        let glue = Arc::new(Glue::default());
        let locks = Locks::default();
        let mut env: std::collections::HashMap<String, String> = std::env::vars().collect();
        if let Some(bin) = bin {
            let path = env.get("PATH").cloned().unwrap_or_default();
            env.insert("PATH".into(), format!("{}:{path}", bin.display()));
        }
        let trees = Trees::new(
            data.clone(),
            env.into_iter().collect(),
            glue.clone(),
            locks.clone(),
        );
        let followups = Followups::new(
            data.clone(),
            home.clone(),
            Arc::new(SystemClock),
            trees.clone(),
        );
        let _ = glue.0.set(Arc::downgrade(&followups));
        let mut parts = Parts::with_runner(Arc::new(NoRunner));
        parts.followups = followups.clone();
        parts.trees = Arc::new(trees.clone());
        let policy = PolicyEnv {
            home: home.clone(),
            cwd: home,
            sidecar_port: "3999".into(),
            data_dir: data.0.display().to_string(),
        };
        let mut engine = Engine::new(data.clone(), policy, parts, None);
        engine.locks = locks;
        let engine = Arc::new(engine);
        followups.attach(&engine);
        Self {
            dir,
            data,
            repo,
            followups,
            engine,
            trees,
        }
    }

    /// Creates the record, or merges `patch` over it.
    pub fn meta(&self, session: &str, patch: Value) {
        let file = self
            .data
            .0
            .join(format!("sessions/{PROJECT}/{session}.meta.json"));
        let mut record = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_else(|| {
                json!({
                    "version": 1,
                    "marvinSessionId": session,
                    "projectId": PROJECT,
                    "workDir": self.repo,
                    "tree": {"mode": "shared"},
                    "posture": {"model": "m", "advisorModel": null, "personality": "ultron",
                                "permissionStrategy": "auto", "thinkingMode": "high"},
                    "createdAt": "2027-01-01T00:00:00.000Z",
                    "updatedAt": "2027-01-01T00:00:00.000Z",
                })
            });
        for (k, v) in patch.as_object().unwrap() {
            record[k] = v.clone();
        }
        write(file, &record.to_string());
    }

    /// The tab's own worktree, as a new tab gets it.
    pub async fn tab(&self, session: &str) -> Value {
        let tree = self
            .trees
            .create_session_worktree(
                &self.repo,
                SessionInput {
                    session_id: session,
                    ..SessionInput::default()
                },
            )
            .await
            .unwrap();
        let tree = Value::Object(tree);
        let mut record = json!({"mode": "worktree"});
        for key in ["slug", "path", "branch", "base"] {
            record[key] = tree[key].clone();
        }
        self.meta(session, json!({"tree": record}));
        record
    }

    pub async fn watch(&self, ids: &str, fresh: bool) -> Value {
        let q = format!(
            "projectId={PROJECT}&ids={ids}{}",
            if fresh { "&fresh=1" } else { "" }
        );
        let reply = self.followups.watch_get(&query(&q)).await;
        assert_eq!(reply.status, 200);
        body(&reply)
    }

    pub async fn row(&self, id: &str, fresh: bool) -> Value {
        self.watch(id, fresh).await["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["marvinSessionId"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }
}
