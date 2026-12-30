//! The default for new tabs: what the supervisor may do in a tab from the
//! moment the tab exists. Laid down in the tab's own delegation when its
//! record is first written, so a later change of the default reaches no tab
//! that is already open.
//!
//! As the rest of the state it is held in memory: a later edit of the file
//! does not change what is enforced.

use std::collections::HashMap;

use marvin_base::{fsx, json};
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::control::Refusal;
use crate::policy::rank;
use crate::rights::Right;
use crate::util::{lock, str_of, warn, write_private};

/// `answer-confirms` stays a choice for one tab at a time.
const LEVELS: [&str; 3] = ["off", "observe", "answer-questions"];
const FILE: &str = "new-tabs.json";
/// Tabs left out before they had a record.
const MAX_LEFT_OUT: usize = 500;

fn read(raw: &Value) -> Option<Value> {
    let level = str_of(raw, "level");
    LEVELS.contains(&level).then(|| {
        let left_out: Vec<&str> = raw["leftOut"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        json!({"version": 1, "level": level, "at": raw["at"], "by": raw["by"], "leftOut": left_out})
    })
}

/// Every project's default, read once at the start. One that cannot be read
/// is off.
pub(crate) fn load(data: &marvin_base::paths::DataDir) -> HashMap<String, Value> {
    let root = data.0.join("supervisor");
    let mut out = HashMap::new();
    for project in fsx::read_dir_names(&root).unwrap_or_default() {
        let file = root.join(&project).join(FILE);
        match fsx::read_text(&file) {
            Ok(text) => match json::parse(&text).as_ref().and_then(read) {
                Some(held) => {
                    out.insert(project, held);
                }
                None => warn(&format!(
                    "[supervisor] {} is not readable; new tabs are off",
                    file.display()
                )),
            },
            // The folder also holds files of its own.
            Err(why)
                if matches!(
                    why.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(why) => warn(&format!(
                "[supervisor] {} cannot be read, new tabs are off: {why}",
                file.display()
            )),
        }
    }
    out
}

impl Supervisor {
    fn new_tabs(&self, project: &str) -> Value {
        lock(&self.new_tabs).get(project).cloned().unwrap_or_else(
            || json!({"version": 1, "level": "off", "at": null, "by": null, "leftOut": []}),
        )
    }

    fn save_new_tabs(&self, project: &str, held: Value) -> Result<(), String> {
        let dir = self.ensure_dir(project)?;
        write_private(&dir.join(FILE), &held, Value::is_object)?;
        lock(&self.new_tabs).insert(project.into(), held);
        Ok(())
    }

    /// The default as the status shows it.
    pub(crate) fn new_tabs_view(&self, project: &str) -> Value {
        let held = self.new_tabs(project);
        json!({"level": held["level"], "at": held["at"], "by": held["by"]})
    }

    /// The action `new-tabs`.
    pub(crate) fn set_new_tabs(
        &self,
        project: &str,
        input: &Value,
        hand: Hand,
        right: &Right,
    ) -> Result<(), Refusal> {
        let level = str_of(input, "level");
        if !LEVELS.contains(&level) {
            return Err((400, format!("level must be one of {}", LEVELS.join(", "))));
        }
        let _held = lock(&self.states);
        let mut held = self.new_tabs(project);
        let widens = rank(Some(level)) > rank(held["level"].as_str());
        right.check(hand, widens).map_err(|why| (403, why.into()))?;
        held["level"] = level.into();
        held["at"] = self.now_iso().into();
        held["by"] = hand.name().into();
        self.save_new_tabs(project, held)
            .map_err(|why| (500, why))?;
        let state = self.state(project);
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "new-tabs", "by": hand.name(), "tab": null, "wakeId": null,
                "mode": state["mode"], "reason": format!("{}: new-tabs {level}", hand.name())}),
        );
        self.announce(
            "supervisor.state",
            json!({"projectId": project, "revision": state["revision"],
                "mode": state["mode"], "paused": state["paused"]}),
        );
        Ok(())
    }

    /// The user turned a tab off before its first message: there is no record
    /// yet, and the default must not reach it. Called with `states` held.
    pub(crate) fn note_left_out(&self, project: &str, session: &str) -> Result<(), String> {
        if self.meta(project, session).is_some() {
            return Ok(());
        }
        let mut held = self.new_tabs(project);
        let mut all: Vec<String> = held["leftOut"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .filter(|id| id != session && self.meta(project, id).is_none())
            .collect();
        if all.len() >= MAX_LEFT_OUT {
            return Err(format!(
                "{MAX_LEFT_OUT} tabs without a first message are already left out"
            ));
        }
        all.push(session.into());
        held["leftOut"] = all.into();
        self.save_new_tabs(project, held)
    }

    /// Before a tab's record is first written. `left_out`: it was opened with
    /// the supervisor off for it. What was chosen for this one tab wins.
    pub fn note_new_tab(&self, project: &str, session: &str, left_out: bool) {
        let _held = lock(&self.states);
        let mut s = self.state(project);
        let chosen = s["delegation"].get(session).is_some();
        let held = self.new_tabs(project);
        let default = str_of(&held, "level");
        let excluded = held["leftOut"]
            .as_array()
            .is_some_and(|all| all.iter().any(|id| id == session));
        let level = match left_out {
            true if chosen => "off",
            true => return,
            false if chosen || excluded || default == "off" => return,
            false => default,
        };
        if self.is_supervisor_session(session) {
            return;
        }
        Self::set_delegation(&mut s, session, level);
        let state = match self.commit(project, s) {
            Ok(state) => state,
            Err(why) => {
                warn(&format!(
                    "[supervisor] a new tab's default not saved: {why}"
                ));
                return;
            }
        };
        let by = if left_out {
            "left out as it opened"
        } else {
            "the default for new tabs"
        };
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "delegate", "by": "marvin", "tab": session, "wakeId": null,
                "mode": state["mode"], "reason": format!("{by}: delegate {session}={level}"),
                "reasonCode": "new-tab-default"}),
        );
    }
}
