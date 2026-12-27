//! `supervisor-merge-pass.ts`: the standing merge the user approved. Finished
//! branches are merged into the one target in a scratch tree, the user's gate
//! is run there, and the target moves only by a fast-forward of a tested
//! commit. It never pushes, tags, fetches, resets, deletes a branch, starts CI
//! or resolves a conflict: every git command passes [`argv_violation`] first.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::paths::is_safe_project_dir;
use marvin_base::{js, json, tz};
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::meta;
use marvin_trees::git::Opts;
use marvin_trees::setup;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::dispatch::Abort;
use crate::locks::MERGE_LOCK;
use crate::send::Message;
use crate::shell;
use crate::util::{lock, str_of, warn};

pub const MERGE_MAX_ATTEMPTS: u32 = 3;
const GIT_TIMEOUT: Duration = Duration::from_secs(600);
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
const MAX_BRANCH_RECORDS: usize = 50;

/// Where the pass may write: the one target and its own scratch folder.
pub struct Bounds {
    pub target: String,
    pub scratch_root: PathBuf,
}

fn sha(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Why the standing merge may not run this git command; `None` when it may.
pub fn argv_violation(argv: &[&str], bounds: &Bounds) -> Option<String> {
    let mut args = argv;
    if args.first() == Some(&"-c") {
        if args.get(1) != Some(&NO_HOOKS[1]) {
            return Some(format!("a git -c option other than {}", NO_HOOKS[1]));
        }
        args = &args[2..];
    }
    let cmd = args.first().copied().unwrap_or_default();
    let rest = args.get(1..).unwrap_or_default();
    let under_scratch = |p: &str| {
        let path = crate::util::normalise(Path::new(p));
        path != bounds.scratch_root && path.starts_with(&bounds.scratch_root)
    };
    let refusal = match (cmd, rest) {
        (
            "rev-parse" | "merge-tree" | "merge-base" | "rev-list" | "log" | "diff" | "status"
            | "show-ref",
            _,
        ) => rest
            .iter()
            .any(|a| {
                ["--output", "-o"]
                    .iter()
                    .any(|f| *a == *f || a.strip_prefix(f).is_some_and(|r| r.starts_with('=')))
            })
            .then_some("a read command that writes"),
        ("worktree", ["list", "--porcelain"] | ["prune"]) => None,
        ("worktree", ["add", "--detach", at, commit]) if under_scratch(at) && sha(commit) => None,
        ("worktree", ["remove", "--force", at]) if under_scratch(at) => None,
        ("worktree", _) => {
            Some("a worktree command other than the pass's own scratch add / remove / prune / list")
        }
        ("merge", ["--abort"]) => None,
        ("merge", ["--ff-only", commit]) if sha(commit) => None,
        ("merge", ["--no-ff", "-m", _, commit]) if sha(commit) => None,
        ("merge", _) => {
            Some("a merge other than --no-ff of one commit in the scratch tree, or --ff-only")
        }
        ("update-ref", [name, new, old])
            if *name == format!("refs/heads/{}", bounds.target) && sha(new) && sha(old) =>
        {
            None
        }
        ("update-ref", _) => Some(
            "a ref update other than refs/heads/<target> to a commit, guarded by its old value",
        ),
        _ => {
            return Some(format!(
                "git {cmd} is not something the standing merge may run (no push, tag, fetch, reset, branch delete, rebase or force)"
            ));
        }
    };
    refusal.map(str::to_string)
}

struct GitResult {
    status: i32,
    stdout: String,
    stderr: String,
}

#[derive(Clone)]
struct Waiting {
    branch: String,
    session: Option<String>,
    commit: String,
    tip: String,
    scratch: PathBuf,
}

/// What the pass keeps between its runs.
#[derive(Default)]
pub struct MergeState {
    waiting: Mutex<HashMap<String, Waiting>>,
    /// Conflicts already reported: project, branch, its tip, the target's tip.
    conflicts: Mutex<HashSet<(String, String, String, String)>>,
}

#[derive(Debug, Default)]
pub struct PassResult {
    pub merged: Vec<String>,
    pub skipped: Vec<String>,
    pub stopped: Option<String>,
    /// `ours`, `held` or `none`.
    pub lock: &'static str,
}

enum Attempt {
    Merged,
    Skipped,
    Waiting,
    Retry,
    Stop(String),
}

enum Advance {
    Merged,
    Waiting,
    Moved,
}

/// The last `units` of a text, marked when cut.
fn tail_of(text: &str, units: usize) -> String {
    let all: Vec<u16> = text.encode_utf16().collect();
    if all.len() <= units {
        return text.to_string();
    }
    let mut tail = &all[all.len() - units..];
    if tail.first().is_some_and(|u| (0xDC00..=0xDFFF).contains(u)) {
        tail = &tail[1..];
    }
    format!("…{}", String::from_utf16_lossy(tail))
}

fn real(path: &str) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| crate::util::normalise(Path::new(path)))
}

fn minutes_of(clock: &Value) -> i64 {
    let text = clock.as_str().unwrap_or_default();
    let part = |from: usize, to: usize| {
        text.get(from..to)
            .and_then(|p| p.parse::<i64>().ok())
            .unwrap_or(0)
    };
    part(0, 2) * 60 + part(3, 5)
}

/// Is `now`, in local time, inside the window? `from` counts, `to` does not;
/// a window may wrap midnight.
pub fn inside_window(window: &Value, now_ms: i64) -> bool {
    let at = tz::local_of_utc(now_ms).rem_euclid(86_400_000) / 60_000;
    let (from, to) = (minutes_of(&window["from"]), minutes_of(&window["to"]));
    if from < to {
        at >= from && at < to
    } else {
        at >= from || at < to
    }
}

/// One run of the pass for one project.
struct Run {
    s: Arc<Supervisor>,
    state: Arc<MergeState>,
    project: String,
    work_dir: String,
    bounds: Bounds,
    abort: Abort,
    /// The authorisation the run started under.
    auth: Value,
}

impl Supervisor {
    pub fn active_authorisation(&self, project: &str) -> Option<Value> {
        let auth = self.read_merge(project)["authorisation"].clone();
        let until = js::date_parse(str_of(&auth, "expiresAt"))?;
        (self.now_ms() < until).then_some(auth)
    }

    /// Ends an authorisation past its time. True when it was this call that did.
    fn note_merge_expired(&self, project: &str) -> bool {
        let current = self.read_merge(project)["authorisation"].clone();
        let Some(until) = js::date_parse(str_of(&current, "expiresAt")) else {
            return false;
        };
        if self.now_ms() < until {
            return false;
        }
        let at = self.now_iso();
        self.edit_merge(project, "expired", |m| {
            m["authorisation"] = Value::Null;
            m["ended"] = json!({"at": at, "why": "expired", "target": current["target"]});
            m["running"] = Value::Null;
        });
        true
    }

    fn edit_merge(&self, project: &str, change: &str, edit: impl FnOnce(&mut Value)) {
        let done = self.update_merge(project, change, |m| {
            edit(m);
            Ok(())
        });
        if let Err(why) = done {
            // The record is what the user sees; git is what happened.
            warn(&format!("[supervisor] merge record not written: {why}"));
        }
    }

    /// A test's limit on a gate run, below what a proposal may ask for.
    pub fn limit_gate_runs(&self, limit: Duration) {
        let _ = self.gate_limit.set(limit);
    }

    pub fn scratch_root(&self, project: &str) -> Option<PathBuf> {
        is_safe_project_dir(project).then(|| self.data.0.join("merge-scratch").join(project))
    }

    fn merge_line(&self, project: &str, line: Value) {
        let mut entry = json!({"kind": "control", "tab": null, "wakeId": null});
        if let (Some(entry), Value::Object(line)) = (entry.as_object_mut(), line) {
            entry.extend(line);
        }
        self.followups.ledger.append(project, &entry);
    }

    /// A turn that would see its files move under it.
    fn checkout_busy(&self, project: &str, work_dir: &str, checkout: &str) -> Option<String> {
        let main = real(work_dir) == real(checkout);
        let engine = self.engine()?;
        for m in meta::list_session_metas(&self.data, project).unwrap_or_default() {
            let id = m.get("marvinSessionId").and_then(Value::as_str)?;
            let live = engine.turns.get(id).is_some_and(|t| !t.ended());
            if !live || self.is_supervisor_session(id) {
                continue;
            }
            let tree = m.get("tree");
            let own = tree.filter(|t| t["mode"] == "worktree");
            let short = js::slice_to(id, 8);
            if main && own.is_none() {
                return Some(format!(
                    "a turn is running in the shared checkout (tab {short}, ADR-0102)"
                ));
            }
            if !main && own.is_some_and(|t| real(str_of(t, "path")) == real(checkout)) {
                return Some(format!("a turn is running in that checkout (tab {short})"));
            }
        }
        None
    }

    /// One pass. The caller lets one run at a time per project; `abort` stops
    /// the gate of this one.
    pub async fn merge_pass(
        self: &Arc<Self>,
        state: &Arc<MergeState>,
        project: &str,
        abort: &Abort,
    ) -> PassResult {
        let mut result = PassResult {
            lock: "none",
            ..PassResult::default()
        };
        let (Some(work_dir), Some(scratch_root)) =
            (self.work_dir(project), self.scratch_root(project))
        else {
            return result;
        };
        let target = self.read_merge(project)["authorisation"]["target"]
            .as_str()
            .unwrap_or("-")
            .to_string();
        let mut run = Run {
            s: self.clone(),
            state: state.clone(),
            project: project.to_string(),
            work_dir,
            bounds: Bounds {
                target,
                scratch_root,
            },
            abort: abort.clone(),
            auth: Value::Null,
        };
        let holds_one = lock(&state.waiting).contains_key(project);
        if !holds_one {
            run.remove_leftovers().await;
        }
        if self.note_merge_expired(project) {
            self.merge_line(
                project,
                json!({"verb": "merge.expired", "decision": "drop",
                    "reason": "the standing merge authorisation expired — nothing merges until the user approves a new one",
                    "reasonCode": "expired"}),
            );
            run.drop_waiting().await;
        }
        let Some(auth) = self.active_authorisation(project) else {
            run.drop_waiting().await;
            return result;
        };
        run.bounds.target = str_of(&auth, "target").to_string();
        run.auth = auth;
        if run.refused() {
            result.stopped = Some("paused".into());
            return result;
        }
        if !self.acquire_lock(project, MERGE_LOCK) {
            self.merge_line(
                project,
                json!({"verb": "merge.refused", "decision": "refuse",
                    "reason": "another process holds this project's merge-pass lock — this one merges nothing",
                    "reasonCode": "lock-held"}),
            );
            result.lock = "held";
            return result;
        }
        result.lock = "ours";
        if let Err(why) = run.branches(&mut result).await {
            self.merge_line(
                project,
                json!({"verb": "merge.error", "decision": "refuse",
                    "reason": format!("the merge pass failed: {}", js::slice_to(&why, 300)),
                    "reasonCode": "pass-error"}),
            );
            result.stopped = Some("error".into());
        }
        self.edit_merge(project, "running", |m| m["running"] = Value::Null);
        self.release_lock(project, MERGE_LOCK);
        result
    }
}

impl Run {
    fn refused(&self) -> bool {
        let state = self.s.state(&self.project);
        state["mode"] == "off" || state["paused"] == true
    }

    async fn git(&self, cwd: &str, args: &[&str]) -> Result<GitResult, String> {
        if let Some(why) = argv_violation(args, &self.bounds) {
            return Err(format!(
                "refused a git command the standing merge may not run: {why} — {}",
                js::slice_to(&args.join(" "), 120)
            ));
        }
        let opts = Opts {
            timeout: Some(GIT_TIMEOUT),
            env: &[("GIT_TERMINAL_PROMPT", "0")],
            ..Opts::default()
        };
        Ok(
            match self.s.followups.trees.git().raw(cwd, args, opts).await {
                Ok(out) => GitResult {
                    status: 0,
                    stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: out.stderr,
                },
                Err(fail) => GitResult {
                    status: fail.code.unwrap_or(-1),
                    stdout: fail.stdout,
                    stderr: fail.stderr,
                },
            },
        )
    }

    async fn tip_of(&self, branch: &str) -> Result<String, String> {
        let name = format!("refs/heads/{branch}^{{commit}}");
        let r = self
            .git(&self.work_dir, &["rev-parse", "--verify", "--quiet", &name])
            .await?;
        Ok(if r.status == 0 {
            js::trim(&r.stdout).to_string()
        } else {
            String::new()
        })
    }

    fn line(&self, line: Value) {
        self.s.merge_line(&self.project, line);
    }

    async fn remove_scratch(&self, scratch: &Path) {
        if crate::util::normalise(scratch) == self.bounds.scratch_root
            || !crate::util::normalise(scratch).starts_with(&self.bounds.scratch_root)
        {
            return;
        }
        let at = scratch.to_string_lossy();
        // Not registered (a pass killed before `add` finished), or gone.
        let _ = self
            .git(&self.work_dir, &["worktree", "remove", "--force", &at])
            .await;
        // What is left is removed at the next pass's start.
        let _ = std::fs::remove_dir_all(scratch);
        let _ = self.git(&self.work_dir, &["worktree", "prune"]).await;
    }

    /// The scratch trees a killed pass left behind.
    async fn remove_leftovers(&mut self) {
        let Ok(found) = std::fs::read_dir(&self.bounds.scratch_root) else {
            return;
        };
        let mut removed = 0;
        for entry in found.flatten() {
            self.remove_scratch(&entry.path()).await;
            removed += 1;
        }
        if removed > 0 {
            let s = if removed == 1 { "" } else { "s" };
            self.line(json!({"verb": "merge.cleanup", "decision": "act",
                "reason": format!("removed {removed} scratch worktree{s} a killed pass left behind"),
                "reasonCode": "scratch-leftover"}));
        }
    }

    async fn drop_waiting(&self) {
        let waiting = lock(&self.state.waiting).remove(&self.project);
        if let Some(w) = waiting {
            self.remove_scratch(&w.scratch).await;
        }
    }

    /// Why the run stops before doing anything more: the authorisation it
    /// started under is no longer the one in force.
    fn ended(&self) -> Option<&'static str> {
        if self.abort.aborted() {
            return Some("revoked");
        }
        match self.s.active_authorisation(&self.project) {
            Some(now)
                if now["approvedAt"] == self.auth["approvedAt"]
                    && now["target"] == self.auth["target"]
                    && now["gate"] == self.auth["gate"] =>
            {
                None
            }
            Some(_) => Some("revoked"),
            None => Some(
                if json::truthy(Some(&self.s.read_merge(&self.project)["authorisation"])) {
                    "expired"
                } else {
                    "revoked"
                },
            ),
        }
    }

    /// Writes a branch's record when it says something new.
    fn note(&self, record: Value) {
        let current = self.s.read_merge(&self.project);
        let same = current["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| {
                b["branch"] == record["branch"]
                    && ["status", "code", "reason", "commit"]
                        .iter()
                        .all(|k| b.get(k) == record.get(k).filter(|v| !v.is_null()))
            });
        if same {
            return;
        }
        let mut record = record;
        record["at"] = self.s.now_iso().into();
        self.s.edit_merge(&self.project, "branch", |m| {
            if let Some(branches) = m["branches"].as_array_mut() {
                branches.retain(|b| b["branch"] != record["branch"]);
                branches.push(record);
                let over = branches.len().saturating_sub(MAX_BRANCH_RECORDS);
                branches.drain(..over);
            }
        });
    }

    fn skip(&self, row: &Value, status: &str, code: &str, reason: &str, extra: Value) {
        let branch = str_of(row, "branch");
        let mut record =
            json!({"branch": branch, "status": status, "code": code, "reason": reason});
        if let (Some(record), Value::Object(extra)) = (record.as_object_mut(), extra) {
            record.extend(extra);
        }
        self.note(record);
        let mut line = json!({
            "verb": if status == "held" { "merge.held" } else { "merge.skipped" },
            "decision": "refuse", "reason": format!("{branch}: {reason}"), "reasonCode": code,
            "argsDigest": digest_args(&json!({"branch": branch}))});
        if let Some(tab) = row["sessionId"].as_str() {
            line["tab"] = tab.into();
        }
        self.line(line);
    }

    /// Tells the tab, or leaves the report in the record.
    async fn tell(&self, session: Option<&str>, text: &str) -> &'static str {
        let Some(session) = session else {
            return "recorded";
        };
        let sent = self
            .s
            .send_to_tab(Message {
                project: &self.project,
                session,
                text,
                kind: "instruction",
                grounds: json!([]),
                ledger_id: None,
                edited_by_user: false,
            })
            .await;
        if sent.is_ok() { "sent" } else { "recorded" }
    }

    fn eligibility(&self, row: &Value) -> Option<(&'static str, &'static str, String)> {
        let skip = |code, reason: &str| Some(("skipped", code, reason.to_string()));
        let branch = str_of(row, "branch");
        if branch == self.bounds.target {
            return skip("is-target", "this is the target branch itself");
        }
        let session = str_of(row, "sessionId");
        if row["kind"] != "session" || session.is_empty() {
            return skip(
                "not-a-tab",
                "not a chat tab's branch — only a tab that closed its scope merges on its own",
            );
        }
        let Some(meta) = self.s.meta(&self.project, session) else {
            return skip(
                "no-session",
                "its tab's record is missing, so it cannot be shown to have closed its scope",
            );
        };
        if !json::truthy(meta.get("scopeMetAt")) {
            return skip(
                "scope-not-met",
                "its tab did not close scope-met — the user decides this branch",
            );
        }
        if json::truthy(row.get("dirty")) {
            return skip("dirty", "its worktree has uncommitted changes");
        }
        let merge = self.s.read_merge(&self.project);
        let hold = merge["holds"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|h| h["branch"] == branch)?;
        Some((
            "held",
            "supervisor-hold",
            format!("held by the supervisor: {}", str_of(hold, "reason")),
        ))
    }

    async fn rows(&self) -> Result<Vec<Value>, String> {
        let now = self.s.now_ms();
        Ok(self
            .s
            .followups
            .trees
            .reconcile(&self.work_dir, now)
            .await?
            .into_iter()
            .map(Value::Object)
            .collect())
    }

    async fn branches(&mut self, result: &mut PassResult) -> Result<(), String> {
        let mut decided: HashSet<String> = HashSet::new();
        let waiting = lock(&self.state.waiting).get(&self.project).cloned();
        if let Some(w) = waiting {
            match self.resume_waiting(&w).await? {
                Advance::Merged => result.merged.push(w.branch),
                Advance::Waiting => {
                    result.stopped = Some("waiting".into());
                    return Ok(());
                }
                Advance::Moved => {}
            }
        }
        for _ in 0..500 {
            if let Some(why) = self.ended() {
                self.line(json!({"verb": format!("merge.{why}"), "decision": "drop",
                    "reason": format!("the pass stopped before its next branch: the authorisation was {why}"),
                    "reasonCode": why}));
                result.stopped = Some(why.into());
                return Ok(());
            }
            if self.refused() {
                result.stopped = Some("paused".into());
                return Ok(());
            }
            let mut rows: Vec<Value> = self
                .rows()
                .await?
                .into_iter()
                .filter(|w| w["state"] == "ready" && !decided.contains(str_of(w, "branch")))
                .collect();
            rows.sort_by(|a, b| {
                str_of(a, "createdAt")
                    .cmp(str_of(b, "createdAt"))
                    .then_with(|| js::locale_compare(str_of(a, "branch"), str_of(b, "branch")))
            });
            let Some(row) = rows.into_iter().next() else {
                return Ok(());
            };
            let branch = str_of(&row, "branch").to_string();
            decided.insert(branch.clone());
            if let Some((status, code, reason)) = self.eligibility(&row) {
                self.skip(&row, status, code, &reason, json!({}));
                result.skipped.push(branch);
                continue;
            }
            match self.merge_one(&row).await? {
                Attempt::Merged => result.merged.push(branch),
                Attempt::Skipped | Attempt::Retry => result.skipped.push(branch),
                Attempt::Waiting => {
                    result.stopped = Some("waiting".into());
                    return Ok(());
                }
                Attempt::Stop(why) => {
                    if why == "conflict" {
                        result.skipped.push(branch);
                    }
                    result.stopped = Some(why);
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    async fn merge_one(&self, row: &Value) -> Result<Attempt, String> {
        for attempt in 1..=MERGE_MAX_ATTEMPTS {
            match self.attempt(row, attempt).await? {
                Attempt::Retry => {}
                out => return Ok(out),
            }
        }
        self.skip(
            row,
            "skipped",
            "target-moving",
            &format!(
                "{} moved under the gate {MERGE_MAX_ATTEMPTS} times — the branch waits for the next pass",
                self.bounds.target
            ),
            json!({}),
        );
        Ok(Attempt::Skipped)
    }

    fn stage(&self, branch: &str, stage: &str) {
        let at = self.s.now_iso();
        self.s.edit_merge(&self.project, "running", |m| {
            m["running"] = json!({"branch": branch, "stage": stage, "startedAt": at});
        });
    }

    async fn attempt(&self, row: &Value, attempt: u32) -> Result<Attempt, String> {
        let branch = str_of(row, "branch").to_string();
        let target = self.bounds.target.clone();
        let session = row["sessionId"].as_str().map(str::to_string);
        let with_tab = |mut line: Value| {
            if let Some(tab) = &session {
                line["tab"] = tab.as_str().into();
            }
            line
        };
        let tip = self.tip_of(&target).await?;
        if tip.is_empty() {
            let reason = format!("the target branch \"{target}\" does not exist locally");
            self.note(json!({"branch": branch, "status": "waiting", "code": "target-missing", "reason": reason}));
            self.line(json!({"verb": "merge.refused", "decision": "refuse",
                "reason": format!("{reason} — the pass stops"), "reasonCode": "target-missing"}));
            return Ok(Attempt::Stop("target-missing".into()));
        }
        let branch_tip = self.tip_of(&branch).await?;
        if branch_tip.is_empty() {
            self.skip(
                row,
                "skipped",
                "branch-gone",
                "the branch no longer exists",
                json!({}),
            );
            return Ok(Attempt::Skipped);
        }
        self.stage(&branch, "predicting");
        let holds = self.auth["holds"].as_array().cloned().unwrap_or_default();
        if !holds.is_empty() {
            let range = format!("{tip}...{branch_tip}");
            let diff = self
                .git(
                    &self.work_dir,
                    &["diff", "--name-only", "--no-renames", "-z", &range],
                )
                .await?;
            if diff.status != 0 {
                let reason = "git could not list the branch's files, so the merge window could not be checked";
                self.skip(row, "held", "window", reason, json!({}));
                return Ok(Attempt::Skipped);
            }
            let names: Vec<&str> = diff.stdout.split('\0').filter(|n| !n.is_empty()).collect();
            let now = self.s.now_ms();
            for hold in &holds {
                let glob = str_of(hold, "pathGlob");
                if names.iter().any(|n| setup::matches_include(glob, n))
                    && !inside_window(&hold["window"], now)
                {
                    let zone = str_of(&self.auth, "timeZone");
                    let zone = if zone.is_empty() { "local time" } else { zone };
                    let reason = format!(
                        "touches {glob} — merges only {}–{} ({zone})",
                        str_of(&hold["window"], "from"),
                        str_of(&hold["window"], "to")
                    );
                    self.skip(row, "held", "window", &reason, json!({}));
                    return Ok(Attempt::Skipped);
                }
            }
        }
        let dry = self
            .s
            .followups
            .trees
            .dry_run_merge(&self.work_dir, &tip, &branch_tip)
            .await;
        let conflicts = dry.conflicts.join(", ");
        let found = if conflicts.is_empty() {
            String::new()
        } else {
            format!(" ({conflicts})")
        };
        self.line(with_tab(
            json!({"verb": "merge.predicted", "decision": "act",
            "reason": format!("{branch} into {target}: {}{found}", dry.verdict),
            "reasonCode": format!("predict-{}", dry.verdict),
            "argsDigest": digest_args(&json!({"branch": branch}))}),
        ));
        if dry.verdict == "conflict" {
            let shown: Vec<&str> = dry.conflicts.iter().take(30).map(String::as_str).collect();
            let more = if dry.conflicts.len() > 30 {
                ", …"
            } else {
                ""
            };
            let text = format!(
                "Your branch {branch} conflicts with {target} in: {}{more}. \
                 The standing merge never resolves a conflict, so it did not try; no gate run was spent. Bring {target} into your branch, resolve, and finish again.",
                shown.join(", ")
            );
            let key = (self.project.clone(), branch.clone(), branch_tip, tip);
            let first = lock(&self.state.conflicts).insert(key);
            let n = dry.conflicts.len();
            let s = if n == 1 { "" } else { "s" };
            let reason = format!("would conflict in {n} file{s}");
            if first {
                let reported = self.tell(session.as_deref(), &text).await;
                self.skip(
                    row,
                    "skipped",
                    "conflict",
                    &reason,
                    json!({"prediction": "conflict", "report": text, "reported": reported}),
                );
                // The pass stops at the first conflict it meets.
                return Ok(Attempt::Stop("conflict".into()));
            }
            // Known and reported: left aside.
            return Ok(Attempt::Skipped);
        }
        if dry.verdict == "unknown" {
            self.skip(
                row,
                "skipped",
                "predict-unknown",
                "git could not predict the merge — never guessed",
                json!({"prediction": "unknown"}),
            );
            return Ok(Attempt::Skipped);
        }
        if let Some(command) = self.s.read_queue(&self.project)["guard"]["command"].as_str() {
            let g = shell::run_guard(&self.work_dir, command, shell::GUARD_TIMEOUT).await;
            if !g.ok {
                self.note(json!({"branch": branch, "status": "waiting", "code": "guard",
                    "reason": format!("the guard command held the gate run ({})", g.detail), "prediction": "clean"}));
                self.line(with_tab(json!({"verb": "merge.waiting", "decision": "refuse",
                    "reason": format!("{branch}: the guard command {} — the pass waits for the next event", g.detail),
                    "reasonCode": "guard"})));
                return Ok(Attempt::Stop("guard".into()));
            }
        }
        if let Some(disk) = self.s.disk_refusal(&self.work_dir) {
            self.note(json!({"branch": branch, "status": "waiting", "code": "disk", "reason": disk, "prediction": "clean"}));
            return Ok(Attempt::Stop("disk".into()));
        }
        // Stopped or paused while the guard ran: nothing is made.
        if self.refused() {
            return Ok(Attempt::Stop("paused".into()));
        }
        self.stage(&branch, "merging");
        std::fs::create_dir_all(&self.bounds.scratch_root).map_err(|e| e.to_string())?;
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let scratch = self.bounds.scratch_root.join(format!(
            "{}-{attempt}-{}",
            self.s.now_ms(),
            &unique[..6]
        ));
        let done = self
            .in_scratch(row, &tip, &branch_tip, &scratch, attempt)
            .await;
        match done {
            Ok((Attempt::Waiting, _)) => Ok(Attempt::Waiting),
            Ok((out, commit)) => {
                self.remove_scratch(&scratch).await;
                if let Some(commit) = commit {
                    // Recorded once the scratch tree is gone.
                    self.after_merge(&branch, session.as_deref(), row, &commit, Some(0))
                        .await?;
                }
                Ok(out)
            }
            Err(why) => {
                self.remove_scratch(&scratch).await;
                self.note(json!({"branch": branch, "status": "failed", "code": "pass-error",
                    "reason": format!("the pass failed on this branch: {}", js::slice_to(&why, 300)), "prediction": "clean"}));
                self.line(with_tab(json!({"verb": "merge.error", "decision": "refuse",
                    "reason": format!("{branch}: {}", js::slice_to(&why, 300)), "reasonCode": "pass-error"})));
                Ok(Attempt::Skipped)
            }
        }
    }

    /// The merge, the gate and the move of the target.
    async fn in_scratch(
        &self,
        row: &Value,
        tip: &str,
        branch_tip: &str,
        scratch: &Path,
        attempt: u32,
    ) -> Result<(Attempt, Option<String>), String> {
        let branch = str_of(row, "branch").to_string();
        let target = self.bounds.target.clone();
        let session = row["sessionId"].as_str().map(str::to_string);
        let with_tab = |mut line: Value| {
            if let Some(tab) = &session {
                line["tab"] = tab.as_str().into();
            }
            line
        };
        let at = scratch.to_string_lossy().into_owned();
        let added = self
            .git(&self.work_dir, &["worktree", "add", "--detach", &at, tip])
            .await?;
        if added.status != 0 {
            self.note(json!({"branch": branch, "status": "failed", "code": "scratch-failed",
                "reason": format!("could not make the scratch worktree: {}", tail_of(&added.stderr, 300)), "prediction": "clean"}));
            return Ok((Attempt::Stop("scratch-failed".into()), None));
        }
        let config = setup::read_setup_config(&self.work_dir);
        self.s
            .followups
            .trees
            .prepare_setup(&self.work_dir, &at, &config)
            .await?;
        let message = format!("Merge branch '{branch}' into {target} (MARVIN standing merge)");
        let merged = self
            .git(
                &at,
                &[
                    NO_HOOKS[0],
                    NO_HOOKS[1],
                    "merge",
                    "--no-ff",
                    "-m",
                    &message,
                    branch_tip,
                ],
            )
            .await?;
        if merged.status != 0 {
            let _ = self.git(&at, &["merge", "--abort"]).await;
            let said = format!("{}\n{}", merged.stdout, merged.stderr);
            let text = format!(
                "Your branch {branch} did not merge into {target} although git predicted it would: {}",
                tail_of(js::trim(&said), 800)
            );
            let reported = self.tell(session.as_deref(), &text).await;
            self.note(json!({"branch": branch, "status": "failed", "code": "merge-failed",
                "reason": "the merge failed in the scratch tree — nothing moved", "prediction": "clean",
                "report": text, "reported": reported}));
            self.line(with_tab(json!({"verb": "merge.failed", "decision": "refuse",
                "reason": format!("{branch}: the merge failed in the scratch tree"), "reasonCode": "merge-failed"})));
            return Ok((Attempt::Skipped, None));
        }
        let commit = js::trim(&self.git(&at, &["rev-parse", "HEAD"]).await?.stdout).to_string();
        self.stage(&branch, "gate");
        let until = js::date_parse(str_of(&self.auth, "expiresAt")).unwrap_or(0);
        let allowed = self.auth["timeoutMs"].as_i64().unwrap_or(0);
        let mut ms = allowed.min(until - self.s.now_ms()).max(1000);
        if let Some(limit) = self.s.gate_limit.get() {
            ms = ms.min(i64::try_from(limit.as_millis()).unwrap_or(i64::MAX));
        }
        let gate = shell::run_gate(
            &self.work_dir,
            &at,
            str_of(&self.auth, "gate"),
            Duration::from_millis(ms.unsigned_abs()),
            &self.abort,
        )
        .await;
        let exit = if gate.ok { Some(0) } else { gate.exit_code };
        let said = if gate.ok {
            "exited 0".into()
        } else if gate.timed_out {
            "timed out".into()
        } else if gate.aborted {
            "was stopped".into()
        } else {
            gate.exit_code
                .map_or_else(|| "exited without a code".into(), |c| format!("exited {c}"))
        };
        let code = if gate.ok {
            "gate-ok"
        } else if gate.timed_out {
            "gate-timeout"
        } else if gate.aborted {
            "gate-aborted"
        } else {
            "gate-failed"
        };
        self.line(with_tab(json!({"verb": "merge.gate",
            "decision": if gate.ok { "act" } else { "refuse" },
            "reason": format!("{branch}: the gate {said}"), "reasonCode": code,
            "argsDigest": digest_args(&json!({"branch": branch, "commit": commit}))})));
        let ended = self.ended();
        if !gate.ok && (gate.aborted || ended.is_some()) {
            let how = ended.unwrap_or("ended");
            self.note(json!({"branch": branch, "status": "skipped", "code": "authorisation-ended",
                "reason": format!("the authorisation {how} while the gate ran — it was stopped and nothing moved"),
                "prediction": "clean", "gateExit": exit}));
            return Ok((Attempt::Stop(ended.unwrap_or("revoked").into()), None));
        }
        if !gate.ok {
            let why = if gate.timed_out {
                format!("timed out after {}s", (ms + 500) / 1000)
            } else {
                format!(
                    "exit {}",
                    gate.exit_code
                        .map_or_else(|| "null".into(), |c| c.to_string())
                )
            };
            let text = format!(
                "Your branch {branch} merged into {target} cleanly but the gate failed ({why}); {target} was not moved. The end of its output:\n{}",
                tail_of(&gate.tail, 1500)
            );
            let reported = self.tell(session.as_deref(), &text).await;
            let why = if gate.timed_out {
                "timed out".into()
            } else {
                format!(
                    "exited {}",
                    gate.exit_code
                        .map_or_else(|| "null".into(), |c| c.to_string())
                )
            };
            self.note(
                json!({"branch": branch, "status": "failed", "code": "gate-failed",
                "reason": format!("the gate {why} — {target} was not moved"), "prediction": "clean",
                "gateExit": exit, "commit": commit, "report": text, "reported": reported}),
            );
            return Ok((Attempt::Skipped, None));
        }
        if let Some(why) = ended {
            self.note(
                json!({"branch": branch, "status": "skipped", "code": "authorisation-ended",
                "reason": format!("the authorisation {why} after the gate passed — nothing moved"),
                "prediction": "clean", "gateExit": exit, "commit": commit}),
            );
            return Ok((Attempt::Stop(why.into()), None));
        }
        // Stopped or paused while the gate ran: nothing moves.
        if self.refused() {
            return Ok((Attempt::Stop("paused".into()), None));
        }
        self.stage(&branch, "advancing");
        if self.tip_of(&target).await? != tip {
            self.line(with_tab(json!({"verb": "merge.retry", "decision": "drop",
                "reason": format!("{branch}: {target} moved while the gate ran (attempt {attempt}) — the result is discarded and the branch retried against the new tip"),
                "reasonCode": "target-moved"})));
            return Ok((Attempt::Retry, None));
        }
        let waiting = Waiting {
            branch,
            session,
            commit,
            tip: tip.to_string(),
            scratch: scratch.to_path_buf(),
        };
        Ok(match self.advance(&waiting).await? {
            Advance::Waiting => {
                lock(&self.state.waiting).insert(self.project.clone(), waiting);
                (Attempt::Waiting, None)
            }
            Advance::Moved => (Attempt::Retry, None),
            Advance::Merged => (Attempt::Merged, Some(waiting.commit)),
        })
    }

    /// The folder that has the target checked out, if any. Nothing at all when
    /// git could not list them: that is not "checked out nowhere".
    async fn checkout_of(&self) -> Result<Option<Option<String>>, String> {
        let out = self
            .git(&self.work_dir, &["worktree", "list", "--porcelain"])
            .await?;
        if out.status != 0 {
            return Ok(None);
        }
        let wanted = format!("branch refs/heads/{}", self.bounds.target);
        Ok(Some(out.stdout.split("\n\n").find_map(|block| {
            block.split('\n').any(|l| l == wanted).then(|| {
                block
                    .split('\n')
                    .find_map(|l| l.strip_prefix("worktree "))
                    .map(str::to_string)
            })?
        })))
    }

    /// The tested commit becomes the target: a fast-forward in the checkout
    /// that has it, else the ref moved from the value that was tested.
    async fn advance(&self, w: &Waiting) -> Result<Advance, String> {
        let target = self.bounds.target.clone();
        if self.tip_of(&target).await? != w.tip {
            return Ok(Advance::Moved);
        }
        let wait = |reason: String| {
            self.note(
                json!({"branch": w.branch, "status": "waiting", "code": "checkout-busy",
                "reason": format!("tested and ready — waiting to fast-forward {target}: {reason}"),
                "prediction": "clean", "gateExit": 0, "commit": w.commit}),
            );
            let mut line = json!({"verb": "merge.waiting", "decision": "refuse",
                "reason": format!("{}: the gate passed; the fast-forward of {target} waits — {reason}", w.branch),
                "reasonCode": "checkout-busy"});
            if let Some(tab) = &w.session {
                line["tab"] = tab.as_str().into();
            }
            self.line(line);
            Ok(Advance::Waiting)
        };
        let Some(checkout) = self.checkout_of().await? else {
            return wait("git could not list the worktrees".into());
        };
        if let Some(checkout) = checkout {
            let status = self
                .git(
                    &checkout,
                    &["status", "--porcelain", "--untracked-files=no"],
                )
                .await?;
            // A status that could not be read is not a clean one.
            if status.status != 0 {
                return wait(
                    "git could not say whether that checkout has uncommitted changes".into(),
                );
            }
            if !js::trim(&status.stdout).is_empty() {
                let name = Path::new(&checkout).file_name().map_or_else(
                    || "the checkout".into(),
                    |n| n.to_string_lossy().into_owned(),
                );
                return wait(format!(
                    "{name} that has {target} checked out has uncommitted changes"
                ));
            }
            if let Some(busy) = self
                .s
                .checkout_busy(&self.project, &self.work_dir, &checkout)
            {
                return wait(busy);
            }
            let ff = self
                .git(
                    &checkout,
                    &[NO_HOOKS[0], NO_HOOKS[1], "merge", "--ff-only", &w.commit],
                )
                .await?;
            if ff.status != 0 {
                return wait(format!(
                    "git refused the fast-forward ({})",
                    tail_of(js::trim(&ff.stderr), 200)
                ));
            }
            return Ok(Advance::Merged);
        }
        let name = format!("refs/heads/{target}");
        let moved = self
            .git(&self.work_dir, &["update-ref", &name, &w.commit, &w.tip])
            .await?;
        Ok(if moved.status == 0 {
            Advance::Merged
        } else {
            Advance::Moved
        })
    }

    async fn resume_waiting(&self, w: &Waiting) -> Result<Advance, String> {
        if self.ended().is_some() {
            self.drop_waiting().await;
            return Ok(Advance::Moved);
        }
        let advanced = self.advance(w).await?;
        if matches!(advanced, Advance::Waiting) {
            return Ok(Advance::Waiting);
        }
        self.drop_waiting().await;
        if matches!(advanced, Advance::Moved) {
            self.line(json!({"verb": "merge.retry", "decision": "drop",
                "reason": format!("{}: {} moved while the fast-forward waited — the tested commit is discarded and the branch retried", w.branch, self.bounds.target),
                "reasonCode": "target-moved"}));
            return Ok(Advance::Moved);
        }
        let row = self
            .rows()
            .await?
            .into_iter()
            .find(|r| r["branch"] == w.branch.as_str())
            .unwrap_or_else(|| json!({"branch": w.branch, "sessionId": w.session, "dirty": false}));
        self.after_merge(&w.branch, w.session.as_deref(), &row, &w.commit, Some(0))
            .await?;
        Ok(Advance::Merged)
    }

    /// Closes the tab the branch came from, keeping the branch, and says what
    /// happened.
    async fn after_merge(
        &self,
        branch: &str,
        session: Option<&str>,
        row: &Value,
        commit: &str,
        gate_exit: Option<i32>,
    ) -> Result<(), String> {
        let mut tab = "no tab to close".to_string();
        if let Some(session) = session {
            let meta = self.s.meta(&self.project, session);
            let dirty = self
                .rows()
                .await?
                .into_iter()
                .find(|r| r["branch"] == branch)
                .unwrap_or_else(|| row.clone());
            let dirty = json::truthy(dirty.get("dirty"));
            tab = match &meta {
                None => "tab not found — left as it is".into(),
                Some(m) if json::truthy(m.get("closedAt")) => "tab already closed".into(),
                Some(m) if !json::truthy(m.get("scopeMetAt")) => {
                    "tab left open: its last turn did not close its scope".into()
                }
                Some(_) if dirty => "tab left open: its worktree has uncommitted changes".into(),
                Some(_) => {
                    let body = json!({"projectId": self.project, "marvinSessionId": session, "worktree": "keep"});
                    let reply = self.s.close_tab(json::stringify(&body).as_bytes()).await;
                    if reply.status == 200 {
                        "tab closed (branch kept)".into()
                    } else {
                        let said = json::parse(&String::from_utf8_lossy(&reply.body))
                            .unwrap_or(Value::Null);
                        format!(
                            "tab left open: {}",
                            said["error"].as_str().unwrap_or("could not close")
                        )
                    }
                }
            };
        }
        let target = &self.bounds.target;
        let exit = gate_exit.map_or_else(|| "null".into(), |c| c.to_string());
        self.note(json!({"branch": branch, "status": "merged", "code": "merged",
            "reason": format!("merged into {target} after the gate exited 0"), "prediction": "clean",
            "gateExit": gate_exit, "commit": commit, "tab": tab}));
        let mut line = json!({"verb": "merge.merged", "decision": "act",
            "reason": format!("{branch} merged into {target} at {} (gate exit {exit}); {tab}", js::slice_to(commit, 10)),
            "reasonCode": "merged",
            "argsDigest": digest_args(&json!({"branch": branch, "commit": commit}))});
        if let Some(session) = session {
            line["tab"] = session.into();
        }
        self.line(line);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only strings are judged here; nothing is run.
    #[test]
    fn the_standing_merge_may_only_merge() {
        let bounds = Bounds {
            target: "main".into(),
            scratch_root: PathBuf::from("/s/proj"),
        };
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let (a, b) = (a.as_str(), b.as_str());
        let ok = |argv: &[&str]| argv_violation(argv, &bounds).is_none();
        assert!(ok(&["rev-parse", "HEAD"]));
        assert!(ok(&["worktree", "add", "--detach", "/s/proj/1", a]));
        assert!(ok(&[
            "-c",
            "core.hooksPath=/dev/null",
            "merge",
            "--ff-only",
            a
        ]));
        assert!(ok(&["update-ref", "refs/heads/main", a, b]));
        for argv in [
            &["push", "origin", "main"][..],
            &["fetch"],
            &["tag", "v1"],
            &["reset", "--soft", a],
            &["rebase", "main"],
            &["branch", "-d", "x"],
            &["checkout", "main"],
            &["commit", "-m", "x"],
            &["merge", "main"],
            &["merge", "--no-ff", "-m", "x", "main"],
            &["update-ref", "refs/heads/other", a, b],
            &["update-ref", "refs/heads/main", a],
            &["worktree", "add", "--detach", "/s/proj/../elsewhere", a],
            &["worktree", "remove", "--force", "/s/proj"],
            &["diff", "--output=/tmp/x"],
            &["-c", "core.sshCommand=x", "status"],
            &[],
        ] {
            assert!(!ok(argv), "{argv:?}");
        }
    }

    #[test]
    fn a_window_counts_from_and_not_to_and_may_wrap() {
        let at = |h: i64, m: i64| {
            // An instant whose local time of day is h:m.
            let base = 1_800_000_000_000_i64;
            let local = tz::local_of_utc(base).rem_euclid(86_400_000);
            base - local + (h * 60 + m) * 60_000
        };
        let night = json!({"from": "22:00", "to": "06:00"});
        assert!(inside_window(&night, at(22, 0)));
        assert!(inside_window(&night, at(2, 30)));
        assert!(!inside_window(&night, at(6, 0)));
        let day = json!({"from": "09:00", "to": "17:00"});
        assert!(inside_window(&day, at(9, 0)));
        assert!(!inside_window(&day, at(17, 0)));
    }
}
