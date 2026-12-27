//! The clones of the two installers: same argv, environment, time limit and
//! messages. Nothing inside a clone is ever run.

use marvin_base::spawn::Start as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::Ctx;

const TIMEOUT: Duration = Duration::from_secs(60);
/// Node's `maxBuffer`.
const MAX_STDERR: usize = 1024 * 1024;

fn tmp_root<'a>(ctx: &Ctx<'a>) -> &'a str {
    let env = ctx.env;
    let given = env.get("TMPDIR").map(String::as_str);
    let given = given.filter(|t| !t.is_empty()).unwrap_or("/tmp");
    if given.len() > 1 {
        given.strip_suffix('/').unwrap_or(given)
    } else {
        given
    }
}

/// `mkdtempSync(join(tmpdir(), prefix))`, removed when dropped.
pub fn temp_dir(ctx: &Ctx, prefix: &str) -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(prefix)
        .rand_bytes(6)
        .tempdir_in(tmp_root(ctx))
}

/// `git clone --depth=1 [--branch ref] -- url into`. `Err` is the message of
/// the error `execFileSync` throws.
pub fn clone(ctx: &Ctx, url: &str, branch: Option<&str>, into: &str) -> Result<(), String> {
    let mut args = vec!["clone", "--depth=1"];
    if let Some(branch) = branch.filter(|b| !b.is_empty()) {
        args.extend(["--branch", branch]);
    }
    args.extend(["--", url, into]);
    let command_line = format!("git {}", args.join(" "));
    let path = ctx.env.get("PATH").map(String::as_str);
    let mut command = marvin_base::spawn::command("git", path);
    command
        .args(&args)
        .env_clear()
        .envs(ctx.env)
        .current_dir(ctx.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let spawn_error = |code: &str| format!("spawnSync git {code}");
    let mut child = command.start().map_err(|e| {
        spawn_error(match e.kind() {
            std::io::ErrorKind::NotFound => "ENOENT",
            std::io::ErrorKind::PermissionDenied => "EACCES",
            std::io::ErrorKind::ArgumentListTooLong => "E2BIG",
            _ => "EINVAL",
        })
    })?;
    let mut pipe = child.stderr.take();
    let (send, receive) = mpsc::channel();
    // Not joined: a helper git started may hold the pipe after git is gone.
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        if let Some(pipe) = pipe.as_mut() {
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                if kept.len() <= MAX_STDERR {
                    kept.extend_from_slice(&chunk[..n]);
                }
            }
        }
        let _ = send.send(kept);
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(spawn_error("ETIMEDOUT"));
            }
        }
    };
    let left = TIMEOUT.saturating_sub(started.elapsed());
    let stderr = receive
        .recv_timeout(left)
        .map_err(|_| spawn_error("ETIMEDOUT"))?;
    if stderr.len() > MAX_STDERR {
        return Err(spawn_error("ENOBUFS"));
    }
    if status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&stderr);
    Err(if stderr.is_empty() {
        format!("Command failed: {command_line}")
    } else {
        format!("Command failed: {command_line}\n{stderr}")
    })
}

/// The last two lines of the message, as the installers show it.
pub fn short_message(message: &str) -> String {
    let lines: Vec<&str> = message.split('\n').collect();
    lines[lines.len().saturating_sub(2)..].join(" ")
}

/// The git folder of the repository holding `folder`.
fn git_dir(folder: &Path) -> Option<PathBuf> {
    folder.ancestors().find_map(|at| {
        let dot = at.join(".git");
        let meta = std::fs::metadata(&dot).ok()?;
        if meta.is_dir() {
            return Some(dot);
        }
        // A linked worktree or a submodule: `.git` is a file naming the folder.
        let text = marvin_base::fsx::read_text(&dot).unwrap_or_default();
        let named = text.lines().find_map(|l| l.strip_prefix("gitdir: "));
        Some(named.map_or(dot.clone(), |n| at.join(n.trim())))
    })
}

fn stamp(path: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map_or_else(
        |_| "-".into(),
        |m| format!("{}.{}:{}:{}", m.mtime(), m.mtime_nsec(), m.size(), m.ino()),
    )
}

/// `isGitTracked`: true when `file` is tracked, and when that cannot be
/// answered.
pub fn is_tracked(ctx: &Ctx, file: &Path) -> bool {
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
        return true;
    };
    let Some(repo) = git_dir(folder) else {
        return false;
    };
    let key = format!("{} {}", stamp(file), stamp(&repo.join("index")));
    let cache = &ctx.cache.tracked;
    if let Some((before, tracked)) = cache.lock().ok().and_then(|c| c.get(file).cloned())
        && before == key
    {
        return tracked;
    }
    // `icase`: a committed `Honeycomb.json` opens as this file on macOS.
    // `fsmonitor`: the repository's configuration must not start a program.
    let path = ctx.env.get("PATH").map(String::as_str);
    let mut command = marvin_base::spawn::command("git", path);
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(folder)
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(format!(":(icase){}", name.to_string_lossy()))
        .env_clear()
        .envs(ctx.env)
        .current_dir(ctx.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        command.env_remove(name);
    }
    let tracked = match exit_code(command, Duration::from_secs(5)) {
        Some(0) => true,
        Some(1) => false,
        // No answer: not remembered.
        _ => return true,
    };
    if let Ok(mut cache) = cache.lock() {
        cache.insert(file.to_path_buf(), (key, tracked));
    }
    tracked
}

fn exit_code(mut command: Command, limit: Duration) -> Option<i32> {
    let mut child = command.start().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(2)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}
