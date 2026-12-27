//! `supervisor-queue-guard.ts` and `supervisor-merge-gate.ts`: the two
//! commands the user wrote and approved on a card. No model writes or edits
//! them. Each runs in its own process group, which is killed as a whole.

use marvin_base::spawn::StartAsync as _;
use std::process::Stdio;
use std::time::Duration;

use marvin_trees::setup;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

use crate::dispatch::Abort;

pub const GUARD_TIMEOUT: Duration = Duration::from_secs(30);
pub const GATE_TAIL_CHARS: usize = 3000;

pub struct Outcome {
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
    pub detail: String,
    /// The end of what a gate wrote; empty for a guard.
    pub tail: String,
}

impl Outcome {
    fn failed(detail: String) -> Self {
        Self {
            ok: false,
            exit_code: None,
            timed_out: false,
            aborted: false,
            detail,
            tail: String::new(),
        }
    }
}

fn command(project_dir: &str, cwd: &str, line: &str) -> Command {
    let env = setup::read_setup_config(project_dir).env;
    let mut command = Command::from(marvin_base::spawn::command("/bin/sh", None));
    command
        .args(["-c", line])
        .current_dir(cwd)
        .envs(setup::expand_port_refs(&env, None))
        .stdin(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    command
}

/// Ends the whole group when dropped before the command was waited for, so
/// that a cancelled pass leaves nothing running.
struct Group(Option<i32>);

impl Group {
    fn of(child: &Child) -> Self {
        Self(child.id().and_then(|id| i32::try_from(id).ok()))
    }

    fn kill(&self) {
        if let Some(pid) = self.0.filter(|p| *p > 1) {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }

    fn done(&mut self) {
        self.0 = None;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn keep_tail(pipe: Option<impl AsyncRead + Unpin>, held: &std::sync::Mutex<Vec<u8>>) {
    let Some(mut pipe) = pipe else { return };
    let mut chunk = [0u8; 4096];
    while let Ok(n) = pipe.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        let mut tail = crate::util::lock(held);
        tail.extend_from_slice(&chunk[..n]);
        let over = tail.len().saturating_sub(GATE_TAIL_CHARS * 8);
        tail.drain(..over);
    }
}

fn trimmed(held: &std::sync::Mutex<Vec<u8>>) -> String {
    let text = String::from_utf8_lossy(&crate::util::lock(held)).into_owned();
    let units: Vec<u16> = text.encode_utf16().collect();
    let from = units.len().saturating_sub(GATE_TAIL_CHARS);
    let mut tail = &units[from..];
    if tail.first().is_some_and(|u| (0xDC00..=0xDFFF).contains(u)) {
        tail = &tail[1..];
    }
    marvin_base::js::trim(&String::from_utf16_lossy(tail)).to_string()
}

async fn run(
    mut command: Command,
    limit: Duration,
    abort: Option<&Abort>,
    seconds: u64,
) -> Outcome {
    let piped = abort.is_some();
    let io = || {
        if piped { Stdio::piped() } else { Stdio::null() }
    };
    command.stdout(io()).stderr(io());
    if abort.is_some_and(Abort::aborted) {
        let mut out = Outcome::failed("stopped: the authorisation ended".into());
        out.aborted = true;
        return out;
    }
    let mut child = match command.start() {
        Ok(child) => child,
        Err(why) => return Outcome::failed(why.to_string()),
    };
    let mut group = Group::of(&child);
    let held = std::sync::Mutex::new(Vec::new());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let ended = {
        // As `close`: the program has ended and nothing holds its pipes.
        let finish = async {
            let (status, (), ()) =
                tokio::join!(child.wait(), keep_tail(out, &held), keep_tail(err, &held));
            status
        };
        let stopped = async {
            match abort {
                Some(abort) => abort.wait().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            status = finish => Ok(status),
            () = tokio::time::sleep(limit) => Err(false),
            () = stopped => Err(true),
        }
    };
    let status = match ended {
        Ok(status) => status,
        Err(aborted) => {
            group.kill();
            group.done();
            let _ = child.wait().await;
            let mut result = Outcome::failed(if aborted {
                "stopped: the authorisation ended".into()
            } else if piped {
                format!("no exit within {seconds}s")
            } else {
                format!("no answer within {seconds}s")
            });
            result.aborted = aborted;
            result.timed_out = !aborted;
            result.tail = trimmed(&held);
            return result;
        }
    };
    group.done();
    let tail = trimmed(&held);
    match status {
        Ok(status) if status.success() => Outcome {
            ok: true,
            exit_code: Some(0),
            timed_out: false,
            aborted: false,
            detail: String::new(),
            tail,
        },
        Ok(status) => {
            use std::os::unix::process::ExitStatusExt;
            let detail = match (status.signal(), status.code()) {
                (Some(signal), _) => format!(
                    "killed by {}",
                    Signal::try_from(signal).map_or_else(|_| signal.to_string(), |s| s.to_string())
                ),
                (None, code) => format!("exit {}", code.unwrap_or(-1)),
            };
            let mut result = Outcome::failed(detail);
            result.exit_code = status.code();
            result.tail = tail;
            result
        }
        Err(why) => Outcome::failed(why.to_string()),
    }
}

fn seconds(limit: Duration) -> u64 {
    u64::try_from((limit.as_millis() + 500) / 1000).unwrap_or(u64::MAX)
}

/// Run in the project's folder; only its status counts.
pub async fn run_guard(work_dir: &str, line: &str, limit: Duration) -> Outcome {
    run(
        command(work_dir, work_dir, line),
        limit,
        None,
        seconds(limit),
    )
    .await
}

/// Run in the scratch tree of the merge, stopped when the authorisation ends.
pub async fn run_gate(
    project_dir: &str,
    cwd: &str,
    line: &str,
    limit: Duration,
    abort: &Abort,
) -> Outcome {
    run(
        command(project_dir, cwd, line),
        limit,
        Some(abort),
        seconds(limit),
    )
    .await
}
