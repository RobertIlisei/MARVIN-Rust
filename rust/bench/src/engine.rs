//! An engine under test: a command, started with a port and a data folder
//! inside the fixture. `original` is the built TypeScript engine, copied, with
//! the bundled program replaced by the stand-in.

use std::net::TcpListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Nothing but this machine's own addresses: no model can be reached. `ps` is
/// setuid and must run outside the sandbox, the engine asks it at start.
const SANDBOX: &str = r#"(version 1)(allow default)(deny network-outbound (remote ip))(allow network-outbound (remote ip "localhost:*"))(allow process-exec (literal "/bin/ps") (with no-sandbox))"#;

const MARKER: &str = ".made-by-bench";

/// The folder everything happens in. Fixed, so that paths are equal in two runs.
pub struct Fixture {
    pub root: PathBuf,
}

impl Fixture {
    pub fn new() -> Result<Self, String> {
        let root = PathBuf::from(
            std::env::var("MARVIN_BENCH_ROOT")
                .unwrap_or_else(|_| "/private/tmp/marvin-bench-fixture".into()),
        );
        if root.exists() && !root.join(MARKER).exists() {
            return Err(format!(
                "refusing {}: it was not made by the bench",
                root.display()
            ));
        }
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        std::fs::write(root.join(MARKER), "").map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    pub fn run(&self) -> PathBuf {
        self.root.join("run")
    }

    /// An empty `run` folder.
    pub fn clean(&self) -> Result<(), String> {
        let run = self.run();
        if run.exists() {
            std::fs::remove_dir_all(&run).map_err(|e| e.to_string())?;
        }
        for folder in ["home", "data", "proj", "marks", "log"] {
            std::fs::create_dir_all(run.join(folder)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<(), String> {
        std::fs::remove_dir_all(&self.root).map_err(|e| e.to_string())
    }
}

/// The stand-in built next to this program.
pub fn stand_in() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = me.with_file_name("fake-claude");
    if path.exists() {
        Ok(path)
    } else {
        Err("build it first: cargo build -p marvin-claude --bin fake-claude".into())
    }
}

fn run(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{command:?} failed: {status}"))
    }
}

fn find(folder: &Path, prefix: &str) -> Result<PathBuf, String> {
    std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .map(|e| e.path())
        .ok_or_else(|| format!("no {prefix}* in {}", folder.display()))
}

/// Copies the built engine of `repo` into the fixture and replaces the bundled
/// program. Next's standalone tree lacks the link the SDK finds the program
/// through; the app's `scripts/bundle-sidecar.sh` adds the same one.
pub fn prepare(fixture: &Fixture, repo: &Path) -> Result<(), String> {
    // A built MARVIN.app carries the same tree. It is copied, never touched.
    let built = if repo.extension().is_some_and(|e| e == "app") {
        repo.join("Contents/Resources/sidecar")
    } else {
        repo.join("sidecar/.next/standalone")
    };
    if !built.join("sidecar/server.js").exists() {
        return Err("build the original first: (cd sidecar && next build)".into());
    }
    let engine = fixture.root.join("engine");
    if engine.exists() {
        std::fs::remove_dir_all(&engine).map_err(|e| e.to_string())?;
    }
    // A clone on APFS: nearly free in time and space.
    run(Command::new("cp").arg("-Rc").arg(&built).arg(&engine))?;
    let store = engine.join("node_modules/.pnpm");
    let native = find(&store, "@anthropic-ai+claude-agent-sdk-darwin-arm64@")?;
    let name = native
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let program = native.join("node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64/claude");
    std::fs::remove_file(&program).map_err(|e| format!("{}: {e}", program.display()))?;
    std::fs::copy(stand_in()?, &program).map_err(|e| e.to_string())?;
    let sdk = find(&store, "@anthropic-ai+claude-agent-sdk@")?;
    let link = sdk.join("node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64");
    if !link.exists() {
        let target =
            format!("../../../{name}/node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64");
        std::os::unix::fs::symlink(target, &link).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Engine {
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

impl Engine {
    pub fn original(fixture: &Fixture) -> Result<Self, String> {
        let engine = fixture.root.join("engine");
        if !engine.join("sidecar/server.js").exists() {
            return Err("run `marvin-bench prepare` first".into());
        }
        Ok(Self {
            name: "original".into(),
            command: [
                "sandbox-exec",
                "-p",
                SANDBOX,
                "node",
                "--max-old-space-size=2048",
                "server.js",
            ]
            .map(str::to_owned)
            .to_vec(),
            cwd: engine.join("sidecar"),
            env: vec![
                ("NODE_ENV".into(), "production".into()),
                ("NEXT_TELEMETRY_DISABLED".into(), "1".into()),
            ],
        })
    }

    /// `{"name", "command": [..], "cwd", "env": {..}}`, for any other engine.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let spec: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let strings = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        };
        let command = strings(&spec["command"]);
        if command.is_empty() {
            return Err("an engine needs a `command`".into());
        }
        Ok(Self {
            name: spec["name"].as_str().unwrap_or("other").into(),
            command,
            cwd: PathBuf::from(spec["cwd"].as_str().unwrap_or(".")),
            env: spec["env"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect(),
        })
    }
}

/// A free port that is neither the user's MARVIN nor next to it.
pub fn free_port() -> Result<u16, String> {
    for _ in 0..50 {
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map_err(|e| e.to_string())?
            .port();
        if !(3000..=3200).contains(&port) {
            return Ok(port);
        }
    }
    Err("no free port".into())
}

pub struct Running {
    child: Child,
    pub port: u16,
}

/// A clean environment for the engine and for setup scripts.
pub fn environment(fixture: &Fixture) -> Vec<(String, String)> {
    let run = fixture.run();
    let node = std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .find(|d| Path::new(d).join("node").exists())
        .unwrap_or("/usr/local/bin")
        .to_owned();
    [
        ("HOME", run.join("home").display().to_string()),
        // As the app's shell starts either engine (`SidecarManager.swift`).
        (
            "PATH",
            format!(
                "{node}:/usr/local/bin:{}:/usr/bin:/bin:/usr/sbin:/sbin",
                run.join("home/.local/bin").display()
            ),
        ),
        ("TZ", "UTC".into()),
        ("LANG", "en_US.UTF-8".into()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("GIT_AUTHOR_DATE", "2026-01-05T09:30:00Z".into()),
        ("GIT_COMMITTER_DATE", "2026-01-05T09:30:00Z".into()),
    ]
    .map(|(k, v)| (k.to_owned(), v))
    .to_vec()
}

impl Running {
    pub fn start(
        fixture: &Fixture,
        engine: &Engine,
        extra: &[(String, String)],
    ) -> Result<Self, String> {
        let run = fixture.run();
        let port = free_port()?;
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(run.join("engine.log"))
            .map_err(|e| e.to_string())?;
        let data = run.join("data").display().to_string();
        let mut command = Command::new(&engine.command[0]);
        command
            .args(&engine.command[1..])
            .current_dir(&engine.cwd)
            .env_clear()
            .envs(environment(fixture))
            .envs([
                ("PORT", port.to_string()),
                ("HOSTNAME", "127.0.0.1".into()),
                ("MARVIN_DATA_DIR", data.clone()),
                ("MARVIN_RUST_DATA_DIR", data),
                ("MARVIN_USE_HOST_CREDENTIALS", "0".into()),
                // Not a key: the program is the stand-in and nothing leaves the machine.
                ("ANTHROPIC_API_KEY", "invented-not-a-key".into()),
                (
                    "FAKE_CLAUDE_SCRIPT",
                    run.join("script.json").display().to_string(),
                ),
                ("FAKE_CLAUDE_LOG", run.join("log").display().to_string()),
                ("FAKE_CLAUDE_ROOT", run.display().to_string()),
                ("MARVIN_WORKTREE_MIN_FREE_GB", "1".into()),
            ])
            .envs(engine.env.iter().cloned())
            .envs(extra.iter().cloned())
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| e.to_string())?)
            .stderr(log)
            .process_group(0);
        let child = command.spawn().map_err(|e| e.to_string())?;
        let mut running = Self { child, port };
        let start = Instant::now();
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            if let Ok(Some(status)) = running.child.try_wait() {
                return Err(format!("the engine ended at start: {status}"));
            }
            if start.elapsed() > Duration::from_secs(30) {
                return Err("the engine did not listen within 30 s".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(running)
    }

    fn group(&self) -> Option<rustix::process::Pid> {
        i32::try_from(self.child.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw)
    }

    /// `hard` is SIGKILL to the engine alone, as a crash; otherwise SIGTERM to
    /// the engine alone, as the app does, and three seconds later SIGKILL to
    /// whatever of its group is left.
    pub fn stop(mut self, hard: bool) {
        let Some(group) = self.group() else { return };
        if hard {
            let _ = self.child.kill();
            let _ = self.child.wait();
            return;
        }
        let _ = rustix::process::kill_process(group, rustix::process::Signal::TERM);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if matches!(self.child.try_wait(), Ok(Some(_)))
                && rustix::process::test_kill_process_group(group).is_err()
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        let _ = self.child.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None))
            && let Some(group) = self.group()
        {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            let _ = self.child.wait();
        }
    }
}

/// Processes whose command names the fixture: only the bench puts anything
/// there, so whatever is left is ours. They are ended and returned.
pub fn leftovers(fixture: &Fixture) -> Vec<String> {
    let Ok(out) = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
    else {
        return Vec::new();
    };
    let root = fixture.root.display().to_string();
    let mine = std::process::id();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(&root))
        .filter_map(|l| {
            let (pid, command) = l.trim_start().split_once(' ')?;
            let pid: i32 = pid.parse().ok()?;
            if u32::try_from(pid) == Ok(mine) || command.contains("marvin-bench") {
                return None;
            }
            let target = rustix::process::Pid::from_raw(pid)?;
            rustix::process::kill_process(target, rustix::process::Signal::KILL).ok()?;
            Some(command.chars().take(120).collect())
        })
        .collect()
}
