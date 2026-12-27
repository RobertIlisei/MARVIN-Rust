//! The crate's side of `tools/session-diff.mjs`.
//!
//!   sessions list <session> <options as JSON>
//!   sessions fork <session> <options as JSON>

use marvin_claude::{ForkOptions, ListOptions, fork_session, get_session_messages};
use serde_json::{Value, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [what, session, options] = args.as_slice() else {
        return Err("list|fork <session> <options>".into());
    };
    let o: Value = serde_json::from_str(options)?;
    let out = if what == "list" {
        let options = ListOptions {
            limit: o["limit"].as_u64().map(usize::try_from).transpose()?,
            offset: usize::try_from(o["offset"].as_u64().unwrap_or(0))?,
            include_system_messages: o["includeSystemMessages"] == true,
            ..ListOptions::default()
        };
        Value::from(get_session_messages(session, &options))
    } else {
        let options = ForkOptions {
            up_to_message_id: o["upToMessageId"].as_str().map(str::to_owned),
            title: o["title"].as_str().map(str::to_owned),
            ..ForkOptions::default()
        };
        match fork_session(session, &options) {
            Ok(id) => json!({"sessionId": id}),
            Err(e) => json!({"error": e.to_string()}),
        }
    };
    println!("{out}");
    Ok(())
}
