//! Throw-away repositories under the temp folder, and a world that can be
//! told what is running.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Deref;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use marvin_base::async_lock::Locks;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_trees::worktrees::{Record, SessionInput, text};
use marvin_trees::{BoxFuture, Refused, Trees, Wakeup, World};
use serde_json::Value;

/// Two days on, past every grace window.
pub fn later() -> i64 {
    js::now_ms() + 48 * 3_600_000
}

#[derive(Default)]
pub struct Fake {
    pub busy: Mutex<HashSet<String>>,
    pub jobs: Mutex<HashMap<String, String>>,
    pub foreign: Mutex<Vec<String>>,
    pub supervisors: Mutex<HashSet<String>>,
    pub wakeups: Mutex<Vec<Wakeup>>,
    pub cancelled: Mutex<Vec<String>>,
    pub forgot: Mutex<Vec<String>>,
    pub resumed: Mutex<Vec<(String, String)>>,
    /// The model's saved conversations, by id.
    pub conversations: Mutex<HashMap<String, Vec<String>>>,
    pub forks: Mutex<Vec<(String, String)>>,
    pub fork_fails: Mutex<Option<String>>,
    pub told: Mutex<Vec<Value>>,
    /// The step of a creation at which this process dies.
    pub die_at: Mutex<Option<String>>,
}

impl World for Fake {
    fn step(&self, name: &str) {
        if self.die_at.lock().unwrap().as_deref() == Some(name) {
            std::process::abort();
        }
    }
    fn session_busy(&self, session: &str) -> bool {
        self.busy.lock().unwrap().contains(session)
    }
    fn job_running(&self, session: &str) -> Option<String> {
        self.jobs.lock().unwrap().get(session).cloned()
    }
    fn foreign_job_dirs(&self, _session: &str) -> Vec<String> {
        self.foreign.lock().unwrap().clone()
    }
    fn is_supervisor_session(&self, _project: &str, session: &str) -> bool {
        self.supervisors.lock().unwrap().contains(session)
    }
    fn verify_token(&self, token: Option<&str>) -> bool {
        token == Some("token")
    }
    fn wakeups(&self, _project: &str, _session: &str) -> Vec<Wakeup> {
        self.wakeups.lock().unwrap().clone()
    }
    fn cancel_wakeup(&self, _project: &str, id: &str) -> bool {
        self.cancelled.lock().unwrap().push(id.into());
        true
    }
    fn forget_skill_runs(&self, _project: &str, _session: &str, since: &str) {
        self.forgot.lock().unwrap().push(since.into());
    }
    fn resume_session<'a>(
        &'a self,
        _project: &'a str,
        session: &'a str,
        prompt: &'a str,
        _external: bool,
    ) -> BoxFuture<'a, Result<(), Refused>> {
        self.resumed
            .lock()
            .unwrap()
            .push((session.into(), prompt.into()));
        Box::pin(std::future::ready(Ok(())))
    }
    fn session_message_ids<'a>(
        &'a self,
        sdk: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Option<Vec<String>>> {
        let found = self.conversations.lock().unwrap().get(sdk).cloned();
        Box::pin(std::future::ready(found))
    }
    fn fork_session<'a>(
        &'a self,
        sdk: &'a str,
        up_to: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        let mut forks = self.forks.lock().unwrap();
        forks.push((sdk.into(), up_to.into()));
        let answer = match self.fork_fails.lock().unwrap().clone() {
            Some(why) => Err(why),
            None => Ok(format!("fork-{}", forks.len())),
        };
        Box::pin(std::future::ready(answer))
    }
    fn telemetry(&self, fields: Value) {
        self.told.lock().unwrap().push(fields);
    }
}

pub fn run_in(dir: &str, program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(said)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// `git` in `dir`; it must succeed.
pub fn git_in(dir: &str, args: &[&str]) -> String {
    run_in(dir, "git", args).unwrap_or_else(|e| panic!("git {args:?} in {dir}: {e}"))
}

pub fn write(dir: &str, file: &str, body: &str) {
    let path = Path::new(dir).join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

pub fn read(dir: &str, file: &str) -> String {
    fs::read_to_string(Path::new(dir).join(file)).unwrap()
}

pub fn exists(path: impl AsRef<Path>) -> bool {
    path.as_ref().exists()
}

pub fn commit_in(dir: &str, file: &str, body: &str) {
    write(dir, file, body);
    git_in(dir, &["add", "--", file]);
    git_in(dir, &["commit", "-qm", &format!("add {file}")]);
}

/// A repository with one commit, an engine over it, and their folders.
pub struct Repo {
    pub root: tempfile::TempDir,
    pub dir: String,
    pub data: String,
    pub world: Arc<Fake>,
    pub trees: Trees,
}

impl Deref for Repo {
    type Target = Trees;
    fn deref(&self) -> &Trees {
        &self.trees
    }
}

pub fn environment(home: &str) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = ["PATH", "TMPDIR"]
        .iter()
        .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
        .collect();
    env.push(("HOME".into(), home.into()));
    env.push(("GIT_CONFIG_GLOBAL".into(), users_config(home)));
    env.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    env
}

/// The user's own git configuration: a file that is there once a test writes it.
pub fn users_config(home: &str) -> String {
    format!("{home}/user.gitconfig")
}

/// An empty folder that resolves to itself.
pub fn temp() -> (tempfile::TempDir, String) {
    let root = tempfile::Builder::new()
        .prefix("marvin-trees-")
        .tempdir()
        .unwrap();
    let real = fs::canonicalize(root.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    (root, real)
}

pub fn init(dir: &str) {
    fs::create_dir_all(dir).unwrap();
    git_in(dir, &["init", "-q", "-b", "main"]);
    git_in(dir, &["config", "user.email", "t@x"]);
    git_in(dir, &["config", "user.name", "t"]);
    commit_in(dir, "README.md", "hi\n");
}

impl Repo {
    pub fn new() -> Self {
        let (root, real) = temp();
        let dir = format!("{real}/repo");
        let data = format!("{real}/data");
        init(&dir);
        let world = Arc::new(Fake::default());
        let trees = Trees::new(
            DataDir(data.clone().into()),
            environment(&real),
            world.clone(),
            Locks::default(),
        );
        // The turn's own 3 s can run out on a loaded machine; what the tests
        // ask about is what a snapshot holds, not how fast it came.
        trees.set_capture_deadline(std::time::Duration::from_secs(60));
        Repo {
            root,
            dir,
            data,
            world,
            trees,
        }
    }

    /// The user has a filter that takes `seconds`, for every `*.slow` here.
    pub fn slow_filter(&self, seconds: u32) {
        write(&self.dir, ".git/info/attributes", "*.slow filter=slow\n");
        let filter = format!("[filter \"slow\"]\n\tclean = \"sleep {seconds}; cat\"\n");
        fs::write(self.users_config(), filter).unwrap();
    }

    pub fn no_filter(&self) {
        fs::remove_file(self.users_config()).unwrap();
    }

    pub fn users_config(&self) -> String {
        users_config(self.dir.strip_suffix("/repo").unwrap())
    }

    /// Another engine over the same folders, as after a restart.
    pub fn restarted(&self, env: Vec<(String, String)>) -> Trees {
        Trees::new(
            DataDir(self.data.clone().into()),
            env,
            self.world.clone(),
            Locks::default(),
        )
    }

    pub fn git(&self, args: &[&str]) -> String {
        git_in(&self.dir, args)
    }

    pub fn path(&self, rel: &str) -> String {
        format!("{}/{rel}", self.dir)
    }

    pub fn commit(&self, file: &str, body: &str) {
        commit_in(&self.dir, file, body);
    }

    pub async fn tab(&self, session: &str, title: Option<&str>) -> Record {
        self.try_tab(session, title).await.unwrap()
    }

    pub async fn try_tab(&self, session: &str, title: Option<&str>) -> Result<Record, String> {
        let input = SessionInput {
            session_id: session,
            title,
            ..SessionInput::default()
        };
        self.trees.create_session_worktree(&self.dir, input).await
    }

    pub fn close(&self, session: &str) {
        self.trees
            .mark_session_closed(&self.dir, session, js::now_ms())
            .unwrap();
    }

    pub async fn states(&self, now: i64) -> HashMap<String, String> {
        let all = self.trees.reconcile(&self.dir, now).await.unwrap();
        all.iter()
            .map(|w| (text(w, "slug").to_string(), text(w, "state").to_string()))
            .collect()
    }

    pub async fn state_of(&self, record: &Record) -> String {
        self.states(js::now_ms())
            .await
            .remove(text(record, "slug"))
            .unwrap_or_default()
    }
}
