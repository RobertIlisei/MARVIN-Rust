//! The trees: a tab's git worktree (ADR-0107, ADR-0122), what happens to its
//! branch (ADR-0103, ADR-0109), the change checkpoints (ADR-0034) and the
//! rewind (ADR-0144).
//!
//! Everything a person's work can be lost through is here, so two rules hold
//! in every module: a folder is removed only from the place the function owns
//! and never through a link, and what cannot be established is kept.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod checkpoints;
pub mod clone;
pub mod git;
pub mod integration;
pub mod job;
pub mod jsdiff;
pub mod lifecycle;
pub mod merge;
pub mod merge_request;
pub mod paths;
pub mod rewind;
pub mod rewind_git;
pub mod routes;
pub mod seen;
pub mod setup;
mod shell_merge;
pub mod stop;
pub mod worktrees;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use serde_json::{Map, Value};

pub use worktrees::Record;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

fn ready<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

/// One wake-up a rewind may have to cancel.
#[derive(Debug, Clone)]
pub struct Wakeup {
    pub id: String,
    pub author: Option<String>,
    pub created_at: String,
}

/// What the other packages know and do. Every default is "nothing is running".
pub trait World: Send + Sync {
    /// A turn is running or starting in this tab.
    fn session_busy(&self, _session: &str) -> bool {
        false
    }
    /// The reason or command of a background job still running in this tab.
    fn job_running(&self, _session: &str) -> Option<String> {
        None
    }
    /// The folders where another tab's background job is running.
    fn foreign_job_dirs(&self, _session: &str) -> Vec<String> {
        Vec::new()
    }
    /// The supervisor's own conversation, which is not a tab.
    fn is_supervisor_session(&self, _project: &str, _session: &str) -> bool {
        false
    }
    /// The per-boot capability token of ADR-0144.
    fn verify_token(&self, _token: Option<&str>) -> bool {
        false
    }
    fn wakeups(&self, _project: &str, _session: &str) -> Vec<Wakeup> {
        Vec::new()
    }
    fn cancel_wakeup(&self, _project: &str, _id: &str) -> bool {
        false
    }
    /// The skills gate forgets what ran in the session's checkout `cwd`
    /// (ADR-0138).
    fn forget_skill_runs(&self, _project: &str, _session: &str, _cwd: &str) {}
    /// Starts a turn in a tab, for "Sync with target". `external`: another
    /// program asked for it, not the user.
    fn resume_session<'a>(
        &'a self,
        _project: &'a str,
        _session: &'a str,
        _prompt: &'a str,
        _external: bool,
    ) -> BoxFuture<'a, Result<(), Refused>> {
        ready(Err(Refused {
            status: 409,
            code: "unavailable".into(),
            error: "no turn can be started".into(),
        }))
    }
    /// `getSessionMessages`: the ids of the conversation the model holds, in
    /// order; `None` when it is no longer on disk.
    fn session_message_ids<'a>(
        &'a self,
        _sdk_session: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Option<Vec<String>>> {
        ready(None)
    }
    /// `forkSession` up to a message; the new conversation's id.
    fn fork_session<'a>(
        &'a self,
        _sdk_session: &'a str,
        _up_to: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        ready(Err("the conversation cannot be forked here".into()))
    }
    /// The cache of the last conversation id, after a rewind.
    fn sdk_session_after_rewind(&self, _project: &str, _session: &str, _sdk: Option<&str>) {}
    /// One `[marvin.telemetry]` line.
    fn telemetry(&self, fields: Value) {
        use std::io::Write;
        let mut line = Map::new();
        if let Value::Object(fields) = fields {
            line.extend(fields);
        }
        line.insert("at".into(), js::now_iso().into());
        let _ = writeln!(
            std::io::stdout(),
            "[marvin.telemetry] {}",
            json::stringify(&Value::Object(line))
        );
    }
    /// A named point inside the creation of a tree (the crash test).
    fn step(&self, _name: &str) {}
}

/// Why the app would not start a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub error: String,
}

/// Nothing is running and nothing else is wired.
pub struct Alone;
impl World for Alone {}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Locks held for a whole read-modify-write of one file, never over an await.
#[derive(Default)]
pub(crate) struct Keyed {
    all: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl Keyed {
    pub(crate) fn get(&self, key: &str) -> Arc<Mutex<()>> {
        lock(&self.all).entry(key.to_string()).or_default().clone()
    }
}

/// The engine's state for trees. Clones share it.
#[derive(Clone)]
pub struct Trees {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub data: DataDir,
    pub git: git::Git,
    pub world: Arc<dyn World>,
    /// Waits across awaits: creation, merge, rewind.
    pub locks: Locks,
    /// Held while git's list of worktrees loses entries.
    pub entries: tokio::sync::Mutex<()>,
    /// One per project for its registry.
    pub registries: Keyed,
    /// Port blocks are unique across projects.
    pub ports: Mutex<()>,
    pub creations: Mutex<HashMap<String, worktrees::Creation>>,
    /// Files already reported as unreadable.
    pub told: Mutex<std::collections::HashSet<String>>,
    pub jobs: Mutex<HashMap<String, job::Job>>,
    pub captures: rewind::Captures,
    /// One per checkout for its captures and manifests.
    pub capture_files: Keyed,
    pub reconciled_heads: Mutex<HashMap<String, String>>,
    /// Checkpoint folders this process has looked at.
    pub opened_stores: Mutex<HashSet<String>>,
    pub rewinding: Mutex<HashSet<String>>,
    pub snapshot_index: rewind_git::Indexes,
    pub clone_tools: Mutex<clone::Tools>,
    pub capture_deadline: Mutex<std::time::Duration>,
}

impl Trees {
    /// `env` is what every program started here gets, `MARVIN_*` included.
    /// `locks` are the turn core's, so that a turn's capture and a rewind of
    /// the same tab or checkout wait for each other.
    pub fn new(
        data: DataDir,
        env: Vec<(String, String)>,
        world: Arc<dyn World>,
        locks: Locks,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                data,
                git: git::Git::new(env),
                world,
                locks,
                registries: Keyed::default(),
                ports: Mutex::new(()),
                creations: Mutex::default(),
                told: Mutex::default(),
                entries: tokio::sync::Mutex::default(),
                jobs: Mutex::default(),
                captures: rewind::Captures::default(),
                capture_files: Keyed::default(),
                reconciled_heads: Mutex::default(),
                opened_stores: Mutex::default(),
                rewinding: Mutex::default(),
                snapshot_index: rewind_git::Indexes::default(),
                clone_tools: Mutex::new(clone::Tools::default()),
                capture_deadline: Mutex::new(rewind_git::Limits::default().deadline),
            }),
        }
    }

    pub fn data(&self) -> &DataDir {
        &self.inner.data
    }

    pub fn git(&self) -> &git::Git {
        &self.inner.git
    }

    /// A rewind of this tab is at work: no turn starts in it.
    pub fn is_rewinding(&self, session: &str) -> bool {
        lock(&self.inner.rewinding).contains(session)
    }

    pub fn world(&self) -> &dyn World {
        self.inner.world.as_ref()
    }

    /// The longest an opening snapshot takes, its usual limit unless a test
    /// sets another.
    pub fn set_capture_deadline(&self, deadline: std::time::Duration) {
        *lock(&self.inner.capture_deadline) = deadline;
    }

    /// Where `cp` and `df` are; a test points them elsewhere.
    pub fn set_clone_tools(&self, tools: clone::Tools) {
        *lock(&self.inner.clone_tools) = tools;
    }
}
