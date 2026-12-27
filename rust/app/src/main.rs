//! `marvin-engine`: the front door of the Rust version (RUST-006).

use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().collect();
    if marvin_engine::watchdog(&arguments) {
        return ExitCode::SUCCESS;
    }
    serve()
}

#[tokio::main]
async fn serve() -> ExitCode {
    match marvin_engine::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            marvin_engine::log(&message);
            ExitCode::FAILURE
        }
    }
}
