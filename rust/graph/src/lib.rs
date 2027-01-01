//! The graph tools (the original's `graphify-bridge`): what a project's
//! graphify graph answers, and keeping it fresh.
//!
//! All state is in [`Graph`]; one is made per engine.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod areas;
pub mod callers;
pub mod calls;
pub mod cross;
mod cycles;
pub mod doc;
pub mod exec;
pub mod gate;
pub mod graphify;
pub mod impact;
mod imports;
pub mod mcp;
pub mod names;
pub mod path;
mod reach;
pub mod read;
pub mod refresh;
pub mod routes;
pub mod rows;
pub mod search;
mod sections;
pub mod slice;
pub mod stale;
pub mod steps;
pub mod terse;
pub mod text;
mod tracked;
mod v8_json;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::Semaphore;

pub use mcp::graph_server;
pub use read::{Scope, SearchHit, Summary};
pub use refresh::Refresh;
pub use sections::is_document;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Background graph builds yield the CPU to the user's builds and the engine.
pub(crate) fn set_background_priority(pid: Option<u32>) {
    let pid = pid
        .and_then(|p| i32::try_from(p).ok())
        .and_then(rustix::process::Pid::from_raw);
    if pid.is_some() {
        // The child may already have exited; this is only an optimisation.
        let _ = rustix::process::setpriority_process(pid, 15);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphError(pub String);

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GraphError {}

pub const PREORIENT_HITS: usize = 8;
const PREORIENT_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Graph {
    pub env: Vec<(String, String)>,
    pub home: String,
    /// The engine's own directory: where the knowledge builder is looked for.
    pub server_cwd: String,
    pub deps: gate::Deps,
    pub gate: gate::Gate,
    pub slice_wait: Duration,
    /// A tool call that takes longer is logged with its steps.
    pub slow_after: Duration,
    pub slow_log: Arc<dyn Fn(&str) + Send + Sync>,
    pub memo: read::Memo,
    pub resolvers: read::Resolvers,
    pub indexes: calls::Indexes,
    pub areas: areas::Cache,
    pub(crate) terse_slots: Semaphore,
    pub(crate) slices: Semaphore,
    /// Every check of a whole branch holds its tab's graph.
    pub branch_checks: Semaphore,
    pub branch_wait: Duration,
    bin: Arc<Mutex<Option<String>>>,
    pub(crate) watched: Mutex<HashMap<String, refresh::Watched>>,
    pub(crate) seeding: tokio::sync::Mutex<()>,
    stale_notes: Mutex<HashMap<String, &'static str>>,
    warned: Mutex<HashSet<String>>,
    /// The folders a page is being drawn into.
    pub(crate) drawing: Mutex<HashSet<String>>,
    /// Versions read for the lookup and cycles gates, per binary.
    versions: Mutex<HashMap<String, graphify::Version>>,
}

impl Graph {
    pub fn new(env: Vec<(String, String)>, home: String, server_cwd: String) -> Graph {
        Graph::with_deps(env, home, server_cwd, gate::Deps::default())
    }

    pub fn with_deps(
        env: Vec<(String, String)>,
        home: String,
        server_cwd: String,
        deps: gate::Deps,
    ) -> Graph {
        Graph {
            gate: gate::Gate::new(&env, deps.clone()),
            env,
            home,
            server_cwd,
            deps,
            slice_wait: slice::SLICE_WAIT,
            slow_after: steps::SLOW,
            slow_log: Arc::new(|line| println!("{}", steps::stamped("graph-slow", line))),
            memo: read::Memo::default(),
            resolvers: read::Resolvers::default(),
            indexes: calls::Indexes::default(),
            areas: areas::Cache::default(),
            terse_slots: Semaphore::new(terse::TERSE_MAX_CONCURRENT),
            slices: Semaphore::new(slice::SLICE_MAX),
            branch_checks: Semaphore::new(impact::AT_ONCE),
            branch_wait: impact::WAIT,
            bin: Arc::default(),
            watched: Mutex::default(),
            seeding: tokio::sync::Mutex::default(),
            stale_notes: Mutex::default(),
            warned: Mutex::default(),
            drawing: Mutex::default(),
            versions: Mutex::default(),
        }
    }

    pub fn inproc_max_mb(&self) -> u64 {
        read::inproc_max_mb(&self.env)
    }

    pub fn graphify_env(&self) -> Vec<(String, String)> {
        graphify::graphify_env(&self.env, graphify::cpus())
    }

    /// `GRAPHIFY_BIN`, else the newest install.
    pub async fn graphify_bin(&self) -> String {
        let (env, home, held) = (self.env.clone(), self.home.clone(), self.bin.clone());
        steps::aside(move || graphify::resolve_bin(&env, &home, &mut lock(&held)))
            .await
            .unwrap_or_else(|_| "graphify".into())
    }

    /// The version of `bin`, read once when it can be.
    pub(crate) async fn graphify_version(&self, bin: &str) -> Option<graphify::Version> {
        if let Some(known) = lock(&self.versions).get(bin) {
            return Some(*known);
        }
        let (path, env) = (bin.to_string(), self.env.clone());
        let found = steps::aside(move || graphify::version(&path, &env))
            .await
            .ok()
            .flatten()?;
        lock(&self.versions).insert(bin.to_string(), found);
        Some(found)
    }

    pub(crate) fn warn_once(&self, what: &str) -> bool {
        lock(&self.warned).insert(what.to_string())
    }

    pub fn stale_note(&self, work_dir: &str) -> Option<&'static str> {
        lock(&self.stale_notes).get(work_dir).copied()
    }

    pub(crate) fn set_stale_note(&self, work_dir: &str, note: &'static str) {
        lock(&self.stale_notes).insert(work_dir.to_string(), note);
    }

    pub(crate) fn clear_stale_note(&self, work_dir: &str) {
        lock(&self.stale_notes).remove(work_dir);
    }

    /// The nodes the first message of a turn is about, from the graph of the
    /// checkout the session runs in. The graph is parsed aside, in time, and
    /// not kept.
    pub async fn preorient(
        &self,
        work_dir: &str,
        cwd: &str,
        message: &str,
    ) -> Result<Vec<SearchHit>, GraphError> {
        let root = refresh::resolve_graph_root(work_dir, Some(cwd)).root;
        let path = read::graph_path(&root, Scope::Code);
        if let Some(mb) = read::too_large_mb(&self.env, &path) {
            println!(
                "[marvin.telemetry] {{\"kind\":\"graph.preorient.skipped\",\"reason\":\"graph-too-large\",\"mb\":{mb}}}"
            );
            return Ok(Vec::new());
        }
        let message = message.to_string();
        let work = tokio::task::spawn_blocking(move || {
            if !std::path::Path::new(&path).exists() {
                return Ok(Vec::new());
            }
            let doc = read::parse_file(&path)?;
            search::search(&doc, &message, PREORIENT_HITS)
        });
        match tokio::time::timeout(PREORIENT_TIMEOUT, work).await {
            Ok(Ok(found)) => found.map_err(GraphError),
            Ok(Err(e)) => Err(GraphError(e.to_string())),
            Err(_) => Err(GraphError("pre-orientation timed out".into())),
        }
    }
}
