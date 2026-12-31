//! The emergency stop (ADR-0151): one stored stop per project. The flag is on
//! the disk before anything is ended, so it holds after a restart, and only
//! the user's release removes it.

use std::path::PathBuf;

use marvin_base::{fsx, js, json};
use marvin_followups::followups::EngineTurns;
use marvin_followups::stop_all;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::control::Refusal;
use crate::dispatch::Abort;
use crate::send::is_first;
use crate::util::{lock, replace_private, str_of, warn, write_private};

const STOPPED: &str = "the emergency stop is on; nothing starts until the user releases it";
const UNREADABLE: &str = "the emergency stop's file cannot be read, which counts as stopped; nothing starts until the user releases it";
/// What a refusal of the stop is called in the ledger, a card and the queue.
pub const STOP_CODE: &str = "emergency-stop";
const ENDED: &str = "the emergency stop ended it";
const MAX_WHO: usize = 40;
/// Newest kept: a tab older than these has long been closed.
const MAX_OPENED_TABS: usize = 500;

/// What this process knows beside the flag.
#[derive(Default)]
pub(crate) struct Halt {
    /// Ends what runs now. A release puts a new one in its place, so that what
    /// was still ending does not come back to life.
    signal: Abort,
    /// The flag could not be written: the stop holds while this process lives.
    unsaved: bool,
}

enum Flag {
    Missing,
    /// Null when it cannot be read or is not what a stop writes.
    Set(Value),
}

/// Who asked, as they call themselves. The token does not say, and another
/// program does not pass for the user.
fn who(input: &Value, hand: Hand) -> String {
    let name: String = str_of(input, "by")
        .chars()
        .filter(|c| c.is_alphanumeric() || " ._-".contains(*c))
        .collect();
    let name = js::slice_to(js::trim(&name), MAX_WHO);
    match hand {
        Hand::External if name.is_empty() => hand.name().into(),
        Hand::External => format!("{} ({name})", hand.name()),
        _ if name.is_empty() => hand.name().into(),
        _ => name,
    }
}

/// Whose line it is in the ledger. A name that somebody gave without the key
/// is theirs and not the user's.
fn whose(input: &Value, hand: Hand) -> String {
    match hand {
        Hand::Unkeyed => who(input, hand),
        Hand::User | Hand::External => hand.name().into(),
    }
}

impl Supervisor {
    fn stop_path(&self, project: &str) -> Option<PathBuf> {
        self.dir(project).map(|d| d.join("stop.json"))
    }

    fn stop_flag(&self, project: &str) -> Flag {
        let Some(file) = self.stop_path(project) else {
            return Flag::Set(Value::Null);
        };
        match fsx::read_text(&file) {
            Ok(text) => Flag::Set(
                json::parse(&text)
                    .filter(|v| js::date_parse(str_of(v, "at")).is_some())
                    .unwrap_or(Value::Null),
            ),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Flag::Missing,
            Err(_) => Flag::Set(Value::Null),
        }
    }

    fn stop_reason(&self, project: &str, halt: Option<&Halt>) -> Option<&'static str> {
        if halt.is_some_and(|h| h.unsaved) {
            return Some(STOPPED);
        }
        match self.stop_flag(project) {
            Flag::Missing => None,
            Flag::Set(Value::Null) => Some(UNREADABLE),
            Flag::Set(_) => Some(STOPPED),
        }
    }

    /// Why nothing may start or act in this project now; `None` when it may.
    ///
    /// The one check of the emergency stop. Everything the supervisor or its
    /// runtime starts asks it twice: before it begins and again right before
    /// its effect. That is a wake, an opening, a merge, the guard, a message
    /// into a tab and every verb. **Named commands, schedules and mandates
    /// (ADR-0151) must go through it too**, and must give [`Supervisor::halt`]
    /// to every program they run, so that a stop ends it.
    pub fn stopped(&self, project: &str) -> Option<&'static str> {
        let halts = lock(&self.halts);
        self.stop_reason(project, halts.get(project))
    }

    /// Ends what a program or a pass is doing when the project is stopped. Ask
    /// for it before starting; it is already set while the stop is on.
    pub fn halt(&self, project: &str) -> Abort {
        let mut halts = lock(&self.halts);
        let stopped = self.stop_reason(project, halts.get(project)).is_some();
        let halt = halts.entry(project.into()).or_default();
        if stopped {
            halt.signal.abort();
        } else if halt.signal.aborted() {
            // Someone took the flag away by hand.
            halt.signal = Abort::default();
        }
        halt.signal.clone()
    }

    /// The stop as the status shows it; nothing when the project is not
    /// stopped.
    pub(crate) fn stop_view(&self, project: &str) -> Option<Value> {
        let reason = self.stopped(project)?;
        let record = match self.stop_flag(project) {
            Flag::Set(record) => record,
            Flag::Missing => Value::Null,
        };
        Some(json!({
            "at": record["at"],
            "by": record["by"],
            "tabs": record["tabs"] == true,
            "ended": record["ended"],
            // What was told to end and has not yet.
            "ending": self.loops.running(project),
            "reason": reason,
        }))
    }

    /// `stop-all`: the flag first, then the end of everything that runs. With
    /// `tabs`, also what runs in the tabs the supervisor opened; those tabs
    /// stay open. An error says that all was ended but the flag is not saved.
    pub(crate) fn stop_all(&self, project: &str, input: &Value, hand: Hand) -> Result<(), Refusal> {
        let _one = lock(&self.stop_file);
        let by = who(input, hand);
        let whose = whose(input, hand);
        let tabs = input["tabs"] == true;
        lock(&self.halts).entry(project.into()).or_default().unsaved = true;
        // A second stop keeps when and by whom the first was made.
        let mut record = match self.stop_flag(project) {
            Flag::Set(first) if first.is_object() => first,
            _ => json!({"version": 1, "at": self.now_iso(), "by": by}),
        };
        record["tabs"] = (tabs || record["tabs"] == true).into();
        let saved = self.save_stop(project, &record);
        {
            let mut halts = lock(&self.halts);
            let halt = halts.entry(project.into()).or_default();
            halt.unsaved = saved.is_err();
        }
        let running = self.loops.running(project);
        let wake = self.loops.snapshot(project)["currentWake"]["wakeId"].clone();
        let merging = self.read_merge(project)["running"].clone();
        lock(&self.halts)
            .entry(project.into())
            .or_default()
            .signal
            .abort();
        self.loops.control(project, "stop-all");
        let ended_tabs = if tabs {
            self.stop_opened_tabs(project, &by, &whose)
        } else {
            Value::Null
        };
        let mut said: Vec<String> = running
            .iter()
            .map(|what| match *what {
                "merge" if merging.is_object() => format!(
                    "the merge pass on {} ({})",
                    str_of(&merging, "branch"),
                    str_of(&merging, "stage")
                ),
                "merge" => "the merge pass".into(),
                "opener" => "the queue's opener".into(),
                "command" => "the named commands".into(),
                _ => "the wake".into(),
            })
            .collect();
        if let Some(all) = ended_tabs.as_array() {
            said.push(format!(
                "the work of {} tab{} the supervisor opened",
                all.len(),
                if all.len() == 1 { "" } else { "s" }
            ));
        } else if tabs {
            said.push("no tab: the list of tabs the supervisor opened could not be read".into());
        }
        let ended = if said.is_empty() {
            "nothing was running".to_string()
        } else {
            format!("ended {}", said.join(", "))
        };
        let mut line = json!({"kind": "control", "verb": "stop-all", "by": whose, "tab": null, "wakeId": wake,
            "mode": self.state(project)["mode"], "decision": "act",
            "reason": format!("{by}: stop-all — {ended}"), "reasonCode": STOP_CODE});
        if let Err(why) = &saved {
            line["reason"] = format!(
                "{} — the flag could not be saved, so the stop ends with this process: {}",
                str_of(&line, "reason"),
                js::slice_to(why, 200)
            )
            .into();
        }
        self.followups.ledger.append(project, &line);
        record["ended"] =
            json!({"running": running, "wakeId": wake, "merge": merging, "tabs": ended_tabs});
        if saved.is_ok()
            && let Err(why) = self.save_stop(project, &record)
        {
            // The flag is there; only what it ended is missing from it.
            warn(&format!(
                "[supervisor] what the stop ended was not saved: {why}"
            ));
        }
        self.announce_stop(project, true);
        saved.map_err(|why| {
            (
                500,
                format!("everything was ended, but the stop could not be saved and will not survive a restart: {why}"),
            )
        })
    }

    fn save_stop(&self, project: &str, record: &Value) -> Result<(), String> {
        let dir = self.ensure_dir(project)?;
        // A stop is saved whatever is there: what cannot be read is a stop too.
        replace_private(&dir.join("stop.json"), record)
    }

    /// `release`: the user ends the stop. What waited goes on.
    pub(crate) fn release_stop(&self, project: &str, hand: Hand) -> Result<(), Refusal> {
        let _one = lock(&self.stop_file);
        let Some(view) = self.stop_view(project) else {
            return Err((409, "nothing is stopped".into()));
        };
        let Some(file) = self.stop_path(project) else {
            return Err((400, "invalid projectId".into()));
        };
        {
            // One step for whoever asks: the flag and the signal go together.
            let mut halts = lock(&self.halts);
            match std::fs::remove_file(&file) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => {
                    return Err((500, format!("the stop could not be released: {why}")));
                }
                _ => {}
            }
            halts.remove(project);
        }
        let since = view["at"].as_str().map_or_else(
            || "a stop whose file could not be read".into(),
            |at| format!("the stop of {at} by {}", str_of(&view, "by")),
        );
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "release", "by": hand.name(), "tab": null, "wakeId": null,
                "mode": self.state(project)["mode"], "decision": "act",
                "reason": format!("{}: release — {since}", hand.name()), "reasonCode": STOP_CODE}),
        );
        self.announce_stop(project, false);
        self.loops.control(project, "release");
        Ok(())
    }

    /// The feed says it, so that the window shows it and what waited starts.
    fn announce_stop(&self, project: &str, stopped: bool) {
        let state = self.state(project);
        self.announce(
            "supervisor.state",
            json!({"projectId": project, "revision": state["revision"], "mode": state["mode"],
                "paused": state["paused"], "stopped": stopped}),
        );
    }

    fn opened_tabs_file(&self, project: &str) -> Option<PathBuf> {
        self.dir(project).map(|d| d.join("opened-tabs.json"))
    }

    /// The tabs the supervisor opened. An error is not "none".
    fn opened_tabs(&self, project: &str) -> Result<Vec<String>, String> {
        let unread = || "the list of the tabs it opened could not be read".to_string();
        let Some(file) = self.opened_tabs_file(project) else {
            return Err(unread());
        };
        match fsx::read_text(&file) {
            Ok(text) => json::parse(&text)
                .and_then(|v| v["sessions"].as_array().cloned())
                .map(|all| {
                    all.iter()
                        .filter_map(|id| id.as_str().map(str::to_string))
                        .collect()
                })
                .ok_or_else(unread),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(_) => Err(unread()),
        }
    }

    /// False as well when the list cannot be read.
    pub(crate) fn opened_by_supervisor(&self, project: &str, session: &str) -> bool {
        self.opened_tabs(project)
            .is_ok_and(|all| all.iter().any(|id| id == session))
    }

    /// Before a tab exists: a stop must be able to tell it from the user's.
    pub(crate) fn note_opened_tab(&self, project: &str, session: &str) -> Result<(), String> {
        let _one = lock(&self.opened_file);
        let mut all = self.opened_tabs(project)?;
        if all.iter().any(|id| id == session) {
            return Ok(());
        }
        all.push(session.into());
        all.drain(..all.len().saturating_sub(MAX_OPENED_TABS));
        let dir = self.ensure_dir(project)?;
        write_private(
            &dir.join("opened-tabs.json"),
            &json!({"version": 1, "sessions": all}),
            Value::is_object,
        )
    }

    /// Ends the turn, the jobs and the wakeups of each tab the supervisor
    /// opened. A tab that is not on its lists is the user's and is left alone.
    /// Null: the list could not be read, so no tab was touched.
    fn stop_opened_tabs(&self, project: &str, by: &str, whose: &str) -> Value {
        let Ok(mut ids) = self.opened_tabs(project) else {
            return Value::Null;
        };
        // Tabs of the queue from before the list was kept.
        for e in self.read_queue(project)["entries"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let id = str_of(e, "openedSessionId");
            if !id.is_empty() && !ids.iter().any(|x| x == id) {
                ids.push(id.into());
            }
        }
        let Some(engine) = self.engine() else {
            return json!([]);
        };
        let turns = EngineTurns(engine.clone());
        let mut out = Vec::new();
        for id in ids {
            if self.is_supervisor_session(&id) {
                continue;
            }
            let (jobs, wakeups) = (&self.followups.jobs, &self.followups.wakeups);
            let running = stop_all::preview(&turns, jobs, wakeups, &id, Some(project));
            let Some(what) = running.describe() else {
                continue;
            };
            if let Some(turn) = engine.turns.get(&id) {
                turn.hurry();
            }
            let mut waited = wakeups.list(Some(project), Some(&id));
            waited.retain(|w| {
                let mark = w.0.get("supervisor").unwrap_or(&Value::Null);
                w.text("author") == Some("supervisor") && !is_first(mark)
            });
            let result = stop_all::stop_all(&turns, jobs, wakeups, &id, Some(project));
            self.followups.ledger.append(
                project,
                &json!({"kind": "control", "verb": "stop-all", "by": whose, "tab": id, "wakeId": null,
                    "mode": self.state(project)["mode"], "decision": "act",
                    "reason": format!("{by}: stop-all — ended {what} of a tab the supervisor opened"),
                    "reasonCode": STOP_CODE}),
            );
            // A first message that still waited was ended with the rest.
            self.drop_start(project, &id, STOP_CODE, ENDED);
            for record in waited {
                let engine = engine.clone();
                tokio::spawn(async move {
                    let oversight = &engine.parts.oversight;
                    oversight.dropped(&record, STOP_CODE, ENDED).await;
                });
            }
            out.push(json!({"sessionId": id, "result": result}));
        }
        out.into()
    }
}
