//! The runs of the named commands (ADR-0152): each is on the disk before it
//! starts, and what came of it after. A run that has no end belongs to an
//! engine that is gone; the next one says that it was cut off and does not
//! repeat it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use marvin_base::js;
use marvin_followups::jobs::orphan;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::commands::Command;
use crate::dispatch::Abort;
use crate::locks::pid_alive;
use crate::shell::{self, Named};
use crate::stop::STOP_CODE;
use crate::util::{append_line, lines_of, lock, read_lines, since_today, str_of, warn};

const FILE: &str = "command-runs.jsonl";
/// At once in one project, all its commands together.
pub const MAX_RUNNING: usize = 3;
/// Read at each start, so not let grow for ever.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const KEPT_LINES: usize = 2_000;
pub(crate) const KEPT_MS: i64 = 48 * 60 * 60_000;

/// Who or what starts a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    User,
    Supervisor,
    /// Its time, or something the engine saw.
    Time,
    Event,
}

impl By {
    pub fn words(self) -> &'static str {
        match self {
            Self::User => "the user",
            Self::Supervisor => "the supervisor",
            Self::Time => "its time",
            Self::Event => "an event",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Supervisor => "supervisor",
            Self::Time => "time",
            Self::Event => "event",
        }
    }
}

/// Whose line a run is: one that its time or an event started is MARVIN's.
fn starter(by: &str) -> &str {
    match by {
        "user" | "supervisor" => by,
        _ => "marvin",
    }
}

/// One that runs in this engine.
pub(crate) struct Running {
    project: String,
    command: String,
    abort: Abort,
    /// Why it was told to end before its time.
    ended_by: Option<&'static str>,
}

pub(crate) type Refused = (&'static str, String);

impl Supervisor {
    pub(crate) fn runs_file(&self, project: &str) -> Option<PathBuf> {
        self.dir(project).map(|d| d.join(FILE))
    }

    /// Every project that ever ran one, switched on or not.
    pub(crate) fn projects_with_runs(&self) -> Vec<String> {
        let names = marvin_base::fsx::read_dir_names(&self.data.0.join("supervisor"));
        let mut all = names.unwrap_or_default();
        all.retain(|p| self.runs_file(p).is_some_and(|f| f.is_file()));
        all
    }

    pub(crate) fn note_run(&self, project: &str, line: Value) -> Result<(), String> {
        let mut line = line;
        line["at"] = self.now_iso().into();
        append_line(&self.ensure_dir(project)?.join(FILE), &line)
    }

    /// Each run as one value, oldest first: what it began with, and its end.
    pub fn command_runs(&self, project: &str) -> Vec<Value> {
        let lines = self.runs_file(project).map(|f| read_lines(&f));
        let mut all: Vec<Value> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for line in lines.unwrap_or_default() {
            let id = str_of(&line, "run").to_string();
            if line["what"] == "started" {
                at.insert(id, all.len());
                let mut run = line;
                run["state"] = "running".into();
                if let Some(run) = run.as_object_mut() {
                    run.shift_remove("what");
                }
                all.push(run);
                continue;
            }
            let Some(run) = at.get(&id).and_then(|n| all.get_mut(*n)) else {
                continue;
            };
            for (key, value) in line.as_object().into_iter().flatten() {
                match key.as_str() {
                    "what" | "run" => {}
                    "at" if line["what"] != "ended" => {}
                    "at" => run["endedAt"] = value.clone(),
                    _ => run[key.as_str()] = value.clone(),
                }
            }
        }
        all
    }

    /// Whether a command of the project runs in this engine.
    pub(crate) fn command_running(&self, project: &str) -> bool {
        lock(&self.running_commands)
            .values()
            .any(|r| r.project == project)
    }

    fn end_runs(&self, why: &'static str, which: impl Fn(&Running) -> bool) {
        for run in lock(&self.running_commands).values_mut() {
            if which(run) {
                run.ended_by.get_or_insert(why);
                run.abort.abort();
            }
        }
    }

    pub(crate) fn end_runs_of(&self, command: &str) {
        self.end_runs("withdrawn", |r| r.command == command);
    }

    /// The supervisor is switched off, or the engine goes.
    pub(crate) fn end_project_runs(&self, project: Option<&str>) {
        let why = if project.is_some() { "off" } else { "engine" };
        if project.is_none() {
            self.ends.store(true, Ordering::SeqCst);
        }
        self.end_runs(why, |r| project.is_none_or(|p| r.project == p));
    }

    /// What the user stopped, and only they start again.
    pub(crate) fn held_now(&self, project: &str) -> Option<Refused> {
        if let Some(why) = self.stopped(project) {
            return Some((STOP_CODE, why.into()));
        }
        let state = self.state(project);
        if state["mode"] == "off" {
            return Some(("off", "the supervisor is off; nothing starts".into()));
        }
        let paused = state["paused"] == true;
        paused.then(|| ("paused", "the supervisor is paused; nothing starts".into()))
    }

    /// Why this command may not start now.
    fn may_start(&self, project: &str, c: &Command, by: By) -> Result<PathBuf, Refused> {
        if let Some(held) = self.held_now(project) {
            return Err(held);
        }
        if self.ends.load(Ordering::SeqCst) {
            return Err(("engine", "MARVIN is ending".into()));
        }
        let t = &c.terms;
        if by == By::Supervisor && !t.by_supervisor {
            return Err((
                "only-the-user",
                "only the user's own click starts this one".into(),
            ));
        }
        {
            let running = lock(&self.running_commands);
            let here = running.values().filter(|r| r.project == project);
            let (all, same) = here.fold((0, 0), |(all, same), r| {
                (all + 1, same + usize::from(r.command == c.id))
            });
            if same > 0 && !t.overlap {
                return Err(("running", "an earlier run of it still goes on".into()));
            }
            if all >= MAX_RUNNING {
                return Err(("busy", format!("{MAX_RUNNING} commands run already")));
            }
        }
        if let Some(why) = self.followups.machine.hold() {
            return Err(("machine", why));
        }
        // Both work in the main checkout.
        if self.loops.running(project).contains(&"merge") {
            return Err(("busy", "a merge is under way in the main checkout".into()));
        }
        let today = self.now_iso();
        let runs = self.command_runs(project);
        // By name: approving it anew does not start the day anew.
        let used = runs
            .iter()
            .filter(|r| r["name"] == t.name.as_str())
            .filter(|r| since_today(str_of(r, "at"), &today))
            .count() as u64;
        if used >= t.per_day {
            return Err(("limit", format!("it may run {} times a day", t.per_day)));
        }
        self.check_command(project, t, by == By::User)
            .map_err(|why| ("changed", why))
    }

    /// Starts an approved command and answers with the run's id. Whoever asks
    /// passes nothing but the name.
    pub(crate) fn start_command(
        self: &Arc<Self>,
        project: &str,
        name: &str,
        by: By,
        due: Option<&Value>,
    ) -> Result<String, Refused> {
        let _held = lock(&self.command_file);
        let c = self
            .standing_command(project, name)
            .map_err(|why| ("not-approved", why))?;
        let cwd = self.may_start(project, &c, by)?;
        let halt = self.halt(project);
        let run = uuid::Uuid::new_v4().to_string();
        let abort = Abort::default();
        let unwritten = |why| ("ledger", format!("{why}; it was not started"));
        let mut line = json!({"what": "started", "run": run, "commandId": c.id,
            "name": c.terms.name, "by": by.as_str(), "engine": std::process::id()});
        for (key, value) in due.and_then(Value::as_object).into_iter().flatten() {
            line[key.as_str()] = value.clone();
        }
        self.note_run(project, line).map_err(unwritten)?;
        let line = json!({"id": run, "verb": "run_command", "tab": null, "commandId": c.id,
            "command": c.terms.name, "startedBy": by.as_str(), "argSummary": js::slice_to(&c.terms.command, 200),
            "reason": format!("about to: run \"{}\", started by {}", c.terms.name, by.words())});
        if let Err(why) = self.followups.ledger.intent(project, &line) {
            let _ = self.note_run(
                project,
                json!({"what": "ended", "run": run, "state": "not-started", "ok": false}),
            );
            return Err(unwritten(why));
        }
        lock(&self.running_commands).insert(
            run.clone(),
            Running {
                project: project.into(),
                command: c.id.clone(),
                abort: abort.clone(),
                ended_by: None,
            },
        );
        if self.ends.load(Ordering::SeqCst) {
            self.end_project_runs(None);
        }
        self.announce(
            "supervisor.commands",
            json!({"projectId": project, "id": c.id, "name": c.terms.name, "run": run}),
        );
        let (me, project, id) = (self.clone(), project.to_string(), run.clone());
        tokio::spawn(async move {
            me.run_command(&project, &c, by, &id, cwd, abort, halt)
                .await
        });
        Ok(run)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_command(
        self: Arc<Self>,
        project: &str,
        c: &Command,
        by: By,
        run: &str,
        cwd: PathBuf,
        abort: Abort,
        halt: Abort,
    ) {
        let root = self.work_dir(project).unwrap_or_default();
        let begun = Instant::now();
        let started = |pid: u32| {
            let line = json!({"what": "pid", "run": run, "pid": pid});
            if let Err(why) = self.note_run(project, line) {
                warn(&format!(
                    "[supervisor] a command's process was not noted: {why}"
                ));
            }
        };
        let out = shell::run_named(
            Named {
                root: &root,
                cwd: &cwd,
                text: &c.terms.command,
                run,
                limit: Duration::from_secs(c.terms.limit_seconds),
            },
            &abort,
            &halt,
            &started,
        )
        .await;
        let ended_by = lock(&self.running_commands)
            .remove(run)
            .and_then(|r| r.ended_by);
        let state = match ended_by {
            Some(why) if out.aborted => why,
            _ if out.aborted => STOP_CODE,
            _ if out.timed_out => "time-limit",
            _ => "ended",
        };
        let seconds = begun.elapsed().as_secs();
        let line = json!({"what": "ended", "run": run, "state": state, "ok": out.ok,
            "exitCode": out.exit_code, "seconds": seconds, "detail": out.detail, "tail": out.tail});
        if let Err(why) = self.note_run(project, line.clone()) {
            warn(&format!(
                "[supervisor] a command's result was not saved: {why}"
            ));
        }
        let how = match state {
            "ended" if out.ok => "it ended well".to_string(),
            "ended" => format!("it failed: {}", out.detail),
            "time-limit" => format!(
                "it was ended at its limit of {} seconds",
                c.terms.limit_seconds
            ),
            STOP_CODE => "the emergency stop ended it".into(),
            "withdrawn" => "it was ended, because the command was withdrawn".into(),
            "off" => "it was ended, because the supervisor was switched off".into(),
            _ => "it was ended with the engine".into(),
        };
        self.followups.ledger.append(
            project,
            &json!({"id": run, "kind": "verb", "verb": "run_command", "tab": null, "wakeId": null,
                "commandId": c.id, "command": c.terms.name, "startedBy": by.as_str(), "by": starter(by.as_str()),
                "decision": "act", "reasonCode": state, "exitCode": out.exit_code, "seconds": seconds,
                "reason": format!("\"{}\" ran for {seconds} s: {how}", c.terms.name)}),
        );
        self.announce(
            "supervisor.commands",
            json!({"projectId": project, "id": c.id, "name": c.terms.name, "run": run,
                "change": "ended", "ok": out.ok, "state": state, "by": by.as_str()}),
        );
    }

    /// The runs an engine that is gone left without an end: what still runs of
    /// them is ended, and the record says that nobody knows their result.
    pub(crate) async fn take_up_runs(&self, project: &str) {
        for run in self.command_runs(project) {
            let id = str_of(&run, "run");
            let engine = run["engine"].as_i64().unwrap_or(0);
            let alive = engine != i64::from(std::process::id()) && pid_alive(engine);
            let here = lock(&self.running_commands).contains_key(id);
            if run["state"] != "running" || alive || here {
                continue;
            }
            let since = js::date_parse(str_of(&run, "at")).unwrap_or(0);
            let left = match run["pid"].as_i64().and_then(|p| i32::try_from(p).ok()) {
                Some(pid) => orphan(pid, since, &shell::marker(id)).await,
                None => None,
            };
            if let Some(pid) = left {
                shell::end_leftover(pid, id).await;
            }
            let line = json!({"what": "ended", "run": id, "state": "cut-off", "ok": false,
                "detail": "MARVIN ended while it ran; its result is not known"});
            if let Err(why) = self.note_run(project, line) {
                warn(&format!("[supervisor] a cut-off run was not noted: {why}"));
                continue;
            }
            self.followups.ledger.append(
                project,
                &json!({"id": id, "kind": "verb", "verb": "run_command", "tab": null, "wakeId": null,
                    "commandId": run["commandId"], "command": run["name"], "startedBy": run["by"], "by": starter(str_of(&run, "by")),
                    "decision": "act", "reasonCode": "cut-off",
                    "reason": format!("\"{}\" was cut off when MARVIN ended; it is not repeated{}",
                        str_of(&run, "name"), if left.is_some() { ", and what was left of it was ended" } else { "" })}),
            );
            self.announce(
                "supervisor.commands",
                json!({"projectId": project, "id": run["commandId"], "name": run["name"],
                    "run": id, "change": "ended", "ok": false, "state": "cut-off",
                    "by": run["by"]}),
            );
        }
        self.shorten_runs(project);
    }

    pub(crate) fn shorten_runs(&self, project: &str) {
        let _held = lock(&self.command_file);
        let Some(file) = self.runs_file(project) else {
            return;
        };
        if !std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
            return;
        }
        // One that cannot be read would be left empty.
        let Ok(text) = marvin_base::fsx::read_text(&file) else {
            return;
        };
        let lines = lines_of(&text);
        // The last two days say which events were seen, and the last word on
        // each time says what was handled.
        let since = js::iso(self.now_ms() - KEPT_MS);
        let new = lines.len().saturating_sub(KEPT_LINES);
        let mut last: HashMap<(&str, &str), usize> = HashMap::new();
        for (n, line) in lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l["key"].is_string())
        {
            last.insert((str_of(line, "commandId"), str_of(line, "key")), n);
        }
        let kept: String = lines
            .iter()
            .enumerate()
            .filter(|(n, l)| {
                *n >= new || str_of(l, "at") > since.as_str() || last.values().any(|k| k == n)
            })
            .map(|(_, l)| l)
            .map(|l| format!("{}\n", marvin_base::json::stringify(l)))
            .collect();
        if let Err(why) = marvin_base::fsx::write_atomic(&file, kept) {
            warn(&format!("[supervisor] the runs were not shortened: {why}"));
        }
    }
}
