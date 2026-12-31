//! `worktrees.ts`: the registry, the creation of a tree, and what a tab does
//! with its own. The sweep is here too; merging is in `merge`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::time::Duration;

use marvin_base::projects::slugify_work_dir;
use marvin_base::{disk, fsx, js, json};
use marvin_policy::containment::{BRANCH_PREFIX, is_inside_worktree};
use marvin_policy::read_git::READ_GIT_ARGS;
use serde_json::{Map, Value, json};

use crate::git::GitFail;
use crate::git::{Opts, nul_fields, status_path};
use crate::lifecycle::flag;
use crate::merge::unlike;
use crate::paths::{self, basename, canonical, exists, join, worktrees_dir};
use crate::seen::{Purpose, Seen};
use crate::setup::is_the_projects;
use crate::{BoxFuture, Trees, clone, lock};
use marvin_base::spawn;

/// One entry of `.marvin/worktrees.json`, keys in the order they were written.
pub type Record = Map<String, Value>;

pub const SESSION_BRANCH_PREFIX: &str = "marvin/tab/";
pub const SESSION_DIR_PREFIX: &str = "tab-";
pub const ARCHIVE_REF_PREFIX: &str = "refs/marvin/archive/";
pub const PORT_BLOCK_SIZE: u64 = 10;
const PORT_FIRST: u64 = 20_000;
const PORT_END: u64 = 27_000;
/// Some 40,000 records.
const MAX_REGISTRY: u64 = 16 * 1024 * 1024;
const CREATING_PREFIX: &str = ".creating-";
const CREATION_MAX_AGE: Duration = Duration::from_secs(3_600);

/// A tree being made by this process.
#[derive(Debug, Clone)]
pub struct Creation {
    pub work_dir: String,
    pub slug: String,
    pub branch: String,
}

pub fn text<'a>(record: &'a Record, key: &str) -> &'a str {
    record.get(key).and_then(Value::as_str).unwrap_or("")
}

/// JavaScript's truthiness of an optional string field.
pub fn set(record: &Record, key: &str) -> bool {
    json::truthy(record.get(key))
}

pub fn is_session(record: &Record) -> bool {
    text(record, "kind") == "session"
}

fn is_session_of(record: &Record, session: &str) -> bool {
    is_session(record) && record.get("sessionId").and_then(Value::as_str) == Some(session)
}

fn port_of(value: Option<&Value>) -> Option<u64> {
    let n = value?.as_f64()?;
    let whole = n.fract() == 0.0 && n >= PORT_FIRST as f64 && n < PORT_END as f64;
    (whole && (n as u64 - PORT_FIRST).is_multiple_of(PORT_BLOCK_SIZE)).then_some(n as u64)
}

pub fn registry_path(work_dir: &str) -> String {
    join(&join(work_dir, ".marvin"), "worktrees.json")
}

/// The registry is there and does not hold what it should. It lists as empty,
/// so nothing may be removed, or written over it, on the strength of it.
pub(crate) fn registry_unreadable(work_dir: &str) -> bool {
    let path = registry_path(work_dir);
    if fs::metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return false;
    }
    !paths::read_small(&path, MAX_REGISTRY)
        .and_then(|raw| json::parse(&raw))
        .is_some_and(|v| v["worktrees"].is_array())
}

fn rows(work_dir: &str) -> Vec<Value> {
    let parsed =
        paths::read_small(&registry_path(work_dir), MAX_REGISTRY).and_then(|raw| json::parse(&raw));
    // Not `v["worktrees"]`, which panics on a file that holds no object.
    match parsed.and_then(|mut v| v.get_mut("worktrees").map(Value::take)) {
        Some(Value::Array(all)) => all,
        _ => Vec::new(),
    }
}

/// A row with no branch or no folder: the original throws where it derives the
/// trees or makes one, and leaves the file.
pub(crate) fn check_rows(work_dir: &str) -> Result<(), String> {
    let whole = |w: &Value| w["branch"].is_string() && w["path"].is_string();
    if rows(work_dir).iter().all(whole) {
        return Ok(());
    }
    Err(format!(
        "{} holds a record without a branch or a folder",
        registry_path(work_dir)
    ))
}

/// A registry that is missing or damaged holds nothing.
pub fn list_worktrees(work_dir: &str) -> Vec<Record> {
    let Some(raw) = paths::read_small(&registry_path(work_dir), MAX_REGISTRY) else {
        return Vec::new();
    };
    match json::parse(&raw)
        .as_mut()
        .and_then(|v| v.get_mut("worktrees"))
    {
        Some(Value::Array(all)) => std::mem::take(all)
            .into_iter()
            .filter_map(|w| match w {
                Value::Object(w) => Some(w),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The rows a change starts from, with the registry held. A registry that
/// cannot be read is an error: written over, its trees would be forgotten.
fn rows_to_change(work_dir: &str) -> Result<Vec<Value>, String> {
    let path = registry_path(work_dir);
    let held = fsx::read_to_change(path.as_ref(), |v| v["worktrees"].is_array())?;
    Ok(held
        .and_then(|mut v| v["worktrees"].as_array_mut().map(std::mem::take))
        .unwrap_or_default())
}

pub(crate) fn records_to_change(work_dir: &str) -> Result<Vec<Record>, String> {
    let rows = rows_to_change(work_dir)?.into_iter();
    Ok(rows
        .filter_map(|w| match w {
            Value::Object(w) => Some(w),
            _ => None,
        })
        .collect())
}

pub fn registry_text(records: &[Record]) -> String {
    text_of(records.iter().cloned().map(Value::Object).collect())
}

fn text_of(all: Vec<Value>) -> String {
    format!("{}\n", json::stringify_pretty(&json!({"worktrees": all})))
}

pub(crate) fn save_worktrees(work_dir: &str, records: &[Record]) -> Result<(), String> {
    fs::create_dir_all(join(work_dir, ".marvin")).map_err(|e| e.to_string())?;
    let path = registry_path(work_dir);
    let held = rows_to_change(work_dir)?;
    if held.iter().any(Value::is_null) {
        return Err(format!("{path} holds a null record"));
    }
    // A row that is not a record stays in the file.
    let mut all: Vec<Value> = held.into_iter().filter(|w| !w.is_object()).collect();
    all.extend(records.iter().cloned().map(Value::Object));
    fsx::write_atomic(path.as_ref(), text_of(all))
}

fn stringify(record: &Record) -> String {
    json::stringify(&Value::Object(record.clone()))
}

/// Two records name the same branch or the same folder.
fn same_tree(record: &Record, path: &str, branch: &str) -> bool {
    record.get("branch").and_then(Value::as_str) == Some(branch)
        || canonical(text(record, "path")) == canonical(path)
}

pub fn worktree_slug(task: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in task.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out.truncate(40);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "task".into()
    } else {
        out.into()
    }
}

pub fn symlink_exclude_pattern(rel: &str) -> String {
    format!("/{}", rel.trim_matches('/'))
}

pub(crate) struct Spec<'a> {
    name: String,
    dir_prefix: &'a str,
    branch_prefix: &'a str,
    min_free_bytes: Option<f64>,
    sparse_exclude: &'a [String],
    /// The record whose branch gets its checkout back, instead of a new branch.
    again: Option<&'a Record>,
}

/// Runs on the new tree before it is recorded; an error takes the tree back.
pub type Prepare<'a> = Box<dyn FnMut(String) -> BoxFuture<'a, Result<(), String>> + Send + 'a>;

#[derive(Default)]
pub struct SessionInput<'a> {
    pub session_id: &'a str,
    pub title: Option<&'a str>,
    pub replace: bool,
    /// The tab's tree as its own record has it: its branch is checked out again
    /// where it was, and no new one is made.
    pub again: Option<&'a Value>,
    pub min_free_bytes: Option<f64>,
    pub sparse_exclude: Vec<String>,
    pub prepare: Option<Prepare<'a>>,
}

struct Made {
    slug: String,
    path: String,
    branch: String,
    base: String,
    base_ref: String,
}

impl Made {
    fn record(&self) -> Record {
        let mut r = Record::new();
        r.insert("slug".into(), self.slug.clone().into());
        r.insert("path".into(), self.path.clone().into());
        r.insert("branch".into(), self.branch.clone().into());
        r.insert("base".into(), self.base.clone().into());
        if !self.base_ref.is_empty() {
            r.insert("baseRef".into(), self.base_ref.clone().into());
        }
        r
    }
}

#[derive(Debug, Clone, Default)]
pub struct OwnChanges {
    pub files: Vec<String>,
    pub branch: String,
}

/// A checkout that is still there, and why.
#[derive(Debug)]
pub(crate) struct Kept {
    pub path: String,
    pub why: String,
}

impl Kept {
    fn not_removed(&self, slug: &str) -> String {
        format!(
            "{slug} was not removed: its checkout is still at {}. {}",
            self.path, self.why
        )
    }

    pub(crate) fn row(&self) -> String {
        format!(
            "kept — its checkout is still at {}. {}",
            self.path, self.why
        )
    }
}

/// Never empty: git's first line, the signal that stopped it, or its exit code.
pub(crate) fn git_reason(failed: &GitFail) -> String {
    // The original's time limit ends git with SIGTERM.
    if let Some(signal) = failed.signal.or(failed.timed_out.then_some(15)) {
        return format!("git was stopped by signal {}", spawn::signal_name(signal));
    }
    let Some(line) = failed.stderr.lines().map(str::trim).find(|l| !l.is_empty()) else {
        let code = failed
            .code
            .map_or_else(|| "unknown".to_string(), |c| c.to_string());
        return format!("git gave no reason (exit code {code})");
    };
    let line = ["fatal: ", "error: "]
        .iter()
        .find_map(|p| line.strip_prefix(p))
        .unwrap_or(line);
    match line.char_indices().nth(200) {
        Some((end, _)) => format!("git says: {}…", &line[..end]),
        None => format!("git says: {line}"),
    }
}

#[derive(Debug, Clone)]
pub struct Removed {
    pub removed: Option<Record>,
    pub refused: Option<String>,
}

impl Trees {
    /// Holds the project's registry for one read-modify-write. No await, and
    /// no second call of this, inside.
    pub(crate) fn with_registry<R>(&self, work_dir: &str, f: impl FnOnce() -> R) -> R {
        let held = self.inner.registries.get(&canonical(work_dir));
        let _held = lock(&held);
        f()
    }

    /// Reads, changes and, when `f` says so, writes the registry.
    pub(crate) fn edit<R>(
        &self,
        work_dir: &str,
        f: impl FnOnce(&mut Vec<Record>) -> (R, bool),
    ) -> Result<R, String> {
        self.with_registry(work_dir, || {
            let mut all = records_to_change(work_dir)?;
            let (out, changed) = f(&mut all);
            if changed {
                save_worktrees(work_dir, &all)?;
            }
            Ok(out)
        })
    }

    pub async fn exclude_from_status(&self, work_dir: &str, patterns: &[String]) {
        let Ok(git_dir) = self
            .git()
            .run(work_dir, &["rev-parse", "--git-common-dir"])
            .await
        else {
            return;
        };
        let git_dir = if git_dir.starts_with('/') {
            git_dir
        } else {
            join(work_dir, &git_dir)
        };
        let exclude = join(&join(&git_dir, "info"), "exclude");
        // Two tabs add their lines to one file.
        let held = self.inner.registries.get(&format!("exclude:{exclude}"));
        let _held = lock(&held);
        let existing = match fs::read(&exclude) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) if !exists(&exclude) => String::new(),
            Err(_) => return,
        };
        let have: HashSet<&str> = existing.split('\n').collect();
        let missing: Vec<&str> = patterns
            .iter()
            .map(String::as_str)
            .filter(|p| !have.contains(p))
            .collect();
        if missing.is_empty() {
            return;
        }
        let glue = if existing.is_empty() || existing.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let add = format!("{glue}{}\n", missing.join("\n"));
        let _ = fs::create_dir_all(paths::dirname(&exclude));
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&exclude)
        {
            use std::io::Write;
            let _ = file.write_all(add.as_bytes());
        }
    }

    async fn exclude_worktrees_dir(&self, work_dir: &str) {
        self.exclude_from_status(work_dir, &[".marvin/worktrees/".into()])
            .await;
    }

    /// `MARVIN_GIT_PROBE_TIMEOUT_MS`, else `usual`.
    pub(crate) fn probe_timeout(&self, usual: Duration) -> Duration {
        let ms = self
            .git()
            .var("MARVIN_GIT_PROBE_TIMEOUT_MS")
            .map(js::number);
        match ms {
            Some(ms) if ms >= 1.0 && ms.is_finite() => Duration::from_millis(ms as u64),
            _ => usual,
        }
    }

    /// `MARVIN_WORKTREE_MIN_FREE_GB`, then the project's number, then 10 GB.
    pub fn min_free_bytes(&self, project_gb: Option<f64>) -> f64 {
        disk::min_free_bytes(self.git().var("MARVIN_WORKTREE_MIN_FREE_GB"), project_gb)
    }

    async fn assert_sparse_capable_git(&self, work_dir: &str) -> Result<(), String> {
        let version = self
            .git()
            .run(work_dir, &["--version"])
            .await
            .map_err(|e| e.message)?;
        let found = regex::Regex::new(r"git version ([0-9]+)\.([0-9]+)")
            .ok()
            .and_then(|r| r.captures(&version));
        let number = |i: usize| {
            found
                .as_ref()
                .and_then(|c| c.get(i))
                .and_then(|m| m.as_str().parse::<u64>().ok())
                .unwrap_or(0)
        };
        let (major, minor) = (number(1), number(2));
        if major < 2 || (major == 2 && minor < 36) {
            let what = found
                .as_ref()
                .and_then(|c| c.get(0))
                .map_or("unknown", |m| m.as_str());
            return Err(format!(
                "\"sparseExclude\" needs git 2.36 or newer (this is {what})"
            ));
        }
        Ok(())
    }

    /// Removes one of the project's own checkouts; any folder that is not
    /// directly inside its worktrees folder is left alone. `Ok` only when the
    /// folder is gone.
    pub(crate) async fn remove_checkout(
        &self,
        work_dir: &str,
        path: &str,
        force: &[&str],
    ) -> Result<(), Kept> {
        let kept = |at: &str, why: String| Kept {
            path: at.to_string(),
            why,
        };
        if !paths::owned_checkout(work_dir, path) {
            return match paths::exists(path) {
                true => Err(kept(path, "It is outside .marvin/worktrees.".into())),
                false => Ok(()),
            };
        }
        // A prune while the folder is aside would take git's entry for it.
        let _entry = self.inner.entries.lock().await;
        let aside = paths::set_aside(path);
        let mut args = vec!["worktree", "remove"];
        args.extend_from_slice(force);
        args.push(path);
        if let Err(failed) = self.git().run(work_dir, &args).await {
            // A name the sweep never deletes, when its own cannot be had back.
            let at = match aside {
                Some(aside) if fs::rename(&aside, path).is_err() => paths::keep(&aside, path),
                _ => path.to_string(),
            };
            return match paths::exists(&at) {
                true => Err(kept(&at, git_reason(&failed))),
                false => Ok(()),
            };
        }
        if let Some(aside) = aside {
            paths::delete_in_background(aside);
        }
        paths::discard_directory(path);
        match paths::exists(path) {
            true => Err(kept(path, "The folder could not be deleted.".into())),
            false => Ok(()),
        }
    }

    pub(crate) async fn prune(&self, work_dir: &str) {
        let _entry = self.inner.entries.lock().await;
        self.git().ok(work_dir, &["worktree", "prune"]).await;
    }

    async fn rollback_add(
        &self,
        work_dir: &str,
        path: &str,
        branch: &str,
        path_existed: bool,
        branch_existed: bool,
    ) {
        // A stop ends what makes a tree, not what takes it back.
        crate::stop::cleaning(async {
            if !path_existed {
                // What is left of a half-made tree is deleted below.
                let _ = self
                    .remove_checkout(work_dir, path, &["--force", "--force"])
                    .await;
                if paths::owned_checkout(work_dir, path) {
                    paths::discard_directory(path);
                }
            }
            self.prune(work_dir).await;
            if !branch_existed {
                self.git().ok(work_dir, &["branch", "-D", branch]).await;
            }
        })
        .await;
    }

    fn creation_key(work_dir: &str, dir_name: &str) -> String {
        join(&canonical(&worktrees_dir(work_dir)), dir_name)
    }

    pub(crate) fn creations_of(&self, work_dir: &str) -> Vec<Creation> {
        let root = canonical(work_dir);
        lock(&self.inner.creations)
            .values()
            .filter(|c| c.work_dir == root)
            .cloned()
            .collect()
    }

    pub(crate) fn begin_creating(
        &self,
        work_dir: &str,
        path: &str,
        slug: &str,
        branch: &str,
    ) -> String {
        let key = Self::creation_key(work_dir, basename(path));
        let creation = Creation {
            work_dir: canonical(work_dir),
            slug: slug.into(),
            branch: branch.into(),
        };
        lock(&self.inner.creations).insert(key.clone(), creation);
        key
    }

    pub(crate) fn end_creating(&self, key: &str) {
        lock(&self.inner.creations).remove(key);
    }

    pub(crate) async fn unique_slug(
        &self,
        work_dir: &str,
        base: &str,
        existing: &[Record],
        prefix: &str,
    ) -> String {
        for n in 1..1000 {
            let slug = if n == 1 {
                base.to_string()
            } else {
                format!("{base}-{n}")
            };
            let branch = format!("{prefix}{slug}");
            let taken = existing
                .iter()
                .any(|w| text(w, "slug") == slug || text(w, "branch") == branch)
                || self
                    .creations_of(work_dir)
                    .iter()
                    .any(|c| c.slug == slug || c.branch == branch)
                || self
                    .git()
                    .ok(work_dir, &["rev-parse", "--verify", "--quiet", &branch])
                    .await;
            if !taken {
                return slug;
            }
        }
        format!("{base}-{}", js::now_ms())
    }

    /// All or nothing: a marker while it is made, and every failure takes back
    /// what this call made and nothing else.
    async fn add_atomically(
        &self,
        work_dir: &str,
        spec: Spec<'_>,
        prepare: Option<&mut Prepare<'_>>,
        finish: impl FnOnce(&Made) -> Result<Record, String>,
    ) -> Result<Record, String> {
        let dir = worktrees_dir(work_dir);
        let (slug, path, branch) = if let Some(record) = spec.again {
            let own = |key| text(record, key).to_string();
            (own("slug"), own("path"), own("branch"))
        } else {
            let listed = list_worktrees(work_dir);
            let slug = self
                .unique_slug(work_dir, &spec.name, &listed, spec.branch_prefix)
                .await;
            let path = join(&dir, &format!("{}{slug}", spec.dir_prefix));
            let branch = format!("{}{slug}", spec.branch_prefix);
            (slug, path, branch)
        };
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let min = spec
            .min_free_bytes
            .unwrap_or_else(|| self.min_free_bytes(None));
        disk::assert_room(dir.as_ref(), 0.0, min, "a worktree")?;
        if !spec.sparse_exclude.is_empty() {
            self.assert_sparse_capable_git(work_dir).await?;
        }
        let path_existed = exists(&path);
        let branch_ref = format!("refs/heads/{branch}");
        // Only "not there" (exit 1) lets a failed creation delete the branch.
        let branch_existed = self
            .git()
            .run(work_dir, &["show-ref", "--verify", "--quiet", &branch_ref])
            .await
            .map_or_else(|e| e.code != Some(1), |_| true);
        let marker = join(&dir, &format!("{CREATING_PREFIX}{}.json", basename(&path)));
        let key = self.begin_creating(work_dir, &path, &slug, &branch);
        let made = self
            .add_marked(work_dir, &spec, &marker, &slug, &path, &branch, prepare)
            .await
            .and_then(|made| finish(&made));
        // Only now: until the record is written the marker is all that says
        // the tree is unfinished. The original removes it first, and a process
        // that dies in between leaves a tree nobody takes back.
        if made.is_ok() {
            self.world().step("after-record");
            let _ = fs::remove_file(&marker);
        } else {
            self.world().step("rollback");
            self.rollback_add(work_dir, &path, &branch, path_existed, branch_existed)
                .await;
            let _ = fs::remove_file(&marker);
        }
        self.end_creating(&key);
        made
    }

    #[allow(clippy::too_many_arguments)]
    async fn add_marked(
        &self,
        work_dir: &str,
        spec: &Spec<'_>,
        marker: &str,
        slug: &str,
        path: &str,
        branch: &str,
        prepare: Option<&mut Prepare<'_>>,
    ) -> Result<Made, String> {
        let world = self.world();
        self.exclude_worktrees_dir(work_dir).await;
        world.step("before-marker");
        let again = spec.again.is_some();
        let mark = json!({"pid": std::process::id(), "again": again});
        fs::write(marker, mark.to_string()).map_err(|e| e.to_string())?;
        world.step("after-marker");
        let own_ref = format!("refs/heads/{branch}");
        let from = if again { own_ref.as_str() } else { "HEAD" };
        let base = self
            .git()
            .run(work_dir, &["rev-parse", from])
            .await
            .map_err(|e| e.message)?;
        let base_ref = self
            .git()
            .or(work_dir, &["symbolic-ref", "--short", "-q", "HEAD"], "")
            .await;
        let sparse = spec.sparse_exclude;
        let add = async |flags: &[&str]| -> Result<(), String> {
            let mut args = vec!["worktree", "add", "-q"];
            args.extend_from_slice(flags);
            if again {
                args.extend_from_slice(&["--", path, branch]);
            } else {
                args.extend_from_slice(&["-b", branch, path, &base]);
            }
            self.git()
                .run(work_dir, &args)
                .await
                .map(drop)
                .map_err(|e| e.message)
        };
        let plan = if again {
            // Git still lists the folder that is gone, and would refuse the path.
            self.prune(work_dir).await;
            Err("the tab's own branch".into())
        } else {
            clone::plan(self, work_dir, &worktrees_dir(work_dir), &base, sparse).await
        };
        let mut skipped = match &plan {
            Err(why) => Some(why.clone()),
            Ok(_) => None,
        };
        if let Ok(plan) = &plan {
            add(&["--no-checkout"]).await?;
            world.step("after-add");
            if let Err(err) = clone::populate(self, plan, path).await {
                if clone::is_disk_full(&err) {
                    return Err(err);
                }
                skipped = Some(format!("clone failed: {}", js::slice_to(&err, 300)));
                self.rollback_add(work_dir, path, branch, false, false)
                    .await;
            }
            if skipped.is_none() {
                world.step("after-populate");
                clone::run_post_checkout_hook(self, path, &base).await?;
            }
        }
        if skipped.is_some() {
            let flags: &[&str] = if sparse.is_empty() {
                &[]
            } else {
                &["--no-checkout"]
            };
            add(flags).await?;
            world.step("after-add");
            if !sparse.is_empty() {
                let excluded: Vec<String> = sparse.iter().map(|p| format!("!/{p}/")).collect();
                let mut args = vec!["sparse-checkout", "set", "--no-cone", "--", "/*"];
                args.extend(excluded.iter().map(String::as_str));
                self.git().run(path, &args).await.map_err(|e| e.message)?;
                world.step("after-sparse");
                self.git()
                    .run(path, &["checkout", "-q", branch])
                    .await
                    .map_err(|e| e.message)?;
            }
        }
        world.step("after-checkout");
        let mut telemetry = json!({"kind": "worktree.checkout", "branch": branch,
            "method": if skipped.is_none() { "clone" } else { "git" }});
        if let Some(reason) = skipped.filter(|r| !r.is_empty()) {
            telemetry["reason"] = reason.into();
        }
        world.telemetry(telemetry);
        if let Some(prepare) = prepare {
            prepare(path.to_string()).await?;
        }
        world.step("after-prepare");
        world.step("before-record");
        Ok(Made {
            slug: slug.into(),
            path: path.into(),
            branch: branch.into(),
            base,
            base_ref,
        })
    }

    /// An implementer's tree.
    pub async fn create_worktree(&self, work_dir: &str, task: &str) -> Result<Record, String> {
        self.create_worktree_for(work_dir, task, "").await
    }

    /// An implementer's tree, and the tab that asked for it: only that tab
    /// merges it without the user (ADR-0081).
    pub async fn create_worktree_for(
        &self,
        work_dir: &str,
        task: &str,
        session: &str,
    ) -> Result<Record, String> {
        let _held = self
            .inner
            .locks
            .hold(&format!("worktree:{}", canonical(work_dir)))
            .await;
        check_rows(work_dir)?;
        let spec = Spec {
            name: worktree_slug(task),
            dir_prefix: "",
            branch_prefix: BRANCH_PREFIX,
            min_free_bytes: None,
            sparse_exclude: &[],
            again: None,
        };
        self.add_atomically(work_dir, spec, None, |made| {
            let mut record = made.record();
            record.insert("createdAt".into(), js::now_iso().into());
            record.insert("task".into(), task.into());
            record.insert("state".into(), "running".into());
            if !session.is_empty() {
                record.insert("madeBy".into(), session.into());
            }
            self.edit(work_dir, |all| {
                all.retain(|w| !same_tree(w, &made.path, &made.branch));
                all.push(record.clone());
                ((), true)
            })?;
            Ok(record)
        })
        .await
    }

    fn free_port_base(&self, work_dir: &str, records: &[Record]) -> Option<u64> {
        let here = canonical(work_dir);
        let mut taken: HashSet<u64> = records
            .iter()
            .filter_map(|w| port_of(w.get("portBase")))
            .collect();
        for project in marvin_files::projects::list_projects(self.data()).unwrap_or_default() {
            let dir = project.get("workDir").and_then(Value::as_str).unwrap_or("");
            if !dir.is_empty() && canonical(dir) != here {
                taken.extend(
                    list_worktrees(dir)
                        .iter()
                        .filter_map(|w| port_of(w.get("portBase"))),
                );
            }
        }
        (PORT_FIRST..PORT_END)
            .step_by(PORT_BLOCK_SIZE as usize)
            .find(|base| !taken.contains(base))
    }

    /// The tab's port block, given to an older or damaged record on first use.
    pub fn ensure_port_block(&self, work_dir: &str, tree_path: &str) -> Option<u64> {
        let _ports = lock(&self.inner.ports);
        let target = canonical(tree_path);
        self.with_registry(work_dir, || {
            let mut all = records_to_change(work_dir).ok()?;
            let idx = all
                .iter()
                .position(|w| is_session(w) && canonical(text(w, "path")) == target)?;
            if let Some(base) = port_of(all[idx].get("portBase")) {
                return Some(base);
            }
            let base = self.free_port_base(work_dir, &all)?;
            all[idx].insert("portBase".into(), base.into());
            // Unsaved, another tab could be given the same one.
            save_worktrees(work_dir, &all).ok()?;
            Some(base)
        })
    }

    /// The tab's own tree, made now or found.
    pub async fn create_session_worktree(
        &self,
        work_dir: &str,
        mut input: SessionInput<'_>,
    ) -> Result<Record, String> {
        let _held = self
            .inner
            .locks
            .hold(&format!("worktree:{}", canonical(work_dir)))
            .await;
        if let Some(tree) = input.again {
            return self.check_out_again(work_dir, tree, input).await;
        }
        let already = self.find_session_worktree(work_dir, input.session_id);
        if let Some(already) = already
            && !input.replace
        {
            // Preparing a folder that is gone would make one that is no
            // checkout, where git acts on the main one.
            let path = text(&already, "path");
            if !paths::exists(&paths::join(path, ".git")) {
                return Err(format!("this tab's worktree is missing: {path}"));
            }
            if let Some(prepare) = input.prepare.as_mut() {
                prepare(text(&already, "path").to_string()).await?;
            }
            return Ok(already);
        }
        check_rows(work_dir)?;
        let session = input.session_id;
        let title = input.title.map(js::trim).filter(|t| !t.is_empty());
        let short = js::slice_to(session, 8);
        let spec = Spec {
            name: worktree_slug(title.unwrap_or(&short)),
            dir_prefix: SESSION_DIR_PREFIX,
            branch_prefix: SESSION_BRANCH_PREFIX,
            min_free_bytes: input.min_free_bytes,
            sparse_exclude: &input.sparse_exclude,
            again: None,
        };
        self.add_atomically(work_dir, spec, input.prepare.as_mut(), |made| {
            let _ports = lock(&self.inner.ports);
            self.with_registry(work_dir, || {
                let mut carried = None;
                let mut others = records_to_change(work_dir)?;
                others.retain(|w| !same_tree(w, &made.path, &made.branch));
                for w in &mut others {
                    if !is_session_of(w, session) {
                        continue;
                    }
                    w.shift_remove("sessionId");
                    if let Some(base) = w
                        .shift_remove("portBase")
                        .as_ref()
                        .and_then(|v| port_of(Some(v)))
                    {
                        carried = Some(base);
                    }
                    if w.get("finishedAt").is_none_or(Value::is_null) {
                        w.insert("finishedAt".into(), js::now_iso().into());
                    }
                }
                let mut record = made.record();
                if let Some(base) = carried.or_else(|| self.free_port_base(work_dir, &others)) {
                    record.insert("portBase".into(), base.into());
                }
                record.insert("createdAt".into(), js::now_iso().into());
                record.insert(
                    "task".into(),
                    title
                        .map_or_else(|| format!("chat tab {short}"), str::to_string)
                        .into(),
                );
                record.insert("kind".into(), "session".into());
                record.insert("sessionId".into(), session.into());
                record.insert("state".into(), "session".into());
                others.push(record.clone());
                save_worktrees(work_dir, &others)?;
                Ok(record)
            })
        })
        .await
    }

    /// The checkout of a closed tab, made again on the tab's own branch. The
    /// record stays closed: the caller opens it.
    async fn check_out_again(
        &self,
        work_dir: &str,
        tree: &Value,
        mut input: SessionInput<'_>,
    ) -> Result<Record, String> {
        check_rows(work_dir)?;
        let session = input.session_id;
        let record = self
            .find_session_worktree(work_dir, session)
            .unwrap_or_else(|| {
                let mut own = Record::new();
                for key in ["slug", "path", "branch", "base", "baseRef"] {
                    if let Some(v) = tree.get(key) {
                        own.insert(key.into(), v.clone());
                    }
                }
                let now: Value = js::now_iso().into();
                own.insert("createdAt".into(), now.clone());
                own.insert("task".into(), "(recovered from the session's meta)".into());
                own.insert("kind".into(), "session".into());
                own.insert("sessionId".into(), session.into());
                own.insert("finishedAt".into(), now);
                own
            });
        let path = text(&record, "path");
        if !paths::owned_checkout(work_dir, path) {
            return Err(format!("{path} is not in this project's worktrees folder"));
        }
        let spec = Spec {
            name: String::new(),
            dir_prefix: SESSION_DIR_PREFIX,
            branch_prefix: SESSION_BRANCH_PREFIX,
            min_free_bytes: input.min_free_bytes,
            sparse_exclude: &input.sparse_exclude,
            again: Some(&record),
        };
        self.add_atomically(work_dir, spec, input.prepare.as_mut(), |_| {
            self.edit(work_dir, |all| {
                if let Some(now) = all.iter().find(|w| is_session_of(w, session)) {
                    return (now.clone(), false);
                }
                all.push(record.clone());
                (record.clone(), true)
            })
        })
        .await
        .map_err(|why| {
            let branch = text(&record, "branch");
            format!("the tab's branch {branch} could not be checked out again: {why}")
        })
    }

    /// Whether the project has this branch. An error when git cannot say.
    pub async fn has_branch(&self, work_dir: &str, branch: &str) -> Result<bool, String> {
        let name = format!("refs/heads/{branch}");
        let found = self
            .git()
            .run(work_dir, &["show-ref", "--verify", "--quiet", &name])
            .await;
        match found {
            Ok(_) => Ok(true),
            Err(e) if e.code == Some(1) => Ok(false),
            Err(e) => Err(e.message),
        }
    }

    /// Takes back a tree made for a tab that then failed to open.
    pub async fn discard_fresh_session_worktree(&self, work_dir: &str, record: &Record) {
        let (path, branch) = (text(record, "path"), text(record, "branch"));
        self.rollback_add(work_dir, path, branch, false, false)
            .await;
        let slug = text(record, "slug");
        // The registry reconciles a record whose ref is gone.
        let _ = self.edit(work_dir, |all| {
            all.retain(|w| text(w, "slug") != slug);
            ((), true)
        });
    }

    /// Takes back a tab's tree that nobody used. What could be somebody's work,
    /// and a git that cannot say, keep all of it: the error says why.
    pub async fn take_back_unused(&self, work_dir: &str, record: &Record) -> Result<(), String> {
        let _held = self
            .inner
            .locks
            .hold(&format!("worktree:{}", canonical(work_dir)))
            .await;
        self.put_back_looked_at(work_dir).await;
        let (path, branch) = (text(record, "path"), text(record, "branch"));
        if exists(path) {
            if !paths::owned_checkout(work_dir, path) {
                return Err(paths::outside_refusal(path));
            }
            let made = AsMade::New(record);
            self.untouched(work_dir, path, path, made).await?;
            self.remove_untouched(work_dir, path, made).await?;
            // What a commit put on it in between is kept under an archive ref.
            if !self.delete_branch_preserving(work_dir, branch).await.0 {
                eprintln!("[marvin] the branch {branch} of a tab that was taken back stays");
            }
        } else if self.has_branch(work_dir, branch).await? {
            return Err("its folder is gone and its branch is not".into());
        }
        let slug = text(record, "slug");
        // The registry reconciles a record whose ref is gone.
        let _ = self.edit(work_dir, |all| {
            all.retain(|w| text(w, "slug") != slug);
            ((), true)
        });
        Ok(())
    }

    /// Looked at once more under another name, where nobody writes to it any
    /// more: git's own check does not see what is ignored.
    async fn remove_untouched(
        &self,
        work_dir: &str,
        path: &str,
        made: AsMade<'_>,
    ) -> Result<(), String> {
        // A prune while the folder is aside would take git's entry for it.
        let _entry = self.inner.entries.lock().await;
        let aside = paths::set_aside_to_look(path).ok_or("its folder could not be renamed")?;
        let gone = match self.untouched(work_dir, path, &aside, made).await {
            Ok(()) => {
                self.unlock_cut_off(work_dir, path, &aside).await;
                let remove = ["worktree", "remove", path];
                let done = self.git().run(work_dir, &remove).await;
                done.map(drop).map_err(|e| git_reason(&e))
            }
            Err(why) => Err(why),
        };
        match gone {
            Ok(()) => {
                paths::discard_looked_at(&aside, path);
                Ok(())
            }
            Err(why) if fs::rename(&aside, path).is_ok() => Err(why),
            Err(why) => Err(format!(
                "{why}; its folder is now {}",
                paths::keep(&aside, path)
            )),
        }
    }

    /// Git locks a tree while it makes it. Where it was killed the lock stays.
    async fn unlock_cut_off(&self, work_dir: &str, path: &str, tree: &str) {
        let args = ["rev-parse", "--absolute-git-dir"];
        let Ok(own) = self.git().run(tree, &args).await else {
            return;
        };
        let why = paths::read_small(&join(&own, "locked"), 4096);
        if why.is_some_and(|w| js::trim(&w) == "initializing") {
            self.git().ok(work_dir, &["worktree", "unlock", path]).await;
        }
    }

    /// Puts back the folders whose last look a crash cut off.
    async fn put_back_looked_at(&self, work_dir: &str) {
        let _no_look = self.inner.entries.lock().await;
        paths::put_back(&worktrees_dir(work_dir));
    }

    /// The checkout of `path`, now in `tree`, is as it was made, with nothing
    /// in it but the project's own files.
    async fn untouched(
        &self,
        work_dir: &str,
        path: &str,
        tree: &str,
        made: AsMade<'_>,
    ) -> Result<(), String> {
        let git = self.git();
        let on = ["rev-parse", "--symbolic-full-name", "HEAD"];
        let on = git.run(tree, &on).await.map_err(unsaid)?;
        match made {
            AsMade::New(record) => {
                let own = format!("refs/heads/{}", text(record, "branch"));
                let base = text(record, "base");
                let tip = ["rev-parse", "--verify", &own];
                let tip = git.run(tree, &tip).await.map_err(unsaid)?;
                if on != own || tip != base || base.is_empty() {
                    return Err("its branch is not where it was cut".into());
                }
            }
            AsMade::Again => {
                // The registry says which tab is open before its turn runs.
                let open = |w: &Record| {
                    is_session(w)
                        && !set(w, "finishedAt")
                        && basename(text(w, "path")) == basename(path)
                };
                if list_worktrees(work_dir).iter().any(open) {
                    return Err("an open tab uses it".into());
                }
                // Without `.git` the answer above is the project's.
                if !exists(&join(tree, ".git")) || !on.starts_with("refs/heads/") {
                    return Err("it is on no branch".into());
                }
            }
        }
        self.only_the_projects(work_dir, tree, made).await
    }

    async fn only_the_projects(
        &self,
        work_dir: &str,
        tree: &str,
        made: AsMade<'_>,
    ) -> Result<(), String> {
        let git = self.git();
        let own = ["rev-parse", "--absolute-git-dir"];
        let own = git.run(tree, &own).await.map_err(unsaid)?;
        let submodule = || Err("a submodule is set up in it".to_string());
        // Its commits stay here also when its folder was emptied.
        if holds_something(&join(&own, "modules")) {
            return submodule();
        }
        // Git writes the index last. Without one it was killed before all
        // files were there, so what is missing was not deleted by anybody. An
        // index made aside then says what is there and differs.
        let half = matches!(made, AsMade::Again) && !exists(&join(&own, "index"));
        let index = join(&own, "marvin-look-index");
        let env: &[(&str, &str)] = &[
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_INDEX_FILE", index.as_str()),
        ];
        let env = if half { env } else { &env[..1] };
        let ask = async |args: &[&str]| {
            let opts = Opts {
                env,
                ..Opts::default()
            };
            let all = [&READ_GIT_ARGS[..], args].concat();
            let out = git.raw(tree, &all, opts).await.map_err(unsaid)?;
            Ok::<_, String>(nul_fields(&out.stdout))
        };
        let found = async {
            if half {
                ask(&["read-tree", "HEAD"]).await?;
            }
            let files = ask(&["ls-files", "--stage", "-z"]).await?;
            let status = [
                "status",
                "--porcelain",
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--ignored=traditional",
                "--ignore-submodules=none",
            ];
            Ok::<_, String>((files, ask(&status).await?))
        }
        .await;
        if half {
            let _ = fs::remove_file(&index);
        }
        let (files, status) = found?;
        for file in files.iter().filter(|f| f.starts_with("160000 ")) {
            let at = file.split_once('\t').map_or("", |(_, at)| at);
            if holds_something(&join(tree, at)) {
                return submodule();
            }
        }
        for entry in status {
            let file = status_path(&entry);
            let added = entry.starts_with("?? ") || entry.starts_with("!! ");
            let missing = half && entry.starts_with(" D ");
            if !missing && !(added && is_the_projects(work_dir, tree, file)) {
                return Err(format!("{file} is in it"));
            }
        }
        Ok(())
    }

    pub(crate) async fn not_other_marvin_refs(&self, cwd: &str, own_ref: &str) -> Vec<String> {
        let heads = format!("refs/heads/{BRANCH_PREFIX}");
        self.git()
            .or(
                cwd,
                &[
                    "for-each-ref",
                    "--format=%(refname)",
                    &heads,
                    ARCHIVE_REF_PREFIX,
                ],
                "",
            )
            .await
            .split('\n')
            .map(js::trim)
            .filter(|r| !r.is_empty() && *r != own_ref)
            .map(|r| format!("^{r}"))
            .collect()
    }

    async fn base_tip(&self, cwd: &str, base_ref: &str) -> Vec<String> {
        let name = format!("refs/heads/{base_ref}");
        if !base_ref.is_empty()
            && self
                .git()
                .ok(cwd, &["rev-parse", "--verify", "--quiet", &name])
                .await
        {
            vec![format!("^{name}")]
        } else {
            Vec::new()
        }
    }

    /// Names a tab's branch after its own first commit, once (ADR-0111).
    pub async fn name_session_branch(
        &self,
        work_dir: &str,
        session: &str,
    ) -> Option<(String, String)> {
        let _held = self
            .inner
            .locks
            .hold(&format!("worktree:{}", canonical(work_dir)))
            .await;
        let all = list_worktrees(work_dir);
        let idx = all.iter().position(|w| is_session_of(w, session))?;
        let record = &all[idx];
        if set(record, "named") {
            return None;
        }
        let (branch, base) = (text(record, "branch"), format!("^{}", text(record, "base")));
        let tip = self.base_tip(work_dir, text(record, "baseRef")).await;
        let others = self
            .not_other_marvin_refs(work_dir, &format!("refs/heads/{branch}"))
            .await;
        let mut args = vec![
            "log",
            "--reverse",
            "--first-parent",
            "--no-merges",
            "--format=%s",
            branch,
            &base,
        ];
        args.extend(tip.iter().chain(&others).map(String::as_str));
        let log = self.git().or(work_dir, &args, "").await;
        let subject = log.split('\n').map(js::trim).find(|s| !s.is_empty())?;
        let mark = |to: &str| {
            let _ = self.edit(work_dir, |all| {
                match all.iter_mut().find(|w| is_session_of(w, session)) {
                    Some(w) => {
                        w.insert("branch".into(), to.into());
                        w.insert("named".into(), true.into());
                        ((), true)
                    }
                    None => ((), false),
                }
            });
        };
        let wanted = worktree_slug(subject);
        if wanted == text(record, "slug") || format!("{SESSION_BRANCH_PREFIX}{wanted}") == branch {
            mark(branch);
            return None;
        }
        let mut rest = all.clone();
        rest.remove(idx);
        let slug = self
            .unique_slug(work_dir, &wanted, &rest, SESSION_BRANCH_PREFIX)
            .await;
        let to = format!("{SESSION_BRANCH_PREFIX}{slug}");
        if !self
            .git()
            .ok(work_dir, &["branch", "-m", branch, &to])
            .await
        {
            mark(branch);
            return None;
        }
        mark(&to);
        Some((branch.to_string(), to))
    }

    /// The tab's own commits and uncommitted files (ADR-0121).
    pub async fn session_own_changes(&self, path: &str, base: &str, base_ref: &str) -> OwnChanges {
        let tip = self.base_tip(path, base_ref).await;
        let own = self
            .git()
            .or(path, &["symbolic-ref", "-q", "HEAD"], "")
            .await;
        let others = self.not_other_marvin_refs(path, &own).await;
        let base = format!("^{base}");
        let mut args = vec![
            "log",
            "--first-parent",
            "--no-merges",
            "--name-only",
            "--no-renames",
            "-z",
            "--format=",
            "HEAD",
            &base,
        ];
        args.extend(tip.iter().chain(&others).map(String::as_str));
        let mut files: HashSet<String> = self.git().fields(path, &args).await.into_iter().collect();
        let status = [
            "status",
            "--porcelain",
            "--no-renames",
            "-z",
            "--untracked-files=all",
        ];
        for entry in self.git().fields(path, &status).await {
            let file = status_path(&entry);
            if !file.is_empty() {
                files.insert(file.to_string());
            }
        }
        let mut files: Vec<String> = files.into_iter().collect();
        files.sort_by(|a, b| js::cmp_utf16(a, b));
        OwnChanges {
            files,
            branch: self
                .git()
                .or(path, &["rev-parse", "--abbrev-ref", "HEAD"], "")
                .await,
        }
    }

    fn edit_session(
        &self,
        work_dir: &str,
        session: &str,
        f: impl FnOnce(&mut Record) -> bool,
    ) -> Result<Option<Record>, String> {
        self.edit(work_dir, |all| {
            match all.iter_mut().find(|w| is_session_of(w, session)) {
                Some(w) => {
                    let changed = f(w);
                    (Some(w.clone()), changed)
                }
                None => (None, false),
            }
        })
    }

    pub fn mark_session_closed(
        &self,
        work_dir: &str,
        session: &str,
        now: i64,
    ) -> Result<Option<Record>, String> {
        self.edit_session(work_dir, session, |w| {
            if set(w, "finishedAt") {
                return false;
            }
            w.insert("finishedAt".into(), js::iso(now).into());
            true
        })
    }

    pub fn reopen_session_record(
        &self,
        work_dir: &str,
        session: &str,
    ) -> Result<Option<Record>, String> {
        self.edit_session(work_dir, session, |w| {
            w.shift_remove("finishedAt");
            w.insert("state".into(), "session".into());
            true
        })
    }

    pub fn find_session_worktree(&self, work_dir: &str, session: &str) -> Option<Record> {
        list_worktrees(work_dir)
            .into_iter()
            .find(|w| is_session_of(w, session))
    }

    pub fn find_worktree_by_path(&self, work_dir: &str, path: &str) -> Option<Record> {
        let target = canonical(path);
        list_worktrees(work_dir)
            .into_iter()
            .find(|w| canonical(text(w, "path")) == target)
    }

    /// Writes a tab's record again from what its meta says.
    pub async fn recover_session_worktree(
        &self,
        work_dir: &str,
        session: &str,
        tree: &Record,
    ) -> Result<Option<Record>, String> {
        let (path, branch) = (text(tree, "path"), text(tree, "branch"));
        if !branch.starts_with(SESSION_BRANCH_PREFIX) {
            return Ok(None);
        }
        let root = canonical(&worktrees_dir(work_dir));
        let real = canonical(path);
        if !is_inside_worktree(&real, &root, "/") || real == root {
            return Ok(None);
        }
        let branch_ref = format!("refs/heads/{branch}");
        let branch_exists = self
            .git()
            .ok(work_dir, &["rev-parse", "--verify", "--quiet", &branch_ref])
            .await;
        self.edit(work_dir, |all| {
            let found = all
                .iter_mut()
                .find(|w| text(w, "branch") == branch || canonical(text(w, "path")) == real);
            if let Some(record) = found {
                let bound = text(record, "sessionId");
                // An absent kind is an implementer's.
                if (set(record, "sessionId") && bound != session) || !is_session(record) {
                    return (None, false);
                }
                record.insert("kind".into(), "session".into());
                record.insert("sessionId".into(), session.into());
                return (Some(record.clone()), true);
            }
            if !branch_exists {
                return (None, false);
            }
            let mut record = Record::new();
            for key in ["slug", "path", "branch", "base"] {
                if let Some(v) = tree.get(key) {
                    record.insert(key.into(), v.clone());
                }
            }
            if set(tree, "baseRef") {
                record.insert("baseRef".into(), tree["baseRef"].clone());
            }
            record.insert("createdAt".into(), js::now_iso().into());
            record.insert("task".into(), "(recovered from the session's meta)".into());
            record.insert("kind".into(), "session".into());
            record.insert("sessionId".into(), session.into());
            record.insert("state".into(), "session".into());
            all.push(record.clone());
            (Some(record), true)
        })
    }

    /// Deletes a branch; commits no other ref holds are kept under an archive
    /// ref first. `(deleted, archive ref)`.
    pub(crate) async fn delete_branch_preserving(
        &self,
        work_dir: &str,
        branch: &str,
    ) -> (bool, Option<String>) {
        let name = format!("refs/heads/{branch}");
        let exclude = format!("--exclude={name}");
        let Ok(tip) = self
            .git()
            .run(work_dir, &["rev-parse", "--verify", "--quiet", &name])
            .await
        else {
            return (false, None);
        };
        let Ok(unique) = self
            .git()
            .run(
                work_dir,
                &["rev-list", "-1", &name, "--not", &exclude, "--all"],
            )
            .await
        else {
            return (false, None);
        };
        let mut archived = None;
        if !unique.is_empty() {
            let iso = js::now_iso().replace(['-', ':'], "");
            let stamp = format!("{}Z", iso.split('.').next().unwrap_or(""));
            let archive = format!("{ARCHIVE_REF_PREFIX}{branch}/{stamp}");
            if !self
                .git()
                .ok(work_dir, &["update-ref", &archive, &tip, ""])
                .await
            {
                return (false, None);
            }
            archived = Some(archive);
        }
        if self.git().ok(work_dir, &["branch", "-D", branch]).await {
            (true, archived)
        } else {
            (false, None)
        }
    }

    /// The "Discard" of a closed tab: the one removal that does not ask
    /// whether the checkout is clean.
    pub async fn discard_worktree(
        &self,
        work_dir: &str,
        slug: &str,
    ) -> Result<(bool, String), String> {
        self.discard_as_seen(work_dir, slug, None).await
    }

    /// The same for a card: only what the card was made on is thrown away.
    pub async fn discard_as_seen(
        &self,
        work_dir: &str,
        slug: &str,
        seen: Option<&Seen>,
    ) -> Result<(bool, String), String> {
        let Some(record) = list_worktrees(work_dir)
            .into_iter()
            .find(|w| text(w, "slug") == slug)
        else {
            return Ok((false, format!("No worktree named {slug}.")));
        };
        if !is_session(&record) {
            return Ok((
                false,
                format!("{slug} is an implementer worktree — use sweep or drop."),
            ));
        }
        if !set(&record, "finishedAt") {
            return Ok((
                false,
                format!("{slug} belongs to an open tab — close the tab first."),
            ));
        }
        let (path, branch) = (text(&record, "path"), text(&record, "branch"));
        if paths::foreign_checkout(work_dir, path) {
            return Ok((false, paths::outside_refusal(path)));
        }
        if let Some(seen) = seen {
            let one = [slug.to_string()];
            let now = self.seen(work_dir, Some(&one), Purpose::Discard).await?;
            let changes = seen.of(slug).changes(&now);
            if !changes.is_empty() {
                return Ok((false, unlike(&changes)));
            }
        }
        if let Err(kept) = self.remove_checkout(work_dir, path, &["--force"]).await {
            return Ok((false, kept.not_removed(slug)));
        }
        self.prune(work_dir).await;
        let (deleted, archived) = self.delete_branch_preserving(work_dir, branch).await;
        self.edit(work_dir, |all| {
            all.retain(|w| text(w, "slug") != slug);
            ((), true)
        })?;
        let message = match (deleted, archived) {
            (false, _) => format!("Removed the checkout; branch {branch} could not be deleted."),
            (true, Some(at)) => format!(
                "Discarded {branch} and its checkout. Its commits no other branch held are kept at {at} (restore: git branch <name> {at})."
            ),
            (true, None) => format!("Discarded {branch} and its checkout."),
        };
        Ok((true, message))
    }

    /// What a forced removal of this tree would throw away, for the card that
    /// asks first. The count is left out when git cannot give it quickly.
    pub async fn removal_loses(&self, work_dir: &str, slug: &str) -> String {
        let Some(record) = list_worktrees(work_dir)
            .into_iter()
            .find(|w| text(w, "slug") == slug)
        else {
            return "No worktree of that name is registered.".into();
        };
        let path = text(&record, "path");
        let status = [
            "status",
            "--porcelain",
            "--no-renames",
            "-z",
            "--untracked-files=all",
        ];
        let opts = Opts {
            timeout: Some(self.probe_timeout(Duration::from_secs(3))),
            ..Opts::default()
        };
        let count = match self.git().raw(path, &status, opts).await {
            Ok(out) => {
                let n = out
                    .stdout
                    .split(|&b| b == 0)
                    .filter(|f| !f.is_empty())
                    .count();
                format!(
                    " ({n} changed {} now)",
                    if n == 1 { "file" } else { "files" }
                )
            }
            Err(_) => String::new(),
        };
        format!(
            "Checkout {path}, branch {} (the branch is kept). Its uncommitted work{count} is lost, as are commits on a detached HEAD.",
            text(&record, "branch")
        )
    }

    /// The "Drop" of the panel: the checkout goes, the branch stays.
    pub async fn remove_worktree(
        &self,
        work_dir: &str,
        slug: &str,
        force: bool,
    ) -> Result<Removed, String> {
        let Some(record) = list_worktrees(work_dir)
            .into_iter()
            .find(|w| text(w, "slug") == slug)
        else {
            return Ok(Removed {
                removed: None,
                refused: None,
            });
        };
        if !force {
            let checkouts = self.checkout_paths(work_dir).await;
            let state = self
                .reconcile_one(work_dir, &record, &checkouts, js::now_ms())
                .await;
            let refused = match text(&state, "state") {
                "session" => Some(format!(
                    "{slug} is the checkout of an open chat tab — close the tab first, or pass force."
                )),
                "running" => Some(format!(
                    "{slug} is still being built by its implementer — removing its checkout now would \
                     discard work in progress. Wait for it to report, or pass force to remove it anyway."
                )),
                _ => None,
            };
            if refused.is_some() {
                return Ok(Removed {
                    removed: None,
                    refused,
                });
            }
            // Removing a checkout keeps the branch and nothing else.
            let path = text(&record, "path");
            let only = if !paths::exists(path) {
                None
            } else if flag(&state, "dirty") {
                Some("uncommitted or untracked work in its checkout (or git could not say)")
            } else if self.head_is_held(path).await {
                None
            } else {
                Some("commits on a detached HEAD that no branch has")
            };
            if let Some(only) = only {
                let way = if is_session(&record) {
                    "Commit it on a branch first, or use Discard, which asks before it deletes."
                } else {
                    "Commit it on a branch first; to throw it away, remove it with force."
                };
                return Ok(Removed {
                    removed: None,
                    refused: Some(format!("{slug} has {only}, so it was not removed. {way}")),
                });
            }
        }
        let path = text(&record, "path");
        if paths::foreign_checkout(work_dir, path) {
            return Ok(Removed {
                removed: None,
                refused: Some(paths::outside_refusal(path)),
            });
        }
        if let Err(kept) = self.remove_checkout(work_dir, path, &["--force"]).await {
            return Ok(Removed {
                removed: None,
                refused: Some(kept.not_removed(slug)),
            });
        }
        self.edit(work_dir, |all| {
            all.retain(|w| text(w, "slug") != slug);
            ((), true)
        })?;
        Ok(Removed {
            removed: Some(record),
            refused: None,
        })
    }

    pub fn bind_task(
        &self,
        work_dir: &str,
        worktree_path: &str,
        task_id: &str,
    ) -> Result<(), String> {
        let target = canonical(worktree_path);
        self.edit(work_dir, |all| {
            let mut changed = false;
            for w in all.iter_mut() {
                if canonical(text(w, "path")) != target
                    || w.get("taskId").and_then(Value::as_str) == Some(task_id)
                {
                    continue;
                }
                changed = true;
                w.shift_remove("finishedAt");
                w.insert("taskId".into(), task_id.into());
                w.insert("state".into(), "running".into());
            }
            ((), changed)
        })
    }

    /// The implementer of `task_id` reported: its tree, derived.
    pub async fn mark_finished(
        &self,
        work_dir: &str,
        task_id: &str,
        now: i64,
    ) -> Result<Option<Record>, String> {
        let record = self.edit(work_dir, |all| {
            let Some(w) = all
                .iter_mut()
                .find(|w| w.get("taskId").and_then(Value::as_str) == Some(task_id))
            else {
                return (None, false);
            };
            let changed = !set(w, "finishedAt");
            if changed {
                w.insert("finishedAt".into(), js::iso(now).into());
            }
            (Some(w.clone()), changed)
        })?;
        let Some(record) = record else {
            return Ok(None);
        };
        let checkouts = self.checkout_paths(work_dir).await;
        Ok(Some(
            self.reconcile_one(work_dir, &record, &checkouts, now).await,
        ))
    }

    /// Takes back the trees of creations whose process is gone.
    pub async fn recover_interrupted(&self, work_dir: &str) {
        // One at a time: a second one could take the tree that was made anew
        // after the first.
        let _held = self
            .inner
            .locks
            .hold(&format!("worktree-recover:{}", canonical(work_dir)))
            .await;
        if paths::linked_folder(work_dir).is_some() {
            return;
        }
        self.put_back_looked_at(work_dir).await;
        // A registry that cannot be read may be the one that claims a tree.
        if registry_unreadable(work_dir) {
            return;
        }
        let dir = worktrees_dir(work_dir);
        let Ok(names) = fsx::read_dir_names(dir.as_ref()) else {
            return;
        };
        let markers: Vec<&String> = names
            .iter()
            .filter(|n| n.starts_with(CREATING_PREFIX) && n.ends_with(".json"))
            .collect();
        if markers.is_empty() {
            return;
        }
        // A meta that cannot be read may be the one that claims a tree.
        let Ok(metas) =
            marvin_sessions::meta::list_session_metas(self.data(), &slugify_work_dir(work_dir))
        else {
            return;
        };
        let tree_of = |m: &Record| {
            let tree = m.get("tree").filter(|t| t["mode"] == "worktree")?;
            tree["path"].as_str().map(canonical)
        };
        let session_trees: HashSet<String> = metas.iter().filter_map(tree_of).collect();
        let open = metas.iter().filter(|m| !set(m, "closedAt"));
        let open_trees: HashSet<String> = open.filter_map(tree_of).collect();
        for name in markers {
            let tree = name
                .get(CREATING_PREFIX.len()..name.len().saturating_sub(5))
                .unwrap_or("");
            // `..` or `.` here would name `.marvin` or the whole worktrees folder.
            if !paths::is_plain_name(tree) || tree.starts_with(paths::TRASH_PREFIX) {
                continue;
            }
            let marker = join(&dir, name);
            let key = Self::creation_key(work_dir, tree);
            if lock(&self.inner.creations).contains_key(&key) || creation_is_alive(&marker) {
                continue;
            }
            let path = join(&dir, tree);
            let again = paths::read_small(&marker, 4096)
                .and_then(|raw| json::parse(&raw))
                .is_some_and(|v| v["again"] == true);
            if again && holds_more_than_git(&path) {
                // The tab may have been used since, and what is in the folder
                // may be nowhere else. In doubt it stays, and is the tab's.
                let made = AsMade::Again;
                let mut kept = Err("an open tab uses it".to_string());
                if !open_trees.contains(&canonical(&path)) {
                    kept = self.untouched(work_dir, &path, &path, made).await;
                }
                if kept.is_ok() {
                    kept = self.remove_untouched(work_dir, &path, made).await;
                }
                if let Err(why) = kept {
                    self.world().telemetry(
                        json!({"kind": "worktree.again.kept", "path": path, "reason": why}),
                    );
                }
                let _ = fs::remove_file(&marker);
                continue;
            }
            if again {
                // Nothing is in it. The branch holds the tab's work.
                let _ = self
                    .remove_checkout(work_dir, &path, &["--force", "--force"])
                    .await;
                if paths::owned_checkout(work_dir, &path) {
                    paths::discard_directory(&path);
                }
                self.prune(work_dir).await;
                if !exists(&path) {
                    let _ = fs::remove_file(&marker);
                }
                continue;
            }
            let branch = match tree.strip_prefix(SESSION_DIR_PREFIX) {
                Some(rest) => format!("{SESSION_BRANCH_PREFIX}{rest}"),
                None => format!("{BRANCH_PREFIX}{tree}"),
            };
            let real = canonical(&path);
            let claimed = session_trees.contains(&real)
                // A record that creation wrote has a date; one adopted from a
                // bare branch has the epoch and says nothing about the tree.
                || list_worktrees(work_dir).iter().any(|w| {
                    canonical(text(w, "path")) == real
                        && (set(w, "sessionId")
                            || set(w, "taskId")
                            || js::date_parse(text(w, "createdAt")).is_some_and(|at| at > 0))
                });
            if !claimed {
                let _ = self
                    .remove_checkout(work_dir, &path, &["--force", "--force"])
                    .await;
                if paths::owned_checkout(work_dir, &path) {
                    paths::discard_directory(&path);
                }
                self.prune(work_dir).await;
                self.delete_branch_preserving(work_dir, &branch).await;
                let _ = self.edit(work_dir, |all| {
                    let before = all.len();
                    all.retain(|w| !same_tree(w, &path, &branch));
                    ((), all.len() != before)
                });
                self.world().telemetry(
                    json!({"kind": "worktree.creation.recovered", "branch": branch, "path": path}),
                );
                if exists(&path) {
                    continue;
                }
            }
            let _ = fs::remove_file(&marker);
        }
    }
}

/// What a tree has to be like to be taken back.
#[derive(Clone, Copy)]
enum AsMade<'a> {
    /// A new tab's: its branch is still where it was cut.
    New(&'a Record),
    /// A closed tab's, checked out again on the branch with its work.
    Again,
}

fn unsaid(e: GitFail) -> String {
    format!("git did not say whether it was used: {}", git_reason(&e))
}

/// A folder that cannot be read holds something.
fn holds_something(dir: &str) -> bool {
    exists(dir) && fsx::read_dir_names(dir.as_ref()).map_or(true, |names| !names.is_empty())
}

fn holds_more_than_git(dir: &str) -> bool {
    let names = || fsx::read_dir_names(dir.as_ref());
    exists(dir) && names().map_or(true, |names| names.iter().any(|n| n != ".git"))
}

fn creation_is_alive(marker: &str) -> bool {
    let Ok(meta) = fs::metadata(marker) else {
        return false;
    };
    let age = meta.modified().ok().and_then(|at| at.elapsed().ok());
    if age.is_some_and(|age| age > CREATION_MAX_AGE) {
        return false;
    }
    let pid = paths::read_small(marker, 4096)
        .and_then(|raw| json::parse(&raw))
        .and_then(|v| v.get("pid").cloned())
        .map(|v| match v {
            Value::String(s) => js::number(&s),
            other => other.as_f64().unwrap_or(f64::NAN),
        });
    let Some(pid) = pid else { return false };
    if pid.fract() != 0.0
        || pid <= 1.0
        || pid > f64::from(i32::MAX)
        || pid == f64::from(std::process::id())
    {
        return false;
    }
    match nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as i32), None) {
        Ok(()) => true,
        Err(e) => e == nix::errno::Errno::EPERM,
    }
}

/// Records by slug, for the merge of a reconcile with what was written meanwhile.
pub(crate) fn by_slug(records: &[Record]) -> HashMap<&str, &Record> {
    records.iter().map(|w| (text(w, "slug"), w)).collect()
}

pub(crate) fn unchanged(seen: &HashMap<&str, &Record>, record: &Record) -> bool {
    seen.get(text(record, "slug"))
        .is_some_and(|s| stringify(s) == stringify(record))
}

pub(crate) fn registry_differs(a: &[Record], b: &[Record]) -> bool {
    registry_text(a) != registry_text(b)
}
