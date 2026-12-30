//! The commands the user wrote and approved on a card: the guard, the test of a
//! merge and what names a culprit. No model writes or edits them. Each runs in
//! its own process group, which is killed as a whole. The named commands
//! (ADR-0152) run here too, with an environment of their own.

use marvin_base::spawn::StartAsync as _;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use marvin_sessions::secrets::redact_secrets;
use marvin_trees::setup;
use marvin_trees::stop::{Group, POLITE};
use marvin_turns::reaper;
use nix::sys::signal::Signal;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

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
    pub(crate) fn failed(detail: String) -> Self {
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

/// Secrets are masked before the end is cut off, and a first line that may have
/// lost its beginning is dropped, so that no half of one stays.
fn trimmed(held: &std::sync::Mutex<Vec<u8>>) -> String {
    let mut text = String::from_utf8_lossy(&crate::util::lock(held)).into_owned();
    if text.len() + 4 >= GATE_TAIL_CHARS * 8 {
        text = text
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .to_string();
    }
    text = redact_secrets(&text)
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let units: Vec<u16> = text.encode_utf16().collect();
    let from = units.len().saturating_sub(GATE_TAIL_CHARS);
    let mut tail = &units[from..];
    if tail.first().is_some_and(|u| (0xDC00..=0xDFFF).contains(u)) {
        tail = &tail[1..];
    }
    marvin_base::js::trim(&String::from_utf16_lossy(tail)).to_string()
}

/// What ends a command before its time.
struct Ends<'a> {
    limit: Duration,
    /// The authorisation it runs under; a guard has none.
    abort: Option<&'a Abort>,
    /// The project's emergency stop.
    halt: &'a Abort,
    named: Option<Name<'a>>,
}

/// What a named command has besides: its run, and who is told its process.
struct Name<'a> {
    run: &'a str,
    started: &'a (dyn Fn(u32) + Sync),
}

enum Cut {
    Limit,
    Ended,
    Stopped,
}

async fn run(mut command: Command, ends: Ends<'_>) -> Outcome {
    let Ends {
        limit,
        abort,
        halt,
        named,
    } = ends;
    let piped = abort.is_some();
    let io = || {
        if piped { Stdio::piped() } else { Stdio::null() }
    };
    command.stdout(io()).stderr(io());
    let aborted = |cut: &Cut| {
        let mut out = Outcome::failed(
            match cut {
                Cut::Stopped => "stopped: the emergency stop",
                _ => "stopped: the authorisation ended",
            }
            .into(),
        );
        out.aborted = true;
        out
    };
    if halt.aborted() {
        return aborted(&Cut::Stopped);
    }
    if abort.is_some_and(Abort::aborted) {
        return aborted(&Cut::Ended);
    }
    let mut child = match command.start() {
        Ok(child) => child,
        Err(why) => return Outcome::failed(why.to_string()),
    };
    // Ends the whole group when dropped before the command was waited for, so
    // that a cancelled pass leaves nothing running.
    let mut group = Group::led_by(child.id());
    if let (Some(name), Some(pid)) = (&named, child.id()) {
        (name.started)(pid);
    }
    let held = std::sync::Mutex::new(Vec::new());
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let ended = {
        // As `close`: the program has ended and nothing holds its pipes.
        let finish = async {
            let (status, (), ()) =
                tokio::join!(child.wait(), keep_tail(out, &held), keep_tail(err, &held));
            status
        };
        let ended = async {
            match abort {
                Some(abort) => abort.wait().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            status = finish => Ok(status),
            () = halt.wait() => Err(Cut::Stopped),
            () = tokio::time::sleep(limit) => Err(Cut::Limit),
            () = ended => Err(Cut::Ended),
        }
    };
    let status = match ended {
        Ok(status) => status,
        Err(cut) => {
            if let Some(name) = &named {
                end_whole(&group, child.id(), name.run).await;
            } else if matches!(cut, Cut::Stopped) {
                group.end().await;
            } else {
                group.kill();
            }
            let _ = child.wait().await;
            group.done();
            let mut result = if matches!(cut, Cut::Limit) {
                let seconds = seconds(limit);
                let mut out = Outcome::failed(if piped {
                    format!("no exit within {seconds}s")
                } else {
                    format!("no answer within {seconds}s")
                });
                out.timed_out = true;
                out
            } else {
                aborted(&cut)
            };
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
pub async fn run_guard(work_dir: &str, line: &str, limit: Duration, halt: &Abort) -> Outcome {
    let ends = Ends {
        limit,
        abort: None,
        halt,
        named: None,
    };
    run(command(work_dir, work_dir, line), ends).await
}

/// Run in the scratch tree of the merge, stopped when the authorisation ends.
pub async fn run_gate(
    project_dir: &str,
    cwd: &str,
    line: &str,
    limit: Duration,
    abort: &Abort,
    halt: &Abort,
) -> Outcome {
    run_until(command(project_dir, cwd, line), limit, abort, halt).await
}

/// Run where a group failed its test. `branches`: a line for each, its name and
/// its commit.
pub async fn run_culprit(
    project_dir: &str,
    cwd: &str,
    line: &str,
    branches: &str,
    ends: (Duration, &Abort, &Abort),
) -> Outcome {
    let mut command = command(project_dir, cwd, line);
    command.env("MARVIN_MERGE_BRANCHES", branches);
    run_until(command, ends.0, ends.1, ends.2).await
}

/// Keeps the end of what it writes, and ends with the authorisation.
pub(crate) async fn run_until(
    command: Command,
    limit: Duration,
    abort: &Abort,
    halt: &Abort,
) -> Outcome {
    let ends = Ends {
        limit,
        abort: Some(abort),
        halt,
        named: None,
    };
    run(command, ends).await
}

/// One run of a named command.
pub struct Named<'a> {
    pub root: &'a str,
    pub cwd: &'a Path,
    pub text: &'a str,
    pub run: &'a str,
    pub limit: Duration,
}

/// Nothing else of the engine's environment reaches a named command.
const PASSED: [&str; 9] = [
    "HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "TZ",
];
/// How what a run started is known again, once it has left its parent.
const RUN_WORD: &str = "COMMAND_RUN";

/// The last argument of a run's shell, by which a later engine knows it.
pub fn marker(run: &str) -> String {
    format!("named-command:{run}")
}

/// Where programs are looked for: never in the project, which could bring its
/// own `git`.
fn search_path(root: &str) -> String {
    let real = Path::new(root).canonicalize().ok();
    let own = |dir: &Path| {
        dir.starts_with(root)
            || real
                .as_ref()
                .is_some_and(|r| dir.canonicalize().is_ok_and(|d| d.starts_with(r)))
    };
    let all = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&all)
        .filter(|dir| dir.is_absolute() && !own(dir))
        .filter_map(|dir| dir.to_str().map(str::to_string))
        .collect::<Vec<_>>()
        .join(":")
}

/// `started` hears the process before anything else is waited for.
pub async fn run_named(
    named: Named<'_>,
    abort: &Abort,
    halt: &Abort,
    started: &(dyn Fn(u32) + Sync),
) -> Outcome {
    let mut command = Command::from(marvin_base::spawn::command("/bin/sh", None));
    command.env_clear();
    for name in PASSED {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    // The shell that leads the group outlives the text, and ends what the text
    // left in the background.
    let line = format!(
        "(\n{}\n)\ns=$?\ntrap '' TERM\nkill -TERM 0\nexit $s",
        named.text
    );
    command
        .args(["-c", &line, &marker(named.run)])
        .env("PATH", search_path(named.root))
        .env(RUN_WORD, named.run)
        .current_dir(named.cwd)
        .stdin(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    let ends = Ends {
        limit: named.limit,
        abort: Some(abort),
        halt,
        named: Some(Name {
            run: named.run,
            started,
        }),
    };
    run(command, ends).await
}

/// Ends the group and what left it: what still runs below the shell, and what
/// carries the run's word.
async fn end_whole(group: &Group, leader: Option<u32>, run: &str) {
    let word = format!("{RUN_WORD}={run}");
    let leader = leader.and_then(|p| i32::try_from(p).ok()).unwrap_or(0);
    let strays = tokio::task::spawn_blocking(move || reaper::strays(leader, &word))
        .await
        .unwrap_or_default();
    let away = tokio::task::spawn_blocking(move || strays.end(POLITE));
    group.end().await;
    let _ = away.await;
}

/// What an engine that is gone left of a run; `pid` leads its group.
pub async fn end_leftover(pid: i32, run: &str) {
    let mut group = Group::led_by(u32::try_from(pid).ok());
    end_whole(&group, u32::try_from(pid).ok(), run).await;
    group.done();
}
