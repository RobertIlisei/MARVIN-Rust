//! The front door: answers the routes that are ported, hands every other
//! request to the original engine, which runs as a child process.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod child;
pub mod config;
pub mod csrf;
pub mod files;
pub mod graph;
pub mod guard;
pub mod health;
pub mod models;
pub mod notes;
pub mod ownership;
pub mod paths;
pub mod proxy;
pub mod routes;
pub mod scan;
pub mod sessions;
pub mod settings;
mod turn;
pub mod turns;
pub mod user_key;

use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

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
    marvin_turns::reaper::watch(std::io::stdin().lock(), &data);
    true
}

/// How long blocking work may take to return after the engine has stopped.
const LAST_WORK: Duration = Duration::from_secs(10);

/// Runs `served`, then keeps the runtime until its blocking threads are done. A
/// runtime that is dropped first shuts its timers under a thread that still
/// awaits one: it panics, and what it was writing stays half done.
pub fn run_to_end<F: Future>(served: F) -> std::io::Result<F::Output> {
    let threads = Arc::new(AtomicUsize::new(0));
    let (started, stopped) = (threads.clone(), threads.clone());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(move || {
            started.fetch_add(1, Ordering::SeqCst);
        })
        .on_thread_stop(move || {
            stopped.fetch_sub(1, Ordering::SeqCst);
        })
        // An idle blocking thread leaves soon, so that the busy ones can be counted.
        .thread_keep_alive(Duration::from_millis(100))
        .build()?;
    let out = runtime.block_on(served);
    let workers = runtime.metrics().num_workers();
    runtime.block_on(async {
        let until = tokio::time::Instant::now() + LAST_WORK;
        // A thread only just asked for is counted once it runs.
        tokio::time::sleep(Duration::from_millis(200)).await;
        while threads.load(Ordering::SeqCst) > workers && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    Ok(out)
}

/// A listener on every address or on `::1` leaves 127.0.0.1 free to bind, so
/// binding alone does not tell whether an engine is there.
async fn nothing_answers(port: u16) -> Result<(), String> {
    for host in ["127.0.0.1", "::1"] {
        let connect = tokio::net::TcpStream::connect((host, port));
        let answered = tokio::time::timeout(Duration::from_secs(2), connect).await;
        if matches!(answered, Ok(Ok(_))) {
            return Err(format!(
                "Another MARVIN engine, or another program, answers on port {port}. Quit it (the \
                 other MARVIN app, or `bin/marvin start`) and start this one again. Nothing was \
                 written."
            ));
        }
    }
    Ok(())
}

/// Start, serve until SIGTERM, SIGINT or SIGHUP, then stop. With the user's
/// key, a request without it is another program's.
pub async fn run(user_key: Option<user_key::UserKey>) -> Result<(), String> {
    let config = config::Config::from_env()?;
    // Installed before the child exists, so a signal during start-up cannot
    // leave it behind.
    let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    let mut hup = signal(SignalKind::hangup()).map_err(|e| e.to_string())?;

    // In the normal MARVIN's place the folder is one another engine may be
    // using, so the port says so before anything is written.
    if config.replaces {
        nothing_answers(config.port).await?;
    }
    let listener = TcpListener::bind(("127.0.0.1", config.port))
        .await
        .map_err(|e| format!("Cannot listen on 127.0.0.1:{}: {e}", config.port))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;

    config::create_private_dir(&config.data_dir)?;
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
        Arc::new(routes::App::new(
            config,
            routes::Behind::Rust(turns),
            user_key,
        ))
    } else {
        let child = child::Engine::spawn(&config).await?;
        Arc::new(routes::App::new(
            config,
            routes::Behind::Original(child),
            user_key,
        ))
    };

    let in_app = app.config.app;
    let (why, result) = tokio::select! {
        result = serve(listener, address, app.clone()) => ("the server ended", result),
        _ = term.recv() => ("SIGTERM", Ok(())),
        _ = int.recv() => ("SIGINT", Ok(())),
        _ = hup.recv() => ("SIGHUP", Ok(())),
        () = orphaned(), if in_app => ("the app that started it is gone", Ok(())),
    };
    // A log that ends without these two lines is a crash or a kill.
    log(&format!("stopping: {why}"));
    match &app.behind {
        routes::Behind::Original(child) => child.stop().await,
        routes::Behind::Rust(turns) => turns.stop().await,
    }
    log("stopped");
    result
}

/// Returns when the process that started this one has ended. The app that is
/// force quit or crashes sends no signal, and its engine must not stay.
async fn orphaned() {
    let parent = std::os::unix::process::parent_id();
    while std::os::unix::process::parent_id() == parent {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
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

#[cfg(test)]
mod last_work {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn blocking_work_that_still_awaits_a_timer_is_finished() {
        let done = Arc::new(AtomicBool::new(false));
        let mark = done.clone();
        run_to_end(async move {
            let runtime = tokio::runtime::Handle::current();
            tokio::task::spawn_blocking(move || {
                runtime.block_on(tokio::time::sleep(Duration::from_millis(300)));
                mark.store(true, Ordering::SeqCst);
            });
        })
        .expect("a runtime");
        assert!(done.load(Ordering::SeqCst));
    }
}
