//! An answer as the original's routes give it.

use marvin_base::json;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn new(status: u16, body: Vec<u8>) -> Self {
        Reply {
            status,
            headers: Vec::new(),
            body,
        }
    }

    /// `NextResponse.json(value, { status })`.
    pub fn json(status: u16, value: &Value) -> Self {
        Reply::new(status, json::stringify(value).into_bytes())
            .header("content-type", "application/json")
    }

    pub fn ok(value: &Value) -> Self {
        Reply::json(200, value)
    }

    /// `NextResponse.json({ error }, { status })`.
    pub fn error(status: u16, error: &str) -> Self {
        Reply::json(status, &json!({ "error": error }))
    }

    /// What a throw in the original comes out as.
    pub fn thrown() -> Self {
        Reply::new(500, Vec::new())
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

/// A step that either goes on with `T` or ends the request with an answer.
pub type Step<T> = Result<T, Box<Reply>>;

pub fn stop<T>(reply: Reply) -> Step<T> {
    Err(Box::new(reply))
}
