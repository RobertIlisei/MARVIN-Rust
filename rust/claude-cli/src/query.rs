//! One run of the program: start, `initialize`, messages both ways, shutdown.

use crate::BoxFuture;
use marvin_base::spawn::StartAsync as _;
use std::collections::HashMap;
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::callbacks::HookCallback;
use crate::line::{self, Line};
use crate::message::Message;
use crate::options::{Options, StderrSink};

/// stdin closed to SIGTERM.
const EXIT_GRACE: Duration = Duration::from_secs(2);
/// SIGTERM to SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(5);
/// The two for an emergency stop.
const HURRIED_EXIT: Duration = Duration::from_millis(500);
const HURRIED_KILL: Duration = Duration::from_millis(1_500);
/// How long stderr may stay open after the exit (a grandchild can hold it).
const STDERR_DRAIN: Duration = Duration::from_millis(200);
/// Longest wait for `idle` after a result, when the program reports its state.
const RUN_END_CEILING_MS: i64 = 600_000;
const STDERR_TAIL: usize = 2048;
/// The longest line taken from the program.
const MAX_LINE: usize = 64 * 1024 * 1024;
/// How much output waits for the caller before the program is made to wait.
const MAX_QUEUED: usize = 64 * 1024 * 1024;
/// A message counts at least this much, so that short ones are bounded too.
const MESSAGE_FLOOR: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The options cannot be turned into a command.
    Options(String),
    Spawn(String),
    /// The program ended badly; the text is the SDK's.
    Exit(String),
    /// A control request the program refused.
    Control(String),
    /// The run is over, so nothing can be sent or answered.
    Closed,
    Aborted,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Options(m) | Self::Exit(m) | Self::Control(m) => f.write_str(m),
            Self::Spawn(m) => write!(f, "Failed to spawn Claude Code process: {m}"),
            Self::Closed => f.write_str("Query closed before response received"),
            Self::Aborted => f.write_str("Claude Code process aborted by user"),
        }
    }
}

impl std::error::Error for Error {}

pub enum Prompt {
    /// One user message; stdin is closed when the run ends.
    Text(String),
    /// Messages arrive through [`Handle::send`] until [`Handle::end_input`].
    Stream,
}

enum Write {
    Line(String),
    End,
}

#[derive(Default)]
struct State {
    result_received: bool,
    session_state: Option<String>,
    /// Bumped to disarm the run-end ceiling.
    ceiling: u64,
    last_error_result: Option<String>,
    /// Why the run cannot go on.
    broken: Option<String>,
    commands: Option<Value>,
}

struct Shared {
    writer: mpsc::UnboundedSender<Write>,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, Error>>>>,
    in_flight: Mutex<HashMap<String, AbortHandle>>,
    state: Mutex<State>,
    run_ended: watch::Sender<bool>,
    /// `initialize` answered: `None` while waiting.
    ready: watch::Sender<Option<Result<Value, Error>>>,
    /// Ask the supervisor to stop the child.
    shutdown: watch::Sender<bool>,
    hurry: watch::Sender<bool>,
    /// Set when the program is told to terminate.
    terminated: AtomicBool,
    aborted: AtomicBool,
    closed: AtomicBool,
    sent: AtomicU64,
    next_id: AtomicU64,
    single_turn: bool,
    /// The program will ask the host something, so stdin must stay open.
    bidirectional: bool,
    hold_prompt: bool,
    /// A hook of this run is to stop what it cannot judge.
    fails_closed: bool,
    ceiling_ms: i64,
    /// Bytes of output the caller has not taken yet.
    queued: AtomicUsize,
    /// Bytes for the program's stdin not written yet.
    unwritten: AtomicUsize,
    /// The caller took a message, or asked something of the program.
    wake_reader: Notify,
    options: Options,
    hooks: HashMap<String, HookCallback>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn write(&self, value: &Value) {
        let mut line = value.to_string();
        line.push('\n');
        let waiting = self.unwritten.fetch_add(line.len(), Ordering::SeqCst);
        if waiting > 4 * self.queue_limit() {
            self.break_off("Claude Code stopped reading what it is told");
            return;
        }
        let _ = self.writer.send(Write::Line(line));
    }

    fn queue_limit(&self) -> usize {
        self.options.max_queued_bytes.unwrap_or(MAX_QUEUED)
    }

    /// The run cannot go on: it ends with this error.
    fn break_off(&self, why: &str) {
        lock(&self.state)
            .broken
            .get_or_insert_with(|| format!("{why}; the turn was stopped."));
        self.shutdown.send_replace(true);
    }

    fn write_user(&self, message: &Value) {
        lock(&self.state).result_received = false;
        lock(&self.state).ceiling += 1;
        self.run_ended.send_replace(false);
        self.sent.fetch_add(1, Ordering::SeqCst);
        if self.options.verbatim_prompts {
            let mut composed = message.clone();
            composed["client_composed"] = true.into();
            self.write(&composed);
        } else {
            self.write(message);
        }
    }

    fn end_run(&self) {
        if self.run_ended.send_replace(true) {
            return;
        }
        lock(&self.state).ceiling += 1;
        if self.single_turn {
            let _ = self.writer.send(Write::End);
        }
    }

    fn arm_ceiling(self: &Arc<Self>) {
        let generation = {
            let mut s = lock(&self.state);
            s.ceiling += 1;
            s.ceiling
        };
        if *self.run_ended.borrow() || self.ceiling_ms <= 0 {
            return;
        }
        let wait = Duration::from_millis(self.ceiling_ms.unsigned_abs());
        let shared = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            if lock(&shared.state).ceiling == generation {
                shared.end_run();
            }
        });
    }

    async fn request(&self, request: Value) -> Result<Value, Error> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let id = format!("marvin_{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id.clone(), tx);
        self.wake_reader.notify_one();
        // The reader marks the run closed before it empties `pending`.
        if self.closed.load(Ordering::SeqCst) {
            lock(&self.pending).remove(&id);
            return Err(Error::Closed);
        }
        self.write(&json!({"request_id": id, "type": "control_request", "request": request}));
        rx.await.map_err(|_| Error::Closed)?
    }

    async fn ready(&self) -> Result<Value, Error> {
        let mut rx = self.ready.subscribe();
        let value = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Error::Closed)?;
        value.clone().unwrap_or(Err(Error::Closed))
    }
}

/// Controls a run. Cloneable; usable while another task reads the messages.
#[derive(Clone)]
pub struct Handle(Arc<Shared>);

impl Handle {
    /// Sends one `user` message (the SDK's `SDKUserMessage` shape).
    pub async fn send(&self, message: Value) -> Result<(), Error> {
        if message.get("type").and_then(Value::as_str) != Some("user") {
            return Err(Error::Options(
                "A prompt stream may not carry control messages. Send user messages.".into(),
            ));
        }
        if self.0.hold_prompt {
            self.0.ready().await?;
        }
        if self.0.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        self.0.write_user(&message);
        Ok(())
    }

    /// No more messages. Closes stdin once the run is over, or at once when the
    /// program has nothing left to ask.
    pub async fn end_input(&self) {
        if self.0.bidirectional && self.0.sent.load(Ordering::SeqCst) > 0 {
            let mut rx = self.0.run_ended.subscribe();
            let mut stop = self.0.shutdown.subscribe();
            tokio::select! {
                () = until_true(&mut rx) => {}
                () = until_true(&mut stop) => {}
            }
        }
        let _ = self.0.writer.send(Write::End);
    }

    /// Any control request; `subtype` names it.
    pub async fn request(&self, request: Value) -> Result<Value, Error> {
        self.0.ready().await?;
        self.0.request(request).await
    }

    /// The `initialize` response: commands, agents, models, account.
    pub async fn initialization(&self) -> Result<Value, Error> {
        self.0.ready().await
    }

    pub async fn supported_commands(&self) -> Result<Value, Error> {
        let init = self.0.ready().await?;
        let latest = lock(&self.0.state).commands.clone();
        Ok(latest
            .or_else(|| init.get("commands").cloned())
            .unwrap_or(Value::Null))
    }

    pub async fn account_info(&self) -> Result<Value, Error> {
        Ok(self
            .0
            .ready()
            .await?
            .get("account")
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub async fn interrupt(&self) -> Result<Value, Error> {
        self.request(json!({"subtype": "interrupt"})).await
    }

    pub async fn set_permission_mode(&self, mode: &str) -> Result<Value, Error> {
        self.request(json!({"subtype": "set_permission_mode", "mode": mode}))
            .await
    }

    pub async fn set_model(&self, model: Option<&str>) -> Result<Value, Error> {
        let mut r = Map::new();
        r.insert("subtype".into(), "set_model".into());
        if let Some(m) = model {
            r.insert("model".into(), m.into());
        }
        self.request(Value::Object(r)).await
    }

    /// Needs `enable_file_checkpointing`.
    pub async fn rewind_files(&self, user_message_id: &str, dry_run: bool) -> Result<Value, Error> {
        let mut r = Map::new();
        r.insert("subtype".into(), "rewind_files".into());
        r.insert("user_message_id".into(), user_message_id.into());
        if dry_run {
            r.insert("dry_run".into(), true.into());
        }
        self.request(Value::Object(r)).await
    }

    pub async fn context_usage(&self, detail: &str) -> Result<Value, Error> {
        self.request(json!({"subtype": "get_context_usage", "detail": detail}))
            .await
    }

    /// Stops the run: stdin is closed, then SIGTERM, then SIGKILL, on this child only.
    pub fn close(&self) {
        self.0.shutdown.send_replace(true);
    }

    /// Like [`Handle::close`], and the message stream ends with [`Error::Aborted`].
    pub fn abort(&self) {
        self.0.aborted.store(true, Ordering::SeqCst);
        self.close();
    }

    /// Like [`Handle::abort`], for an emergency stop: a program that does not
    /// end by itself is killed within two seconds, also when an ordinary close
    /// is already waiting for it.
    pub fn abort_now(&self) {
        self.0.hurry.send_replace(true);
        self.abort();
    }
}

/// A running program. Dropping it closes the run.
pub struct Query {
    handle: Handle,
    messages: mpsc::UnboundedReceiver<Result<Message, Error>>,
    pid: u32,
}

impl Drop for Query {
    fn drop(&mut self) {
        self.handle.close();
    }
}

impl Query {
    /// Starts the program. Needs a tokio runtime.
    pub fn start(mut options: Options, prompt: Prompt) -> Result<Self, Error> {
        let command = options.command().map_err(Error::Options)?;
        crate::refuse_real_program_under_test(&options.executable);
        let mut process = tokio::process::Command::from(marvin_base::spawn::command(
            &options.executable,
            command.env.get("PATH").map(String::as_str),
        ));
        process
            .args(&command.args)
            .env_clear()
            .envs(&command.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &options.cwd {
            process.current_dir(cwd);
        }
        let mut child = process.start().map_err(|e| Error::Spawn(e.to_string()))?;
        let pid = child
            .id()
            .ok_or_else(|| Error::Spawn("no process id".into()))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Error::Spawn("pipes are missing".into()));
        };

        // Hook ids are handed out in registration order, as the SDK does.
        let mut callbacks = HashMap::new();
        let mut wire_hooks = Map::new();
        let mut next_hook = 0;
        let mut fails_closed = false;
        for (event, matchers) in std::mem::take(&mut options.hooks) {
            if matchers.is_empty() {
                continue;
            }
            let list: Vec<Value> = matchers
                .into_iter()
                .map(|m| {
                    let ids: Vec<Value> = m
                        .hooks
                        .into_iter()
                        .map(|cb| {
                            let id = format!("hook_{next_hook}");
                            next_hook += 1;
                            callbacks.insert(id.clone(), cb);
                            id.into()
                        })
                        .collect();
                    let mut o = Map::new();
                    if let Some(name) = m.matcher {
                        o.insert("matcher".into(), name.into());
                    }
                    o.insert("hookCallbackIds".into(), ids.into());
                    if let Some(t) = m.timeout {
                        o.insert("timeout".into(), t.into());
                    }
                    if m.block_on_failure {
                        fails_closed = true;
                        o.insert("onFailure".into(), "block".into());
                    }
                    Value::Object(o)
                })
                .collect();
            wire_hooks.insert(event, list.into());
        }
        let wire_hooks = (!wire_hooks.is_empty()).then_some(wire_hooks);

        let (writer, writes) = mpsc::unbounded_channel();
        let (messages_tx, messages) = mpsc::unbounded_channel();
        let initialize = options.initialize_request(wire_hooks.clone());
        let ceiling_ms = command
            .env
            .get("CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS")
            .and_then(|v| v.parse().ok())
            .filter(|n: &i64| *n >= 0)
            .unwrap_or(RUN_END_CEILING_MS);
        let shared = Arc::new(Shared {
            writer,
            pending: Mutex::default(),
            in_flight: Mutex::default(),
            state: Mutex::default(),
            run_ended: watch::Sender::new(false),
            ready: watch::Sender::new(None),
            shutdown: watch::Sender::new(false),
            hurry: watch::Sender::new(false),
            terminated: AtomicBool::new(false),
            aborted: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            sent: AtomicU64::new(0),
            next_id: AtomicU64::new(1),
            single_turn: matches!(prompt, Prompt::Text(_)),
            bidirectional: wire_hooks.is_some()
                || options.can_use_tool.is_some()
                || !options.sdk_mcp_servers.is_empty(),
            hold_prompt: fails_closed || !options.mcp_servers.is_empty(),
            fails_closed,
            ceiling_ms,
            queued: AtomicUsize::new(0),
            unwritten: AtomicUsize::new(0),
            wake_reader: Notify::new(),
            options,
            hooks: callbacks,
        });

        // `initialize` goes first, registered before anything can read the answer.
        // The prompt follows without waiting for it, unless servers travel inside.
        let (tx, rx) = oneshot::channel();
        let id = format!("marvin_{}", shared.next_id.fetch_add(1, Ordering::SeqCst));
        lock(&shared.pending).insert(id.clone(), tx);
        shared.write(&json!({"request_id": id, "type": "control_request", "request": initialize}));

        tokio::spawn(write_stdin(stdin, writes, Arc::clone(&shared)));
        let stderr = tokio::spawn(read_stderr(stderr, shared.options.stderr.clone()));
        let (status_tx, status) = oneshot::channel();
        tokio::spawn(supervise(child, Arc::clone(&shared), status_tx));
        tokio::spawn(read_stdout(
            stdout,
            Arc::clone(&shared),
            messages_tx,
            status,
            stderr,
        ));
        tokio::spawn(finish_initialize(Arc::clone(&shared), rx));

        let handle = Handle(shared);
        if let Prompt::Text(text) = prompt {
            let message = json!({
                "type": "user",
                "session_id": "",
                "message": {"role": "user", "content": [{"type": "text", "text": text}]},
                "parent_tool_use_id": null,
            });
            if handle.0.hold_prompt {
                let held = handle.clone();
                tokio::spawn(async move { held.send(message).await });
            } else {
                handle.0.write_user(&message);
            }
        }
        Ok(Self {
            handle,
            messages,
            pid,
        })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// The child's process id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The next message, or `None` after the last one.
    pub async fn next(&mut self) -> Option<Result<Message, Error>> {
        let message = self.messages.recv().await;
        if let Some(Ok(taken)) = &message {
            let size = taken.line().len().max(MESSAGE_FLOOR);
            self.handle.0.queued.fetch_sub(size, Ordering::SeqCst);
            self.handle.0.wake_reader.notify_one();
        }
        message
    }
}

async fn finish_initialize(shared: Arc<Shared>, rx: oneshot::Receiver<Result<Value, Error>>) {
    let mut answer = rx.await.unwrap_or(Err(Error::Closed));
    let refusal = answer.as_ref().ok().and_then(|response| {
        let says = |key: &str| response.get(key).and_then(Value::as_bool);
        if !shared.options.mcp_servers.is_empty() && says("mcp_servers_applied").is_none() {
            return Some("This Claude Code is too old to read MCP servers over stdin, so the session was ended and no further prompt was sent.");
        }
        let blocks = says("hook_on_failure_supported") == Some(true);
        (shared.fails_closed && (!blocks || says("hooks_applied") == Some(false))).then_some(
            "This Claude Code would run a tool call whose hook failed, so the session was ended and no prompt was sent.",
        )
    });
    if let Some(refusal) = refusal {
        answer = Err(Error::Control(refusal.into()));
        // Also when the program ends without a fault of its own.
        lock(&shared.state).broken = Some(refusal.into());
        shared.shutdown.send_replace(true);
    }
    shared.ready.send_replace(Some(answer));
}

async fn write_stdin(
    mut stdin: ChildStdin,
    mut writes: mpsc::UnboundedReceiver<Write>,
    shared: Arc<Shared>,
) {
    while let Some(Write::Line(line)) = writes.recv().await {
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
        shared.unwritten.fetch_sub(line.len(), Ordering::SeqCst);
    }
    // Dropping `stdin` closes the pipe; later writes are dropped with the channel.
}

async fn read_stderr(mut stderr: ChildStderr, sink: Option<StderrSink>) -> String {
    let mut tail = String::new();
    let mut buffer = [0_u8; 4096];
    let mut partial = Vec::new();
    loop {
        match timeout(Duration::from_secs(3600), stderr.read(&mut buffer)).await {
            Ok(Ok(0) | Err(_)) => break,
            Err(_) => continue,
            Ok(Ok(n)) => {
                partial.extend_from_slice(&buffer[..n]);
                // Keep an unfinished character for the next read.
                let valid = match std::str::from_utf8(&partial) {
                    Ok(s) => s.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => partial.len(),
                };
                let text = String::from_utf8_lossy(&partial[..valid]).into_owned();
                partial.drain(..valid);
                if let Some(sink) = &sink {
                    sink(&text);
                }
                tail.push_str(&text);
                if tail.len() > 2 * STDERR_TAIL {
                    let mut cut = tail.len() - STDERR_TAIL;
                    while !tail.is_char_boundary(cut) {
                        cut += 1;
                    }
                    tail.drain(..cut);
                }
            }
        }
    }
    tail
}

async fn until_true(rx: &mut watch::Receiver<bool>) {
    // The borrowed value is dropped here, so callers stay `Send`.
    let _ = rx.wait_for(|v| *v).await;
}

/// Waits for the child as long as `usual`, or `hurried` once it must be quick.
/// Nothing: it still runs.
async fn ends_within(
    child: &mut Child,
    shared: &Shared,
    usual: Duration,
    hurried: Duration,
) -> Option<Option<ExitStatus>> {
    let mut hurry = shared.hurry.subscribe();
    tokio::select! {
        s = child.wait() => Some(s.ok()),
        () = tokio::time::sleep(usual) => None,
        () = async {
            until_true(&mut hurry).await;
            tokio::time::sleep(hurried).await;
        } => None,
    }
}

/// Owns the child. Only this task signals it, and never after it was reaped, so
/// the process id cannot name another process.
async fn supervise(
    mut child: Child,
    shared: Arc<Shared>,
    status: oneshot::Sender<Option<ExitStatus>>,
) {
    let mut stop = shared.shutdown.subscribe();
    let exited = tokio::select! {
        s = child.wait() => s.ok(),
        () = until_true(&mut stop) => {
            let _ = shared.writer.send(Write::End);
            if let Some(s) = ends_within(&mut child, &shared, EXIT_GRACE, HURRIED_EXIT).await {
                s
            } else {
                if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()).and_then(rustix::process::Pid::from_raw) {
                    shared.terminated.store(true, Ordering::SeqCst);
                    let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
                }
                if let Some(s) = ends_within(&mut child, &shared, KILL_GRACE, HURRIED_KILL).await {
                    s
                } else {
                    let _ = child.start_kill();
                    child.wait().await.ok()
                }
            }
        }
    };
    let _ = status.send(exited);
}

async fn read_stdout(
    stdout: ChildStdout,
    shared: Arc<Shared>,
    messages: mpsc::UnboundedSender<Result<Message, Error>>,
    status: oneshot::Receiver<Option<ExitStatus>>,
    stderr: tokio::task::JoinHandle<String>,
) {
    let mut lines = Lines {
        reader: BufReader::new(stdout),
        buffer: Vec::new(),
        max: shared.options.max_line_bytes.unwrap_or(MAX_LINE),
    };
    let mut status = std::pin::pin!(status);
    let mut exit = None;
    loop {
        let line = tokio::select! {
            line = lines.next() => line,
            // A grandchild can hold stdout open: read what is left, then stop.
            s = &mut status, if exit.is_none() => {
                exit = Some(s.ok().flatten());
                while let Ok(Some(Ok(rest))) = timeout(STDERR_DRAIN, lines.next()).await {
                    deliver(&shared, &messages, &rest).await;
                }
                break;
            }
        };
        match line {
            Some(Ok(line)) => deliver(&shared, &messages, &line).await,
            Some(Err(TooLong)) => {
                shared.break_off("Claude Code sent a line longer than MARVIN takes");
                break;
            }
            None => break,
        }
    }
    let exit = match exit {
        Some(s) => s,
        // stdout closed first: give the program the usual grace to exit.
        None => {
            let _ = shared.writer.send(Write::End);
            if let Ok(s) = timeout(EXIT_GRACE, &mut status).await {
                s.ok().flatten()
            } else {
                shared.shutdown.send_replace(true);
                status.await.ok().flatten()
            }
        }
    };
    let tail = timeout(STDERR_DRAIN, stderr)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();

    shared.closed.store(true, Ordering::SeqCst);
    let _ = shared.writer.send(Write::End);
    shared.shutdown.send_replace(true);
    for (_, worker) in lock(&shared.in_flight).drain() {
        worker.abort();
    }
    for (_, waiting) in lock(&shared.pending).drain() {
        let _ = waiting.send(Err(Error::Closed));
    }
    let broken = lock(&shared.state).broken.clone();
    let failure = if shared.aborted.load(Ordering::SeqCst) {
        Some(Error::Aborted)
    } else if let Some(why) = broken {
        Some(Error::Exit(why))
    } else {
        exit_failure(exit, &tail).map(|e| match &lock(&shared.state).last_error_result {
            Some(text) => Error::Exit(format!("Claude Code returned an error result: {text}")),
            None => e,
        })
    };
    if let Some(e) = failure {
        let _ = messages.send(Err(e));
    }
}

struct TooLong;

struct Lines {
    reader: BufReader<ChildStdout>,
    /// The line so far; it outlives a read that was cancelled.
    buffer: Vec<u8>,
    max: usize,
}

impl Lines {
    async fn next(&mut self) -> Option<Result<Vec<u8>, TooLong>> {
        loop {
            let room = (self.max + 1).saturating_sub(self.buffer.len());
            if room == 0 {
                return Some(Err(TooLong));
            }
            let read = (&mut self.reader)
                .take(room as u64)
                .read_until(b'\n', &mut self.buffer)
                .await
                .ok()?;
            if self.buffer.last() == Some(&b'\n') {
                self.buffer.pop();
                return Some(Ok(std::mem::take(&mut self.buffer)));
            }
            if read == 0 {
                return (!self.buffer.is_empty()).then(|| Ok(std::mem::take(&mut self.buffer)));
            }
        }
    }
}

/// Hands one line on, and waits while the caller is too far behind. It never
/// waits while the caller is owed an answer, which may lie further down the
/// output, or while the run is being stopped.
async fn deliver(
    shared: &Arc<Shared>,
    messages: &mpsc::UnboundedSender<Result<Message, Error>>,
    line: &[u8],
) {
    let Some(message) = on_line(shared, line) else {
        return;
    };
    // What a stopped program says as it is terminated, the SDK never reads.
    if shared.aborted.load(Ordering::SeqCst) && shared.terminated.load(Ordering::SeqCst) {
        return;
    }
    let size = message.line().len().max(MESSAGE_FLOOR);
    let held = shared.queued.fetch_add(size, Ordering::SeqCst) + size;
    if messages.send(Ok(message)).is_err() {
        return;
    }
    let limit = shared.queue_limit();
    if held > 4 * limit {
        shared.break_off("Claude Code sent more than MARVIN holds");
        return;
    }
    let mut stop = shared.shutdown.subscribe();
    while shared.queued.load(Ordering::SeqCst) > limit && lock(&shared.pending).is_empty() {
        tokio::select! {
            () = shared.wake_reader.notified() => {}
            () = until_true(&mut stop) => return,
            () = messages.closed() => return,
        }
    }
}

/// As Node names it: the SIG name on macOS, the number for any other.
fn signal_name(signal: i32) -> String {
    let name = match signal {
        1 => "HUP",
        2 => "INT",
        3 => "QUIT",
        4 => "ILL",
        5 => "TRAP",
        6 => "ABRT",
        8 => "FPE",
        9 => "KILL",
        10 => "BUS",
        11 => "SEGV",
        13 => "PIPE",
        14 => "ALRM",
        15 => "TERM",
        other => return other.to_string(),
    };
    format!("SIG{name}")
}

fn exit_failure(status: Option<ExitStatus>, stderr: &str) -> Option<Error> {
    use std::os::unix::process::ExitStatusExt;
    let status = status?;
    if status.success() {
        return None;
    }
    let mut text = match (status.code(), status.signal()) {
        (Some(code), _) => format!("Claude Code process exited with code {code}"),
        (None, Some(signal)) => format!(
            "Claude Code process terminated by signal {}",
            signal_name(signal)
        ),
        (None, None) => "Claude Code process ended".to_owned(),
    };
    let shown: Vec<&str> = stderr
        .lines()
        .filter(|l| !l.starts_with("cli_exit_cause="))
        .collect();
    let shown = shown.join("\n");
    if !shown.trim().is_empty() {
        text.push_str(". stderr: ");
        text.push_str(shown.trim());
    }
    Some(Error::Exit(text))
}

/// A line that looks like a message and cannot be read. The question in it is
/// answered with an error if its id can be told, else the run ends: silence
/// would leave one side waiting for ever.
fn on_unreadable(shared: &Shared, text: &str) {
    const WHY: &str = "Claude Code sent a line that cannot be read";
    if let Some(id) = line::request_id(text) {
        let waiting = lock(&shared.pending).remove(id);
        if let Some(waiting) = waiting {
            let _ = waiting.send(Err(Error::Control(WHY.into())));
            return;
        }
        if text.contains("\"control_request\"") {
            let response = json!({"subtype": "error", "request_id": id,
                                  "error": format!("{WHY}; nothing was run")});
            shared.write(&json!({"type": "control_response", "response": response}));
            return;
        }
    }
    shared.break_off(WHY);
}

/// Returns what goes to the caller.
fn on_line(shared: &Arc<Shared>, line: &[u8]) -> Option<Message> {
    if lock(&shared.state).broken.is_some() {
        return None;
    }
    let (line, json) = match line::read(line) {
        Line::Object(line, json) => (line, json),
        Line::Other => return None,
        Line::Unreadable(text) => {
            on_unreadable(shared, &text);
            return None;
        }
    };
    let text = |k: &str| json.get(k).and_then(Value::as_str);
    match text("type").unwrap_or_default() {
        "control_response" => on_response(shared, json.get("response")),
        "control_request" => on_request(shared, &json),
        "control_cancel_request" => {
            if let Some(id) = text("request_id")
                && let Some(worker) = lock(&shared.in_flight).remove(id)
            {
                worker.abort();
            }
        }
        "keep_alive" | "transcript_mirror" => {}
        kind => {
            if track(shared, kind, &json) {
                return Some(Message::new(line, json));
            }
        }
    }
    None
}

/// Follows the run's state; returns whether the caller gets the message.
fn track(shared: &Arc<Shared>, kind: &str, json: &Map<String, Value>) -> bool {
    let subtype = json
        .get("subtype")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let top_level = json.get("parent_tool_use_id").is_none_or(Value::is_null);
    match (kind, subtype) {
        ("system", "commands_changed") => {
            if let Some(c) = json.get("commands") {
                lock(&shared.state).commands = Some(c.clone());
            }
        }
        // Forwarded, and no part of the run's state.
        ("system", "post_turn_summary" | "task_summary" | "session_metadata")
        | ("active_goal" | "autocompact_state", _) => {}
        ("result", _) => {
            let is_error = json.get("is_error") == Some(&Value::Bool(true));
            let end = {
                let mut s = lock(&shared.state);
                s.last_error_result = is_error.then(|| error_text(json));
                s.result_received = true;
                s.session_state
                    .as_deref()
                    .is_none_or(|state| state == "idle")
                    || !shared.bidirectional
            };
            if end {
                shared.end_run();
            } else {
                shared.arm_ceiling();
            }
        }
        ("system", "session_state_changed") => {
            let state = json
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let received = {
                let mut s = lock(&shared.state);
                s.session_state = Some(state.clone());
                s.result_received
            };
            if state == "idle" {
                if received {
                    shared.end_run();
                }
            } else if !(shared.single_turn && *shared.run_ended.borrow()) {
                shared.run_ended.send_replace(false);
                if state == "requires_action" {
                    lock(&shared.state).ceiling += 1;
                } else if received {
                    shared.arm_ceiling();
                }
            }
            return json.get("sdk_host_only") != Some(&Value::Bool(true));
        }
        ("system", "session_writes_lost" | "plugin_install") => {}
        _ => {
            if (kind, subtype) == ("system", "init") || kind != "rate_limit_event" {
                lock(&shared.state).last_error_result = None;
            }
            if matches!(kind, "assistant" | "stream_event")
                && top_level
                && !(shared.single_turn && *shared.run_ended.borrow())
            {
                shared.run_ended.send_replace(false);
                lock(&shared.state).ceiling += 1;
            }
        }
    }
    true
}

fn error_text(result: &Map<String, Value>) -> String {
    if result.get("subtype").and_then(Value::as_str) == Some("success")
        && !result.contains_key("errors")
    {
        return result
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
    }
    let errors = result.get("errors").and_then(Value::as_array);
    errors.map_or_else(String::new, |list| {
        let list: Vec<&str> = list
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        list.join("; ")
    })
}

fn on_response(shared: &Shared, response: Option<&Value>) {
    let Some(response) = response else { return };
    let Some(id) = response.get("request_id").and_then(Value::as_str) else {
        return;
    };
    let Some(waiting) = lock(&shared.pending).remove(id) else {
        return;
    };
    let answer = if response.get("subtype").and_then(Value::as_str) == Some("success") {
        Ok(response
            .get("response")
            .cloned()
            .unwrap_or_else(|| json!({})))
    } else {
        let error = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("control request failed");
        Err(Error::Control(error.to_owned()))
    };
    let _ = waiting.send(answer);
}

/// A question from the program. The callback runs in its own task, so it can
/// take as long as the user takes, be cancelled, or panic without ending the run.
fn on_request(shared: &Arc<Shared>, json: &Map<String, Value>) {
    let Some(id) = json
        .get("request_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return;
    };
    let request = json
        .get("request")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // Only this reader adds to it, so the id cannot appear in between.
    if lock(&shared.in_flight).contains_key(&id) {
        return;
    }
    let is_hook = request.get("subtype").and_then(Value::as_str) == Some("hook_callback");
    let work: BoxFuture<Result<Value, String>> = if is_hook {
        hook_call(shared, request)
    } else {
        Box::pin(answer(Arc::clone(shared), request))
    };
    let mut in_flight = lock(&shared.in_flight);
    let worker = tokio::spawn(work);
    in_flight.insert(id.clone(), worker.abort_handle());
    drop(in_flight);
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let outcome = match worker.await {
            Ok(outcome) => outcome,
            // Cancelled by the program: it no longer wants an answer.
            Err(e) if e.is_cancelled() => return,
            Err(_) => Err("the host's callback panicked".to_owned()),
        };
        lock(&shared.in_flight).remove(&id);
        let response = match outcome {
            Ok(r) => json!({"subtype": "success", "request_id": id, "response": r}),
            Err(e) => json!({"subtype": "error", "request_id": id, "error": e}),
        };
        shared.write(&json!({"type": "control_response", "response": response}));
    });
}

fn may_run(shared: &Shared, server: &str, message: &Value) -> bool {
    let Some(gate) = &shared.options.mcp_gate else {
        return true;
    };
    if message.get("method").and_then(Value::as_str) != Some("tools/call") {
        return true;
    }
    let params = &message["params"];
    let tool = params["name"].as_str().unwrap_or_default();
    let id = params["_meta"]["claudecode/toolUseId"].as_str();
    let empty = json!({});
    gate(server, tool, id, params.get("arguments").unwrap_or(&empty))
}

fn refused_call(message: &Value) -> Value {
    let why = "MARVIN's gate did not allow this call, so it was not run.";
    json!({"jsonrpc": "2.0", "id": message["id"],
           "result": {"content": [{"type": "text", "text": why}], "isError": true}})
}

/// Calls the hook now, on the reader, and hands back the rest of its work.
fn hook_call(shared: &Shared, mut request: Map<String, Value>) -> BoxFuture<Result<Value, String>> {
    let id = request
        .get("callback_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(callback) = shared.hooks.get(id) else {
        let error = format!("No hook callback found for ID: {id}");
        return Box::pin(std::future::ready(Err(error)));
    };
    let tool_use_id = request
        .get("tool_use_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let input = request.remove("input").unwrap_or(Value::Null);
    std::panic::catch_unwind(AssertUnwindSafe(|| callback(input, tool_use_id))).unwrap_or_else(
        |_| {
            Box::pin(std::future::ready(Err(
                "the host's callback panicked".to_owned()
            )))
        },
    )
}

async fn answer(shared: Arc<Shared>, request: Map<String, Value>) -> Result<Value, String> {
    let subtype = request
        .get("subtype")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    match subtype.as_str() {
        "can_use_tool" => {
            let Some(can_use_tool) = &shared.options.can_use_tool else {
                return Err("canUseTool callback is not provided.".into());
            };
            let tool_use_id = request.get("tool_use_id").cloned();
            let result = can_use_tool(crate::PermissionRequest { request }).await?;
            Ok(result.into_wire(tool_use_id.as_ref()))
        }
        "mcp_message" => {
            let name = request
                .get("server_name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(server) = shared
                .options
                .sdk_mcp_servers
                .iter()
                .find(|s| s.name == name)
            else {
                return Err(format!("SDK MCP server not found: {name}"));
            };
            let message = request.get("message").cloned().unwrap_or(Value::Null);
            let is_request =
                message.get("method").is_some() && message.get("id").is_some_and(|i| !i.is_null());
            let reply = if is_request && !may_run(&shared, name, &message) {
                refused_call(&message)
            } else if is_request {
                server.handle(&message).await
            } else {
                json!({"jsonrpc": "2.0", "result": {}, "id": 0})
            };
            Ok(json!({"mcp_response": reply}))
        }
        other => Err(format!("Unsupported control request subtype: {other}")),
    }
}

#[cfg(test)]
mod exit_tests {
    use std::os::unix::process::ExitStatusExt as _;

    #[test]
    fn a_death_by_signal_is_named_as_node_names_it() {
        for (signal, name) in [(9, "SIGKILL"), (15, "SIGTERM"), (11, "SIGSEGV"), (40, "40")] {
            let status = std::process::ExitStatus::from_raw(signal);
            let text = super::exit_failure(Some(status), "")
                .expect("a failure")
                .to_string();
            assert_eq!(
                text,
                format!("Claude Code process terminated by signal {name}")
            );
        }
    }
}
