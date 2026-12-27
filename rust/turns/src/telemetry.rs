//! `telemetry.ts`: one `[marvin.telemetry]` line on stdout.

use std::io::Write;

use marvin_base::{js, json};
use serde_json::{Map, Value};

/// One line on standard error; a closed pipe is ignored here too.
pub fn warn(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

pub fn log(fields: Value) {
    let mut line = Map::new();
    if let Value::Object(fields) = fields {
        line.extend(fields);
    }
    line.insert("at".into(), js::now_iso().into());
    // A closed pipe must not stop the engine (`stdio-guard.ts`).
    let _ = writeln!(
        std::io::stdout(),
        "[marvin.telemetry] {}",
        json::stringify(&Value::Object(line))
    );
}
