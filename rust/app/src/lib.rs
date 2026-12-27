//! The front door: answers the routes that are ported, hands every other
//! request to the original engine, which runs as a child process.

pub mod child;
pub mod config;
pub mod csrf;
pub mod files;
pub mod graph;
pub mod guard;
pub mod health;
pub mod models;
pub mod notes;
pub mod paths;
pub mod proxy;
pub mod routes;
pub mod scan;
pub mod sessions;
pub mod settings;
mod turn;
pub mod turns;

use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};

/// One line on standard error. A closed pipe is not an error worth dying for.
pub fn log(message: &str) {
    let _ = writeln!(std::io::stderr(), "[marvin-engine] {message}");
}

/// One engine over a data folder (RUST-011). Held until the process ends.
fn lock_data_dir(data_dir: &Path) -> Result<File, String> {
    let path = data_dir.join("engine.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    file.try_lock().map_err(|_| {
        format!(
            "Another engine already runs over the data folder {}",
            data_dir.display()
        )
    })?;
    Ok(file)
}

/// The watchdog of the programs: this executable again, waiting for the engine
/// that started it to go.
pub fn watchdog(arguments: &[String]) -> bool {
    let [_, first, data_dir] = arguments else {
        return false;
    };
    if first != turn::WATCHDOG_ARGUMENT {
        return false;
    }
    let data = marvin_base::paths::DataDir(data_dir.into());
    let marker = marvin_turns::reaper::marker(&data);
    marvin_turns::reaper::watch(std::io::stdin().lock(), &marker);
    true
}

/// Start, serve until SIGTERM, SIGINT or SIGHUP, then stop.
pub async fn run() -> Result<(), String> {
    let config = config::Config::from_env()?;
    // Installed before the child exists, so a signal during start-up cannot
    // leave it behind.
    let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    let mut hup = signal(SignalKind::hangup()).map_err(|e| e.to_string())?;

    let listener = TcpListener::bind(("127.0.0.1", config.port))
        .await
        .map_err(|e| format!("Cannot listen on 127.0.0.1:{}: {e}", config.port))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;

    let _lock = lock_data_dir(&config.data_dir)?;

    let app = if config.rust_turns {
        let ignored: Vec<String> = std::env::vars()
            .map(|(k, _)| k)
            .filter(|k| k.starts_with("MARVIN_RUST_ROUTE_"))
            .collect();
        if !ignored.is_empty() {
            log(&format!(
                "MARVIN_RUST_TURNS=rust has no original to send to; ignored: {}",
                ignored.join(", ")
            ));
        }
        let turns = turn::TurnService::start(&config).await?;
        Arc::new(routes::App::new(config, routes::Behind::Rust(turns)))
    } else {
        let child = child::Engine::spawn(&config).await?;
        Arc::new(routes::App::new(config, routes::Behind::Original(child)))
    };

    let result = tokio::select! {
        result = serve(listener, address, app.clone()) => result,
        _ = term.recv() => Ok(()),
        _ = int.recv() => Ok(()),
        _ = hup.recv() => Ok(()),
    };
    match &app.behind {
        routes::Behind::Original(child) => child.stop().await,
        routes::Behind::Rust(turns) => turns.stop().await,
    }
    result
}

async fn serve(
    listener: TcpListener,
    address: SocketAddr,
    app: Arc<routes::App>,
) -> Result<(), String> {
    let behind = match &app.behind {
        routes::Behind::Original(child) => {
            child.wait_until_healthy(&app.config).await?;
            format!(
                "original engine on port {} (pid {})",
                app.config.original_port,
                child.pid()
            )
        }
        routes::Behind::Rust(_) => "turns in Rust".to_string(),
    };
    log(&format!(
        "listening on http://{address}, {behind}, data folder {}",
        app.config.data_dir.display()
    ));
    let service = routes::router(app).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .await
        .map_err(|e| e.to_string())
}
