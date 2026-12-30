//! What happens after a turn ends: wakeups and background jobs, the control
//! tools the model arms them with, the guards of a close, the supervisor's
//! files, and the routes a window reads and steers them through.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod checkback;
pub mod clock;
pub mod control;
pub mod followups;
pub mod graph_usage;
pub mod jobs;
pub mod machine;
mod memo;
mod output;
pub mod own_consequence;
pub mod routes;
mod routes_tabs;
pub mod sandbox;
pub mod stop_all;
pub mod supervisor;
pub mod wakeups;
mod watch;
pub use watch::proposal_view;

pub use followups::Followups;

use std::sync::{Mutex, MutexGuard, PoisonError};

use marvin_base::{js, json};
use serde_json::{Map, Value};

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn warn(message: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{message}");
}

/// One `[marvin.telemetry]` line, `at` last.
pub(crate) fn telemetry(fields: Value) {
    use std::io::Write;
    let mut line = Map::new();
    if let Value::Object(fields) = fields {
        line.extend(fields);
    }
    line.insert("at".into(), js::now_iso().into());
    let _ = writeln!(
        std::io::stdout(),
        "[marvin.telemetry] {}",
        json::stringify(&Value::Object(line))
    );
}
