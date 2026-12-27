//! `run_git(cwd, argv, opts)` — the one place MARVIN shells to git (ADR-0012).
//! No shell; argv was guarded by the caller and is checked once more here.
//! Default 10 s timeout (cap 60 s), 2 MB cap on each output stream.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::time::Instant;

use crate::argv_guards::contains_forbidden_flag;
use crate::read_git::READ_GIT_ARGS;

/// Reads that stat the whole index.
const INDEX_READS: &[&str] = &["status", "diff", "ls-files"];

const DEFAULT_TIMEOUT_MS: u64 = 10_000;
const MAX_TIMEOUT_MS: u64 = 60_000;
const MAX_BUFFER_BYTES: usize = 2 * 1024 * 1024;
/// A timer this much overdue fired after a blocked runtime, not after git.
const LOOP_LAG_GRACE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Default)]
pub struct RunGitOptions {
    /// Total timeout in ms.
    pub timeout_ms: Option<f64>,
    /// Written to git's stdin, which is then closed.
    pub stdin: Option<String>,
    /// The whole environment; the process's own when None.
    /// `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C` are set either way.
    pub env: Option<Vec<(String, String)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunGitOk {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunGitError {
    ForbiddenFlag,
    Timeout,
    SpawnFailed,
    BufferOverflow,
    NonZeroExit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunGitErr {
    pub error: RunGitError,
    pub detail: String,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub exit_code: Option<i32>,
    pub flag: Option<&'static str>,
}

impl RunGitErr {
    fn new(error: RunGitError, detail: String) -> Self {
        RunGitErr {
            error,
            detail,
            stdout: None,
            stderr: None,
            exit_code: None,
            flag: None,
        }
    }
}

impl std::fmt::Display for RunGitErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for RunGitErr {}

fn clamp_timeout(requested: Option<f64>) -> u64 {
    match requested {
        Some(ms) if ms.is_finite() && ms > 0.0 => {
            if ms > MAX_TIMEOUT_MS as f64 {
                MAX_TIMEOUT_MS
            } else {
                ms.floor() as u64
            }
        }
        _ => DEFAULT_TIMEOUT_MS,
    }
}

fn errno_name(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::NotFound => "ENOENT".into(),
        ErrorKind::PermissionDenied => "EACCES".into(),
        ErrorKind::NotADirectory => "ENOTDIR".into(),
        ErrorKind::ArgumentListTooLong => "E2BIG".into(),
        _ => e.to_string(),
    }
}

/// 0 = within the cap, 1 = stdout went over first, 2 = stderr did.
async fn drain(
    mut from: impl AsyncRead + Unpin,
    into: &mut Vec<u8>,
    stream: u8,
    over: Arc<AtomicU8>,
    full: Arc<tokio::sync::Notify>,
) {
    let mut chunk = vec![0u8; 64 * 1024];
    let mut bytes = 0usize;
    while let Ok(n) = from.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        bytes += n;
        if bytes > MAX_BUFFER_BYTES {
            let _ = over.compare_exchange(0, stream, Ordering::SeqCst, Ordering::SeqCst);
            full.notify_one();
            continue;
        }
        into.extend_from_slice(&chunk[..n]);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Where `path`, a `PATH` value, finds `name`. Rust starts a program by
/// fork and exec when the child's `PATH` was set and the program is a bare
/// name, which costs over a millisecond each time; a full path does not.
/// Nothing when a `PATH` entry is not absolute, or when none has the program.
pub fn find_program(name: &str, path: &str) -> Option<PathBuf> {
    for dir in path.split(':') {
        let dir = Path::new(dir);
        if !dir.is_absolute() {
            return None;
        }
        let candidate = dir.join(name);
        let runs = std::fs::metadata(&candidate)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        if runs {
            return Some(candidate);
        }
    }
    None
}

/// A command that runs `name` as `path` finds it, under its bare name.
pub fn command_on(name: &str, path: Option<&str>) -> Command {
    match path.and_then(|path| find_program(name, path)) {
        Some(found) => {
            let mut command = Command::new(found);
            command.arg0(name);
            command
        }
        None => Command::new(name),
    }
}

/// Spawn `git` with `argv` in `cwd`. The caller has sandboxed `cwd` and guarded
/// every user-supplied element of `argv`.
///
/// Every way git can end gets an answer.
pub async fn run_git<S: AsRef<str>>(
    cwd: &str,
    argv: &[S],
    opts: RunGitOptions,
) -> Result<RunGitOk, RunGitErr> {
    let argv: Vec<&str> = argv.iter().map(AsRef::as_ref).collect();
    if let Some(flag) = contains_forbidden_flag(&argv) {
        let mut err = RunGitErr::new(
            RunGitError::ForbiddenFlag,
            format!("argv contains forbidden flag: {flag}"),
        );
        err.flag = Some(flag);
        return Err(err);
    }
    let timeout_ms = clamp_timeout(opts.timeout_ms);
    let timeout = Duration::from_millis(timeout_ms.max(1));

    let path = opts.env.as_ref().and_then(|env| {
        let found = env.iter().rev().find(|(name, _)| name == "PATH");
        found.map(|(_, value)| value.as_str())
    });
    let mut command = command_on("git", path);
    if argv.first().is_some_and(|a| INDEX_READS.contains(a)) {
        command.args(READ_GIT_ARGS);
    }
    command.args(&argv).current_dir(cwd);
    if let Some(env) = &opts.env {
        command.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    }
    command.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = command.spawn().map_err(|e| {
        let detail = if e.kind() == std::io::ErrorKind::InvalidInput {
            "spawn failed: an argument contains a NUL byte".to_string()
        } else {
            format!("spawn error: Error: spawn git {}", errno_name(&e))
        };
        RunGitErr::new(RunGitError::SpawnFailed, detail)
    })?;

    let stdin = child.stdin.take();
    let input = opts.stdin;
    // Written beside the reads, so neither side can block the other.
    tokio::spawn(async move {
        if let (Some(mut pipe), Some(input)) = (stdin, input) {
            // git may close its stdin early; that is not an error.
            let _ = pipe.write_all(input.as_bytes()).await;
            let _ = pipe.shutdown().await;
        }
    });

    let over = Arc::new(AtomicU8::new(0));
    let full = Arc::new(tokio::sync::Notify::new());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let status = {
        let (Some(out_pipe), Some(err_pipe)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(RunGitErr::new(
                RunGitError::SpawnFailed,
                "spawn failed: no output pipes".into(),
            ));
        };
        let reads = async {
            tokio::join!(
                drain(out_pipe, &mut stdout, 1, over.clone(), full.clone()),
                drain(err_pipe, &mut stderr, 2, over.clone(), full.clone()),
            )
        };
        tokio::pin!(reads);
        let mut deadline = Instant::now() + timeout;
        let mut rearmed = false;
        let mut read_done = false;
        let mut status = None;
        while !(read_done && status.is_some()) {
            tokio::select! {
                biased;
                _ = &mut reads, if !read_done => read_done = true,
                exit = child.wait(), if status.is_none() => status = Some(exit),
                () = full.notified() => {
                    let _ = child.start_kill();
                }
                () = tokio::time::sleep_until(deadline) => {
                    // A late timer was not measuring git: re-arm once.
                    let exited = status.is_some() || matches!(child.try_wait(), Ok(Some(_)));
                    if !rearmed && (exited || Instant::now().saturating_duration_since(deadline) > LOOP_LAG_GRACE) {
                        rearmed = true;
                        deadline = Instant::now() + timeout;
                        continue;
                    }
                    let _ = child.start_kill();
                    break;
                }
            }
        }
        if read_done { status } else { None }
    };

    let Some(status) = status else {
        let mut err = RunGitErr::new(
            RunGitError::Timeout,
            format!("git timed out after {timeout_ms}ms: {}", argv.join(" ")),
        );
        err.stdout = Some(text(&stdout));
        err.stderr = Some(text(&stderr));
        return Err(err);
    };
    let overflowed = over.load(Ordering::SeqCst);
    if overflowed != 0 {
        let stream = if overflowed == 1 { "stdout" } else { "stderr" };
        return Err(RunGitErr::new(
            RunGitError::BufferOverflow,
            format!("{stream} exceeded {MAX_BUFFER_BYTES}-byte cap"),
        ));
    }
    let code = match &status {
        Ok(status) => status.code(),
        Err(e) => {
            return Err(RunGitErr::new(
                RunGitError::SpawnFailed,
                format!("spawn error: {e}"),
            ));
        }
    };
    // Ended by a signal that was not ours: a timeout has answered above.
    let Some(code) = code else {
        let mut err = RunGitErr::new(
            RunGitError::NonZeroExit,
            format!(
                "git was ended by {}: {}",
                signal_name(status.as_ref().ok()),
                argv.join(" ")
            ),
        );
        err.stdout = Some(text(&stdout));
        err.stderr = Some(text(&stderr));
        return Err(err);
    };
    if code == 0 {
        return Ok(RunGitOk {
            stdout: text(&stdout),
            stderr: text(&stderr),
        });
    }
    let mut err = RunGitErr::new(
        RunGitError::NonZeroExit,
        format!("git exited {code}: {}", argv.join(" ")),
    );
    err.stdout = Some(text(&stdout));
    err.stderr = Some(text(&stderr));
    err.exit_code = Some(code);
    Err(err)
}

/// Node's name for the signal that ended a child.
fn signal_name(status: Option<&std::process::ExitStatus>) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        match status.and_then(ExitStatusExt::signal) {
            Some(1) => "SIGHUP",
            Some(2) => "SIGINT",
            Some(3) => "SIGQUIT",
            Some(4) => "SIGILL",
            Some(5) => "SIGTRAP",
            Some(6) => "SIGABRT",
            Some(8) => "SIGFPE",
            Some(9) => "SIGKILL",
            Some(11) => "SIGSEGV",
            Some(13) => "SIGPIPE",
            Some(14) => "SIGALRM",
            Some(15) => "SIGTERM",
            _ => "a signal",
        }
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        "a signal"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_exec_would_run_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("marvin-find-{}", std::process::id()));
        let (first, second) = (root.join("a"), root.join("b"));
        for dir in [&first, &second] {
            std::fs::create_dir_all(dir).expect("a temporary file");
        }
        std::fs::write(first.join("tool"), "not a program").expect("a temporary file");
        std::fs::write(second.join("tool"), "#!/bin/sh\n").expect("a temporary file");
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(second.join("tool"), mode).expect("a temporary file");
        let path = format!("{}:{}", first.display(), second.display());
        assert_eq!(find_program("tool", &path), Some(second.join("tool")));
        assert_eq!(find_program("missing", &path), None);
        // A relative or empty entry is read against the child's folder.
        assert_eq!(find_program("tool", &format!(":{path}")), None);
        assert_eq!(find_program("tool", &format!("bin:{path}")), None);
        std::fs::remove_dir_all(&root).expect("a temporary file");
    }
}
