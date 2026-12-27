//! One line of the program's output. The whole line is kept, so unknown types
//! and fields survive; the accessors read what MARVIN reads.

use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind<'a> {
    System,
    Assistant,
    User,
    Result,
    StreamEvent,
    RateLimit,
    CommandLifecycle,
    Unknown(&'a str),
}

#[derive(Debug, Clone)]
pub struct Message {
    line: String,
    json: Map<String, Value>,
}

impl Message {
    pub(crate) fn new(line: String, json: Map<String, Value>) -> Self {
        Self { line, json }
    }
    /// The line exactly as the program wrote it.
    pub fn line(&self) -> &str {
        &self.line
    }
    pub fn json(&self) -> &Map<String, Value> {
        &self.json
    }
    pub fn into_json(self) -> Value {
        Value::Object(self.json)
    }
    fn text(&self, key: &str) -> Option<&str> {
        self.json.get(key).and_then(Value::as_str)
    }
    pub fn kind(&self) -> MessageKind<'_> {
        match self.text("type").unwrap_or_default() {
            "system" => MessageKind::System,
            "assistant" => MessageKind::Assistant,
            "user" => MessageKind::User,
            "result" => MessageKind::Result,
            "stream_event" => MessageKind::StreamEvent,
            "rate_limit_event" => MessageKind::RateLimit,
            "command_lifecycle" => MessageKind::CommandLifecycle,
            other => MessageKind::Unknown(other),
        }
    }
    pub fn subtype(&self) -> Option<&str> {
        self.text("subtype")
    }
    pub fn session_id(&self) -> Option<&str> {
        self.text("session_id")
    }
    pub fn uuid(&self) -> Option<&str> {
        self.text("uuid")
    }
    /// The content blocks of an `assistant` or `user` message.
    pub fn content(&self) -> &[Value] {
        self.json
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }
    /// The answer text of a successful `result`.
    pub fn result_text(&self) -> Option<&str> {
        self.text("result")
    }
    pub fn total_cost_usd(&self) -> Option<f64> {
        self.json.get("total_cost_usd").and_then(Value::as_f64)
    }
}
