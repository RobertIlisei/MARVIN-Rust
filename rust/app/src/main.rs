//! `marvin-engine`: the front door of the Rust version (RUST-006).

use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    if marvin_engine::watchdog(&arguments) {
        return ExitCode::SUCCESS;
    }
    serve()
}

fn serve() -> ExitCode {
    let served = marvin_engine::run_to_end(marvin_engine::run());
    match served.map_err(|e| e.to_string()).and_then(|ran| ran) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            marvin_engine::log(&message);
            ExitCode::FAILURE
        }
    }
}
