//! Repositories of other people: asked for a commit, fetched, measured and only
//! then written out. Nothing inside one is ever run.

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

/// What of a repository is wanted. A commit wins over a name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Want<'a> {
    /// A branch or a tag; nothing is the default branch.
    pub reference: Option<&'a str>,
    pub commit: Option<&'a str>,
    /// The commit was looked up under `reference`: a server that hands out
    /// names only may be asked for that name instead.
    pub named: bool,
}

/// The commit whose files were written out, and when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Got {
    pub commit: String,
    pub date: String,
}

/// For a command that answers a question about a remote.
const ASK: Duration = Duration::from_secs(20);
/// What a repository may send, and what its files may take on disk.
const MAX_FETCH: u64 = 300 * 1024 * 1024;
const MAX_TREE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_TREE_FILES: usize = 100_000;
const MAX_STDOUT: usize = 64 * 1024 * 1024;

/// Set for every command: no hook and no protocol that starts a program.
const HARD: [&str; 8] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.ext.allow=never",
    "-c",
    "submodule.recurse=false",
    "-c",
    "core.fsmonitor=false",
];

pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn folder_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| Some((e.path(), e.metadata().ok()?)))
        .map(|(path, meta)| {
            if meta.is_dir() {
                folder_bytes(&path)
            } else {
                meta.len()
            }
        })
        .sum()
}

struct Run<'a> {
    dir: &'a Path,
    limit: Duration,
    /// The folder that must not grow beyond `MAX_FETCH`.
    grows: Option<PathBuf>,
    /// Without the user's git settings: what a file filter could start.
    bare: bool,
}

fn drain(pipe: Option<impl Read + Send + 'static>, most: usize) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    // Not joined: a helper git started may hold the pipe after git is gone.
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        if let Some(mut pipe) = pipe {
            while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                if kept.len() <= most {
                    kept.extend_from_slice(&chunk[..n]);
                }
            }
        }
        let _ = send.send(kept);
    });
    receive
}

/// One git command to its end: its output, or why there is none.
fn run(ctx: &Ctx, args: &[&str], how: &Run) -> Result<String, String> {
    let (code, stdout, stderr) = run_to_end(ctx, args, how)?;
    if code == Some(0) {
        return Ok(stdout);
    }
    let command_line = format!("git {}", args.join(" "));
    Err(if stderr.is_empty() {
        format!("Command failed: {command_line}")
    } else {
        format!("Command failed: {command_line}\n{stderr}")
    })
}

/// Exit code, standard output and standard error.
type Ended = (Option<i32>, String, String);

fn run_to_end(ctx: &Ctx, args: &[&str], how: &Run) -> Result<Ended, String> {
    let path = ctx.env.get("PATH").map(String::as_str);
    // Behind whatever else the Mac is doing.
    let mut command = marvin_base::spawn::command("nice", path);
    command
        .args(["-n", "10", "git"])
        .args(HARD)
        .args(args)
        .env_clear()
        .envs(ctx.env)
        // Nobody is there to answer a question.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("LC_ALL", "C")
        .current_dir(how.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !ctx.env.contains_key("GIT_ALLOW_PROTOCOL") {
        command.env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file");
    }
    if how.bare {
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
    }
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(name);
    }
    let spawn_error = |code: &str| format!("spawnSync git {code}");
    let mut child = command.start().map_err(|e| {
        spawn_error(match e.kind() {
            std::io::ErrorKind::NotFound => "ENOENT",
            std::io::ErrorKind::PermissionDenied => "EACCES",
            std::io::ErrorKind::ArgumentListTooLong => "E2BIG",
            _ => "EINVAL",
        })
    })?;
    let out = drain(child.stdout.take(), MAX_STDOUT);
    let err = drain(child.stderr.take(), MAX_STDERR);
    let started = Instant::now();
    let mut looks = 0u32;
    let status = loop {
        looks += 1;
        let grown = looks % 20 == 0
            && how
                .grows
                .as_deref()
                .is_some_and(|dir| folder_bytes(dir) > MAX_FETCH);
        let stop = |child: &mut std::process::Child, why: String| {
            let _ = child.kill();
            let _ = child.wait();
            Err(why)
        };
        if grown {
            return stop(&mut child, "the repository is too large".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < how.limit => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => return stop(&mut child, spawn_error("ETIMEDOUT")),
        }
    };
    let left = how.limit.saturating_sub(started.elapsed());
    let timed_out = |_| spawn_error("ETIMEDOUT");
    let stdout = out.recv_timeout(left).map_err(timed_out)?;
    let stderr = err.recv_timeout(left).map_err(timed_out)?;
    if stderr.len() > MAX_STDERR || stdout.len() > MAX_STDOUT {
        return Err(spawn_error("ENOBUFS"));
    }
    if status.code() == Some(127) {
        return Err(spawn_error("ENOENT"));
    }
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Ok((status.code(), text(&stdout), text(&stderr)))
}

/// The commit an address has under a name now, and the full name of it.
/// Reads nothing but the list of names.
pub fn head(ctx: &Ctx, url: &str, reference: Option<&str>) -> Result<(String, String), String> {
    let names = match reference.filter(|r| !r.is_empty()) {
        None => vec!["HEAD".to_string()],
        Some(r) => vec![
            format!("refs/heads/{r}"),
            // The commit an annotated tag points to, before the tag itself.
            format!("refs/tags/{r}^{{}}"),
            format!("refs/tags/{r}"),
        ],
    };
    let mut args = vec!["ls-remote", "--", url];
    args.extend(names.iter().map(String::as_str));
    let how = Run {
        dir: ctx.cwd,
        limit: ASK,
        grows: None,
        bare: false,
    };
    let listed = run(ctx, &args, &how)?;
    let found = |name: &str| {
        listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(commit, n)| *n == name && is_commit(commit))
            .map(|(commit, _)| commit.to_string())
    };
    names
        .iter()
        .find_map(|name| Some((found(name)?, name.trim_end_matches("^{}").to_string())))
        .ok_or_else(|| {
            format!(
                "there is no '{}' in that repository",
                reference.unwrap_or("HEAD")
            )
        })
}

/// The files of one commit of `url`, written into the empty folder `into`.
/// Without history, submodules, hooks, templates or file filters, and only
/// after their number and size are known.
pub fn fetch(ctx: &Ctx, url: &str, want: Want, into: &Path) -> Result<Got, String> {
    let mut commit = match want.commit {
        Some(commit) => commit.to_string(),
        None => head(ctx, url, want.reference)?.0,
    };
    let named = want.named || want.commit.is_none();
    let within = |grows: Option<PathBuf>, bare| Run {
        dir: into,
        limit: TIMEOUT,
        grows,
        bare,
    };
    let quick = within(None, true);
    run(ctx, &["init", "-q", "--template="], &quick)?;
    let get = |what: &str| {
        let args = [
            "fetch",
            "-q",
            "--depth=1",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            url,
            what,
        ];
        run(ctx, &args, &within(Some(into.join(".git")), false))
    };
    if let Err(refused) = get(&commit) {
        // A server may hand out names only. What it then has is what counts.
        let said = refused.to_lowercase();
        if !named || !(said.contains("not our ref") || said.contains("unadvertised")) {
            return Err(refused);
        }
        get(&head(ctx, url, want.reference)?.1)?;
        let head = run(ctx, &["rev-parse", "FETCH_HEAD^{commit}"], &quick)?;
        commit = head.trim().to_string();
    }
    let tree = run(ctx, &["ls-tree", "-r", "-l", "-z", &commit], &quick)?;
    let (mut files, mut bytes) = (0usize, 0u64);
    for line in tree.split('\0').filter(|l| !l.is_empty()) {
        files += 1;
        let size = line.split('\t').next().unwrap_or_default();
        let size = size.split_whitespace().nth(3).unwrap_or_default();
        bytes = bytes.saturating_add(size.parse::<u64>().unwrap_or(0));
    }
    if files > MAX_TREE_FILES || bytes > MAX_TREE_BYTES {
        return Err("the repository is too large".into());
    }
    let date = run(ctx, &["show", "-s", "--format=%cI", &commit], &quick)?;
    let write = ["checkout", "-q", "--force", "--detach", &commit];
    run(ctx, &write, &quick)?;
    // The files are what was asked for; git's own folder must not travel on.
    std::fs::remove_dir_all(into.join(".git")).map_err(|e| e.to_string())?;
    Ok(Got {
        commit,
        date: date.trim().to_string(),
    })
}

/// The text difference of two files, three lines of surroundings each.
pub fn difference(ctx: &Ctx, dir: &Path, old: &str, new: &str) -> Option<String> {
    let args = [
        "diff",
        "--no-index",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--",
        old,
        new,
    ];
    let how = Run {
        dir,
        limit: ASK,
        grows: None,
        bare: true,
    };
    match run_to_end(ctx, &args, &how) {
        // 1 is "they differ".
        Ok((Some(0 | 1), text, _)) => Some(text),
        _ => None,
    }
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
