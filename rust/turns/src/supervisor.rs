//! `supervisor-touch.ts`: a turn the supervisor started or answered into. From
//! then on a human-only act in it is the user's alone.

use std::collections::HashMap;

use marvin_base::js;
use marvin_sessions::meta;
use marvin_sessions::transcript::{Unreadable, append_session_turn};
use serde_json::{Map, Value, json};

use crate::confirms::Rule;
use crate::engine::{Engine, lock};
use crate::host::WakeupRecord;
use crate::pending::EXTERNAL;
use crate::registry::{Event, LiveTurn};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchBy {
    Message,
    Answer,
    Confirm,
}

impl TouchBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Answer => "answer",
            Self::Confirm => "confirm",
        }
    }
}

impl TouchBy {
    pub fn of(by: &str) -> Self {
        match by {
            "answer" => Self::Answer,
            "confirm" => Self::Confirm,
            _ => Self::Message,
        }
    }
}

/// The turn that armed a follow-up, in the follow-up's record.
const FROM_TURN: &str = "fromTurn";
const TOUCHED: &str = "supervisorTouched";
/// The session's last turn that heard another program, in its meta.
const EXTERNAL_TURN: &str = "externalTurn";

/// Who had a hand in a turn beside the user. What grows out of it without the
/// user, a wakeup or a job's end, keeps this (ADR-0127 §5, ADR-0151).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    pub touched: Option<TouchBy>,
    pub external: bool,
}

impl Marks {
    /// As a follow-up's record holds them.
    pub fn record(self) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(by) = self.touched {
            out.insert(TOUCHED.into(), by.as_str().into());
        }
        if self.external {
            out.insert(EXTERNAL.into(), true.into());
        }
        out
    }
}

/// `{turnId, at, by}` of each session's last touched turn.
pub type Touches = HashMap<String, Value>;

/// The rules whose card the supervisor may never answer in a touched turn.
pub fn human_only(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::SupervisorTouched
            | Rule::SharedTree
            | Rule::MeteredCi
            | Rule::Lane
            | Rule::SessionWorktree
            | Rule::Discard
            | Rule::WorktreeMerge
            | Rule::UnknownTool
    )
}

impl Engine {
    pub fn mark_turn_touched(
        &self,
        project: &str,
        session: &str,
        turn: &str,
        by: TouchBy,
    ) -> Value {
        let touched = {
            let mut touches = lock(&self.touches);
            if let Some(held) = touches.get(session).filter(|t| t["turnId"] == turn) {
                return held.clone();
            }
            let touched = json!({"turnId": turn, "at": js::now_iso(), "by": by.as_str()});
            touches.insert(session.into(), touched.clone());
            touched
        };
        let patch = [("supervisorTouched", Some(touched.clone()))];
        let mut record = json!({"type": "turn.supervisor-touched"});
        let mut announced = json!({"projectId": project, "marvinSessionId": session});
        for key in ["turnId", "at", "by"] {
            record[key] = touched[key].clone();
            announced[key] = touched[key].clone();
        }
        // The mark stands in memory; a failure loses only the record.
        let _ = meta::update_session_meta(&self.data, project, session, &patch, js::now_ms());
        let _ = append_session_turn(&self.data, project, session, &record);
        self.turns.announce(Event {
            name: "turn.supervisor-touched",
            data: announced.into(),
        });
        touched
    }

    pub fn is_turn_touched(&self, turn: &str) -> bool {
        lock(&self.touches).values().any(|t| t["turnId"] == turn)
    }

    pub fn touched_turn_for(
        &self,
        project: &str,
        session: &str,
    ) -> Result<Option<Value>, Unreadable> {
        if let Some(touched) = lock(&self.touches).get(session) {
            return Ok(Some(touched.clone()));
        }
        let meta = meta::read_session_meta(&self.data, project, session)?;
        Ok(meta.and_then(|m| m.get("supervisorTouched").cloned()))
    }

    /// Who had a hand in this turn, as far as it is known now.
    pub fn marks(&self, project: &str, session: &str, turn: &str) -> Marks {
        if let Some(marks) = lock(&self.marked).get(turn) {
            return *marks;
        }
        let touched = self.touched_turn_for(project, session).ok().flatten();
        let live = self.turns.by_turn_id(turn);
        let heard = || {
            self.meta(project, session)
                .is_some_and(|m| m.get(EXTERNAL_TURN).is_some_and(|t| t == turn))
        };
        Marks {
            touched: touched
                .filter(|t| t["turnId"] == turn)
                .map(|t| TouchBy::of(t["by"].as_str().unwrap_or_default())),
            external: live.is_some_and(|t| t.heard_external()) || heard(),
        }
    }

    /// When the turn's program is gone and nobody can step in any more.
    pub(crate) fn keep_marks(&self, turn: &LiveTurn) {
        let marks = self.marks(&turn.project, &turn.session, &turn.turn);
        if marks != Marks::default() {
            lock(&self.marked).insert(turn.turn.clone(), marks);
        }
        // The turn that another program started is noted since its start.
        if marks.external && !turn.external {
            self.note_external_turn(turn);
        }
    }

    /// For the resume after a restart.
    pub(crate) fn note_external_turn(&self, turn: &LiveTurn) {
        let patch = [(EXTERNAL_TURN, Some(turn.turn.clone().into()))];
        let (project, session) = (&turn.project, &turn.session);
        let _ = meta::update_session_meta(&self.data, project, session, &patch, js::now_ms());
    }

    /// What the turn that armed this now gets with it. The marks are asked for
    /// a second time: somebody may have stepped in after it was armed.
    pub fn marks_of(&self, project: &str, session: &str, record: &WakeupRecord) -> Marks {
        let by = record.text(TOUCHED).filter(|by| !by.is_empty());
        let late = record
            .text(FROM_TURN)
            .map(|turn| self.marks(project, session, turn))
            .unwrap_or_default();
        Marks {
            touched: by.map(TouchBy::of).or(late.touched),
            external: late.external || record.0.get(EXTERNAL) == Some(&Value::Bool(true)),
        }
    }

    /// What a follow-up of a running turn inherits, for its record.
    pub fn follow_up_marks(&self, project: &str, session: &str, turn: &str) -> Map<String, Value> {
        let mut out = self.marks(project, session, turn).record();
        out.insert(FROM_TURN.into(), turn.into());
        out
    }

    /// How the supervisor touched the tab's last turn, if it did. A message
    /// that is not the user's goes on from there.
    pub fn last_touch(&self, project: &str, session: &str) -> Option<TouchBy> {
        let last = match self.turns.get(session) {
            Some(turn) => turn.turn.clone(),
            None => {
                let meta = self.meta(project, session)?;
                meta.get("lastTurn")?["turnId"].as_str()?.to_string()
            }
        };
        self.marks(project, session, &last).touched
    }

    /// Decided when asked, from the rule that raised the card and the touch, and
    /// from whose server its tool is.
    pub fn is_user_only_confirm(&self, turn: &str, tool_use: &str) -> bool {
        let ruled = match self.confirms.raised(turn, tool_use) {
            Some((_, Some(rule))) if human_only(rule) => {
                rule == Rule::SupervisorTouched || self.is_turn_touched(turn)
            }
            _ => false,
        };
        ruled || self.confirms.from_foreign_server(turn, tool_use)
    }
}
