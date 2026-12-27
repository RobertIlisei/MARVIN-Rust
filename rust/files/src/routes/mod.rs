//! The route handlers, free of any web framework. The front door applies the
//! CSRF check before it calls a mutating one, as each original handler does
//! first of all. `None` leaves the request to the original.

pub mod git;
pub mod projects;
pub mod read;
pub mod write;

use marvin_base::js;
use serde_json::Value;

use crate::reply::{Reply, Step, stop};

/// The query string as `URLSearchParams` reads it.
pub struct Query(Vec<(String, String)>);

impl Query {
    pub fn of(raw: Option<&str>) -> Self {
        Query(
            form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
                .into_owned()
                .collect(),
        )
    }

    /// `searchParams.get`: the first one.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// `req.json()`: UTF-8 with replacement, a leading BOM dropped. JSON this reader
/// cannot hold (a lone surrogate, nesting past 128) is refused too.
pub fn json_body(body: &[u8]) -> Option<Value> {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    serde_json::from_str(&String::from_utf8_lossy(body)).ok()
}

/// The body whose properties a handler reads: reading one of `null` throws, and
/// any other value that is not an object has none of them.
pub fn body_of(body: &[u8], invalid: &str) -> Step<Value> {
    match json_body(body) {
        None => stop(Reply::error(400, invalid)),
        Some(Value::Null) => stop(Reply::thrown()),
        Some(value) => Ok(value),
    }
}

/// `value?.trim()`: nothing for a missing or `null` value, a throw otherwise
/// unless it is a string.
pub fn trimmed(value: Option<&Value>) -> Step<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(js::trim(s).to_string())),
        Some(_) => stop(Reply::thrown()),
    }
}
