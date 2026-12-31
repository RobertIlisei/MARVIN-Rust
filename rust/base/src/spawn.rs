//! The one way a program is started: by `posix_spawn`, never by `fork`.
//!
//! `std` forks for a program named without a folder once the child's `PATH` was
//! touched. A fork in a process with many threads can die before its program
//! runs (macOS: `os_once_t is corrupt` in libSystem's fork handlers), and then
//! looks like a program that was killed. So a program is looked up here, and one
//! without a full path is not started. The other causes of a fork (`pre_exec`,
//! `uid`, `gid`, `groups`) need `unsafe` or are refused by `clippy.toml`.

#![allow(clippy::disallowed_methods)]

use std::ffi::OsStr;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// Where `path`, a `PATH` value, finds `name`. An entry that is not a full path
/// is passed over: what it holds depends on the folder one is in.
pub fn find_program(name: impl AsRef<OsStr>, path: impl AsRef<OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path.as_ref())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name.as_ref()))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// The profile folder (`target/debug`) when `this` is a test binary. Cargo puts
/// those in `deps/`, or in `build/<package>/<hash>/out/`; nothing else runs there.
pub fn profile_of_a_test_binary(this: &Path) -> Option<&Path> {
    let dir = this.parent()?;
    let named = |p: &Path, name: &str| p.file_name().is_some_and(|n| n == name);
    if named(dir, "deps") {
        return dir.parent();
    }
    let build = dir.ancestors().nth(3)?;
    (named(dir, "out") && named(build, "build")).then(|| build.parent())?
}

/// What a test run lacks to be kept from the programs that write to outside
/// services: the stand-ins of `rust/guard` first on `PATH`, and a git that
/// reaches no remote. `guard/run.sh` gives both.
fn unguarded(path: &OsStr, git_protocols: Option<&OsStr>) -> Option<&'static str> {
    let stand_in = |name: &str| {
        find_program(name, path)
            .is_some_and(|found| found.ends_with(Path::new("guard/bin").join(name)))
    };
    ["gh", "glab", "claude"]
        .into_iter()
        .find(|name| !stand_in(name))
        .or_else(|| (git_protocols != Some(OsStr::new("file"))).then_some("git"))
}

/// Ends a test run that has no stand-ins before it starts anything. Cargo reads
/// `.cargo/config.toml`, which names the runner, from the folder it is started
/// in and not from the manifest's.
fn require_stand_ins() {
    static LACKS: OnceLock<Option<&'static str>> = OnceLock::new();
    let lacks = LACKS.get_or_init(|| {
        let this = std::env::current_exe().ok()?;
        profile_of_a_test_binary(&this)?;
        unguarded(
            &std::env::var_os("PATH").unwrap_or_default(),
            std::env::var_os("GIT_ALLOW_PROTOCOL").as_deref(),
        )
    });
    if let Some(name) = lacks {
        // Not `eprintln!`, which the test harness holds back; and not a panic,
        // which a task could swallow.
        let _ = writeln!(
            io::stderr(),
            "no stand-in for {name} in this test run, nothing is started: run cargo from rust/, \
             where .cargo/config.toml names guard/run.sh"
        );
        std::process::exit(97);
    }
}

/// A command for `program` as `path` finds it (this process's `PATH` when none),
/// under its own name. `tokio::process::Command::from` takes it too.
pub fn command(program: impl AsRef<OsStr>, path: Option<&str>) -> Command {
    require_stand_ins();
    let program = program.as_ref();
    if program.as_encoded_bytes().contains(&b'/') {
        return Command::new(program);
    }
    let path = path.map_or_else(
        || std::env::var_os("PATH").unwrap_or_default(),
        |p| p.into(),
    );
    match find_program(program, path) {
        Some(found) => {
            let mut command = Command::new(found);
            command.arg0(program);
            command
        }
        None => Command::new(program),
    }
}

/// A name without a folder was not found; a relative one with a folder of its
/// own to start in would make `std` fork. Both answer as a missing program does.
fn full_path(program: &OsStr, cwd: Option<&Path>) -> io::Result<()> {
    let named = program.as_encoded_bytes().contains(&b'/');
    if named && (cwd.is_none() || Path::new(program).is_absolute()) {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(ENOENT))
    }
}

const ENOENT: i32 = 2;

/// Node's name for the signals macOS numbers this way.
pub fn signal_name(signal: i32) -> &'static str {
    match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        10 => "SIGBUS",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        24 => "SIGXCPU",
        25 => "SIGXFSZ",
        30 => "SIGUSR1",
        31 => "SIGUSR2",
        _ => "a signal",
    }
}

/// The app starts the engine with it, for the engine's own memory (ADR-0140).
/// It is not a setting for the programs the engine starts.
const MALLOC_LARGE_CACHE: &str = "MallocLargeCache";

/// What every start goes through, after the caller has set the environment.
fn ready(command: &mut Command) -> io::Result<()> {
    full_path(command.get_program(), command.get_current_dir())?;
    command.env_remove(MALLOC_LARGE_CACHE);
    crate::repo_programs::keep_out(command)
}

/// Held for the moment of a start, so that programs start one at a time. macOS
/// makes a pipe and keeps it from other programs in two steps. One started in
/// between, with pipes of its own or without, is given this pipe too, and its
/// reader then waits until that program ends. A start that panicked leaves
/// nothing half done, so the next one goes on.
pub(crate) fn alone() -> MutexGuard<'static, ()> {
    static STARTING: Mutex<()> = Mutex::new(());
    STARTING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub trait Start {
    fn start(&mut self) -> io::Result<std::process::Child>;
    /// With nothing on its standard input; both its outputs are in the answer.
    fn start_output(&mut self) -> io::Result<Output>;
    fn start_status(&mut self) -> io::Result<ExitStatus>;
}

impl Start for Command {
    fn start(&mut self) -> io::Result<std::process::Child> {
        // Before the lock: it starts programs too, and waits for them.
        ready(self)?;
        let _alone = alone();
        self.spawn()
    }

    fn start_output(&mut self) -> io::Result<Output> {
        self.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .start()?
            .wait_with_output()
    }

    fn start_status(&mut self) -> io::Result<ExitStatus> {
        self.start()?.wait()
    }
}

/// [`Start`] for tokio's command.
pub trait StartAsync {
    fn start(&mut self) -> io::Result<tokio::process::Child>;
    fn start_output(&mut self) -> impl Future<Output = io::Result<Output>> + Send;
    fn start_status(&mut self) -> impl Future<Output = io::Result<ExitStatus>> + Send;
}

impl StartAsync for tokio::process::Command {
    fn start(&mut self) -> io::Result<tokio::process::Child> {
        ready(self.as_std_mut())?;
        let _alone = alone();
        self.spawn()
    }

    fn start_output(&mut self) -> impl Future<Output = io::Result<Output>> + Send {
        // The program starts in this call; only the wait for it is in the future.
        let running = ready(self.as_std_mut()).map(|()| {
            let _alone = alone();
            self.output()
        });
        async move { running?.await }
    }

    fn start_status(&mut self) -> impl Future<Output = io::Result<ExitStatus>> + Send {
        // The program starts in this call; only the wait for it is in the future.
        let running = ready(self.as_std_mut()).map(|()| {
            let _alone = alone();
            self.status()
        });
        async move { running?.await }
    }
}

#[cfg(test)]
mod tests {
    use super::unguarded;

    /// The check behind a run from the wrong folder.
    #[test]
    fn only_the_stand_ins_and_a_local_git_let_a_test_start_programs() {
        let guard = concat!(env!("CARGO_MANIFEST_DIR"), "/../guard/bin");
        let file = Some(std::ffi::OsStr::new("file"));
        let path = |p: &str| std::ffi::OsString::from(p);
        assert_eq!(unguarded(&path(&format!("{guard}:/usr/bin")), file), None);
        assert_eq!(unguarded(&path("/usr/bin:/bin"), file), Some("gh"));
        assert_eq!(unguarded(&path(""), file), Some("gh"));
        // Behind an installed one is as good as missing.
        let installed = std::env::temp_dir().join(format!("spawn-{}", std::process::id()));
        std::fs::create_dir_all(&installed).expect("folder");
        std::fs::write(installed.join("glab"), "").expect("glab");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(installed.join("glab"), mode).expect("mode");
        let behind = format!("{}:{guard}", installed.display());
        assert_eq!(unguarded(&path(&behind), file), Some("glab"));
        std::fs::remove_dir_all(&installed).expect("removed");
        assert_eq!(unguarded(&path(guard), None), Some("git"));
    }

    use super::*;

    #[test]
    fn the_memory_setting_of_the_engine_stays_with_it() {
        let mut env = Command::new("/usr/bin/env");
        env.env("MallocLargeCache", "0").env("KEPT", "1");
        let said = env.start_output().expect("env").stdout;
        let said = String::from_utf8_lossy(&said);
        assert!(
            said.contains("KEPT=1") && !said.contains("MallocLargeCache"),
            "{said}"
        );
    }

    #[test]
    fn a_start_that_panicked_does_not_stop_the_next_one() {
        let failed = std::thread::spawn(|| {
            let _alone = alone();
            panic!("a start that panics, on purpose");
        });
        assert!(failed.join().is_err());
        let next = command("/usr/bin/true", None).start_status();
        assert!(next.expect("a start").success());
    }

    #[test]
    fn a_program_without_a_full_path_is_not_started() {
        let bare = Command::new("sh").env_clear().arg("-c").start().err();
        assert_eq!(bare.map(|e| e.kind()), Some(io::ErrorKind::NotFound));
        let relative = command("bin/sh", None).current_dir("/").start().err();
        assert_eq!(relative.map(|e| e.kind()), Some(io::ErrorKind::NotFound));
    }

    #[test]
    fn a_name_is_looked_up_and_kept_as_the_programs_own() {
        let found = command("sh", Some("relative::/bin"))
            .env_clear()
            .args(["-c", "echo \"$0\""])
            .stdout(Stdio::piped())
            .start_output()
            .expect("sh");
        assert_eq!(found.stdout, b"sh\n");
    }

    /// A repository that came from elsewhere may name any program there, also
    /// in a submodule, and the caller may have cleared the environment.
    #[test]
    fn a_git_of_our_own_runs_no_program_of_the_repository() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let (inner, top) = (root.path().join("inner"), root.path().join("top"));
        let ran = root.path().join("ran");
        let script = root.path().join("monitor.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho x >> '{}'\n", ran.display()),
        )
        .expect("a script");
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&script, mode).expect("a mode");
        let git = |dir: &Path, args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "protocol.file.allow=always", "-c", "user.name=t"])
                .args([
                    "-c",
                    "user.email=t@example.invalid",
                    "-c",
                    "core.fsmonitor=false",
                ])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .expect("git");
            assert!(done.status.success(), "{args:?} {done:?}");
        };
        for dir in [&inner, &top] {
            std::fs::create_dir(dir).expect("a folder");
            git(dir, &["init", "-q"]);
            std::fs::write(dir.join("a"), "a\n").expect("a file");
            git(dir, &["add", "a"]);
            git(dir, &["commit", "-qm", "one"]);
        }
        let from = inner.display().to_string();
        git(&top, &["submodule", "--quiet", "add", &from, "sub"]);
        let monitor = script.display().to_string();
        for dir in [&top, &top.join("sub")] {
            git(dir, &["config", "core.fsmonitor", &monitor]);
        }
        let path = std::env::var("PATH").expect("a PATH");
        let status = || {
            let mut command = command("git", None);
            command
                .env_clear()
                .env("PATH", &path)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(["status", "--short"])
                .current_dir(&top);
            command
        };
        // Started past `Start`, it does run it: the test can tell.
        assert!(status().output().expect("git").status.success());
        assert!(ran.exists());
        std::fs::remove_file(&ran).expect("removed");
        assert!(status().start_output().expect("git").status.success());
        assert!(!ran.exists());
        let mut kept = status();
        kept.envs([
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "status.short"),
            ("GIT_CONFIG_VALUE_0", "false"),
        ]);
        assert!(kept.start_output().expect("git").status.success());
        assert!(!ran.exists());
    }

    #[test]
    fn finds_what_exec_would_run_and_nothing_else() {
        let root = tempfile::tempdir().expect("a temporary folder");
        let (first, second) = (root.path().join("a"), root.path().join("b"));
        for dir in [&first, &second] {
            std::fs::create_dir_all(dir).expect("a folder");
        }
        std::fs::write(first.join("tool"), "not a program").expect("a file");
        std::fs::write(second.join("tool"), "#!/bin/sh\n").expect("a file");
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(second.join("tool"), mode).expect("a mode");
        let path = format!("{}:{}", first.display(), second.display());
        assert_eq!(find_program("tool", &path), Some(second.join("tool")));
        assert_eq!(find_program("missing", &path), None);
        // What a relative or empty entry holds is never looked at.
        assert_eq!(
            find_program("tool", format!(":bin:{path}")),
            Some(second.join("tool"))
        );
    }

    #[test]
    fn every_crate_of_the_workspace_refuses_the_other_ways() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("manifest");
        let members = manifest
            .split_once("members = [")
            .and_then(|(_, rest)| rest.split_once(']'))
            .expect("members")
            .0;
        let mut seen = 0;
        for member in members.split('"').skip(1).step_by(2) {
            // Test tools only: the bench and the stand-in's crate keep their own.
            if member == "bench" {
                continue;
            }
            let src = root.join(member).join("src");
            for file in rust_files(&src) {
                let text = std::fs::read_to_string(&file).expect(member);
                let name = file.strip_prefix(&src).expect(member);
                if name == Path::new("lib.rs") || name == Path::new("main.rs") {
                    assert!(
                        text.contains("#![cfg_attr(not(test), deny(clippy::disallowed_methods))]"),
                        "{file:?}"
                    );
                    seen += 1;
                }
                // Only these two start a program themselves: a git started
                // elsewhere would run what the repository names.
                let own = member == "base"
                    && ["spawn.rs", "repo_programs.rs"]
                        .iter()
                        .any(|n| name == Path::new(n));
                let except = concat!("allow(clippy::", "disallowed_methods");
                assert!(own || !text.contains(except), "{file:?}");
            }
        }
        assert!(seen > 15, "{seen}");
    }

    fn rust_files(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).expect("a folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                found.extend(rust_files(&path));
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
        found
    }
}
