//! `background-jobs.ts` (ADR-0038): a command in its own process group whose
//! exit starts a turn, and a ledger on disk so that a restart reports what it
//! cut off.
//!
//! The command has passed the gate as a Bash command before it gets here
//! (`marvin_policy::gate::as_shell_call`); the two path refusals below are the
//! second line the original keeps.

use marvin_base::spawn::StartAsync as _;
use std::collections::HashMap;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_base::{fsx, js, json};
use marvin_notes::plans::seed::{TickEvent, auto_tick_spine};
use marvin_policy::protected_paths::{protected_path_denial, sibling_tree_denial};
use marvin_sessions::wait_stretch::mark_restart_rearmed;
use marvin_trees::Trees;
use marvin_trees::setup::{expand_port_refs, port_env, read_setup_config};
use marvin_turns::effort;
use marvin_turns::host::WakeupRecord;
use marvin_turns::reaper::Tab;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::{Pid, getuid};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::task::AbortHandle;

use crate::clock::Clock;
use crate::machine::Machine;
use crate::output::Output;
use crate::wakeups::{MAX_CHAIN_DEPTH, WHOSE, Wakeups};
use crate::{lock, sandbox, telemetry, warn};

pub const MAX_JOBS_PER_SESSION: usize = 3;
pub const STOPPED_JOB_GRACE_MS: u64 = 5_000;
pub const INTERRUPTED_JOB_REPORT_WINDOW_MS: i64 = 6 * 60 * 60 * 1000;
const QUIT_GRACE: Duration = Duration::from_millis(1000);
const CANCEL_GRACE: Duration = Duration::from_millis(2000);
/// What a process that keeps the pipes open after the shell has gone may delay.
const DRAIN_WAIT: Duration = Duration::from_millis(500);

/// The turn a job was started by, as the ledger stores it (`ctx`).
#[derive(Debug, Clone, Default)]
pub struct JobContext(pub Map<String, Value>);

impl JobContext {
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    fn session(&self) -> &str {
        self.text("marvinSessionId").unwrap_or_default()
    }

    fn depth(&self) -> i64 {
        self.0.get("depth").and_then(Value::as_i64).unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub id: String,
    pub command: String,
    pub reason: String,
    pub pid: i32,
    pub started_at: String,
}

impl Summary {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "command": self.command,
            "reason": self.reason,
            "pid": self.pid,
            "startedAt": self.started_at,
        })
    }
}

struct Running {
    summary: Summary,
    ctx: JobContext,
    output: Arc<Mutex<Output>>,
    cancelled: bool,
    kill_timer: Option<AbortHandle>,
}

#[derive(Default)]
struct State {
    /// In the order they were started.
    running: Vec<Running>,
}

struct Inner {
    data: DataDir,
    home: String,
    clock: Arc<dyn Clock>,
    wakeups: Wakeups,
    trees: Trees,
    machine: Arc<Machine>,
    /// The jobs and their ledger file: one lock.
    state: Mutex<State>,
    shutting_down: AtomicBool,
    stopped_grace: OnceLock<Duration>,
    /// Marks a job's shell as this data folder's.
    marker: String,
}

#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

pub use crate::wakeups::Refusal;

fn refuse(error: impl Into<String>) -> Refusal {
    Refusal {
        error: error.into(),
        chain_depth: false,
    }
}

/// The command and the result of the job a tab was told about, from the message
/// the turn began with ([`Jobs::done_record`] and its neighbours write it). A
/// person's message is none: nobody else writes this first line.
pub fn report_in(message: &str) -> Option<String> {
    message.strip_prefix("[scheduled wakeup — background job ")?;
    let report = message.split_once("\n\n")?.1;
    Some(
        report
            .split("\n\nLast output:")
            .next()
            .unwrap_or(report)
            .to_string(),
    )
}

/// Signals the group. False when nothing of it is left.
fn signal_group(pid: i32, signal: Option<Signal>) -> bool {
    // Never 0 or 1: those would mean the engine's own group or every process.
    pid > 1 && killpg(Pid::from_raw(pid), signal).is_ok()
}

/// A stop, not a failure of the job's own: usually the app quitting.
fn stop_signal(signal: &str) -> bool {
    matches!(signal, "SIGTERM" | "SIGINT" | "SIGHUP" | "SIGKILL")
}

/// How a job ended: the exit code, or the signal's name. The shell that leads
/// the group reports a command a stop signal ended as 128+N.
fn ending(code: Option<i32>, signal: Option<i32>) -> (Option<i32>, Option<String>) {
    match code {
        Some(129) => (None, Some("SIGHUP".into())),
        Some(130) => (None, Some("SIGINT".into())),
        Some(137) => (None, Some("SIGKILL".into())),
        Some(143) => (None, Some("SIGTERM".into())),
        Some(code) => (Some(code), None),
        None => (
            None,
            signal.map(|n| {
                Signal::try_from(n).map_or_else(|_| format!("SIG{n}"), |s| s.as_str().to_string())
            }),
        ),
    }
}

async fn collect(pipe: impl AsyncRead + Unpin, into: Arc<Mutex<Output>>) {
    let mut pipe = pipe;
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n) = pipe.read(&mut buf).await {
        if n == 0 {
            break;
        }
        lock(&into).push(&String::from_utf8_lossy(&buf[..n]));
    }
}

fn short(reason: &str, command: &str) -> String {
    if reason.is_empty() {
        js::slice_to(command, 40)
    } else {
        reason.to_string()
    }
}

impl Jobs {
    pub fn new(
        data: DataDir,
        home: String,
        clock: Arc<dyn Clock>,
        wakeups: Wakeups,
        trees: Trees,
        machine: Arc<Machine>,
    ) -> Self {
        let marker = marvin_turns::reaper::marker(&data);
        Self {
            inner: Arc::new(Inner {
                data,
                home,
                clock,
                wakeups,
                trees,
                machine,
                state: Mutex::default(),
                shutting_down: AtomicBool::new(false),
                stopped_grace: OnceLock::new(),
                marker,
            }),
        }
    }

    /// Shortens the wait before an outside kill is reported (tests).
    pub fn set_stopped_grace(&self, grace: Duration) {
        let _ = self.inner.stopped_grace.set(grace);
    }

    fn ledger_file(&self) -> PathBuf {
        self.inner.data.0.join("background-jobs.json")
    }

    fn read_ledger(&self) -> Vec<Value> {
        fsx::read_text(&self.ledger_file())
            .ok()
            .and_then(|t| json::parse(&t))
            .and_then(|v| v.get("jobs")?.as_array().cloned())
            // Nothing is done with a file that holds an empty row.
            .filter(|jobs| !jobs.iter().any(Value::is_null))
            .unwrap_or_default()
    }

    /// One read, change and write, with the state's lock held. The ledger is a
    /// recovery aid: a job never fails on it. One that cannot be read stays.
    fn change_ledger(&self, change: impl FnOnce(&mut Vec<Value>)) {
        let path = self.ledger_file();
        let changed = fsx::read_to_change(&path, |v| v["jobs"].is_array()).and_then(|held| {
            let mut jobs = held
                .and_then(|mut v| v["jobs"].as_array_mut().map(std::mem::take))
                .unwrap_or_default();
            if jobs.iter().any(Value::is_null) {
                return Ok(());
            }
            let before = jobs.clone();
            change(&mut jobs);
            if jobs == before {
                return Ok(());
            }
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            fsx::write_atomic(&path, json::stringify_pretty(&json!({ "jobs": jobs })))
        });
        if let Err(why) = changed {
            warn(&format!(
                "[background-jobs] the ledger was not saved: {why}"
            ));
        }
    }

    /// With the state's lock held.
    fn ledger_remove_held(&self, id: &str) {
        self.change_ledger(|jobs| {
            jobs.retain(|j| j.get("id").and_then(Value::as_str) != Some(id));
        });
    }

    fn job_marker(&self, id: &str) -> String {
        format!("marvin-job:{}:{id}", self.inner.marker)
    }

    /// The project's `env` map, for a job in a tab's own worktree.
    fn job_env(&self, ctx: &JobContext) -> Vec<(String, Option<String>)> {
        let (Some(cwd), Some(work_dir)) = (ctx.text("cwd"), ctx.text("workDir")) else {
            return Vec::new();
        };
        if work_dir.is_empty()
            || std::path::absolute(cwd).ok() == std::path::absolute(work_dir).ok()
        {
            return Vec::new();
        }
        let base = self.inner.trees.ensure_port_block(work_dir, cwd);
        let mut env: Vec<(String, Option<String>)> =
            expand_port_refs(&read_setup_config(work_dir).env, base)
                .into_iter()
                .map(|(k, v)| (k, Some(v)))
                .collect();
        env.extend(port_env(base).map(|(k, v)| (k.to_string(), v)));
        env
    }

    pub fn start(
        &self,
        command: &str,
        reason: &str,
        ctx: JobContext,
    ) -> Result<(String, i32), Refusal> {
        if js::trim(command).is_empty() {
            return Err(refuse("command is empty"));
        }
        let quitting = "MARVIN is quitting; no new background job can start.";
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(refuse(quitting));
        }
        let cwd = ctx.text("cwd").unwrap_or_default().to_string();
        let work_dir = ctx.text("workDir").filter(|w| !w.is_empty());
        let unreadable = || refuse("this command cannot be read, so it is not run");
        let mut refused =
            protected_path_denial(command, &self.inner.home).map_err(|_| unreadable())?;
        if refused.is_none()
            && let Some(work_dir) = work_dir.filter(|w| *w != cwd)
        {
            let there = |p: &str| std::path::Path::new(p).exists();
            refused = sibling_tree_denial(command, &cwd, work_dir, &self.inner.home, &there)
                .map_err(|_| unreadable())?;
        }
        if let Some(why) = refused {
            return Err(refuse(why));
        }
        let depth = ctx.depth() + 1;
        if depth > MAX_CHAIN_DEPTH {
            return Err(Refusal {
                error: format!(
                    "job chain depth {depth} exceeds the cap of {MAX_CHAIN_DEPTH} — refusing to start another background job from a job-completion turn."
                ),
                chain_depth: true,
            });
        }
        if let Some(why) = self.inner.machine.hold() {
            return Err(refuse(format!(
                "{why}. Nothing was started. Do not run it in the foreground instead: end the turn with `schedule_wakeup` and try again then."
            )));
        }
        // Built before the lock: it takes the worktree registry's own.
        let env = self.job_env(&ctx);

        let mut state = lock(&self.inner.state);
        // Again: a stop may have begun, and it looks under this lock.
        if self.inner.shutting_down.load(Ordering::SeqCst) {
            return Err(refuse(quitting));
        }
        let session = ctx.session();
        let running = state
            .running
            .iter()
            .filter(|j| j.ctx.session() == session)
            .count();
        if running >= MAX_JOBS_PER_SESSION {
            return Err(refuse(format!(
                "this session already has {running} background jobs running (cap {MAX_JOBS_PER_SESSION}); wait for one to finish or cancel it."
            )));
        }

        let id = uuid::Uuid::new_v4().to_string();
        let scope = sandbox::Scope {
            cwd: &cwd,
            work_dir: work_dir.unwrap_or(&cwd),
            project: ctx.text("projectId").unwrap_or_default(),
            session,
            skills: ctx.text("skillsDir"),
        };
        let (program, mut args) =
            sandbox::job_argv(&self.inner.data, &self.inner.home, command, &scope)
                .unwrap_or_else(|| ("/bin/bash".into(), vec!["-lc".into(), command.to_string()]));
        // The leader stays the shell (the trap stops bash from replacing
        // itself), and its last argument is how a later start knows it.
        args.pop();
        args.push(format!("trap : EXIT\n{command}"));
        args.push(self.job_marker(&id));
        let mut spawn = Command::from(marvin_base::spawn::command(&program, None));
        spawn
            .args(&args)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        for (key, value) in env {
            match value {
                Some(value) => spawn.env(key, value),
                None => spawn.env_remove(key),
            };
        }
        let mut child = spawn
            .start()
            .map_err(|e| refuse(format!("spawn failed: {e}")))?;
        let pid = child.id().and_then(|p| i32::try_from(p).ok()).unwrap_or(-1);
        let output = Arc::new(Mutex::new(Output::default()));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(tokio::spawn(collect(out, output.clone())));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(tokio::spawn(collect(err, output.clone())));
        }
        let started_at = js::iso(self.inner.clock.now_ms());
        let record = json!({
            "id": id,
            "command": command,
            "reason": reason,
            "pid": pid,
            "startedAt": started_at,
            "ctx": Value::Object(ctx.0.clone()),
        });
        state.running.push(Running {
            summary: Summary {
                id: id.clone(),
                command: command.to_string(),
                reason: reason.to_string(),
                pid,
                started_at,
            },
            ctx,
            output,
            cancelled: false,
            kill_timer: None,
        });
        self.change_ledger(|jobs| {
            jobs.retain(|j| j.get("id").and_then(Value::as_str) != Some(&id));
            jobs.push(record);
        });
        drop(state);

        let jobs = self.clone();
        let mine = id.clone();
        tokio::spawn(async move { jobs.wait(mine, child, readers).await });
        Ok((id, pid))
    }

    async fn wait(&self, id: String, mut child: Child, readers: Vec<tokio::task::JoinHandle<()>>) {
        let status = child.wait().await;
        let deadline = tokio::time::Instant::now() + DRAIN_WAIT;
        for mut reader in readers {
            if tokio::time::timeout_at(deadline, &mut reader)
                .await
                .is_err()
            {
                reader.abort();
            }
        }
        let (code, signal) = match status {
            Ok(s) => ending(s.code(), s.signal()),
            Err(why) => {
                warn(&format!("[background-jobs] {id}: {why}"));
                (None, None)
            }
        };
        self.on_exit(&id, code, signal).await;
    }

    async fn on_exit(&self, id: &str, code: Option<i32>, signal: Option<String>) {
        let job = {
            let mut state = lock(&self.inner.state);
            // A quit: the ledger entry stays and the next start reports it.
            if self.inner.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            let Some(at) = state.running.iter().position(|j| j.summary.id == id) else {
                return;
            };
            let job = state.running.remove(at);
            if job.cancelled {
                // Nothing left of the group: the pending SIGKILL must never
                // reach a number that is used again.
                if !signal_group(job.summary.pid, None)
                    && let Some(timer) = &job.kill_timer
                {
                    timer.abort();
                }
                self.ledger_remove_held(id);
                return;
            }
            if !signal.as_deref().is_some_and(stop_signal) {
                self.ledger_remove_held(id);
            }
            job
        };
        if let Some(stopped) = signal.as_deref().filter(|s| stop_signal(s)) {
            let grace = self
                .inner
                .stopped_grace
                .get()
                .copied()
                .unwrap_or(Duration::from_millis(STOPPED_JOB_GRACE_MS));
            tokio::time::sleep(grace).await;
            {
                let _held = lock(&self.inner.state);
                if self.inner.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                self.ledger_remove_held(id);
            }
            let record = self.stopped_record(&job, stopped);
            self.inner.wakeups.fire_now(record).await;
            return;
        }
        let record = self.done_record(&job, code, signal.as_deref());
        self.inner.wakeups.fire_now(record).await;
    }

    fn tail(job: &Running) -> String {
        let excerpt = lock(&job.output).excerpt();
        let trimmed = js::trim(&excerpt);
        if trimmed.is_empty() {
            "(no output captured)".into()
        } else {
            trimmed.to_string()
        }
    }

    fn done_record(&self, job: &Running, code: Option<i32>, signal: Option<&str>) -> WakeupRecord {
        let s = &job.summary;
        let failed = signal.is_some() || code != Some(0);
        let status = match signal {
            Some(signal) => format!("killed by signal {signal}"),
            None => format!(
                "exit code {}",
                code.map_or_else(|| "unknown".into(), |c| c.to_string())
            ),
        };
        // ADR-0124 D: a green run closes the one seeded step that names it.
        let mut ticked = String::new();
        if !failed {
            let tick = auto_tick_spine(
                &self.inner.data,
                job.ctx.text("projectId").unwrap_or_default(),
                job.ctx.session(),
                TickEvent::Job {
                    command: &s.command,
                },
                &js::iso(self.inner.clock.now_ms()),
            );
            if let Some(step) = tick.ticked {
                ticked = format!(
                    "\n\nMARVIN marked plan step [{step}] done ({} run exited 0).",
                    tick.reason
                );
            }
            telemetry(json!({
                "kind": "plan.spine.autotick",
                "jobId": s.id,
                "ticked": tick.ticked,
                "reason": tick.reason,
            }));
        }
        let end = if failed {
            "It did NOT succeed — read the output, diagnose the cause, and fix it or report clearly to the user.".to_string()
        } else {
            format!(
                "It succeeded — continue the work that depended on it, or report completion to the user.{ticked}"
            )
        };
        let prompt = format!(
            "A background job you started earlier has finished.\n\nCommand: `{}`\nResult: {status}\n\nLast output:\n```\n{}\n```\n\n{end}",
            s.command,
            Self::tail(job)
        );
        // A job that succeeded wakes the session one effort level down.
        let effort = (!failed).then(|| {
            step_down(
                job.ctx.text("thinkingMode"),
                job.ctx.text("model").unwrap_or_default(),
            )
        });
        let reason = format!("background job done: {}", short(&s.reason, &s.command));
        self.record(s, &job.ctx, effort, &prompt, &reason)
    }

    fn stopped_record(&self, job: &Running, signal: &str) -> WakeupRecord {
        let s = &job.summary;
        let prompt = format!(
            "A background job you started earlier was stopped before it finished.\n\nCommand: `{}`\nResult: killed by signal {signal} — not by you and not by a MARVIN shutdown (MARVIN kept running). The usual cause is the machine running out of memory, or another process killing it.\n\nLast output:\n```\n{}\n```\n\nIt did NOT finish. Re-run it (in the foreground if it is short, or when fewer heavy jobs are running), then continue your plan.",
            s.command,
            Self::tail(job)
        );
        let reason = format!("background job stopped: {}", short(&s.reason, &s.command));
        self.record(s, &job.ctx, None, &prompt, &reason)
    }

    fn record(
        &self,
        job: &Summary,
        ctx: &JobContext,
        effort: Option<&str>,
        prompt: &str,
        reason: &str,
    ) -> WakeupRecord {
        let mut r = Map::new();
        r.insert("id".into(), job.id.clone().into());
        for key in [
            "marvinSessionId",
            "projectId",
            "cwd",
            "workDir",
            "model",
            "advisorModel",
            "personality",
            "permissionStrategy",
            "thinkingMode",
            "advisorThinkingMode",
        ] {
            let optional = matches!(key, "workDir" | "advisorThinkingMode");
            if let Some(value) = ctx.0.get(key)
                && (!optional || json::truthy(Some(value)))
            {
                r.insert(key.into(), value.clone());
            }
        }
        for key in WHOSE {
            if let Some(value) = ctx.0.get(key) {
                r.insert(key.into(), value.clone());
            }
        }
        if let Some(effort) = effort {
            r.insert("effort".into(), effort.into());
        }
        r.insert("prompt".into(), prompt.into());
        r.insert("reason".into(), reason.into());
        r.insert("createdAt".into(), job.started_at.clone().into());
        r.insert("fireAt".into(), self.inner.clock.now_ms().into());
        r.insert("depth".into(), (ctx.depth() + 1).into());
        WakeupRecord(r)
    }

    /// At the start: every job still in the ledger was running when the engine
    /// went away. Its tab is told. The answer is (reported, dropped).
    pub fn recover_interrupted(&self) -> (usize, usize) {
        let now = self.inner.clock.now_ms();
        let jobs: Vec<Value> = {
            let state = lock(&self.inner.state);
            self.read_ledger()
                .into_iter()
                .filter(|j| !is_running(&state, j))
                .collect()
        };
        let (mut reported, mut dropped) = (0, 0);
        // Per session, the earliest interrupted start.
        let mut rearmed: HashMap<String, (String, i64, String)> = HashMap::new();
        for job in jobs {
            let text = |key: &str| job.get(key).and_then(Value::as_str).unwrap_or_default();
            let started = text("startedAt");
            let at = js::date_parse(started);
            let ctx = job.get("ctx").and_then(Value::as_object);
            let (Some(at), Some(ctx)) = (at, ctx) else {
                dropped += 1;
                continue;
            };
            if now - at > INTERRUPTED_JOB_REPORT_WINDOW_MS {
                dropped += 1;
                continue;
            }
            let ctx = JobContext(ctx.clone());
            let command = text("command");
            let prompt = format!(
                "A background job you started earlier was cut off when MARVIN restarted, so its completion was never reported.\n\nCommand: `{command}`\nStarted: {started}\n\nIts result is unknown: it may have finished, failed, or been killed (it may even still be running as an orphan). Check what it was meant to produce (git log, test reports, build output), re-run it if the result isn't there, then continue your plan."
            );
            let summary = Summary {
                id: text("id").into(),
                command: command.into(),
                reason: text("reason").into(),
                pid: -1,
                started_at: started.into(),
            };
            let reason = format!(
                "background job interrupted: {}",
                short(&summary.reason, command)
            );
            let mut record = self.record(&summary, &ctx, None, &prompt, &reason);
            record.0.insert("fireAt".into(), (now + 15_000).into());
            record.0.insert("cause".into(), "restart".into());
            self.inner.wakeups.enqueue(record);
            let project = ctx.text("projectId").unwrap_or_default().to_string();
            let seen = rearmed.entry(ctx.session().to_string()).or_insert((
                project.clone(),
                at,
                started.to_string(),
            ));
            if at < seen.1 {
                *seen = (project, at, started.to_string());
            }
            reported += 1;
        }
        for (session, (project, _, since)) in &rearmed {
            mark_restart_rearmed(&self.inner.data, project, session, since, now);
        }
        let state = lock(&self.inner.state);
        self.change_ledger(|jobs| jobs.retain(|j| is_running(&state, j)));
        (reported, dropped)
    }

    /// The leading process of each running job, and its tab.
    pub fn leaders(&self) -> Vec<(i32, Tab)> {
        let state = lock(&self.inner.state);
        let tab = |j: &Running| Tab {
            project: j.ctx.text("projectId").unwrap_or_default().into(),
            session: j.ctx.session().into(),
        };
        state
            .running
            .iter()
            .map(|j| (j.summary.pid, tab(j)))
            .collect()
    }

    pub fn list(&self, session: Option<&str>) -> Vec<Summary> {
        let session = session.filter(|s| !s.is_empty());
        lock(&self.inner.state)
            .running
            .iter()
            .filter(|j| session.is_none_or(|s| j.ctx.session() == s))
            .map(|j| j.summary.clone())
            .collect()
    }

    /// The checkouts other tabs' running jobs can write into.
    pub fn foreign_cwds(&self, session: &str) -> Vec<String> {
        lock(&self.inner.state)
            .running
            .iter()
            .filter(|j| j.ctx.session() != session)
            .filter_map(|j| j.ctx.text("cwd").map(str::to_string))
            .collect()
    }

    /// SIGTERM to the group, SIGKILL for what is left. No turn follows.
    pub fn cancel(&self, id: &str) -> bool {
        let mut state = lock(&self.inner.state);
        let Some(job) = state.running.iter_mut().find(|j| j.summary.id == id) else {
            return false;
        };
        job.cancelled = true;
        let pid = job.summary.pid;
        signal_group(pid, Some(Signal::SIGTERM));
        if let Some(old) = job.kill_timer.take() {
            old.abort();
        }
        let task = tokio::spawn(async move {
            tokio::time::sleep(CANCEL_GRACE).await;
            if signal_group(pid, None) {
                signal_group(pid, Some(Signal::SIGKILL));
            }
        });
        job.kill_timer = Some(task.abort_handle());
        true
    }

    /// The engine is going down: ends every job's group. Blocking on purpose.
    pub fn stop_for_shutdown(&self) {
        let mut left: Vec<i32> = {
            let state = lock(&self.inner.state);
            self.inner.shutting_down.store(true, Ordering::SeqCst);
            state.running.iter().map(|j| j.summary.pid).collect()
        };
        for pid in &left {
            signal_group(*pid, Some(Signal::SIGTERM));
        }
        let deadline = Instant::now() + QUIT_GRACE;
        loop {
            left.retain(|pid| signal_group(*pid, None));
            if left.is_empty() || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        for pid in left {
            signal_group(pid, Some(Signal::SIGKILL));
        }
    }

    /// Ends what a killed engine left running: only a process whose number,
    /// owner, start time and marker all match the ledger.
    pub async fn stop_leftovers(&self) -> usize {
        let jobs = {
            let state = lock(&self.inner.state);
            self.read_ledger()
                .into_iter()
                .filter(|j| !is_running(&state, j))
                .collect::<Vec<_>>()
        };
        let mut found = Vec::new();
        for job in jobs {
            if let Some(pid) = self.leftover_pid(&job).await {
                found.push(pid);
            }
        }
        let mut left: Vec<i32> = found
            .iter()
            .copied()
            .filter(|pid| signal_group(*pid, Some(Signal::SIGTERM)))
            .collect();
        let deadline = Instant::now() + QUIT_GRACE;
        loop {
            left.retain(|pid| signal_group(*pid, None));
            if left.is_empty() || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        for pid in left {
            signal_group(pid, Some(Signal::SIGKILL));
        }
        found.len()
    }

    /// The pid, while it is still the orphaned group leader the ledger wrote.
    async fn leftover_pid(&self, job: &Value) -> Option<i32> {
        let pid = i32::try_from(job.get("pid")?.as_i64()?).ok()?;
        let id = job.get("id")?.as_str()?;
        let started = js::date_parse(job.get("startedAt")?.as_str()?)?;
        orphan(pid, started, &self.job_marker(id)).await
    }
}

/// `pid`, while it is still the group leader without a parent that was started
/// at `started` with `marker` as its last argument.
pub async fn orphan(pid: i32, started: i64, marker: &str) -> Option<i32> {
    if pid <= 1 {
        return None;
    }
    let number = pid.to_string();
    let row = run(
        "/bin/ps",
        &[
            "-ww",
            "-o",
            "uid=,ppid=,pgid=,lstart=,command=",
            "-p",
            &number,
        ],
    )
    .await?;
    let mut words = row.split_ascii_whitespace();
    let uid: u32 = words.next()?.parse().ok()?;
    let ppid = words.next()?;
    let pgid: i32 = words.next()?.parse().ok()?;
    let lstart: Vec<&str> = words.by_ref().take(5).collect();
    if lstart.len() != 5 || uid != getuid().as_raw() || ppid != "1" || pgid != pid {
        return None;
    }
    // `lstart` is local time; the system's own `date` reads it back.
    let seconds = run(
        "/bin/date",
        &["-j", "-f", "%a %b %d %T %Y", &lstart.join(" "), "+%s"],
    )
    .await?;
    let at = js::trim(&seconds).parse::<i64>().ok()?.checked_mul(1000)?;
    let ours = js::trim(&row).ends_with(marker);
    ((at - started).abs() <= 2000 && ours).then_some(pid)
}

fn is_running(state: &State, job: &Value) -> bool {
    let id = job.get("id").and_then(Value::as_str);
    state
        .running
        .iter()
        .any(|r| id == Some(r.summary.id.as_str()))
}

async fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::from(marvin_base::spawn::command(program, None));
    command.args(args).env("LC_ALL", "C").kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(2), command.start_output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `stepDownEffort`: one level below what the model would be run at.
fn step_down(selection: Option<&str>, model: &str) -> &'static str {
    match effort::resolve(selection, model) {
        "max" => "xhigh",
        "xhigh" => "high",
        "high" => "medium",
        _ => "low",
    }
}
