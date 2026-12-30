//! `backlog-derive.ts`: an item is done when a commit on the tabs' base branch
//! carries `Fixes-Backlog: <slug>`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use marvin_base::keyed_lock::with_keyed_lock;
use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{fsx, git, js, json, proc, projects};
use regex::Regex;
use serde_json::Value;

use super::{BacklogItem, Status, backlog_slugs, list_backlog, resolve_derived_backlog_item};

pub const MAX_COMMITS: usize = 20_000;
pub const DERIVE_TTL_MS: i64 = 10_000;
pub const FIXES_TRAILER: &str = "Fixes-Backlog";
const GIT_TIMEOUT: Duration = Duration::from_secs(20);
const GIT_MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_IGNORED_REPORTED: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrailerCommit {
    pub sha: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone)]
pub struct TrailerGroup {
    pub commit: TrailerCommit,
    pub slugs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredLine {
    pub sha: String,
    pub value: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub id: String,
    pub sha: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default)]
pub struct DerivedReport {
    pub branch: Option<String>,
    pub skipped: Option<String>,
    pub resolved: Vec<Resolved>,
    pub ignored: Vec<IgnoredLine>,
    /// Items left alone because the tab working them is still open.
    pub held: Vec<String>,
    pub trailer_commits: usize,
    pub cached: bool,
}

#[derive(Debug, Clone)]
struct Cache {
    branch: String,
    tip: String,
    groups: Vec<TrailerGroup>,
    malformed: Vec<IgnoredLine>,
    commits: usize,
    at: i64,
    pending: HashSet<String>,
}

#[derive(Default)]
struct State {
    caches: HashMap<String, Cache>,
    reported: HashSet<String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run_git(work_dir: &str, args: &[&str]) -> Result<String, String> {
    let mut command = marvin_base::spawn::command("git", None);
    command
        .args(args)
        .current_dir(work_dir)
        // A read must not take index.lock out from under a merge or a commit.
        .env(git::OPTIONAL_LOCKS, "0");
    proc::output(command, GIT_TIMEOUT, GIT_MAX_BYTES)
}

/// A short read of git for another part of the notes.
pub(crate) fn git_within(
    work_dir: &Path,
    args: &[&str],
    patience: std::time::Duration,
) -> Option<String> {
    let mut command = marvin_base::spawn::command("git", None);
    command
        .arg("--literal-pathspecs")
        .args(args)
        .current_dir(work_dir)
        .env(git::OPTIONAL_LOCKS, "0");
    proc::output(command, patience, GIT_MAX_BYTES).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrationChoice {
    pub branch: Option<String>,
    pub source: Option<&'static str>,
    pub skipped: Option<String>,
}

fn operation_in_progress(work_dir: &str) -> Option<&'static str> {
    let out = run_git(work_dir, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let git_dir = Path::new(js::trim(&out));
    [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
    ]
    .iter()
    .find(|(marker, _)| git_dir.join(marker).exists())
    .map(|(_, name)| *name)
}

/// The base branch of every recorded worktree, from `.marvin/worktrees.json`.
fn worktree_bases(work_dir: &str) -> Vec<String> {
    let path = Path::new(work_dir).join(".marvin").join("worktrees.json");
    let parsed = fsx::read_text(&path).ok().and_then(|t| json::parse(&t));
    parsed
        .as_ref()
        .and_then(|p| p.get("worktrees"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|w| w.get("baseRef")?.as_str())
        .filter(|r| !r.is_empty())
        .map(str::to_string)
        .collect()
}

/// The branch a fix must be on: the one most tabs were cut from, else the
/// checkout's.
pub fn integration_branch(work_dir: &str) -> IntegrationChoice {
    let skipped = |why: String| IntegrationChoice {
        branch: None,
        source: None,
        skipped: Some(why),
    };
    let found = |branch: String, source| IntegrationChoice {
        branch: Some(branch),
        source: Some(source),
        skipped: None,
    };
    if run_git(work_dir, &["rev-parse", "--git-dir"]).is_err() {
        return skipped("not a git repository".into());
    }
    if let Some(busy) = operation_in_progress(work_dir) {
        return skipped(format!(
            "a {busy} is in progress in the main checkout; the next read tries again"
        ));
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for base in worktree_bases(work_dir) {
        match counts.iter_mut().find(|(r, _)| *r == base) {
            Some((_, n)) => *n += 1,
            None => counts.push((base, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| js::cmp_utf16(&a.0, &b.0)));
    for (name, _) in counts {
        let full = format!("refs/heads/{name}");
        if run_git(work_dir, &["rev-parse", "--verify", "--quiet", &full]).is_ok() {
            return found(name, "configured");
        }
    }
    if let Ok(head) = run_git(work_dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]) {
        let head = js::trim(&head);
        if !head.is_empty() {
            return found(head.to_string(), "checkout");
        }
    }
    skipped("no integration branch: HEAD is detached and no tab base is recorded".into())
}

static SLUG: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").ok());

/// The whole value must be a comma-separated list of slugs.
pub fn parse_slug_list(value: &str) -> Result<Vec<String>, String> {
    let text = js::trim(value);
    if text.is_empty() {
        return Err("empty value".into());
    }
    let mut slugs: Vec<String> = Vec::new();
    for raw in text.split(',') {
        let token = js::trim(raw).to_lowercase();
        if !SLUG.as_ref().is_some_and(|re| re.is_match(&token)) {
            return Err(format!(
                "\"{}\" is not a slug (the whole value must be a comma-separated list of slugs)",
                js::trim(raw)
            ));
        }
        if !slugs.contains(&token) {
            slugs.push(token);
        }
    }
    Ok(slugs)
}

#[derive(Debug, Clone, Default)]
pub struct TrailerLog {
    pub groups: Vec<TrailerGroup>,
    pub malformed: Vec<IgnoredLine>,
    pub commits: usize,
}

static SHA: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{7,64}$").ok());

pub fn parse_trailer_log(out: &str) -> TrailerLog {
    let mut log = TrailerLog::default();
    for record in out.split('\u{1e}') {
        let mut parts = record.trim_start_matches('\n').split('\0');
        let sha = js::trim(parts.next().unwrap_or_default());
        let date = parts.next().unwrap_or_default();
        let subject = parts.next().unwrap_or_default();
        let Some(values) = parts.next() else { continue };
        if !SHA.as_ref().is_some_and(|re| re.is_match(sha)) {
            continue;
        }
        let commit = TrailerCommit {
            sha: sha.to_string(),
            date: js::trim(date).to_string(),
            subject: js::trim(subject).to_string(),
        };
        let mut any = false;
        for line in values.split('\n') {
            if js::trim(line).is_empty() {
                continue;
            }
            any = true;
            match parse_slug_list(line) {
                Ok(slugs) => log.groups.push(TrailerGroup {
                    commit: commit.clone(),
                    slugs,
                }),
                Err(why) => log.malformed.push(IgnoredLine {
                    sha: commit.sha.clone(),
                    value: js::slice_to(js::trim(line), 160),
                    why,
                }),
            }
        }
        if any {
            log.commits += 1;
        }
    }
    log
}

fn scan(work_dir: &str, range: &str) -> Result<TrailerLog, String> {
    let max = format!("--max-count={MAX_COMMITS}");
    let grep = format!("--grep=^{FIXES_TRAILER}:");
    let format =
        format!("--format=%H%x00%cI%x00%s%x00%(trailers:key={FIXES_TRAILER},valueonly,unfold)%x1e");
    run_git(work_dir, &["log", range, &max, "-i", &grep, &format]).map(|o| parse_trailer_log(&o))
}

/// What the branch holds now, reading only what is new when it only moved
/// forward. The flag says whether the tip moved.
fn refresh(work_dir: &str, branch: &str, now: i64) -> Result<(Cache, bool), String> {
    let spec = format!("{branch}^{{commit}}");
    let tip = run_git(work_dir, &["rev-parse", "--verify", &spec])?;
    let tip = js::trim(&tip).to_string();
    let prev = state().caches.get(work_dir).cloned();
    if let Some(mut prev) = prev.clone()
        && prev.branch == branch
        && prev.tip == tip
    {
        prev.at = now;
        state().caches.insert(work_dir.to_string(), prev.clone());
        return Ok((prev, false));
    }
    let incremental = prev.as_ref().is_some_and(|p| {
        p.branch == branch
            && run_git(work_dir, &["merge-base", "--is-ancestor", &p.tip, &tip]).is_ok()
    });
    let next = match prev.filter(|_| incremental) {
        Some(mut prev) => {
            let added = scan(work_dir, &format!("{}..{tip}", prev.tip))?;
            prev.groups.extend(added.groups);
            prev.malformed.extend(added.malformed);
            prev.commits += added.commits;
            prev.tip = tip;
            prev.at = now;
            prev
        }
        None => {
            let all = scan(work_dir, &tip)?;
            Cache {
                branch: branch.to_string(),
                tip,
                groups: all.groups,
                malformed: all.malformed,
                commits: all.commits,
                at: now,
                pending: HashSet::new(),
            }
        }
    };
    state().caches.insert(work_dir.to_string(), next.clone());
    Ok((next, true))
}

/// An item filed after the commit is not the one the commit fixed.
fn eligible_since(item: &BacklogItem) -> i64 {
    [&item.created, &item.reopened_at]
        .iter()
        .filter_map(|s| js::date_parse(s))
        .max()
        // Commit dates are whole seconds.
        .map_or(0, |ms| ms.div_euclid(1000) * 1000)
}

fn safe_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !id.contains("..")
}

/// Is the holder's session still an open tab, by its meta file?
fn session_is_open(data: &DataDir, work_dir: &str, session_id: &str) -> bool {
    let project = projects::slugify_work_dir(work_dir);
    if !is_safe_project_dir(&project) || !safe_id(session_id) {
        return false;
    }
    let Some(meta) = data
        .session_meta_file(&project, session_id)
        .and_then(|path| fsx::read_text(&path).ok())
        .and_then(|t| json::parse(&t))
    else {
        return false;
    };
    meta.get("version").and_then(Value::as_f64) == Some(1.0)
        && json::truthy(meta.get("tree"))
        && json::truthy(meta.get("posture"))
        && meta.get("workDir").is_some_and(Value::is_string)
        && !json::truthy(meta.get("closedAt"))
}

fn close_fixed(data: &DataDir, work_dir: &str, cache: &mut Cache, report: &mut DerivedReport) {
    let dir = Path::new(work_dir);
    let exists = backlog_slugs(dir);
    let mut by_slug: HashMap<String, Vec<TrailerCommit>> = HashMap::new();
    let mut fresh: Vec<IgnoredLine> = Vec::new();
    {
        let mut state = state();
        let mut note = |line: IgnoredLine| {
            let key = format!("{work_dir}\0{}\0{}", line.sha, line.value);
            if !state.reported.contains(&key) && fresh.len() < MAX_IGNORED_REPORTED {
                state.reported.insert(key);
                fresh.push(line);
            }
        };
        for line in &cache.malformed {
            note(line.clone());
        }
        for group in &cache.groups {
            let missing: Vec<&str> = group
                .slugs
                .iter()
                .filter(|s| !exists.contains(*s))
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                note(IgnoredLine {
                    sha: group.commit.sha.clone(),
                    value: group.slugs.join(", "),
                    why: format!(
                        "names no backlog item: {} (nothing on this line was closed)",
                        missing.join(", ")
                    ),
                });
                continue;
            }
            for slug in &group.slugs {
                by_slug
                    .entry(slug.clone())
                    .or_default()
                    .push(group.commit.clone());
            }
        }
    }
    report.ignored.append(&mut fresh);
    cache.pending.clear();
    if by_slug.is_empty() {
        return;
    }

    let open: Vec<BacklogItem> = list_backlog(dir, None)
        .into_iter()
        .filter(|i| matches!(i.status, Status::Open | Status::Doing))
        .collect();
    for item in open {
        let Some(commits) = by_slug.get(&item.id) else {
            continue;
        };
        let since = eligible_since(&item);
        // The oldest qualifying commit is the fix.
        let proof = commits
            .iter()
            .filter_map(|c| js::date_parse(&c.date).map(|at| (at, c)))
            .filter(|(at, _)| *at >= since)
            .min_by_key(|(at, _)| *at);
        let Some((_, proof)) = proof else { continue };
        if item.status == Status::Doing && session_is_open(data, work_dir, &item.claimed_by) {
            report.held.push(item.id.clone());
            cache.pending.insert(item.id.clone());
            continue;
        }
        // Ask again under the item's lock: a tab may have claimed or reopened it.
        let branch = cache.branch.clone();
        let closed = resolve_derived_backlog_item(
            dir,
            &item.id,
            &proof.sha,
            &proof.subject,
            &branch,
            |now| {
                if js::date_parse(&proof.date).is_none_or(|at| at < eligible_since(now)) {
                    return false;
                }
                if now.status != Status::Doing || !session_is_open(data, work_dir, &now.claimed_by)
                {
                    return true;
                }
                report.held.push(item.id.clone());
                cache.pending.insert(item.id.clone());
                false
            },
        );
        if closed.is_ok() {
            report.resolved.push(Resolved {
                id: item.id.clone(),
                sha: proof.sha.clone(),
                subject: proof.subject.clone(),
            });
        }
    }
}

fn run(data: &DataDir, work_dir: &str, now: i64, force: bool) -> DerivedReport {
    let empty = |skipped: String, branch: Option<String>| DerivedReport {
        branch,
        skipped: Some(skipped),
        ..DerivedReport::default()
    };
    let chosen = integration_branch(work_dir);
    let Some(branch) = chosen.branch else {
        let why = chosen
            .skipped
            .unwrap_or_else(|| "no integration branch".into());
        return empty(why, None);
    };
    let (mut cache, moved) = match refresh(work_dir, &branch, now) {
        Ok(found) => found,
        Err(e) => {
            let line = e.split('\n').next().unwrap_or_default();
            return empty(format!("git could not be read: {line}"), Some(branch));
        }
    };
    let mut report = DerivedReport {
        branch: Some(branch),
        trailer_commits: cache.commits,
        cached: !moved,
        ..DerivedReport::default()
    };
    // Nothing new can close, unless a tab's hold is waiting to be let go.
    if !moved && cache.pending.is_empty() && !force {
        return report;
    }
    if cache.groups.is_empty() && cache.malformed.is_empty() {
        return report;
    }
    close_fixed(data, work_dir, &mut cache, &mut report);
    if let Some(stored) = state().caches.get_mut(work_dir) {
        stored.pending = cache.pending;
    }
    report
}

/// Close what git proves fixed. One run at a time per project; a caller that
/// comes while one runs waits for it and then gets the cached answer.
pub fn derive_backlog_from_git(
    data: &DataDir,
    work_dir: &str,
    force: bool,
    now: Option<i64>,
) -> DerivedReport {
    let now = now.unwrap_or_else(js::now_ms);
    with_keyed_lock(&format!("derive:{work_dir}"), || {
        let fresh = state()
            .caches
            .get(work_dir)
            .filter(|p| !force && now - p.at < DERIVE_TTL_MS && p.pending.is_empty())
            .map(|p| DerivedReport {
                branch: Some(p.branch.clone()),
                trailer_commits: p.commits,
                cached: true,
                ..DerivedReport::default()
            });
        fresh.unwrap_or_else(|| run(data, work_dir, now, force))
    })
}

/// Forget what was read from git.
pub fn reset_backlog_derive() {
    *state() = State::default();
}
