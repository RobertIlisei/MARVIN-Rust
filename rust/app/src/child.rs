//! The original engine as a child process. Only this child, and what it
//! started in its own process group, is ever signalled.

use marvin_base::spawn::StartAsync as _;
use std::process::Stdio;
use std::time::Duration;

use nix::sys::signal::{Signal, kill, killpg};
use nix::unistd::Pid;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{ChildStdin, Command};
use tokio::sync::watch;

use crate::config::Config;
use crate::{log, proxy};

/// How long the original gets to stop its own programs before it is killed.
const GRACE: Duration = Duration::from_secs(5);
const HEAP_LIMIT_MB: u32 = 8192;

/// Kills the child's group when the pipe from this process closes, which the
/// kernel does however this process ends.
const REAPER: &str =
    r#"read -r _; kill -TERM -- "-$1" 2>/dev/null; sleep 3; kill -KILL -- "-$1" 2>/dev/null"#;

/// The environment the original runs with, as its own children see it: what
/// `spawn` sets, plus the lock setting its start-up hook adds.
pub fn environment(config: &Config) -> Vec<(String, String)> {
    let set = [
        ("PATH", config.search_path.clone()),
        ("PORT", config.original_port.to_string()),
        ("HOSTNAME", "127.0.0.1".to_string()),
        ("NODE_ENV", "production".to_string()),
        ("MARVIN_DATA_DIR", config.data_dir.display().to_string()),
        ("NEXT_SHARP_PATH", String::new()),
    ];
    let mut env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| k != "MARVIN_PORT" && !set.iter().any(|(name, _)| name == k))
        .collect();
    env.extend(set.map(|(k, v)| (k.to_string(), v)));
    if !env.iter().any(|(k, _)| k == "GIT_OPTIONAL_LOCKS") {
        env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    }
    env
}

pub struct Engine {
    pid: Pid,
    /// `Some(how it ended)` once the child and its group are gone.
    ended: watch::Receiver<Option<String>>,
    stopping: watch::Sender<bool>,
}

async fn port_is_free(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).await.is_err()
        && TcpListener::bind(("127.0.0.1", port)).await.is_ok()
}

fn reaper(group: Pid) -> Result<(tokio::process::Child, Option<ChildStdin>), String> {
    let mut child = Command::from(marvin_base::spawn::command("/bin/sh", None))
        .args(["-c", REAPER, "sh", &group.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .start()
        .map_err(|e| format!("Cannot start the watcher for the original engine: {e}"))?;
    let pipe = child.stdin.take();
    Ok((child, pipe))
}

impl Engine {
    pub async fn spawn(config: &Config) -> Result<Self, String> {
        if !port_is_free(config.original_port).await {
            return Err(format!(
                "Port {} is already in use, so the original engine cannot start there. \
                 Set MARVIN_ORIGINAL_PORT to a free port.",
                config.original_port
            ));
        }
        let directory = config.server_js.parent().ok_or("server.js has no folder")?;
        let mut child = Command::from(marvin_base::spawn::command(
            &config.node,
            Some(&config.search_path),
        ))
        .arg(format!("--max-old-space-size={HEAP_LIMIT_MB}"))
        .arg(&config.server_js)
        .current_dir(directory)
        .env("PATH", &config.search_path)
        .env("PORT", config.original_port.to_string())
        .env("HOSTNAME", "127.0.0.1")
        .env("NODE_ENV", "production")
        .env("MARVIN_DATA_DIR", &config.data_dir)
        .env("NEXT_SHARP_PATH", "")
        .env_remove("MARVIN_PORT")
        .stdin(Stdio::null())
        .process_group(0)
        .start()
        .map_err(|e| format!("Cannot start the original engine: {e}"))?;
        let id = child.id().ok_or("The original engine ended at once")?;
        let pid = Pid::from_raw(i32::try_from(id).map_err(|e| e.to_string())?);

        let (mut watcher, pipe) = match reaper(pid) {
            Ok(pair) => pair,
            Err(e) => {
                let _ = killpg(pid, Signal::SIGKILL);
                return Err(e);
            }
        };
        let (ended_tx, ended) = watch::channel(None);
        let (stopping, stopping_rx) = watch::channel(false);
        tokio::spawn(async move {
            let status = match child.wait().await {
                Ok(status) => status.to_string(),
                Err(e) => e.to_string(),
            };
            if !*stopping_rx.borrow() {
                log(&format!(
                    "the original engine stopped on its own ({status})"
                ));
            }
            // What it started and left behind goes with it.
            if killpg(pid, Signal::SIGTERM).is_ok() {
                for _ in 0..20 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if killpg(pid, None).is_err() {
                        break;
                    }
                }
                let _ = killpg(pid, Signal::SIGKILL);
            }
            // Killed before its pipe closes: the group id is free to reuse.
            let _ = watcher.kill().await;
            drop(pipe);
            let _ = ended_tx.send(Some(status));
        });
        Ok(Self {
            pid,
            ended,
            stopping,
        })
    }

    pub fn pid(&self) -> i32 {
        self.pid.as_raw()
    }

    pub fn ended(&self) -> Option<String> {
        self.ended.borrow().clone()
    }

    /// Until `/api/health` answers 200 with our data folder.
    pub async fn wait_until_healthy(&self, config: &Config) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(status) = self.ended() {
                return Err(format!(
                    "The original engine stopped while starting ({status})"
                ));
            }
            if let Some(health) = proxy::child_health(config.original_port).await {
                let data = health.get("dataDir").and_then(|d| d.as_str());
                if data != config.data_dir.to_str() {
                    return Err(format!(
                        "The engine on port {} does not use our data folder, so it is not ours",
                        config.original_port
                    ));
                }
                return Ok(());
            }
            if tokio::time::Instant::now() > deadline {
                return Err("The original engine did not answer /api/health in 90 seconds".into());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// SIGTERM, a grace period, then SIGKILL. Returns when it is gone.
    pub async fn stop(&self) {
        let mut ended = self.ended.clone();
        if ended.borrow().is_some() {
            return;
        }
        let _ = self.stopping.send(true);
        let _ = kill(self.pid, Signal::SIGTERM);
        if tokio::time::timeout(GRACE, ended.wait_for(Option::is_some))
            .await
            .is_err()
        {
            log("the original engine did not stop in time; killing it");
            let _ = killpg(self.pid, Signal::SIGKILL);
            let _ = ended.wait_for(Option::is_some).await;
        }
    }
}
