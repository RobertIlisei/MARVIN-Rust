//! Keeping graphs fresh: the project's code and knowledge graphs
//! (`watchdog.ts`, `knowledge-watchdog.ts`) and a tab worktree's own
//! (`worktree-graph.ts`). Every run passes the one gate.

use marvin_base::spawn::StartAsync as _;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::{fsx, js, sha1};

use crate::exec::{self, Run};
use crate::gate::{self, Outcome, Running};
use crate::graphify::{self, var};
use crate::path::{join, relative};
use crate::stale::Update;
use crate::{Graph, lock, set_background_priority};

const FLOOR_MS: i64 = 10 * 60 * 1000;

/// How long after a run of `last_run_ms`: ten times it, never under the floor.
pub fn refresh_interval_ms(last_run_ms: i64, floor_ms: i64) -> i64 {
    floor_ms.max(last_run_ms.saturating_mul(10))
}

fn interval(env: &[(String, String)], name: &str, fallback: i64) -> i64 {
    var(env, name)
        .map(js::number)
        .filter(|n| n.is_finite() && *n != 0.0)
        .map_or(fallback, |n| n as i64)
}

#[derive(Default, Clone)]
pub(crate) struct Watched {
    last_trigger_at: i64,
    head: Option<String>,
    running: bool,
    last_run_ms: i64,
    fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refreshed {
    pub triggered: bool,
    pub reason: String,
    pub head: Option<String>,
    pub seeded: Option<bool>,
}

fn no(reason: &str) -> Refreshed {
    Refreshed {
        triggered: false,
        reason: reason.into(),
        head: None,
        seeded: None,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options<'a> {
    pub force: bool,
    pub source: Option<&'a str>,
}

impl Options<'_> {
    fn source(&self) -> String {
        self.source.unwrap_or("manual").to_string()
    }
}

/// What [`Graph::refresh`] brings up to date.
#[derive(Debug, Clone)]
pub enum Refresh {
    Code { work_dir: String },
    Knowledge { work_dir: String },
    Worktree { work_dir: String, cwd: String },
}

/// The tab worktree `cwd` sits in (`<workDir>/.marvin/worktrees/<slug>`).
pub fn worktree_of(work_dir: &str, cwd: Option<&str>) -> Option<String> {
    let cwd = cwd.filter(|c| !c.is_empty())?;
    let rel = relative(work_dir, cwd);
    if rel.is_empty() || rel.starts_with("..") {
        return None;
    }
    let mut parts = rel.split('/');
    if parts.next() != Some(".marvin") || parts.next() != Some("worktrees") {
        return None;
    }
    let slug = parts.next().filter(|s| !s.is_empty())?;
    Some(join(work_dir, &format!(".marvin/worktrees/{slug}")))
}

pub const WORKTREE_FALLBACK_NOTE: &str = "(project graph; this worktree's changes are not indexed yet — its own graph builds in the background)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRoot {
    /// Whose `graphify-out/graph.json` the code-scope tools read.
    pub root: String,
    pub worktree: Option<String>,
    /// Set when a worktree session is answered from the project graph.
    pub note: Option<&'static str>,
}

fn has_graph(dir: &str) -> bool {
    Path::new(&join(dir, "graphify-out/graph.json")).exists()
}

pub fn resolve_graph_root(work_dir: &str, cwd: Option<&str>) -> GraphRoot {
    let worktree = worktree_of(work_dir, cwd);
    let (root, note) = match &worktree {
        Some(tree) if has_graph(tree) => (tree.clone(), None),
        Some(_) => (work_dir.to_string(), Some(WORKTREE_FALLBACK_NOTE)),
        None => (work_dir.to_string(), None),
    };
    GraphRoot {
        root,
        worktree,
        note,
    }
}

/// Copy what is not there yet.
fn copy_missing(from: &Path, to: &Path) -> io::Result<()> {
    if fs::metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_missing(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if !to.exists() {
        fs::copy(from, to)?;
    }
    Ok(())
}

impl Graph {
    /// A copy-on-write clone on APFS: nine tabs held 13.5 GB of one cache.
    async fn clone_or_copy(&self, from: &str, to: &str) -> io::Result<()> {
        if cfg!(target_os = "macos") && !Path::new(to).exists() {
            let args = ["-cR", from, to].map(String::from);
            let cloned = exec::run(Run {
                timeout: Duration::from_secs(120),
                ..Run::new("/bin/cp", &args, &self.env)
            })
            .await;
            if cloned.is_ok() {
                return Ok(());
            }
        }
        copy_missing(Path::new(from), Path::new(to))
    }

    /// Seed a worktree's graph from the project's. `false`: nothing to seed from.
    pub async fn seed_worktree_graph(&self, work_dir: &str, worktree: &str) -> io::Result<bool> {
        let from = join(work_dir, "graphify-out");
        let to = join(worktree, "graphify-out");
        if !has_graph(work_dir) {
            return Ok(false);
        }
        if has_graph(worktree) {
            return Ok(true);
        }
        fs::create_dir_all(&to)?;
        for name in ["graph.json", "manifest.json", "cache"] {
            let source = join(&from, name);
            if Path::new(&source).exists() {
                self.clone_or_copy(&source, &join(&to, name)).await?;
            }
        }
        Ok(true)
    }

    async fn git(&self, args: &[&str], timeout: u64, max_buffer: usize) -> Option<String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        exec::run(Run {
            timeout: Duration::from_millis(timeout),
            max_buffer,
            ..Run::new("git", &args, &self.env)
        })
        .await
        .ok()
        .map(|o| o.stdout)
    }

    async fn git_head(&self, work_dir: &str) -> Option<String> {
        self.git(&["-C", work_dir, "rev-parse", "HEAD"], 4000, 1024 * 1024)
            .await
            .map(|o| js::trim(&o).to_string())
    }

    async fn tree_fingerprint(&self, worktree: &str) -> Option<String> {
        let head = self.git_head(worktree).await?;
        let status = self
            .git(
                &[
                    "-c",
                    "core.preloadIndex=false",
                    "-C",
                    worktree,
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                ],
                8000,
                8 * 1024 * 1024,
            )
            .await?;
        Some(sha1::hex(format!("{head}\0{status}").as_bytes()))
    }

    /// Keep `graphify-out/` out of the tab's `git status`, unless tracked.
    async fn exclude_graph_out(&self, worktree: &str) {
        let git = |args: &'static [&'static str]| async move {
            let mut full = vec!["-C", worktree];
            full.extend(args);
            self.git(&full, 4000, 1024 * 1024).await
        };
        if git(&["ls-files", "graphify-out"])
            .await
            .is_none_or(|o| !js::trim(&o).is_empty())
        {
            return;
        }
        if git(&["check-ignore", "-q", "graphify-out/graph.json"])
            .await
            .is_some()
        {
            return;
        }
        let Some(common) = git(&["rev-parse", "--git-common-dir"]).await else {
            return;
        };
        let common = js::trim(&common);
        let common = if common.starts_with('/') {
            common.to_string()
        } else {
            join(worktree, common)
        };
        let exclude = join(&common, "info/exclude");
        let path = Path::new(&exclude);
        let existing = if path.exists() {
            match fsx::read_text(path) {
                Ok(text) => text,
                Err(_) => return,
            }
        } else {
            String::new()
        };
        if existing.split('\n').any(|l| js::trim(l) == "graphify-out/") {
            return;
        }
        let newline = if existing.is_empty() || existing.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let write = || -> io::Result<()> {
            use std::io::Write;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(path)?;
            file.write_all(format!("{newline}graphify-out/\n").as_bytes())
        };
        // A visible graphify-out/ is noise, not damage.
        let _ = write();
    }

    fn settle(self: &Arc<Self>, key: String, done: gate::Done) {
        let graph = self.clone();
        tokio::spawn(async move {
            let ms = gate::finished(done).await;
            let mut watched = lock(&graph.watched);
            let state = watched.entry(key.clone()).or_default();
            state.running = false;
            match ms {
                // Never ran: the next turn may ask again.
                None => {
                    state.last_trigger_at = 0;
                    state.head = None;
                    state.fingerprint = None;
                }
                Some(ms) if key.starts_with("code:") => state.last_run_ms = ms,
                Some(_) => {}
            }
        });
    }

    fn watched(&self, key: &str) -> Watched {
        lock(&self.watched)
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn trigger(&self, key: &str, head: Option<&str>) {
        let mut watched = lock(&self.watched);
        let state = watched.entry(key.to_string()).or_default();
        state.last_trigger_at = js::now_ms();
        state.head = head.map(str::to_string);
        state.running = true;
    }

    /// Why a project graph needs no run now, or the head it would be built at.
    async fn due(
        &self,
        key: &str,
        work_dir: &str,
        options: Options<'_>,
        floor: impl Fn(&Watched) -> i64,
    ) -> Result<Option<String>, Refreshed> {
        let state = self.watched(key);
        if !options.force {
            if state.running {
                return Err(no("already running"));
            }
            if js::now_ms() - state.last_trigger_at < floor(&state) {
                return Err(no("debounced"));
            }
        }
        let head = self.git_head(work_dir).await.filter(|h| !h.is_empty());
        if !options.force && head.is_some() && head == self.watched(key).head {
            return Err(no("head unchanged"));
        }
        Ok(head)
    }

    /// Once per binary: an update from an old graphify drops cross-file edges.
    async fn warn_if_below_minimum(&self, bin: &str) {
        if !self.warn_once(&format!("version:{bin}")) {
            return;
        }
        let (path, env) = (bin.to_string(), self.env.clone());
        let found = tokio::task::spawn_blocking(move || graphify::version(&path, &env))
            .await
            .ok()
            .flatten();
        if graphify::below_minimum(found) {
            eprintln!(
                "[graphify-watchdog] {bin} is graphify {}; MARVIN needs {}+ — older versions drop cross-file call edges on every incremental update, so graph_affected under-reports. Upgrade: uv tool install 'graphifyy[mcp]@latest' --force",
                found.map(graphify::dotted).unwrap_or_default(),
                graphify::dotted(graphify::MIN_VERSION)
            );
        }
    }

    pub async fn refresh_code(self: &Arc<Self>, work_dir: &str, options: Options<'_>) -> Refreshed {
        let key = format!("code:{work_dir}");
        let floor = interval(&self.env, "GRAPHIFY_REFRESH_MIN_INTERVAL_MS", FLOOR_MS);
        let head = match self
            .due(&key, work_dir, options, |s| {
                refresh_interval_ms(s.last_run_ms, floor)
            })
            .await
        {
            Ok(head) => head,
            Err(why) => return why,
        };
        self.trigger(&key, head.as_deref());
        let bin = self.graphify_bin().await;
        self.warn_if_below_minimum(&bin).await;
        let update = Update {
            bin,
            work_dir: work_dir.to_string(),
            background: true,
        };
        let graph = self.clone();
        let request = self.gate.request(
            &key,
            Box::new(move || graph.guarded_update(update, "graphify-watchdog")),
        );
        self.settle(key, request.done);
        Refreshed {
            triggered: true,
            reason: options.source(),
            head,
            seeded: None,
        }
    }

    /// `MARVIN_KNOWLEDGE_GRAPH_SCRIPT`, else `scripts/` at or above the
    /// engine's directory.
    fn builder_script(&self) -> Option<String> {
        if let Some(set) = var(&self.env, "MARVIN_KNOWLEDGE_GRAPH_SCRIPT")
            .filter(|s| !s.is_empty() && Path::new(s).exists())
        {
            return Some(set.to_string());
        }
        let mut dir = self.server_cwd.clone();
        for _ in 0..6 {
            let candidate = join(&dir, "scripts/build-knowledge-graph.py");
            if Path::new(&candidate).exists() {
                return Some(candidate);
            }
            let parent = join(&dir, "..");
            if parent == dir {
                break;
            }
            dir = parent;
        }
        None
    }

    /// The knowledge graph's builder under graphify's own interpreter.
    fn build_knowledge(
        self: &Arc<Self>,
        python: String,
        script: String,
        work_dir: String,
    ) -> Option<Running> {
        let env = self.graphify_env();
        let args = [script, work_dir.clone()];
        let mut command = exec::command(&python, &args, &env);
        command
            .current_dir(&work_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .process_group(0);
        let child = command.start().ok()?;
        set_background_priority(child.id());
        let graph = self.clone();
        Some(Box::pin(async move {
            let Ok(out) = child.wait_with_output().await else {
                return;
            };
            if !out.status.success() && graph.warn_once("knowledge-build") {
                let tail = &out.stderr[out.stderr.len().saturating_sub(2000)..];
                eprintln!(
                    "[knowledge-watchdog] knowledge-graph build failed (exit {}, {python}) for {work_dir} — knowledge graphs will NOT refresh until this is fixed.\n{}",
                    out.status
                        .code()
                        .map_or("null".to_string(), |c| c.to_string()),
                    js::trim(&String::from_utf8_lossy(tail))
                );
            }
        }))
    }

    pub async fn refresh_knowledge(
        self: &Arc<Self>,
        work_dir: &str,
        options: Options<'_>,
    ) -> Refreshed {
        let key = format!("knowledge:{work_dir}");
        let floor = interval(&self.env, "GRAPHIFY_REFRESH_MIN_INTERVAL_MS", FLOOR_MS);
        let state = self.watched(&key);
        if !options.force {
            if state.running {
                return no("already running");
            }
            if js::now_ms() - state.last_trigger_at < floor {
                return no("debounced");
            }
        }
        let Some(script) = self.builder_script() else {
            // Said once: a silent no-op once left the graph 15 hours stale.
            if self.warn_once("knowledge-script") {
                eprintln!(
                    "[knowledge-watchdog] build-knowledge-graph.py not found (MARVIN_KNOWLEDGE_GRAPH_SCRIPT unset and no scripts/ above cwd) — knowledge graphs will NOT auto-refresh."
                );
            }
            return no("builder script not found");
        };
        let head = self.git_head(work_dir).await.filter(|h| !h.is_empty());
        if !options.force && head.is_some() && head == self.watched(&key).head {
            return no("head unchanged");
        }
        self.trigger(&key, head.as_deref());
        let python = graphify::python(&self.graphify_bin().await);
        let graph = self.clone();
        let dir = work_dir.to_string();
        let request = self.gate.request(
            &key,
            Box::new(move || graph.build_knowledge(python, script, dir)),
        );
        self.settle(key, request.done);
        Refreshed {
            triggered: true,
            reason: options.source(),
            head,
            seeded: None,
        }
    }

    /// Bring the graph of the worktree `cwd` sits in up to date: seed it first,
    /// then an incremental update. Nothing for the shared checkout.
    pub async fn refresh_worktree(
        self: &Arc<Self>,
        work_dir: &str,
        cwd: Option<&str>,
        options: Options<'_>,
    ) -> Refreshed {
        let Some(worktree) = worktree_of(work_dir, cwd) else {
            return no("not a worktree");
        };
        if !Path::new(&worktree).exists() {
            return no("worktree missing");
        }
        let key = format!("worktree:{worktree}");
        let floor = interval(
            &self.env,
            "GRAPHIFY_WORKTREE_REFRESH_MIN_INTERVAL_MS",
            60 * 1000,
        );
        let state = self.watched(&key);
        let had = has_graph(&worktree);
        if !options.force && had && js::now_ms() - state.last_trigger_at < floor {
            return no("debounced");
        }
        let fingerprint = self.tree_fingerprint(&worktree).await;
        if !options.force
            && had
            && fingerprint.is_some()
            && fingerprint == self.watched(&key).fingerprint
        {
            return no("tree unchanged");
        }
        let mut seeded = false;
        if !had {
            seeded = self
                .seed_worktree_graph(work_dir, &worktree)
                .await
                .unwrap_or(false);
            if !seeded {
                return no("no project graph to seed from");
            }
            self.exclude_graph_out(&worktree).await;
        }
        {
            let mut watched = lock(&self.watched);
            let state = watched.entry(key.clone()).or_default();
            state.last_trigger_at = js::now_ms();
            state.fingerprint = fingerprint;
        }
        let update = Update {
            bin: self.graphify_bin().await,
            work_dir: worktree.clone(),
            background: false,
        };
        let graph = self.clone();
        let request = self.gate.request(
            &format!("code:{worktree}"),
            Box::new(move || graph.guarded_update(update, "graphify-worktree")),
        );
        self.settle(key, request.done);
        let (triggered, reason) = if request.outcome == Outcome::Started {
            (true, options.source())
        } else {
            (
                false,
                format!(
                    "{} behind the machine-wide refresh cap",
                    request.outcome.name()
                ),
            )
        };
        Refreshed {
            triggered,
            reason,
            head: None,
            seeded: Some(seeded),
        }
    }

    /// Start a refresh and return: nothing waits for it.
    pub fn refresh(self: &Arc<Self>, target: Refresh, source: &'static str) {
        let graph = self.clone();
        tokio::spawn(async move {
            let options = Options {
                force: false,
                source: Some(source),
            };
            match target {
                Refresh::Code { work_dir } => {
                    graph.refresh_code(&work_dir, options).await;
                }
                Refresh::Knowledge { work_dir } => {
                    graph.refresh_knowledge(&work_dir, options).await;
                }
                Refresh::Worktree { work_dir, cwd } => {
                    graph.refresh_worktree(&work_dir, Some(&cwd), options).await;
                }
            }
        });
    }
}
