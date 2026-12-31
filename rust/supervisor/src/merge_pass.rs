//! The standing merge the user approved (ADR-0134, ADR-0153). Finished branches
//! are merged into their target in a scratch tree, alone or in groups, the
//! target's test runs there, and the target moves only by a fast-forward to the
//! commit that was tested. It never pushes, tags, fetches, resets, deletes a
//! branch, starts CI or takes a merge back: every git command passes
//! [`argv_violation`] first. A conflict goes back to its tab, unless a script
//! the user approved settles it ([`crate::conflicts`]).
//!
//! A branch is called bad only when the target passes its test without it and
//! the branch, alone, fails twice.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::paths::is_safe_project_dir;
use marvin_base::{js, json, tz};
use marvin_followups::supervisor::ledger::digest_args;
use marvin_trees::git::Opts;
use marvin_trees::setup;
use marvin_trees::stop::{cleaning_until, unless_stopped, until_stopped, whole};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::conflicts;
use crate::dispatch::Abort;
use crate::locks::MERGE_LOCK;
use crate::merge::{authorisations, target_for};
use crate::send::Message;
use crate::shell::{self, Outcome};
use crate::stop::STOP_CODE;
use crate::util::{digest, lock, str_of, warn};

pub const MERGE_MAX_ATTEMPTS: u32 = 3;
const GIT_TIMEOUT: Duration = Duration::from_secs(600);
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
const MAX_BRANCH_RECORDS: usize = 50;
/// How long a stopped pass still deletes the files of its scratch tree.
const HALTED_REMOVAL: Duration = Duration::from_millis(500);

/// Where the pass may write: the one target and its own scratch folder.
pub struct Bounds {
    pub target: String,
    pub scratch_root: PathBuf,
}

/// What only the scratch copy may see: a conflict that a script settled.
fn for_scratch_alone(argv: &[&str]) -> bool {
    let args = match argv {
        ["-c", hooks, rest @ ..] if *hooks == NO_HOOKS[1] => rest,
        all => all,
    };
    match args {
        ["add", "--", files @ ..] => !files.is_empty(),
        ["commit", "-m", _] => true,
        _ => false,
    }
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
        ("worktree", ["remove", "--force", at] | ["remove", "--force", "--force", at])
            if under_scratch(at) =>
        {
            None
        }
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

/// A branch on its way in.
#[derive(Clone, Debug)]
struct Member {
    branch: String,
    session: Option<String>,
    /// Its tip, as it was looked at.
    tip: String,
    /// The merge commit it became in the scratch tree.
    commit: String,
    /// The branch and the target it was looked at on, and the test.
    mark: String,
}

/// A tested commit that is ready to become the target.
#[derive(Clone)]
struct Waiting {
    target: String,
    members: Vec<Member>,
    commit: String,
    tip: String,
    scratch: PathBuf,
}

/// What the pass keeps between its runs: for each project, what waits.
#[derive(Default)]
pub struct MergeState {
    waiting: Mutex<HashMap<String, Vec<Waiting>>>,
}

#[derive(Debug, Default)]
pub struct PassResult {
    pub merged: Vec<String>,
    pub skipped: Vec<String>,
    pub stopped: Option<String>,
    /// `ours`, `held` or `none`.
    pub lock: &'static str,
}

enum Look {
    Ready(Member),
    Skip,
    /// It was tested on this very target. It comes again when that has moved.
    Tested,
    /// The pass takes no further branch after this one.
    Stop(String),
}

/// What a test run came to.
enum Tested {
    Good(Waiting),
    Bad {
        members: Vec<Member>,
        gate: Outcome,
        why: String,
        commit: String,
        scratch: PathBuf,
    },
    /// Nothing to test, and that is noted: for this branch, or for none.
    Unfit(Option<String>),
    Stop(String),
}

enum Round {
    /// These are decided for this pass.
    Merged(Vec<String>),
    Skipped(Vec<String>),
    /// Tested, and not judged, because the target is red.
    Resting(Vec<String>),
    /// Look again: the target moved, or a smaller group comes next.
    Again,
    Moved(Vec<String>),
    Stop(String),
}

enum Alone {
    Green,
    Red,
    Stop(String),
}

enum Brought {
    /// Its merge commit.
    In(String),
    /// It conflicts with a branch before it.
    Out,
    Unfit,
    Stop(String),
}

enum Settled {
    Yes,
    /// The files that conflict, if that is what it was.
    No(Vec<String>),
    Stop(String),
}

/// The kind of a candidate that is another line and not a tab's branch.
const LINE: &str = "line";

impl Member {
    fn row(&self) -> Value {
        json!({"branch": self.branch, "sessionId": self.session})
    }
}

fn branches_of(members: &[Member]) -> Vec<String> {
    members.iter().map(|m| m.branch.clone()).collect()
}

/// The branches in words: one by its name, several with their number.
fn names_of(members: &[Member]) -> String {
    let names = branches_of(members).join(", ");
    match members.len() {
        0 | 1 => names,
        n => format!("{n} branches together ({names})"),
    }
}

fn code_of(gate: &Outcome) -> String {
    gate.exit_code
        .map_or_else(|| "null".into(), |c| c.to_string())
}

fn priority(m: &Value, branch: &str) -> bool {
    let all = m["priority"].as_array().into_iter().flatten();
    all.into_iter().any(|p| p["branch"] == branch)
}

enum Advance {
    Merged,
    Waiting,
    Moved,
    /// A branch of it is held: the tested commit is not wanted any more.
    Held,
}

/// The branches that come no more in this run.
#[derive(Default)]
struct Decided {
    gone: HashSet<String>,
    /// Only as long as the target stays where it is.
    resting: HashSet<String>,
}

/// The search for the branch a group failed for. Only sizes are kept: the
/// order of the branches stays, so the next group is a part of the last one.
#[derive(Default)]
struct Hunt {
    /// How many branches the one is among.
    among: usize,
    /// Named by the project's own command: tested last, each alone.
    named: HashSet<String>,
}

impl Hunt {
    fn size(&self, most: usize) -> usize {
        match self.among {
            0 => most,
            n => (n / 2).clamp(1, most),
        }
    }

    fn failed(&mut self, size: usize) {
        self.among = if size > 1 { size } else { 0 };
    }

    fn passed(&mut self, size: usize) {
        self.among = self.among.saturating_sub(size);
    }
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
    /// The project's emergency stop, as it was when the run started.
    halt: Abort,
    /// The authorisation the run started under.
    auth: Value,
}

impl Supervisor {
    /// The first of the authorisations in force.
    pub fn active_authorisation(&self, project: &str) -> Option<Value> {
        self.in_force(project, &self.read_merge(project))
            .into_iter()
            .next()
    }

    /// Ends the authorisations past their time. True when it was this call
    /// that did.
    fn note_merge_expired(&self, project: &str) -> bool {
        let now = self.now_ms();
        let past =
            |a: &Value| js::date_parse(str_of(a, "expiresAt")).is_some_and(|until| now >= until);
        let m = self.read_merge(project);
        authorisations(&m).any(past) && !self.end_merge(project, "expired", past).is_empty()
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

    pub(crate) fn merge_line(&self, project: &str, line: Value) {
        let mut entry = json!({"kind": "control", "by": "marvin", "tab": null, "wakeId": null});
        if let (Some(entry), Value::Object(line)) = (entry.as_object_mut(), line) {
            entry.extend(line);
        }
        self.followups.ledger.append(project, &entry);
    }

    /// A turn that would see its files move under it. It goes by the turns that
    /// run, not by the records: a tab whose record is damaged or missing may
    /// work anywhere, so it counts as busy until its turn ends.
    fn checkout_busy(&self, project: &str, work_dir: &str, checkout: &str) -> Option<String> {
        let main = real(work_dir) == real(checkout);
        // No engine: nothing runs.
        let engine = self.engine()?;
        for turn in engine.turns.live_in(project) {
            if self.is_supervisor_session(&turn.session) {
                continue;
            }
            let short = js::slice_to(&turn.session, 8);
            let Some(m) = self.meta(project, &turn.session) else {
                return Some(format!(
                    "a turn is running in a tab whose record could not be read, so it may be working there (tab {short})"
                ));
            };
            let own = m.get("tree").filter(|t| t["mode"] == "worktree");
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
        let mut run = Run {
            s: self.clone(),
            state: state.clone(),
            project: project.to_string(),
            work_dir,
            bounds: Bounds {
                target: "-".into(),
                scratch_root,
            },
            abort: abort.clone(),
            halt: self.halt(project),
            auth: Value::Null,
        };
        if run.halted() {
            result.stopped = Some(STOP_CODE.into());
            return result;
        }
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
        }
        let m = self.read_merge(project);
        let mut targets = self.in_force(project, &m);
        run.drop_waiting(|w| targets.iter().any(|a| a["target"] == w.target.as_str()))
            .await;
        let unfinished = m["running"]["group"].is_array();
        if targets.is_empty() && !unfinished {
            return result;
        }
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
        let mut done = run.finish_move().await;
        // The target of a priority branch first.
        targets.sort_by_key(|a| !run.has_priority(&m, a));
        if done.is_ok() && !targets.is_empty() {
            done = run.leave_unclaimed(&targets).await;
        }
        for auth in targets {
            if done.is_err() || run.halted() || abort.aborted() {
                break;
            }
            run.bounds.target = str_of(&auth, "target").to_string();
            run.auth = auth;
            match run.branches(&mut result).await {
                Ok(why) => result.stopped = result.stopped.take().or(why),
                Err(why) => done = Err(why),
            }
        }
        if run.halted() {
            // Whatever failed, failed because of the stop.
            self.merge_line(
                project,
                json!({"verb": "merge.stopped", "decision": "drop",
                    "reason": "the emergency stop ended the merge pass; it goes on after the user's release",
                    "reasonCode": STOP_CODE}),
            );
            result.stopped = Some(STOP_CODE.into());
        } else if let Err(why) = &done {
            self.merge_line(
                project,
                json!({"verb": "merge.error", "decision": "refuse",
                    "reason": format!("the merge pass failed: {}", js::slice_to(why, 300)),
                    "reasonCode": "pass-error"}),
            );
            result.stopped = Some("error".into());
        }
        // A move that was made and not recorded is for the next pass.
        let failed = done.is_err() && !run.halted();
        if !(failed && self.read_merge(project)["running"]["group"].is_array()) {
            self.edit_merge(project, "running", |m| m["running"] = Value::Null);
        }
        self.release_lock(project, MERGE_LOCK);
        result
    }
}

impl Run {
    fn refused(&self) -> bool {
        let state = self.s.state(&self.project);
        state["mode"] == "off" || state["paused"] == true
    }

    /// A branch the user put first goes to this target.
    fn has_priority(&self, m: &Value, auth: &Value) -> bool {
        let in_force = self.s.in_force(&self.project, m);
        marvin_trees::worktrees::list_worktrees(&self.work_dir)
            .iter()
            .any(|w| {
                let text = |key: &str| w.get(key).and_then(Value::as_str).unwrap_or_default();
                priority(m, text("branch"))
                    && target_for(&in_force, &m["past"], text("baseRef")) == auth["target"].as_str()
            })
            || auth["carries"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|line| priority(m, line.as_str().unwrap_or_default()))
    }

    fn halted(&self) -> bool {
        self.halt.aborted() || self.s.stopped(&self.project).is_some()
    }

    /// Asked before each step and right before what a step changes.
    fn go_on(&self) -> Result<(), String> {
        if self.halted() {
            return Err("ended by the emergency stop".into());
        }
        Ok(())
    }

    /// One git command, which a stop ends. After a stop there is no answer.
    async fn git(&self, cwd: &str, args: &[&str]) -> Result<GitResult, String> {
        self.go_on()?;
        let out = until_stopped(self.halt.listen(), self.run_git(cwd, args)).await?;
        self.go_on()?;
        Ok(out)
    }

    /// The one command that moves the target. It is asked about right before;
    /// once begun it runs to its end, because half of it would leave the
    /// checkout broken.
    async fn move_target(&self, cwd: &str, args: &[&str]) -> Result<GitResult, String> {
        self.go_on()?;
        whole(self.run_git(cwd, args)).await
    }

    async fn run_git(&self, cwd: &str, args: &[&str]) -> Result<GitResult, String> {
        let in_scratch = Path::new(cwd).parent() == Some(self.bounds.scratch_root.as_path());
        let refusal = if in_scratch && for_scratch_alone(args) {
            None
        } else {
            argv_violation(args, &self.bounds)
        };
        if let Some(why) = refusal {
            return Err(format!(
                "refused a git command the standing merge may not run: {why} — {}",
                js::slice_to(&args.join(" "), 120)
            ));
        }
        let opts = Opts {
            timeout: Some(GIT_TIMEOUT),
            // A status that is ended must not leave a lock in the checkout.
            env: &[("GIT_TERMINAL_PROMPT", "0"), ("GIT_OPTIONAL_LOCKS", "0")],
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
        let remove = ["worktree", "remove", "--force", &at];
        // Twice: also a tree git locked while making it, when it was killed.
        let remove_locked = ["worktree", "remove", "--force", "--force", &at];
        cleaning_until(self.halt.listen(), async {
            let _ = std::fs::remove_dir_all(conflicts::beside(scratch));
            // Not registered (a pass killed before `add` finished), or gone.
            let removed = self.run_git(&self.work_dir, &remove).await;
            if !removed.is_ok_and(|r| r.status == 0) {
                let _ = self.run_git(&self.work_dir, &remove_locked).await;
            }
            // What is left is removed at the next pass's start.
            let left = scratch.to_path_buf();
            let gone = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(left));
            tokio::select! {
                _ = gone => {}
                () = async {
                    self.halt.wait().await;
                    tokio::time::sleep(HALTED_REMOVAL).await;
                } => {}
            }
            let _ = self.run_git(&self.work_dir, &["worktree", "prune"]).await;
        })
        .await;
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

    /// What waits for its target and may still move it stays; the rest goes.
    async fn drop_waiting(&self, stays: impl Fn(&Waiting) -> bool) {
        let gone: Vec<Waiting> = {
            let mut all = lock(&self.state.waiting);
            let Some(mine) = all.get_mut(&self.project) else {
                return;
            };
            let (left, gone) = std::mem::take(mine).into_iter().partition(stays);
            *mine = left;
            if mine.is_empty() {
                all.remove(&self.project);
            }
            gone
        };
        for w in gone {
            self.remove_scratch(&w.scratch).await;
        }
    }

    /// Why the run stops before doing anything more: the authorisation it
    /// works under is no longer the one in force.
    fn ended(&self) -> Option<&'static str> {
        let m = self.s.read_merge(&self.project);
        let target = &self.auth["target"];
        let now = authorisations(&m).find(|a| a["target"] == *target);
        let same = now.is_some_and(|now| {
            now["approvedAt"] == self.auth["approvedAt"] && now["gate"] == self.auth["gate"]
        });
        if self.abort.aborted() || !same {
            return Some("revoked");
        }
        let until = js::date_parse(str_of(&self.auth, "expiresAt"));
        until
            .is_none_or(|until| self.s.now_ms() >= until)
            .then_some("expired")
    }

    /// The target's test as one word. Another command is another test.
    fn test(&self) -> String {
        digest(str_of(&self.auth, "gate"))
    }

    /// The word for a branch that failed where the target passes. It holds when
    /// the target moves: the same commit is not tested again and its tab is not
    /// told again, until the branch, the test or a script changes, or the user
    /// asks for another try.
    fn verdict_on(&self, branch_tip: &str) -> String {
        digest(&format!(
            "blamed {branch_tip} {} {}",
            self.test(),
            self.auth["scripts"]
        ))
    }

    /// Writes a branch's record when it says something new. False: it did not.
    fn note(&self, record: Value) -> bool {
        let current = self.s.read_merge(&self.project);
        let same = current["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| {
                b["branch"] == record["branch"]
                    && ["status", "code", "reason", "commit", "tested"]
                        .iter()
                        .all(|k| b.get(k) == record.get(k).filter(|v| !v.is_null()))
            });
        if same {
            return false;
        }
        let mut record = record;
        record["at"] = self.s.now_iso().into();
        if record.get("target").is_none() {
            record["target"] = self.bounds.target.as_str().into();
        }
        self.s.edit_merge(&self.project, "branch", |m| {
            if let Some(branches) = m["branches"].as_array_mut() {
                branches.retain(|b| b["branch"] != record["branch"]);
                branches.push(record);
                let over = branches.len().saturating_sub(MAX_BRANCH_RECORDS);
                branches.drain(..over);
            }
        });
        true
    }

    /// The same word for each branch of a group.
    fn note_all(&self, members: &[Member], what: &Value) {
        for m in members {
            let mut record = what.clone();
            record["branch"] = m.branch.as_str().into();
            if !m.commit.is_empty() && !record["gateExit"].is_null() {
                record["commit"] = m.commit.as_str().into();
            }
            self.note(record);
        }
    }

    /// The branch does not exist any more. One that was merged is done, and its
    /// record stays.
    fn gone(&self, row: &Value) {
        let m = self.s.read_merge(&self.project);
        let mut all = m["branches"].as_array().into_iter().flatten();
        if !all.any(|b| b["branch"] == row["branch"] && b["status"] == "merged") {
            let reason = "the branch no longer exists";
            self.skip(row, "skipped", "branch-gone", reason, json!({}));
        }
    }

    fn skip(&self, row: &Value, status: &str, code: &str, reason: &str, extra: Value) {
        let branch = str_of(row, "branch");
        let mut record =
            json!({"branch": branch, "status": status, "code": code, "reason": reason});
        if let (Some(record), Value::Object(extra)) = (record.as_object_mut(), extra) {
            record.extend(extra);
        }
        if !self.note(record) {
            return;
        }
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
                bound: None,
            })
            .await;
        if sent.is_ok() { "sent" } else { "recorded" }
    }

    /// A line of the ledger about these branches; about one tab when it is one.
    fn line_of(&self, members: &[Member], mut line: Value) {
        if let [one] = members
            && let Some(tab) = &one.session
        {
            line["tab"] = tab.as_str().into();
        }
        self.line(line);
    }

    fn eligibility(&self, row: &Value) -> Option<(&'static str, &'static str, String)> {
        let skip = |code, reason: &str| Some(("skipped", code, reason.to_string()));
        let branch = str_of(row, "branch");
        if branch == self.bounds.target {
            return skip("is-target", "this is the target branch itself");
        }
        if row["kind"] != LINE {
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
            if let Some(why) = crate::facts::unreviewed(meta.get("unreviewed")) {
                return skip("not-reviewed", &why);
            }
            if json::truthy(row.get("dirty")) {
                return skip("dirty", "its worktree has uncommitted changes");
            }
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
        let all = self.s.followups.trees.reconcile(&self.work_dir, now);
        // Given up, not failed: a failed git call says something about a tree.
        let all = unless_stopped(self.halt.listen(), all).await;
        self.go_on()?;
        Ok(all
            .ok_or("no answer")??
            .into_iter()
            .map(Value::Object)
            .collect())
    }

    /// Finished branches that no target takes, said once each.
    async fn leave_unclaimed(&self, in_force: &[Value]) -> Result<(), String> {
        // One target takes what nobody claims, and there is no ended one.
        let past = self.s.read_merge(&self.project)["past"].clone();
        if in_force.len() == 1 && past.as_array().is_none_or(Vec::is_empty) {
            return Ok(());
        }
        for row in self.rows().await? {
            let base = str_of(&row, "baseRef");
            if row["state"] != "ready"
                || target_for(in_force, &past, base).is_some()
                || self.eligibility(&row).is_some()
            {
                continue;
            }
            let from = if base.is_empty() { "no branch" } else { base };
            let reason =
                format!("cut from {from}, which has no merge target now — the user decides");
            let known = self.s.read_merge(&self.project);
            let known = known["branches"].as_array().into_iter().flatten();
            let said = |b: &Value| b["branch"] == row["branch"] && b["reason"] == reason.as_str();
            if !known.into_iter().any(said) {
                self.skip(
                    &row,
                    "skipped",
                    "no-target",
                    &reason,
                    json!({"target": null}),
                );
            }
        }
        Ok(())
    }

    /// The branches for this target in the order they go: the priority ones,
    /// the tabs' from the oldest on, the lines it carries, and last the ones
    /// the project's own command named.
    async fn candidates(&self, decided: &Decided, hunt: &Hunt) -> Result<Vec<Value>, String> {
        let m = self.s.read_merge(&self.project);
        let in_force = self.s.in_force(&self.project, &m);
        let target = self.bounds.target.as_str();
        let mut rows: Vec<Value> = self
            .rows()
            .await?
            .into_iter()
            .filter(|w| {
                w["state"] == "ready"
                    && target_for(&in_force, &m["past"], str_of(w, "baseRef")) == Some(target)
            })
            .collect();
        for line in self.auth["carries"].as_array().into_iter().flatten() {
            let name = line.as_str().unwrap_or_default();
            let theirs = format!("refs/heads/{name}");
            let ours = format!("refs/heads/{target}");
            let args = ["merge-base", "--is-ancestor", &theirs, &ours];
            let within = self.git(&self.work_dir, &args).await?;
            // 0: nothing new on it. Anything but 1: git could not say.
            if within.status == 1 {
                rows.push(json!({"branch": name, "kind": LINE}));
            }
        }
        rows.retain(|w| {
            let branch = str_of(w, "branch");
            !decided.gone.contains(branch) && !decided.resting.contains(branch)
        });
        let first = |w: &Value| priority(&m, str_of(w, "branch"));
        rows.sort_by(|a, b| {
            let place = |w: &Value| {
                (
                    !first(w),
                    hunt.named.contains(str_of(w, "branch")),
                    w["kind"] == LINE,
                )
            };
            place(a)
                .cmp(&place(b))
                .then_with(|| str_of(a, "createdAt").cmp(str_of(b, "createdAt")))
                .then_with(|| js::locale_compare(str_of(a, "branch"), str_of(b, "branch")))
        });
        for w in &mut rows {
            let branch = str_of(w, "branch").to_string();
            w["alone"] = (first(w) || hunt.named.contains(&branch)).into();
        }
        Ok(rows)
    }

    /// Everything this target takes now.
    async fn branches(&mut self, result: &mut PassResult) -> Result<Option<String>, String> {
        let mut decided = Decided::default();
        let mut hunt = Hunt::default();
        let mut moved = 0;
        let waiting = lock(&self.state.waiting)
            .get(&self.project)
            .and_then(|all| all.iter().find(|w| w.target == self.bounds.target).cloned());
        if let Some(w) = waiting {
            match self.resume_waiting(&w).await? {
                Advance::Merged => result.merged.extend(branches_of(&w.members)),
                Advance::Waiting => return Ok(Some("waiting".into())),
                Advance::Moved | Advance::Held => {}
            }
        }
        for _ in 0..500 {
            self.go_on()?;
            if let Some(why) = self.ended() {
                self.line(json!({"verb": format!("merge.{why}"), "decision": "drop",
                    "reason": format!("the pass stopped before its next branch: the authorisation was {why}"),
                    "reasonCode": why}));
                return Ok(Some(why.into()));
            }
            if self.refused() {
                return Ok(Some("paused".into()));
            }
            let rows = self.candidates(&decided, &hunt).await?;
            if rows.is_empty() {
                return Ok(None);
            }
            let mut at: Vec<String> = Vec::new();
            let round = self
                .round(&rows, &mut decided, &mut hunt, &mut at, result)
                .await;
            if round.is_err() && self.halted() {
                let what = json!({"status": "skipped", "code": STOP_CODE,
                    "reason": "the emergency stop ended the pass on this branch — nothing moved"});
                for branch in at {
                    let mut record = what.clone();
                    record["branch"] = branch.as_str().into();
                    self.note(record);
                    result.skipped.push(branch);
                }
                return Ok(None);
            }
            let (round, stop) = round?;
            match round {
                Round::Merged(all) => {
                    moved = 0;
                    decided.resting.clear();
                    result.merged.extend(all);
                }
                Round::Skipped(all) => {
                    decided.gone.extend(all.iter().cloned());
                    result.skipped.extend(all);
                }
                Round::Resting(all) => {
                    decided.resting.extend(all.iter().cloned());
                    result.skipped.extend(all);
                }
                Round::Again => {}
                Round::Moved(all) => {
                    moved += 1;
                    if moved == MERGE_MAX_ATTEMPTS {
                        moved = 0;
                        for branch in &all {
                            let row = json!({"branch": branch});
                            let reason = format!(
                                "{} moved under the gate {MERGE_MAX_ATTEMPTS} times — the branch waits for the next pass",
                                self.bounds.target
                            );
                            self.skip(&row, "skipped", "target-moving", &reason, json!({}));
                        }
                        decided.gone.extend(all.iter().cloned());
                        result.skipped.extend(all);
                    }
                }
                Round::Stop(why) => return Ok(Some(why)),
            }
            if stop.is_some() {
                return Ok(stop);
            }
        }
        Ok(None)
    }

    /// One group, from the look at each branch to the move of the target. The
    /// second answer: why no further round comes after this one.
    async fn round(
        &self,
        rows: &[Value],
        decided: &mut Decided,
        hunt: &mut Hunt,
        at: &mut Vec<String>,
        result: &mut PassResult,
    ) -> Result<(Round, Option<String>), String> {
        let most = self.auth["group"].as_u64().unwrap_or(1);
        let size = hunt.size(usize::try_from(most).unwrap_or(1));
        let mut group: Vec<Member> = Vec::new();
        let mut stop = None;
        let mut tip = String::new();
        for row in rows {
            if group.len() >= size || (row["alone"] == true && !group.is_empty()) {
                break;
            }
            let branch = str_of(row, "branch").to_string();
            at.push(branch.clone());
            if let Some((status, code, reason)) = self.eligibility(row) {
                // A branch reclaimed while the list was read is in it as one
                // with unknown work.
                if code == "dirty" && self.tip_of(&branch).await?.is_empty() {
                    self.gone(row);
                } else {
                    self.skip(row, status, code, &reason, json!({}));
                }
                decided.gone.insert(branch.clone());
                result.skipped.push(branch);
                at.pop();
                continue;
            }
            if tip.is_empty() {
                tip = self.tip_of(&self.bounds.target).await?;
            }
            if tip.is_empty() {
                let reason = format!(
                    "the target branch \"{}\" does not exist locally",
                    self.bounds.target
                );
                self.note(json!({"branch": branch, "status": "waiting", "code": "target-missing", "reason": reason}));
                self.line(json!({"verb": "merge.refused", "decision": "refuse",
                    "reason": format!("{reason} — the pass stops"), "reasonCode": "target-missing"}));
                return Ok((Round::Stop("target-missing".into()), None));
            }
            match self.look(row, &tip).await? {
                Look::Ready(member) => {
                    group.push(member);
                    if row["alone"] == true {
                        break;
                    }
                }
                Look::Tested => {
                    at.pop();
                    decided.resting.insert(branch);
                }
                look => {
                    at.pop();
                    decided.gone.insert(branch.clone());
                    result.skipped.push(branch);
                    if let Look::Stop(why) = look {
                        stop = Some(why);
                        break;
                    }
                }
            }
        }
        if group.is_empty() {
            return Ok((Round::Again, stop));
        }
        let round = self.try_group(group, &tip, hunt).await?;
        Ok((round, stop))
    }

    /// Asked before each run of the test: the limits of the Mac, the guard, the
    /// disk, and whether the user paused.
    async fn held_back(&self, group: &[Member]) -> Result<Option<String>, String> {
        if let Some(why) = self.s.followups.machine.hold() {
            self.note_all(
                group,
                &json!({"status": "waiting", "code": "machine", "reason": why, "prediction": "clean"}),
            );
            return Ok(Some("machine".into()));
        }
        let held = match self.s.queue_guard(&self.project) {
            Ok(None) => None,
            Ok(Some(command)) => {
                let limit = shell::GUARD_TIMEOUT;
                let g = shell::run_guard(&self.work_dir, &command, limit, &self.halt).await;
                self.go_on()?;
                (!g.ok).then(|| {
                    (
                        format!("the guard command held the gate run ({})", g.detail),
                        format!("the guard command {}", g.detail),
                    )
                })
            }
            Err(why) => Some((why.clone(), why)),
        };
        if let Some((reason, said)) = held {
            self.note_all(
                group,
                &json!({"status": "waiting", "code": "guard", "reason": reason, "prediction": "clean"}),
            );
            self.line_of(
                group,
                json!({"verb": "merge.waiting", "decision": "refuse",
                "reason": format!("{}: {said} — the pass waits for the next event", self.whom(group)),
                "reasonCode": "guard"}),
            );
            return Ok(Some("guard".into()));
        }
        if let Some(disk) = self.s.disk_refusal(&self.work_dir) {
            self.note_all(
                group,
                &json!({"status": "waiting", "code": "disk", "reason": disk, "prediction": "clean"}),
            );
            return Ok(Some("disk".into()));
        }
        // Stopped or paused while the guard ran: nothing is made.
        Ok(self.refused().then(|| "paused".into()))
    }

    fn stage(&self, branches: &[Member], stage: &str) {
        let at = self.s.now_iso();
        let first = branches
            .first()
            .map_or(self.bounds.target.as_str(), |m| &m.branch);
        self.s.edit_merge(&self.project, "running", |m| {
            m["running"] = json!({"branch": first, "stage": stage, "startedAt": at,
                "target": self.bounds.target});
        });
    }

    /// What can be known of a branch without a test: its window, what it
    /// would conflict with, and whether it was tested on this very target.
    async fn look(&self, row: &Value, tip: &str) -> Result<Look, String> {
        let branch = str_of(row, "branch").to_string();
        let target = self.bounds.target.clone();
        let session = row["sessionId"].as_str().map(str::to_string);
        let branch_tip = self.tip_of(&branch).await?;
        if branch_tip.is_empty() {
            self.gone(row);
            return Ok(Look::Skip);
        }
        let member = Member {
            mark: digest(&format!(
                "{branch_tip} {tip} {} {}",
                self.test(),
                self.auth["scripts"]
            )),
            branch,
            session,
            tip: branch_tip,
            commit: String::new(),
        };
        let record = self.s.read_merge(&self.project);
        let mut records = record["branches"].as_array().into_iter().flatten();
        let blamed = self.verdict_on(&member.tip);
        if records.any(|b| {
            b["branch"] == member.branch.as_str()
                && (b["tested"] == member.mark.as_str() || b["tested"] == blamed.as_str())
        }) {
            return Ok(Look::Tested);
        }
        if row["kind"] != LINE
            && let Some(reason) = self.unreviewed(&member, tip).await?
        {
            self.skip(row, "skipped", "not-reviewed", &reason, json!({}));
            return Ok(Look::Skip);
        }
        let one = std::slice::from_ref(&member);
        self.stage(one, "predicting");
        if let Some(reason) = self.outside_window(&member, tip).await? {
            self.skip(row, "held", "window", &reason, json!({}));
            return Ok(Look::Skip);
        }
        let trees = &self.s.followups.trees;
        let dry = trees.dry_run_merge(&self.work_dir, tip, &member.tip);
        let dry = until_stopped(self.halt.listen(), dry).await;
        self.go_on()?;
        let conflicts = dry.conflicts.join(", ");
        let found = if conflicts.is_empty() {
            String::new()
        } else {
            format!(" ({conflicts})")
        };
        self.line_of(
            one,
            json!({"verb": "merge.predicted", "decision": "act",
            "reason": format!("{} into {target}: {}{found}", member.branch, dry.verdict),
            "reasonCode": format!("predict-{}", dry.verdict),
            "argsDigest": digest_args(&json!({"branch": member.branch}))}),
        );
        match dry.verdict {
            "conflict" => {
                let scripts = conflicts::approved(&self.work_dir, &self.auth);
                if conflicts::covering(&scripts, &dry.conflicts).is_some() {
                    return Ok(Look::Ready(member));
                }
                Ok(
                    if self
                        .report_conflict(&member, tip, &dry.conflicts, dry.note())
                        .await
                    {
                        // The pass stops at the first conflict it meets.
                        Look::Stop("conflict".into())
                    } else {
                        Look::Skip
                    },
                )
            }
            "unknown" => {
                self.skip(
                    row,
                    "skipped",
                    "predict-unknown",
                    "git could not predict the merge — never guessed",
                    json!({"prediction": "unknown"}),
                );
                Ok(Look::Skip)
            }
            _ => Ok(Look::Ready(member)),
        }
    }

    /// The branch itself says whether it needed a review: a commit that no
    /// check saw left no mark on the session.
    async fn unreviewed(&self, member: &Member, tip: &str) -> Result<Option<String>, String> {
        let meta = member
            .session
            .as_ref()
            .and_then(|session| self.s.meta(&self.project, session));
        let reviewed = meta.as_ref().and_then(|m| m.get("reviewed"));
        let reviewed = reviewed.unwrap_or(&Value::Null);
        let missing = marvin_hooks::missing_reviews(&self.work_dir, tip, &member.tip, reviewed);
        let missing = unless_stopped(self.halt.listen(), missing).await;
        self.go_on()?;
        Ok(match missing.flatten() {
            Some(missing) => crate::facts::unreviewed(Some(&missing.into())),
            None => Some(
                "git could not list the branch's changes, so whether they needed a review is not known"
                    .into(),
            ),
        })
    }

    async fn outside_window(&self, member: &Member, tip: &str) -> Result<Option<String>, String> {
        let holds = self.auth["holds"].as_array().cloned().unwrap_or_default();
        if holds.is_empty() {
            return Ok(None);
        }
        let range = format!("{tip}...{}", member.tip);
        let args = ["diff", "--name-only", "--no-renames", "-z", &range];
        let diff = self.git(&self.work_dir, &args).await?;
        if diff.status != 0 {
            let reason =
                "git could not list the branch's files, so the merge window could not be checked";
            return Ok(Some(reason.into()));
        }
        let names: Vec<&str> = diff.stdout.split('\0').filter(|n| !n.is_empty()).collect();
        let now = self.s.now_ms();
        let shut = holds.iter().find(|hold| {
            let glob = str_of(hold, "pathGlob");
            names.iter().any(|n| setup::matches_include(glob, n))
                && !inside_window(&hold["window"], now)
        });
        Ok(shut.map(|hold| {
            let zone = str_of(&self.auth, "timeZone");
            let zone = if zone.is_empty() { "local time" } else { zone };
            format!(
                "touches {} — merges only {}–{} ({zone})",
                str_of(hold, "pathGlob"),
                str_of(&hold["window"], "from"),
                str_of(&hold["window"], "to")
            )
        }))
    }

    /// Sends a conflict back to its tab. False: the tab knows this one.
    /// `note` is what a forecast could not know.
    async fn report_conflict(
        &self,
        member: &Member,
        tip: &str,
        files: &[String],
        note: Option<String>,
    ) -> bool {
        let note = note.map(|n| format!(" {n}")).unwrap_or_default();
        let (branch, target) = (&member.branch, &self.bounds.target);
        // Stored: telling the tab starts a turn in it, so not once more after
        // each restart.
        let first = self.s.first_seen(
            &self.project,
            &format!("conflict:{branch}"),
            &format!("{} {tip}", member.tip),
        );
        if !first {
            return false;
        }
        let shown: Vec<&str> = files.iter().take(30).map(String::as_str).collect();
        let more = if files.len() > 30 { ", …" } else { "" };
        let text = format!(
            "Your branch {branch} conflicts with {target} in: {}{more}. \
             The standing merge never resolves a conflict, so it did not try; no gate run was spent. Bring {target} into your branch, resolve, and finish again.{note}",
            shown.join(", ")
        );
        let n = files.len();
        let s = if n == 1 { "" } else { "s" };
        let reported = self.tell(member.session.as_deref(), &text).await;
        self.skip(
            &member.row(),
            "skipped",
            "conflict",
            &format!("would conflict in {n} file{s}"),
            json!({"prediction": "conflict", "report": text, "reported": reported, "tested": member.mark}),
        );
        true
    }

    /// Tests a group and draws the conclusion.
    async fn try_group(
        &self,
        group: Vec<Member>,
        tip: &str,
        hunt: &mut Hunt,
    ) -> Result<Round, String> {
        let (members, gate, why, commit, scratch) = match self.tested(&group, tip).await? {
            Tested::Good(w) => return self.take(w, hunt).await,
            Tested::Stop(why) => return Ok(Round::Stop(why)),
            Tested::Unfit(Some(branch)) => return Ok(Round::Skipped(vec![branch])),
            Tested::Unfit(None) if group.len() > 1 => {
                hunt.failed(group.len());
                return Ok(Round::Again);
            }
            Tested::Unfit(None) => {
                hunt.failed(1);
                return Ok(Round::Skipped(branches_of(&group)));
            }
            Tested::Bad {
                members,
                gate,
                why,
                commit,
                scratch,
            } => (members, gate, why, commit, scratch),
        };
        // Asked while the failed copy is still there.
        let named_ones = if members.len() > 1 && hunt.named.is_empty() {
            self.ask_culprit(&members, &scratch).await
        } else {
            HashSet::new()
        };
        self.remove_scratch(&scratch).await;
        self.go_on()?;
        match self.target_alone(tip).await? {
            Alone::Green => {}
            Alone::Stop(why) => return Ok(Round::Stop(why)),
            Alone::Red => {
                let reason = format!(
                    "{} fails its own test without this branch, so the branch is not judged",
                    self.bounds.target
                );
                for m in &members {
                    self.note(
                        json!({"branch": m.branch, "status": "waiting", "code": "target-red",
                        "reason": reason, "prediction": "clean", "tested": m.mark}),
                    );
                }
                hunt.failed(1);
                return Ok(Round::Resting(branches_of(&members)));
            }
        }
        if members.len() > 1 {
            if named_ones.is_empty() {
                hunt.failed(members.len());
            } else {
                hunt.named = named_ones;
            }
            return Ok(Round::Again);
        }
        // One failure is no verdict.
        let (gate, why, commit) = match self.tested(&members, tip).await? {
            Tested::Good(w) => {
                let line = json!({"verb": "merge.unsteady", "decision": "act",
                    "reason": format!("{}: the gate failed ({why}) and passed on the second try", names_of(&members)),
                    "reasonCode": "gate-unsteady"});
                self.line_of(&members, line);
                return self.take(w, hunt).await;
            }
            Tested::Stop(why) => return Ok(Round::Stop(why)),
            Tested::Unfit(_) => (gate, why, commit),
            Tested::Bad {
                gate,
                why,
                commit,
                scratch,
                ..
            } => {
                self.remove_scratch(&scratch).await;
                (gate, why, commit)
            }
        };
        hunt.failed(1);
        for m in &members {
            self.blame(m, &gate, &why, &commit).await;
        }
        Ok(Round::Skipped(branches_of(&members)))
    }

    /// The target passes without the branch, and the branch failed twice.
    async fn blame(&self, m: &Member, gate: &Outcome, why: &str, commit: &str) {
        let target = &self.bounds.target;
        self.line_of(
            std::slice::from_ref(m),
            json!({"verb": "merge.failed", "decision": "refuse",
                "reason": format!("{}: the gate failed twice ({why}) and passes on {target} alone", m.branch),
                "reasonCode": "gate-failed"}),
        );
        let text = format!(
            "Your branch {} merged into {target} cleanly but the gate failed ({why}) twice, and it passes on {target} alone; {target} was not moved. The end of its output:\n{}",
            m.branch,
            tail_of(&gate.tail, 1500)
        );
        let reported = self.tell(m.session.as_deref(), &text).await;
        let how = if gate.timed_out {
            "timed out".to_string()
        } else {
            format!("exited {}", code_of(gate))
        };
        self.note(
            json!({"branch": m.branch, "status": "failed", "code": "gate-failed",
            "reason": format!("the gate {how} — {target} was not moved"), "prediction": "clean",
            "gateExit": gate.exit_code, "commit": commit, "report": text,
            "reported": reported, "tested": self.verdict_on(&m.tip)}),
        );
    }

    /// Which of a failed group the project's own command names. It is asked
    /// once for a group, and an answer that names nobody or everybody is none.
    async fn ask_culprit(&self, members: &[Member], scratch: &Path) -> HashSet<String> {
        let command = str_of(&self.auth, "culprit");
        if command.is_empty() {
            return HashSet::new();
        }
        let list: Vec<String> = members
            .iter()
            .map(|m| format!("{} {}", m.branch, m.commit))
            .collect();
        let at = scratch.to_string_lossy();
        let ends = (self.test_limit(), &self.abort, &self.halt);
        let answer = shell::run_culprit(&self.work_dir, &at, command, &list.join("\n"), ends).await;
        let said: HashSet<&str> = answer.tail.lines().map(str::trim).collect();
        let found: HashSet<String> = members
            .iter()
            .map(|m| m.branch.clone())
            .filter(|b| said.contains(b.as_str()))
            .collect();
        let some = !found.is_empty() && found.len() < members.len();
        let mut sorted: Vec<&str> = found.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        self.line(
            json!({"verb": "merge.culprit", "decision": if some { "act" } else { "drop" },
            "reason": if some {
                format!("the project's command names {}; it is tested alone", sorted.join(", "))
            } else {
                "the project's command named no branch of the group; the group is halved".into()
            },
            "reasonCode": if some { "named" } else { "not-named" }}),
        );
        if some { found } else { HashSet::new() }
    }

    /// Whether the target passes its test without any branch. Asked once for
    /// each state of the target and of its test.
    async fn target_alone(&self, tip: &str) -> Result<Alone, String> {
        let test = self.test();
        let m = self.s.read_merge(&self.project);
        let target = self.bounds.target.as_str();
        let known =
            m["known"].as_array().into_iter().flatten().find(|k| {
                k["target"] == target && k["commit"] == tip && k["test"] == test.as_str()
            });
        if let Some(known) = known {
            return Ok(if known["ok"] == true {
                Alone::Green
            } else {
                Alone::Red
            });
        }
        match self.tested(&[], tip).await? {
            Tested::Good(w) => {
                self.remove_scratch(&w.scratch).await;
                self.learn(tip, None);
                Ok(Alone::Green)
            }
            Tested::Bad {
                gate, why, scratch, ..
            } => {
                self.remove_scratch(&scratch).await;
                let reason = format!("{target} fails its own test, without any branch ({why})");
                self.learn(tip, Some((&reason, &tail_of(&gate.tail, 1500))));
                self.line(json!({"verb": "merge.target-red", "decision": "refuse",
                    "reason": format!("{reason} — no branch is blamed"), "reasonCode": "target-red"}));
                Ok(Alone::Red)
            }
            Tested::Unfit(_) => Err("the target could not be tested alone".into()),
            Tested::Stop(why) => Ok(Alone::Stop(why)),
        }
    }

    /// What is known of the target at `commit`; `red` says why it fails.
    fn learn(&self, commit: &str, red: Option<(&str, &str)>) {
        let target = self.bounds.target.as_str();
        let mut known = json!({"target": target, "commit": commit, "test": self.test(),
            "ok": red.is_none(), "at": self.s.now_iso()});
        if let Some((reason, report)) = red {
            known["reason"] = reason.into();
            known["report"] = report.into();
        }
        self.s.edit_merge(&self.project, "branch", |m| {
            if let Some(all) = m["known"].as_array_mut() {
                all.retain(|k| k["target"] != target);
                all.push(known);
            }
        });
    }

    fn test_limit(&self) -> Duration {
        let until = js::date_parse(str_of(&self.auth, "expiresAt")).unwrap_or(0);
        let allowed = self.auth["timeoutMs"].as_i64().unwrap_or(0);
        let mut ms = allowed.min(until - self.s.now_ms()).max(1000);
        if let Some(limit) = self.s.gate_limit.get() {
            ms = ms.min(i64::try_from(limit.as_millis()).unwrap_or(i64::MAX));
        }
        Duration::from_millis(ms.unsigned_abs())
    }

    /// Merges the branches one after the other in a scratch tree of the target
    /// and runs the test there. None at all: the target alone. The tree is
    /// left for a good or a bad result.
    async fn tested(&self, group: &[Member], tip: &str) -> Result<Tested, String> {
        if let Some(why) = self.held_back(group).await? {
            return Ok(Tested::Stop(why));
        }
        self.stage(group, "merging");
        std::fs::create_dir_all(&self.bounds.scratch_root).map_err(|e| e.to_string())?;
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("{}-{}", self.s.now_ms(), &unique[..6]);
        let scratch = self.bounds.scratch_root.join(name);
        let done = self.in_scratch(group, tip, &scratch).await;
        if let Ok(Tested::Good(_) | Tested::Bad { .. }) = done {
            return done;
        }
        self.remove_scratch(&scratch).await;
        let Err(why) = done else {
            return done;
        };
        self.go_on()?;
        let why = js::slice_to(&why, 300);
        self.line_of(
            group,
            json!({"verb": "merge.error", "decision": "refuse",
                "reason": format!("{}: {why}", self.whom(group)), "reasonCode": "pass-error"}),
        );
        // Of several, nobody knows for whom it failed.
        if let [_] = group {
            self.note_all(
                group,
                &json!({"status": "failed", "code": "pass-error",
                    "reason": format!("the pass failed on this branch: {why}"), "prediction": "clean"}),
            );
        }
        Ok(Tested::Unfit(None))
    }

    fn whom(&self, group: &[Member]) -> String {
        if group.is_empty() {
            format!("{} alone", self.bounds.target)
        } else {
            names_of(group)
        }
    }

    async fn in_scratch(
        &self,
        group: &[Member],
        tip: &str,
        scratch: &Path,
    ) -> Result<Tested, String> {
        let target = self.bounds.target.clone();
        let at = scratch.to_string_lossy().into_owned();
        let added = self
            .git(&self.work_dir, &["worktree", "add", "--detach", &at, tip])
            .await?;
        if added.status != 0 {
            self.note_all(group, &json!({"status": "waiting", "code": "scratch-failed",
                "reason": format!("could not make the scratch worktree: {}", tail_of(&added.stderr, 300)), "prediction": "clean"}));
            return Ok(Tested::Stop("scratch-failed".into()));
        }
        let mut members: Vec<Member> = Vec::new();
        for m in group {
            match self.bring_in(m, &at, members.is_empty(), tip).await? {
                Brought::In(commit) => members.push(Member {
                    commit,
                    ..m.clone()
                }),
                // It waits for a round of its own.
                Brought::Out => {}
                Brought::Unfit => return Ok(Tested::Unfit(Some(m.branch.clone()))),
                Brought::Stop(why) => return Ok(Tested::Stop(why)),
            }
        }
        // After the merges, so that a script sees the project's files alone.
        let config = setup::read_setup_config(&self.work_dir);
        let trees = &self.s.followups.trees;
        let setup = trees.prepare_setup(&self.work_dir, &at, &config);
        until_stopped(self.halt.listen(), setup).await?;
        let commit = members.last().map_or(tip, |m| &m.commit).to_string();
        self.stage(&members, "gate");
        let limit = self.test_limit();
        let gate = shell::run_gate(
            &self.work_dir,
            &at,
            str_of(&self.auth, "gate"),
            limit,
            &self.abort,
            &self.halt,
        )
        .await;
        self.go_on()?;
        let exit = if gate.ok { Some(0) } else { gate.exit_code };
        let (code, said) = if gate.ok {
            ("gate-ok", "exited 0".into())
        } else if gate.timed_out {
            ("gate-timeout", "timed out".into())
        } else if gate.aborted {
            ("gate-aborted", "was stopped".into())
        } else {
            let said = gate
                .exit_code
                .map_or_else(|| "exited without a code".into(), |c| format!("exited {c}"));
            ("gate-failed", said)
        };
        self.line_of(
            &members,
            json!({"verb": "merge.gate", "decision": if gate.ok { "act" } else { "refuse" },
                "reason": format!("{}: the gate {said}", self.whom(&members)), "reasonCode": code,
                "argsDigest": digest_args(&json!({"branch": branches_of(&members), "commit": commit}))}),
        );
        let ended = self.ended();
        if ended.is_some() || gate.aborted {
            let how = ended.unwrap_or("revoked");
            let when = if gate.ok {
                "after the gate passed — nothing moved"
            } else {
                "while the gate ran — it was stopped and nothing moved"
            };
            self.note_all(&members, &json!({"status": "skipped", "code": "authorisation-ended",
                "reason": format!("the authorisation {how} {when}"), "prediction": "clean", "gateExit": exit}));
            return Ok(Tested::Stop(how.into()));
        }
        // Stopped or paused while the gate ran: nothing moves.
        if self.refused() {
            return Ok(Tested::Stop("paused".into()));
        }
        if gate.ok {
            return Ok(Tested::Good(Waiting {
                target,
                members,
                commit,
                tip: tip.to_string(),
                scratch: scratch.to_path_buf(),
            }));
        }
        let why = if gate.timed_out {
            format!("timed out after {}s", (limit.as_millis() + 500) / 1000)
        } else {
            format!("exit {}", code_of(&gate))
        };
        Ok(Tested::Bad {
            members,
            gate,
            why,
            commit,
            scratch: scratch.to_path_buf(),
        })
    }

    /// One branch into the scratch tree, as a merge commit of its own. `first`:
    /// nothing but the target is there yet.
    async fn bring_in(
        &self,
        m: &Member,
        at: &str,
        first: bool,
        tip: &str,
    ) -> Result<Brought, String> {
        let target = &self.bounds.target;
        let message = format!(
            "Merge branch '{}' into {target} (MARVIN standing merge)",
            m.branch
        );
        let args = [
            NO_HOOKS[0],
            NO_HOOKS[1],
            "merge",
            "--no-ff",
            "-m",
            &message,
            &m.tip,
        ];
        let merged = self.git(at, &args).await?;
        if merged.status != 0 {
            let settled = self.settle_conflict(m, at, &message).await?;
            if let Settled::Stop(why) = settled {
                return Ok(Brought::Stop(why));
            }
            if let Settled::No(files) = settled {
                let _ = self.git(at, &["merge", "--abort"]).await;
                if !first {
                    return Ok(Brought::Out);
                }
                if !files.is_empty() {
                    self.report_conflict(m, tip, &files, None).await;
                    return Ok(Brought::Unfit);
                }
                self.odd_failure(m, &merged).await;
                return Ok(Brought::Unfit);
            }
        }
        let head = self.git(at, &["rev-parse", "HEAD"]).await?;
        Ok(Brought::In(js::trim(&head.stdout).to_string()))
    }

    async fn odd_failure(&self, m: &Member, merged: &GitResult) {
        let target = &self.bounds.target;
        let said = format!("{}\n{}", merged.stdout, merged.stderr);
        let text = format!(
            "Your branch {} did not merge into {target} although git predicted it would: {}",
            m.branch,
            tail_of(js::trim(&said), 800)
        );
        let reported = self.tell(m.session.as_deref(), &text).await;
        self.note(
            json!({"branch": m.branch, "status": "failed", "code": "merge-failed",
            "reason": "the merge failed in the scratch tree — nothing moved", "prediction": "clean",
            "report": text, "reported": reported}),
        );
        self.line_of(std::slice::from_ref(m), json!({"verb": "merge.failed", "decision": "refuse",
            "reason": format!("{}: the merge failed in the scratch tree", m.branch), "reasonCode": "merge-failed"}));
    }

    /// Everything that differs from the last commit, ignored files too: a line
    /// for each, its state and its name.
    async fn differs(&self, at: &str) -> Result<Vec<(String, String)>, String> {
        let args = [
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored",
        ];
        let out = self.git(at, &args).await?;
        if out.status != 0 {
            return Err("git could not say what differs in the scratch tree".into());
        }
        let lines = out.stdout.split('\0').filter(|l| l.len() > 3);
        Ok(lines
            .map(|l| (l[..2].to_string(), l[3..].to_string()))
            .collect())
    }

    /// Lets the approved scripts settle the conflict that is in the scratch
    /// tree, and commits the merge.
    async fn settle_conflict(
        &self,
        m: &Member,
        at: &str,
        message: &str,
    ) -> Result<Settled, String> {
        let before = self.differs(at).await?;
        let (both, rest): (Vec<_>, Vec<_>) = before
            .into_iter()
            .partition(|(state, _)| state == "UU" || state == "AA");
        let files: Vec<String> = both.into_iter().map(|(_, file)| file).collect();
        let tree = Path::new(at);
        let odd = rest.iter().any(|(s, _)| s.contains('U') || s == "DD")
            || files
                .iter()
                .any(|f| !std::fs::symlink_metadata(tree.join(f)).is_ok_and(|meta| meta.is_file()));
        let scripts = conflicts::approved(&self.work_dir, &self.auth);
        let Some(jobs) = conflicts::covering(&scripts, &files).filter(|_| !odd) else {
            return Ok(Settled::No(files));
        };
        let one = std::slice::from_ref(m);
        for (script, its) in jobs {
            let (abort, halt) = (&self.abort, &self.halt);
            let done = conflicts::run(script, tree, &its, &self.s.data.0, abort, halt).await;
            self.go_on()?;
            // Only the files it was asked for may differ now.
            let mut after = self.differs(at).await?;
            after.retain(|(_, file)| !files.contains(file));
            if after != rest {
                let touched: Vec<&str> = after
                    .iter()
                    .filter(|e| !rest.contains(e))
                    .chain(rest.iter().filter(|e| !after.contains(e)))
                    .map(|(_, file)| file.as_str())
                    .take(5)
                    .collect();
                let why = format!("it changed {}, which it does not list", touched.join(", "));
                self.put_aside(&script.path, &why);
                self.line_of(one, json!({"verb": "merge.script-refused", "decision": "refuse",
                    "reason": format!("{}: the conflict script {} was stopped: {why} — it is not run again until the user approves it again", m.branch, script.path),
                    "reasonCode": "script-overreach"}));
                self.note(
                    json!({"branch": m.branch, "status": "waiting", "code": "conflict-script",
                    "reason": format!("the conflict script {} was put aside: {why}", script.path)}),
                );
                return Ok(Settled::Stop("conflict-script".into()));
            }
            let left = its.iter().find(|f| !conflicts::settled(&tree.join(f)));
            if !done.ok || left.is_some() {
                let why = left.filter(|_| done.ok).map_or_else(
                    || format!("it failed ({})", done.detail),
                    |f| format!("{f} still has a conflict"),
                );
                self.line_of(one, json!({"verb": "merge.script-failed", "decision": "drop",
                    "reason": format!("{}: the conflict script {} did not settle it: {why}", m.branch, script.path),
                    "reasonCode": "script-failed"}));
                return Ok(Settled::No(files));
            }
            self.line_of(one, json!({"verb": "merge.script", "decision": "act",
                "reason": format!("{}: the conflict script {} settled {}", m.branch, script.path, its.join(", ")),
                "reasonCode": "script-settled"}));
        }
        let mut add = vec!["add", "--"];
        add.extend(files.iter().map(String::as_str));
        let added = self.git(at, &add).await?;
        let args = [NO_HOOKS[0], NO_HOOKS[1], "commit", "-m", message];
        if added.status != 0 || self.git(at, &args).await?.status != 0 {
            return Ok(Settled::No(files));
        }
        Ok(Settled::Yes)
    }

    /// The script is not run again until the user approves it once more.
    fn put_aside(&self, path: &str, why: &str) {
        let at = self.s.now_iso();
        let target = &self.auth["target"];
        self.s.edit_merge(&self.project, "branch", |m| {
            let (first, others) = (m["authorisation"].take(), m["others"].take());
            let mut all = vec![first];
            all.extend(others.as_array().cloned().unwrap_or_default());
            for a in all.iter_mut().filter(|a| a["target"] == *target) {
                for s in a["scripts"].as_array_mut().into_iter().flatten() {
                    if s["path"] == path {
                        s["stopped"] = json!({"at": at, "why": why});
                    }
                }
            }
            m["others"] = all.split_off(1).into();
            m["authorisation"] = all.remove(0);
        });
    }

    /// A tested commit becomes the target, or waits for its checkout.
    async fn take(&self, w: Waiting, hunt: &mut Hunt) -> Result<Round, String> {
        let done = self.advance(&w).await;
        match done {
            Ok(Advance::Waiting) => {
                lock(&self.state.waiting)
                    .entry(self.project.clone())
                    .or_default()
                    .push(w);
                Ok(Round::Stop("waiting".into()))
            }
            Ok(Advance::Moved) => {
                self.remove_scratch(&w.scratch).await;
                self.line_of(&w.members, json!({"verb": "merge.retry", "decision": "drop",
                    "reason": format!("{}: {} moved while the gate ran — the result is discarded and tried again on the new tip", names_of(&w.members), w.target),
                    "reasonCode": "target-moved"}));
                Ok(Round::Moved(branches_of(&w.members)))
            }
            Ok(Advance::Held) => {
                self.remove_scratch(&w.scratch).await;
                Ok(Round::Again)
            }
            Ok(Advance::Merged) => {
                hunt.passed(w.members.len());
                // Recorded once the scratch tree is gone.
                self.remove_scratch(&w.scratch).await;
                self.after_merge(&w.members, &w.commit).await?;
                Ok(Round::Merged(branches_of(&w.members)))
            }
            Err(why) => {
                self.remove_scratch(&w.scratch).await;
                Err(why)
            }
        }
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
        self.stage(&w.members, "advancing");
        if self.tip_of(&target).await? != w.tip {
            return Ok(Advance::Moved);
        }
        if self.drop_held(w) {
            return Ok(Advance::Held);
        }
        let wait_for = |code: &str, reason: String| {
            self.note_all(
                &w.members,
                &json!({"status": "waiting", "code": code,
                "reason": format!("tested and ready — waiting to fast-forward {target}: {reason}"),
                "prediction": "clean", "gateExit": 0}),
            );
            self.line_of(&w.members, json!({"verb": "merge.waiting", "decision": "refuse",
                "reason": format!("{}: the gate passed; the fast-forward of {target} waits — {reason}", names_of(&w.members)),
                "reasonCode": code}));
            Ok(Advance::Waiting)
        };
        let wait = |reason: String| wait_for("checkout-busy", reason);
        let Some(checkout) = self.checkout_of().await? else {
            return wait("git could not list the worktrees".into());
        };
        if let Some(checkout) = &checkout {
            let status = self
                .git(checkout, &["status", "--porcelain", "--untracked-files=no"])
                .await?;
            // A status that could not be read is not a clean one.
            if status.status != 0 {
                return wait(
                    "git could not say whether that checkout has uncommitted changes".into(),
                );
            }
            if !js::trim(&status.stdout).is_empty() {
                let name = Path::new(checkout).file_name().map_or_else(
                    || "the checkout".into(),
                    |n| n.to_string_lossy().into_owned(),
                );
                return wait(format!(
                    "{name} that has {target} checked out has uncommitted changes"
                ));
            }
            if let Some(busy) = self
                .s
                .checkout_busy(&self.project, &self.work_dir, checkout)
            {
                return wait(busy);
            }
        }
        // Asked again where it counts: a test ends, and a tested commit waits,
        // long after its branches were looked at.
        for m in &w.members {
            if let Some(reason) = self.outside_window(m, &w.tip).await? {
                return wait_for("window", format!("{} {reason}", m.branch));
            }
        }
        if self.drop_held(w) {
            return Ok(Advance::Held);
        }
        self.write_down(w)?;
        if let Some(checkout) = checkout {
            let ff = self
                .move_target(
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
            .move_target(&self.work_dir, &["update-ref", &name, &w.commit, &w.tip])
            .await?;
        Ok(if moved.status == 0 {
            Advance::Merged
        } else {
            Advance::Moved
        })
    }

    /// The supervisor held one of its branches since it was looked at: said,
    /// and the others are tested again without that one.
    fn drop_held(&self, w: &Waiting) -> bool {
        let m = self.s.read_merge(&self.project);
        let mut holds = m["holds"].as_array().into_iter().flatten();
        let held = holds.find(|h| w.members.iter().any(|m| h["branch"] == m.branch.as_str()));
        let Some(held) = held else { return false };
        self.line_of(&w.members, json!({"verb": "merge.retry", "decision": "drop",
            "reason": format!("{}: the gate passed, but {} is held by the supervisor ({}) — the tested commit is discarded and {} was not moved",
                names_of(&w.members), str_of(held, "branch"), str_of(held, "reason"), w.target),
            "reasonCode": "supervisor-hold"}));
        true
    }

    /// What is about to move, before it does: a pass killed from here on leaves
    /// the next one enough to finish the records and the tabs.
    fn write_down(&self, w: &Waiting) -> Result<(), String> {
        let group: Vec<Value> = w
            .members
            .iter()
            .map(|m| json!({"branch": m.branch, "session": m.session, "commit": m.commit}))
            .collect();
        self.s.update_merge(&self.project, "running", |m| {
            m["running"]["group"] = group.into();
            m["running"]["commit"] = w.commit.as_str().into();
            Ok(())
        })
    }

    /// Finishes a move that a killed pass wrote down, if it was made.
    async fn finish_move(&mut self) -> Result<(), String> {
        let running = self.s.read_merge(&self.project)["running"].clone();
        let (Some(group), Some(target)) = (running["group"].as_array(), running["target"].as_str())
        else {
            return Ok(());
        };
        self.bounds.target = target.into();
        let commit = str_of(&running, "commit");
        let name = format!("refs/heads/{target}");
        let args = ["merge-base", "--is-ancestor", commit, &name];
        if !sha(commit) || self.git(&self.work_dir, &args).await?.status != 0 {
            return Ok(());
        }
        let known = self.s.read_merge(&self.project);
        let done = |m: &Member| {
            let all = known["branches"].as_array().into_iter().flatten();
            all.into_iter().any(|b| {
                b["branch"] == m.branch.as_str()
                    && b["status"] == "merged"
                    && b["commit"] == m.commit.as_str()
            })
        };
        let left: Vec<Member> = group
            .iter()
            .map(|m| Member {
                branch: str_of(m, "branch").into(),
                session: m["session"].as_str().map(str::to_string),
                tip: String::new(),
                commit: str_of(m, "commit").into(),
                mark: String::new(),
            })
            .filter(|m| !done(m))
            .collect();
        self.after_merge(&left, commit).await
    }

    async fn resume_waiting(&self, w: &Waiting) -> Result<Advance, String> {
        let this = |other: &Waiting| other.commit != w.commit;
        if self.ended().is_some() {
            self.drop_waiting(this).await;
            return Ok(Advance::Moved);
        }
        let advanced = self.advance(w).await?;
        if matches!(advanced, Advance::Waiting) {
            return Ok(Advance::Waiting);
        }
        self.drop_waiting(this).await;
        if matches!(advanced, Advance::Held) {
            return Ok(Advance::Held);
        }
        if matches!(advanced, Advance::Moved) {
            self.line(json!({"verb": "merge.retry", "decision": "drop",
                "reason": format!("{}: {} moved while the fast-forward waited — the tested commit is discarded and the branch retried", names_of(&w.members), self.bounds.target),
                "reasonCode": "target-moved"}));
            return Ok(Advance::Moved);
        }
        self.after_merge(&w.members, &w.commit).await?;
        Ok(Advance::Merged)
    }

    /// Closes the tabs the branches came from, keeping the branches, and says
    /// what happened.
    async fn after_merge(&self, members: &[Member], tested: &str) -> Result<(), String> {
        self.learn(tested, None);
        let rows = match self.rows().await {
            Err(why) if !self.halted() => return Err(why),
            rows => rows.unwrap_or_default(),
        };
        for m in members {
            let dirty = rows
                .iter()
                .find(|r| r["branch"] == m.branch.as_str())
                .is_some_and(|r| json::truthy(r.get("dirty")));
            let tab = match &m.session {
                None => "no tab to close".to_string(),
                Some(session) => self.close(session, dirty).await,
            };
            let target = &self.bounds.target;
            self.note(json!({"branch": m.branch, "status": "merged", "code": "merged",
                "reason": format!("merged into {target} after the gate exited 0"), "prediction": "clean",
                "gateExit": 0, "commit": m.commit, "tab": tab}));
            let one = std::slice::from_ref(m);
            self.line_of(one, json!({"verb": "merge.merged", "decision": "act",
                "reason": format!("{} merged into {target} at {} (gate exit 0); {tab}", m.branch, js::slice_to(&m.commit, 10)),
                "reasonCode": "merged",
                "argsDigest": digest_args(&json!({"branch": m.branch, "commit": m.commit}))}));
        }
        let m = self.s.read_merge(&self.project);
        if members.iter().any(|one| priority(&m, &one.branch)) {
            self.s.edit_merge(&self.project, "branch", |m| {
                if let Some(all) = m["priority"].as_array_mut() {
                    all.retain(|p| !members.iter().any(|one| p["branch"] == one.branch.as_str()));
                }
            });
        }
        Ok(())
    }

    async fn close(&self, session: &str, dirty: bool) -> String {
        match &self.s.meta(&self.project, session) {
            // Merged a moment before the stop; closing is one act more.
            _ if self.halted() => "tab left open: the emergency stop is on".into(),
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
                    return "tab closed (branch kept)".into();
                }
                let said =
                    json::parse(&String::from_utf8_lossy(&reply.body)).unwrap_or(Value::Null);
                format!(
                    "tab left open: {}",
                    said["error"].as_str().unwrap_or("could not close")
                )
            }
        }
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
            &["worktree", "remove", "--force", "--force", "/s/proj"],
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
