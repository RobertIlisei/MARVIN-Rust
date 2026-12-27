//! `keep-awake.ts`: one `caffeinate -i` from the first live turn to the end of
//! the last one, counted, and dying with this process.

use marvin_base::spawn::Start as _;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use marvin_base::js;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Settings {
    pub program: String,
    pub own_pid: u32,
    /// macOS, and `MARVIN_KEEP_AWAKE` not `0`, `false` or `off`.
    pub enabled: bool,
}

impl Settings {
    pub fn new(macos: bool, variable: Option<&str>) -> Self {
        Settings {
            program: "caffeinate".to_string(),
            own_pid: std::process::id(),
            enabled: macos && !matches!(variable, Some("0" | "false" | "off")),
        }
    }
}

#[derive(Default)]
struct State {
    live_turns: u32,
    child: Option<u32>,
}

type Log = Arc<dyn Fn(Value) + Send + Sync>;

pub struct KeepAwake {
    settings: Settings,
    state: Arc<Mutex<State>>,
    log: Log,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn line(log: &Log, kind: &str, mut extra: Value) {
    let mut record = json!({ "kind": kind });
    if let (Some(record), Some(extra)) = (record.as_object_mut(), extra.as_object_mut()) {
        record.append(extra);
        record.insert("at".into(), js::now_iso().into());
    }
    log(record);
}

impl KeepAwake {
    /// `log` receives the telemetry records.
    pub fn new(settings: Settings, log: impl Fn(Value) + Send + Sync + 'static) -> Self {
        KeepAwake {
            settings,
            state: Arc::default(),
            log: Arc::new(log),
        }
    }

    /// `(live turns, whether the assertion is held)`.
    pub fn state(&self) -> (u32, bool) {
        let state = lock(&self.state);
        (state.live_turns, state.child.is_some())
    }

    /// A turn became live; the first one raises the assertion.
    pub fn turn_started(&self) {
        let mut state = lock(&self.state);
        state.live_turns += 1;
        if state.live_turns == 1 && state.child.is_none() && self.settings.enabled {
            self.start(&mut state);
        }
    }

    /// A turn ended; the last one releases it.
    pub fn turn_ended(&self) {
        let mut state = lock(&self.state);
        if state.live_turns == 0 {
            return;
        }
        state.live_turns -= 1;
        if state.live_turns == 0
            && let Some(pid) = state.child.take()
        {
            // Still this process's child: it is taken before it is reaped.
            if let Ok(pid) = i32::try_from(pid) {
                let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
            }
            line(&self.log, "keepawake.stop", json!({ "pid": pid }));
        }
    }

    fn start(&self, state: &mut State) {
        let spawned = marvin_base::spawn::command(&self.settings.program, None)
            .args(["-i", "-w", &self.settings.own_pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .start();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                line(
                    &self.log,
                    "keepawake.error",
                    json!({"error": error.to_string()}),
                );
                return;
            }
        };
        let pid = child.id();
        state.child = Some(pid);
        line(&self.log, "keepawake.start", json!({ "pid": pid }));
        let (shared, log) = (self.state.clone(), self.log.clone());
        std::thread::spawn(move || {
            let status = child.wait();
            let mut state = lock(&shared);
            if state.child != Some(pid) {
                return; // stopped by `turn_ended`
            }
            state.child = None;
            // Only one that quit on its own is worth a line.
            if state.live_turns > 0
                && let Ok(status) = status
            {
                use std::os::unix::process::ExitStatusExt;
                let signal = status
                    .signal()
                    .and_then(|n| Signal::try_from(n).ok())
                    .map(Signal::as_str);
                let extra =
                    json!({"code": status.code(), "signal": signal, "liveTurns": state.live_turns});
                line(&log, "keepawake.exited", extra);
            }
        });
    }
}
