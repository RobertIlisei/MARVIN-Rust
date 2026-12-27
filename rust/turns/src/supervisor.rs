//! `supervisor-touch.ts`: a turn the supervisor started or answered into. From
//! then on a human-only act in it is the user's alone.

use std::collections::HashMap;

use marvin_base::js;
use marvin_sessions::meta;
use marvin_sessions::transcript::{Unreadable, append_session_turn};
use serde_json::{Value, json};

use crate::confirms::Rule;
use crate::engine::{Engine, lock};
use crate::registry::Event;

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

    /// Decided when asked, from the rule that raised the card and the touch.
    pub fn is_user_only_confirm(&self, turn: &str, tool_use: &str) -> bool {
        match self.confirms.raised(turn, tool_use) {
            Some((_, Some(rule))) if human_only(rule) => {
                rule == Rule::SupervisorTouched || self.is_turn_touched(turn)
            }
            _ => false,
        }
    }
}
