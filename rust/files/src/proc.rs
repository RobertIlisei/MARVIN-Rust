//! `spawn` as the routes use it: everything collected, killed after a time-out.

use std::process::Stdio;
use std::time::Duration;

use marvin_base::spawn::StartAsync as _;
use marvin_policy::exec::command_on;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::ctx::Ctx;

#[derive(Debug, Clone)]
pub struct Output {
    pub stdout: Vec<u8>,
    /// Nothing when a signal ended it.
    pub code: Option<i32>,
    pub timed_out: bool,
}

/// A command with the original's environment.
pub fn command(ctx: &Ctx, program: &str, cwd: &str) -> Command {
    let path = ctx.env.iter().rev().find(|(name, _)| name == "PATH");
    let mut command = command_on(program, path.map(|(_, value)| value.as_str()));
    command
        .env_clear()
        .envs(ctx.env.iter().map(|(k, v)| (k, v)))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

/// `Err` when the program could not be started.
pub async fn run(mut command: Command, timeout: Duration) -> std::io::Result<Output> {
    let mut child = command.start()?;
    let mut pipe = child.stdout.take();
    let mut stdout = Vec::new();
    let finished = tokio::time::timeout(timeout, async {
        if let Some(pipe) = pipe.as_mut() {
            let _ = pipe.read_to_end(&mut stdout).await;
        }
        child.wait().await
    })
    .await;
    Ok(match finished {
        Ok(status) => Output {
            stdout,
            code: status?.code(),
            timed_out: false,
        },
        Err(_) => {
            // Our own child, not yet reaped.
            let _ = child.kill().await;
            Output {
                stdout,
                code: None,
                timed_out: true,
            }
        }
    })
}
