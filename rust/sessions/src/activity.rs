//! `session-activity.ts`: what each session's turn is doing right now. Memory
//! of the process that runs the turns; the caller announces a change.

use std::collections::HashMap;

use marvin_base::js;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    /// `thinking`, `writing` or `tool`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub turn_id: String,
    pub since: String,
}

/// What one stream event says, if anything.
pub fn derive_activity(event: &Value) -> Option<(&'static str, Option<String>)> {
    match event.get("type").and_then(Value::as_str)? {
        "assistant" => {
            let blocks = event.pointer("/message/content")?.as_array()?;
            let of = |kind: &str| {
                blocks
                    .iter()
                    .find(|b| b.get("type").and_then(Value::as_str) == Some(kind))
            };
            if let Some(tool) = of("tool_use") {
                let name = tool.get("name").and_then(Value::as_str);
                Some(("tool", name.map(str::to_string)))
            } else {
                of("text").map(|_| ("writing", None))
            }
        }
        // A tool result came back: the model is reading it.
        "user" => Some(("thinking", None)),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct Activities {
    current: HashMap<String, Activity>,
}

impl Activities {
    /// Records a change and hands it back to be announced; `None` when nothing
    /// changed.
    pub fn set(
        &mut self,
        session_id: &str,
        turn_id: &str,
        state: &'static str,
        tool: Option<String>,
        now_ms: i64,
    ) -> Option<Activity> {
        let tool = tool.filter(|t| !t.is_empty());
        if self
            .current
            .get(session_id)
            .is_some_and(|p| p.state == state && p.tool == tool && p.turn_id == turn_id)
        {
            return None;
        }
        let next = Activity {
            state,
            tool,
            turn_id: turn_id.to_string(),
            since: js::iso(now_ms),
        };
        self.current.insert(session_id.to_string(), next.clone());
        Some(next)
    }

    pub fn note_event(
        &mut self,
        session_id: &str,
        turn_id: &str,
        event: &Value,
        now_ms: i64,
    ) -> Option<Activity> {
        let (state, tool) = derive_activity(event)?;
        self.set(session_id, turn_id, state, tool, now_ms)
    }

    pub fn clear(&mut self, session_id: &str) {
        self.current.remove(session_id);
    }

    pub fn get(&self, session_id: &str) -> Option<&Activity> {
        self.current.get(session_id)
    }
}
