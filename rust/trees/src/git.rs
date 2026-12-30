//! Git with an argument list, a time limit, and at most two processes at
//! once. Nothing here goes through a shell.

use marvin_base::spawn::StartAsync as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use marvin_policy::read_git::READ_GIT_ARGS;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::stop::{self, Group};

pub const MAX_GIT: usize = 2;
/// For what the original runs with no time limit of its own.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_BUFFER: usize = 16 * 1024 * 1024;

/// A run that did not succeed, with what it said.
#[derive(Debug, Clone, Default)]
pub struct GitFail {
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// The exit status, when the program ran to its end.
    pub code: Option<i32>,
    /// The signal that ended it: then there is no answer at all.
    pub signal: Option<i32>,
    pub message: String,
}

impl std::fmt::Display for GitFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
}

#[derive(Clone)]
pub struct Git {
    env: Arc<Vec<(String, String)>>,
    slots: Arc<Semaphore>,
}

#[derive(Default, Clone)]
pub struct Opts<'a> {
    pub timeout: Option<Duration>,
    pub env: &'a [(&'a str, &'a str)],
    pub env_remove: &'a [&'a str],
    pub input: Option<&'a [u8]>,
}

impl Git {
    pub fn new(env: Vec<(String, String)>) -> Self {
        Self {
            env: Arc::new(env),
            slots: Arc::new(Semaphore::new(MAX_GIT)),
        }
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn tmpdir(&self) -> String {
        match self.var("TMPDIR") {
            Some(dir) if !dir.is_empty() => {
                let trimmed = dir.trim_end_matches('/');
                if trimmed.is_empty() {
                    "/".into()
                } else {
                    trimmed.into()
                }
            }
            _ => "/tmp".into(),
        }
    }

    /// A program with this environment and no shell.
    pub fn command(&self, program: &str, cwd: &str) -> Command {
        let path = self.var("PATH").unwrap_or("/usr/bin:/bin");
        let mut command = Command::from(marvin_base::spawn::command(program, Some(path)));
        command
            .env_clear()
            .envs(self.env.iter().map(|(n, v)| (n.as_str(), v.as_str())))
            .current_dir(cwd);
        command
    }

    /// Runs any program to its end or to the time limit. Git takes a slot.
    pub async fn exec(
        &self,
        mut command: Command,
        label: &str,
        opts: Opts<'_>,
        slot: bool,
    ) -> Result<Output, GitFail> {
        // Set while someone may stop this program (ADR-0151).
        let mut scope = stop::current();
        let ended = || GitFail {
            message: format!("stopped: {label}"),
            signal: Some(nix::sys::signal::Signal::SIGTERM as i32),
            ..GitFail::default()
        };
        let slots = async {
            if slot {
                self.slots.clone().acquire_owned().await.ok()
            } else {
                None
            }
        };
        let _slot = tokio::select! {
            biased;
            () = over(&mut scope) => return Err(ended()),
            held = slots => held,
        };
        for name in opts.env_remove {
            command.env_remove(name);
        }
        command.envs(opts.env.iter().copied());
        command
            .stdin(if opts.input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if scope.is_some() {
            command.process_group(0);
        }
        let fail = |stdout: String, stderr: String, timed_out: bool| GitFail {
            // As `execFileSync` words it.
            message: if stderr.is_empty() {
                format!("Command failed: {label}")
            } else {
                format!("Command failed: {label}\n{stderr}")
            },
            stdout,
            stderr,
            timed_out,
            code: None,
            signal: None,
        };
        let mut child = command.start().map_err(|e| GitFail {
            message: format!("spawn {label}: {e}"),
            ..GitFail::default()
        })?;
        let mut group = Group::led_by(child.id().filter(|_| scope.is_some()));
        let stdin = child.stdin.take();
        let out = tokio::spawn(read_capped(child.stdout.take()));
        let err = tokio::spawn(read_capped(child.stderr.take()));
        let input = opts.input.map(<[u8]>::to_vec);
        let feed = tokio::spawn(async move {
            if let (Some(mut pipe), Some(input)) = (stdin, input) {
                // A program that ends early closes the pipe; its status tells.
                let _ = pipe.write_all(&input).await;
                let _ = pipe.shutdown().await;
            }
        });
        let limit = opts.timeout.unwrap_or(DEFAULT_TIMEOUT);
        let abort = (out.abort_handle(), err.abort_handle(), feed.abort_handle());
        let done = {
            let finish = async {
                let status = child.wait().await;
                (status, out.await, err.await)
            };
            tokio::select! {
                biased;
                done = finish => Ok(done),
                () = over(&mut scope) => Err(true),
                () = tokio::time::sleep(limit) => Err(false),
            }
        };
        let (status, out, err) = match done {
            Ok(done) => {
                group.done();
                done
            }
            Err(stopped) => {
                if stopped {
                    group.end().await;
                } else {
                    group.kill();
                }
                let _ = child.start_kill();
                // What the program left running keeps the pipes: do not wait.
                abort.0.abort();
                abort.1.abort();
                abort.2.abort();
                let _ = child.wait().await;
                group.done();
                return Err(if stopped {
                    ended()
                } else {
                    fail(String::new(), String::new(), true)
                });
            }
        };
        let (stdout, stdout_over) = out.unwrap_or_default();
        let (stderr, stderr_over) = err.unwrap_or_default();
        let stderr = String::from_utf8_lossy(&stderr).into_owned();
        match status {
            Ok(s) if s.success() && !stdout_over && !stderr_over => Ok(Output { stdout, stderr }),
            other => Err(GitFail {
                code: other.as_ref().ok().and_then(|s| s.code()),
                signal: other.ok().and_then(|s| s.signal()),
                ..fail(String::from_utf8_lossy(&stdout).into_owned(), stderr, false)
            }),
        }
    }

    /// `git <args>` in `cwd`, the output as it came.
    pub async fn raw(&self, cwd: &str, args: &[&str], opts: Opts<'_>) -> Result<Output, GitFail> {
        let mut command = self.command("git", cwd);
        command.args(args);
        let label = format!("git {}", args.join(" "));
        if !Path::new(cwd).is_dir() {
            return Err(GitFail {
                message: format!("spawn git ENOENT: {cwd}"),
                ..GitFail::default()
            });
        }
        self.exec(command, &label, opts, true).await
    }

    /// The trimmed output.
    pub async fn run(&self, cwd: &str, args: &[&str]) -> Result<String, GitFail> {
        let out = self.raw(cwd, args, Opts::default()).await?;
        Ok(marvin_base::js::trim(&String::from_utf8_lossy(&out.stdout)).to_string())
    }

    /// The fields of a `-z` command: names as they are on disk. Untrimmed,
    /// because a status column may be a space. Nothing when it fails.
    pub async fn fields(&self, cwd: &str, args: &[&str]) -> Vec<String> {
        let out = self.raw(cwd, args, Opts::default()).await;
        out.map(|o| nul_fields(&o.stdout)).unwrap_or_default()
    }

    /// [`Git::fields`] as a read that takes no lock.
    pub async fn read_fields(&self, cwd: &str, args: &[&str]) -> Vec<String> {
        let out = self.read(cwd, args).await;
        out.map(|o| nul_fields(o.as_bytes())).unwrap_or_default()
    }

    pub async fn ok(&self, cwd: &str, args: &[&str]) -> bool {
        self.run(cwd, args).await.is_ok()
    }

    pub async fn or(&self, cwd: &str, args: &[&str], fallback: &str) -> String {
        self.run(cwd, args)
            .await
            .unwrap_or_else(|_| fallback.to_string())
    }

    /// A read that takes no lock in the repository (`git-slots.ts`).
    pub async fn read(&self, cwd: &str, args: &[&str]) -> Result<String, GitFail> {
        let mut all: Vec<&str> = READ_GIT_ARGS.to_vec();
        all.extend_from_slice(args);
        let out = self
            .raw(
                cwd,
                &all,
                Opts {
                    env: &[("GIT_OPTIONAL_LOCKS", "0")],
                    ..Opts::default()
                },
            )
            .await?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub async fn read_or(&self, cwd: &str, args: &[&str], fallback: &str) -> String {
        match self.read(cwd, args).await {
            Ok(out) => marvin_base::js::trim(&out).to_string(),
            Err(_) => fallback.to_string(),
        }
    }

    pub async fn read_ok(&self, cwd: &str, args: &[&str]) -> bool {
        self.read(cwd, args).await.is_ok()
    }
}

pub(crate) fn nul_fields(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out)
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect()
}

/// The path of an entry of `status --porcelain --no-renames -z`, which lists a
/// move under both names.
pub fn status_path(field: &str) -> &str {
    field.get(3..).unwrap_or("")
}

async fn over(scope: &mut Option<stop::Scope>) {
    match scope {
        Some(scope) => scope.over().await,
        None => std::future::pending().await,
    }
}

async fn read_capped<R: tokio::io::AsyncRead + Unpin>(pipe: Option<R>) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut over = false;
    let Some(mut pipe) = pipe else {
        return (out, over);
    };
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.len() + n <= MAX_BUFFER {
                    out.extend_from_slice(&chunk[..n]);
                } else {
                    over = true;
                }
            }
        }
    }
    (out, over)
}
