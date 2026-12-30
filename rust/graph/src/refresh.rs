//! Keeping graphs fresh: the project's code and knowledge graphs and a tab
//! worktree's own. Every run passes the one gate.

use marvin_base::spawn::StartAsync as _;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::{disk, fsx, js, sha1};

use crate::exec::{self, Run};
use crate::gate::{self, Outcome, Running};
use crate::graphify::{self, var};
use crate::path::{join, relative};
use crate::stale::Update;
use crate::{Graph, lock, set_background_priority};

const FLOOR_MS: i64 = 10 * 60 * 1000;
/// The knowledge graph takes a second to build and no model.
const KNOWLEDGE_FLOOR_MS: i64 = 60 * 1000;

/// What `scripts/build-knowledge-graph.py` reads, and the endings it takes.
const DOCUMENTS: &[&str] = &[
    "CLAUDE.md",
    "AGENTS.md",
    "README.md",
    "docs",
    ".marvin/memory.md",
    ".marvin/memory",
    ".marvin/backlog",
    ".marvin/plans",
    ".graphifyignore",
];
const DOCUMENT_ENDINGS: &[&str] = &["md", "markdown", "mdx", "rst", "adoc", "txt"];

/// Changes with every document: names, sizes and times.
fn documents_fingerprint(work_dir: &str) -> String {
    let mut lines = Vec::new();
    let mut open: Vec<std::path::PathBuf> = DOCUMENTS
        .iter()
        .map(|d| Path::new(work_dir).join(d))
        .collect();
    while let Some(path) = open.pop() {
        // A link to a folder may lead back here.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let entries = fs::read_dir(&path).into_iter().flatten().flatten();
            open.extend(entries.map(|e| e.path()));
            continue;
        }
        let read = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| DOCUMENT_ENDINGS.contains(&e.to_ascii_lowercase().as_str()));
        if read || path.ends_with(".graphifyignore") {
            lines.push(format!(
                "{}:{}:{}",
                path.display(),
                meta.len(),
                fsx::mtime_ms(&meta)
            ));
        }
    }
    lines.sort_unstable();
    sha1::hex(lines.join("\n").as_bytes())
}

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

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

/// A graph of the tab's own: what lies behind a link is somebody else's.
fn has_own_graph(tree: &str) -> bool {
    let out = Path::new(tree).join("graphify-out");
    has_graph(tree) && !is_link(&out) && !is_link(&out.join("graph.json"))
}

pub fn resolve_graph_root(work_dir: &str, cwd: Option<&str>) -> GraphRoot {
    let worktree = worktree_of(work_dir, cwd);
    let (root, note) = match &worktree {
        Some(tree) if has_own_graph(tree) => (tree.clone(), None),
        Some(_) => (work_dir.to_string(), Some(WORKTREE_FALLBACK_NOTE)),
        None => (work_dir.to_string(), None),
    };
    GraphRoot {
        root,
        worktree,
        note,
    }
}

/// Copy what is not there yet. A link is left out: it leads somewhere else.
fn copy_missing(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?;
    if kind.is_symlink() {
        return Ok(());
    }
    if kind.is_dir() {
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

/// The links in a copy that was just made, taken out again.
fn drop_links(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            fs::remove_file(entry.path())?;
        } else if kind.is_dir() {
            drop_links(&entry.path())?;
        }
    }
    Ok(())
}

/// A copy that shares its blocks with what it is a copy of.
#[cfg(target_os = "macos")]
fn clones(from: &Path, to: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let volume = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    volume(from) == volume(to)
        && nix::sys::statfs::statfs(to).is_ok_and(|s| s.filesystem_type_name() == "apfs")
}

#[cfg(not(target_os = "macos"))]
fn clones(_: &Path, _: &Path) -> bool {
    false
}

fn size_of(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| size_of(&e.path()))
            .sum(),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}

/// The parts of a graph a tab starts from. `graph.json` is last: until it is
/// there, the tab has no graph and is seeded again.
const SEEDED: [&str; 3] = ["cache", "manifest.json", "graph.json"];
/// What the project's graph was built from, for graphify to keep to: code only,
/// patterns that are left out, whether `.gitignore` counts. Without it an update
/// takes in every document. It names no program.
const BUILD_CONFIG: &str = ".graphify_build.json";

/// Copies it into a tab's `graphify-out` that has none. The project's is a file
/// of the repository, so a link or anything large is left alone.
fn copy_build_config(from: &Path, to: &Path) -> io::Result<()> {
    let (source, place) = (from.join(BUILD_CONFIG), to.join(BUILD_CONFIG));
    if !fs::symlink_metadata(&source).is_ok_and(|m| m.is_file())
        || fs::symlink_metadata(&place).is_ok()
    {
        return Ok(());
    }
    match fsx::read_small(&source, 64 * 1024) {
        Some(text) => fsx::write_atomic(&place, text).map_err(io::Error::other),
        None => Ok(()),
    }
}

/// Where they are put together, inside the tab's `graphify-out`.
const SEEDING: &str = ".seeding";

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
            // Half a file would be taken for a whole one below.
            let _ = fs::remove_file(to).or_else(|_| fs::remove_dir_all(to));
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
        // One at a time, so that each one's room is measured after the last.
        let _one = self.seeding.lock().await;
        self.unlink_shared(worktree)
            .await
            .map_err(io::Error::other)?;
        if has_own_graph(worktree) {
            return Ok(true);
        }
        let (from, to) = (Path::new(&from), Path::new(&to));
        self.assert_room(work_dir, worktree, from)?;
        fs::create_dir_all(to)?;
        let staging = to.join(SEEDING);
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        let done = self.seed_through(from, to, &staging).await;
        let _ = fs::remove_dir_all(&staging);
        done.map(|()| true)
    }

    /// Copies each part beside its place and then moves it there.
    async fn seed_through(&self, from: &Path, to: &Path, staging: &Path) -> io::Result<()> {
        copy_build_config(from, to)?;
        for name in SEEDED {
            // `graph.json` may be a link in the project; a folder may not.
            let source = match fs::canonicalize(from.join(name)) {
                Ok(real) if real.is_file() || !is_link(&from.join(name)) => real,
                _ => continue,
            };
            let (copy, place) = (staging.join(name), to.join(name));
            self.clone_or_copy(&source.to_string_lossy(), &copy.to_string_lossy())
                .await?;
            if !copy.is_dir() {
                fs::rename(&copy, &place)?;
                continue;
            }
            drop_links(&copy)?;
            if place.exists() {
                copy_missing(&copy, &place)?;
            } else {
                fs::rename(&copy, &place)?;
            }
        }
        Ok(())
    }

    /// ADR-0122: no copy is made under the disk floor.
    fn assert_room(&self, work_dir: &str, worktree: &str, from: &Path) -> io::Result<()> {
        let min = disk::min_free_bytes(
            var(&self.env, "MARVIN_WORKTREE_MIN_FREE_GB"),
            disk::project_min_free_gb(Path::new(work_dir)),
        );
        let tree = Path::new(worktree);
        #[allow(clippy::cast_precision_loss)]
        let needed = if min <= 0.0 || clones(from, tree) {
            0.0
        } else {
            SEEDED.iter().map(|n| size_of(&from.join(n))).sum::<u64>() as f64
        };
        disk::assert_room(tree, needed, min, "the tab's own graph").map_err(io::Error::other)
    }

    /// Takes away a link where the tab's graph belongs, and never what it leads
    /// to. An error says why one had to stay: then nothing may be written there.
    async fn unlink_shared(&self, worktree: &str) -> Result<(), &'static str> {
        let out = Path::new(worktree).join("graphify-out");
        let links: Vec<std::path::PathBuf> = if is_link(&out) {
            vec![out]
        } else {
            let inside = fs::read_dir(&out).into_iter().flatten().flatten();
            inside.map(|e| e.path()).filter(|p| is_link(p)).collect()
        };
        for link in links {
            let path = link.to_string_lossy();
            let tracked = ["-C", worktree, "ls-files", "--", &path];
            match self.git(&tracked, 4000, 1024 * 1024).await {
                None => return Err("the graph is a link, and git did not say whose it is"),
                Some(listed) if !js::trim(&listed).is_empty() => {
                    return Err("the graph is a link that the repository tracks");
                }
                Some(_) => fs::remove_file(&link)
                    .map_err(|_| "the graph is a link that could not be removed")?,
            }
        }
        Ok(())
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
                Some(ms) => state.last_run_ms = ms,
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
        let floor = interval(
            &self.env,
            "GRAPHIFY_REFRESH_MIN_INTERVAL_MS",
            KNOWLEDGE_FLOOR_MS,
        );
        let state = self.watched(&key);
        let floor = refresh_interval_ms(state.last_run_ms, floor);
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
        let dir = work_dir.to_string();
        let fingerprint = tokio::task::spawn_blocking(move || documents_fingerprint(&dir))
            .await
            .ok();
        if !options.force && fingerprint.is_some() && fingerprint == self.watched(&key).fingerprint
        {
            return no("documents unchanged");
        }
        self.trigger(&key, None);
        lock(&self.watched)
            .entry(key.clone())
            .or_default()
            .fingerprint = fingerprint;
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
            head: None,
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
        if let Err(why) = self.unlink_shared(&worktree).await {
            return no(why);
        }
        let state = self.watched(&key);
        let had = has_own_graph(&worktree);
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
            seeded = match self.seed_worktree_graph(work_dir, &worktree).await {
                Ok(seeded) => seeded,
                Err(why) => {
                    if self.warn_once(&format!("seed:{worktree}")) {
                        eprintln!("[graphify-worktree] {worktree} gets no graph of its own: {why}");
                    }
                    return no(&why.to_string());
                }
            };
            if !seeded {
                return no("no project graph to seed from");
            }
            self.exclude_graph_out(&worktree).await;
        } else if let Err(why) = copy_build_config(
            &Path::new(work_dir).join("graphify-out"),
            &Path::new(&worktree).join("graphify-out"),
        ) {
            // The update would take in every document.
            return no(&format!(
                "the graph's build settings could not be copied: {why}"
            ));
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
