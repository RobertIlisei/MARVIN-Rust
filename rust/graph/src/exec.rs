//! `execFile` as Node runs it: arguments as a list, a time limit, a cap on the
//! output, and its error texts, which reach the model.

use marvin_base::spawn::StartAsync as _;
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::steps;

pub struct Run<'a> {
    pub program: &'a str,
    pub args: &'a [String],
    pub cwd: Option<&'a str>,
    pub env: &'a [(String, String)],
    pub timeout: Duration,
    pub max_buffer: usize,
    pub kill: Signal,
}

impl<'a> Run<'a> {
    pub fn new(program: &'a str, args: &'a [String], env: &'a [(String, String)]) -> Self {
        Run {
            program,
            args,
            cwd: None,
            env,
            timeout: Duration::from_secs(30),
            max_buffer: 1024 * 1024,
            kill: Signal::SIGTERM,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It ran to an end that was not exit 0.
    Exit,
    TimedOut,
    MaxBuffer,
    /// It never started; the flag says "no such program".
    Spawn {
        missing: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub kind: Kind,
    /// The exit status, when there is one.
    pub code: Option<i32>,
    /// `err.message`.
    pub message: String,
    pub out: Output,
}

impl Failure {
    pub fn missing(&self) -> bool {
        self.kind == Kind::Spawn { missing: true }
    }
}

type Buffer = Arc<Mutex<(Vec<u8>, bool)>>;

fn text(buffer: &Buffer) -> String {
    let guard = buffer.lock().unwrap_or_else(|e| e.into_inner());
    String::from_utf8_lossy(&guard.0).into_owned()
}

async fn drain(
    pipe: Option<impl AsyncRead + Unpin>,
    into: Buffer,
    cap: usize,
    over: Arc<tokio::sync::Notify>,
) {
    let Some(mut pipe) = pipe else { return };
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                let mut guard = into.lock().unwrap_or_else(|e| e.into_inner());
                let room = cap.saturating_sub(guard.0.len());
                guard.0.extend_from_slice(&chunk[..n.min(room)]);
                if n > room {
                    guard.1 = true;
                    over.notify_one();
                    return;
                }
            }
        }
    }
}

/// Signal a child of ours that has not been waited for, so the id is still its.
pub fn signal(child: &Child, what: Signal) {
    if let Some(pid) = child.id().and_then(|id| i32::try_from(id).ok()) {
        let _ = kill(Pid::from_raw(pid), what);
    }
}

pub fn command(program: &str, args: &[String], env: &[(String, String)]) -> Command {
    let mut command = Command::from(marvin_base::spawn::command(
        program,
        env.iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str()),
    ));
    command
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn spawn_failure(program: &str, error: &io::Error) -> Failure {
    let missing = error.kind() == io::ErrorKind::NotFound;
    let message = if missing {
        format!("spawn {program} ENOENT")
    } else if error.kind() == io::ErrorKind::PermissionDenied {
        "spawn EACCES".to_string()
    } else {
        format!("spawn {program}: {error}")
    };
    Failure {
        kind: Kind::Spawn { missing },
        code: None,
        message,
        out: Output::default(),
    }
}

pub async fn run(run: Run<'_>) -> Result<Output, Failure> {
    let _step = steps::time(steps::program(run.program, run.args));
    let mut command = command(run.program, run.args, run.env);
    command.kill_on_drop(true);
    if let Some(cwd) = run.cwd {
        command.current_dir(cwd);
    }
    let mut child = command
        .start()
        .map_err(|e| spawn_failure(run.program, &e))?;
    drop(child.stdin.take());
    let out: Buffer = Arc::default();
    let err: Buffer = Arc::default();
    let over = Arc::new(tokio::sync::Notify::new());
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let finished = {
        let all = async {
            tokio::join!(
                drain(stdout, out.clone(), run.max_buffer, over.clone()),
                drain(stderr, err.clone(), run.max_buffer, over.clone()),
            );
            child.wait().await
        };
        tokio::select! {
            status = all => Ok(status),
            () = over.notified() => Err(Kind::MaxBuffer),
            () = tokio::time::sleep(run.timeout) => Err(Kind::TimedOut),
        }
    };
    let full = |name: &str, buffer: &Buffer| {
        buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .then(|| format!("{name} maxBuffer length exceeded"))
    };
    let overflow = full("stdout", &out).or_else(|| full("stderr", &err));
    let output = Output {
        stdout: text(&out),
        stderr: text(&err),
    };
    let command_line = std::iter::once(run.program)
        .chain(run.args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let failed = format!("Command failed: {command_line}\n{}", output.stderr);
    let status = match (finished, overflow) {
        (finished, Some(message)) => {
            if !matches!(finished, Ok(Ok(_))) {
                signal(&child, run.kill);
                reap(child);
            }
            return Err(Failure {
                kind: Kind::MaxBuffer,
                code: None,
                message,
                out: output,
            });
        }
        (Ok(status), None) => status,
        (Err(kind), None) => {
            signal(&child, run.kill);
            reap(child);
            return Err(Failure {
                kind,
                code: None,
                message: failed,
                out: output,
            });
        }
    };
    match status {
        Ok(status) if status.success() => Ok(output),
        status => Err(Failure {
            kind: Kind::Exit,
            code: status.ok().and_then(|s| s.code()),
            message: failed,
            out: output,
        }),
    }
}

/// Collect a child that was told to stop, without holding the answer for it.
fn reap(mut child: Child) {
    tokio::spawn(async move {
        if tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
    });
}
