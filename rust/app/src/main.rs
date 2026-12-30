//! `marvin-engine`: the front door of the Rust version (RUST-006).

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::process::ExitCode;

use marvin_engine::user_key::UserKey;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    if marvin_engine::watchdog(&arguments) {
        return ExitCode::SUCCESS;
    }
    match UserKey::handed_over(&arguments) {
        Ok(key) => serve(key),
        Err(message) => {
            marvin_engine::log(&message);
            ExitCode::FAILURE
        }
    }
}

fn serve(key: Option<UserKey>) -> ExitCode {
    let served = marvin_engine::run_to_end(marvin_engine::run(key));
    match served.map_err(|e| e.to_string()).and_then(|ran| ran) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            marvin_engine::log(&message);
            ExitCode::FAILURE
        }
    }
}
