//! `turn-registry.ts`: the turns that are running, each with its stream, and
//! the feed of one project's events.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::js;
use marvin_sessions::keep_awake::KeepAwake;
use regex::Regex;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::pending::{EXTERNAL, RUNTIME};
use crate::turn_input::TurnInput;

/// A turn that is over can still be asked for, for this long.
pub const ENDED_KEPT: Duration = Duration::from_secs(60);
/// A reader this many events behind is cut off; it attaches again.
pub const MAX_BEHIND: usize = 10_000;

pub const SUPERVISOR_CANCEL_MESSAGE: &str = "Cancelled by the MARVIN supervisor, not by the user.";
pub const REPLACED_MESSAGE: &str = "replaced by a newer turn on the same session";
pub const PREEMPTED_MESSAGE: &str = "yielded to a user message (ADR-0069)";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Human,
    Machine,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Machine => "machine",
        }
    }
}

pub struct NewTurn {
    pub turn: String,
    pub session: String,
    pub project: String,
    pub kind: Kind,
    pub by_supervisor: bool,
    /// Its message is from a program that is not the app (ADR-0151).
    pub external: bool,
}

/// One event of a turn's stream or of a project's feed.
#[derive(Debug, Clone)]
pub struct Event {
    pub name: &'static str,
    pub data: Arc<Value>,
}

pub type ProjectEvent = Event;

#[derive(Debug, Clone)]
pub struct Terminal {
    /// `turn.completed` or `turn.error`.
    pub name: &'static str,
    pub data: Value,
}

struct Sender {
    tx: mpsc::UnboundedSender<Event>,
    behind: Arc<AtomicUsize>,
}

impl Sender {
    /// False when the reader is gone or too far behind.
    fn push(&self, event: &Event) -> bool {
        if self.behind.fetch_add(1, Ordering::Relaxed) >= MAX_BEHIND {
            return false;
        }
        self.tx.send(event.clone()).is_ok()
    }
}

pub struct Subscription {
    rx: mpsc::UnboundedReceiver<Event>,
    behind: Arc<AtomicUsize>,
}

impl Subscription {
    fn pair() -> (Sender, Self) {
        let (tx, rx) = mpsc::unbounded_channel();
        let behind = Arc::new(AtomicUsize::new(0));
        let sender = Sender {
            tx,
            behind: behind.clone(),
        };
        (sender, Self { rx, behind })
    }

    /// Nothing once the publisher has let go and the queue is read out.
    pub async fn recv(&mut self) -> Option<Event> {
        let event = self.rx.recv().await?;
        self.behind.fetch_sub(1, Ordering::Relaxed);
        Some(event)
    }

    pub fn try_recv(&mut self) -> Option<Event> {
        let event = self.rx.try_recv().ok()?;
        self.behind.fetch_sub(1, Ordering::Relaxed);
        Some(event)
    }
}

pub type Feed = Subscription;

type Preempted = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct State {
    ended_at: Option<Instant>,
    mutated: bool,
    mutated_at: Option<i64>,
    files_edited: bool,
    cancelled_by_supervisor: bool,
    account_switch: bool,
    /// The messages another program put into the running turn.
    external_texts: Vec<String>,
    subscribers: Vec<Sender>,
    input: Option<Arc<TurnInput>>,
    on_preempted: Option<Preempted>,
}

pub struct LiveTurn {
    pub turn: String,
    pub session: String,
    pub project: String,
    pub started_at: i64,
    pub kind: Kind,
    pub by_supervisor: bool,
    pub external: bool,
    abort: watch::Sender<bool>,
    hurry: watch::Sender<bool>,
    state: Mutex<State>,
    order: Mutex<()>,
}

impl LiveTurn {
    pub fn ended(&self) -> bool {
        lock(&self.state).ended_at.is_some()
    }

    pub fn abort(&self) {
        self.abort.send_replace(true);
    }

    pub fn aborted(&self) -> bool {
        *self.abort.borrow()
    }

    /// Returns when the turn is aborted.
    pub async fn abort_signal(&self) {
        let mut seen = self.abort.subscribe();
        // The sender lives in `self`, so the wait cannot fail.
        let _ = seen.wait_for(|aborted| *aborted).await;
    }

    /// The turn is ended by an emergency stop (ADR-0151): its program does not
    /// get the usual time. The turn itself is cancelled as always.
    pub fn hurry(&self) {
        self.hurry.send_replace(true);
    }

    /// Returns when the turn's program must end at once.
    pub async fn hurry_signal(&self) {
        let mut seen = self.hurry.subscribe();
        let _ = seen.wait_for(|hurried| *hurried).await;
    }

    pub fn subscribe(&self) -> Subscription {
        self.subscribe_with(|| ()).0
    }

    /// Subscribes and reads at one point of the stream: no event falls between
    /// the two, and none sent by [`Turns::emit_and`] is seen half done.
    pub fn subscribe_with<T>(&self, read: impl FnOnce() -> T) -> (Subscription, T) {
        let (sender, subscription) = Subscription::pair();
        let mut state = lock(&self.state);
        state.subscribers.push(sender);
        let value = read();
        (subscription, value)
    }

    /// Held from a record's line in the transcript until it is sent, so that
    /// both have one order.
    pub fn order(&self) -> MutexGuard<'_, ()> {
        lock(&self.order)
    }

    /// Before a call that changes something is allowed. False: the turn is
    /// over or was told to stop, and the call is not to run.
    pub fn claim_write(&self) -> bool {
        let mut state = lock(&self.state);
        if state.ended_at.is_some() || self.aborted() {
            return false;
        }
        state.mutated = true;
        state.mutated_at = Some(js::now_ms());
        true
    }

    pub fn mutated(&self) -> bool {
        lock(&self.state).mutated
    }

    pub fn mutated_at(&self) -> Option<i64> {
        lock(&self.state).mutated_at
    }

    pub fn files_edited(&self) -> bool {
        lock(&self.state).files_edited
    }

    /// Whose message the turn runs, as `turn.user` has it; none is the user's.
    pub fn author(&self) -> Option<&'static str> {
        if self.by_supervisor {
            Some("supervisor")
        } else if self.kind == Kind::Machine {
            Some(RUNTIME)
        } else {
            self.external.then_some(EXTERNAL)
        }
    }

    /// The user said that this one turn may go on with an account or key the
    /// session was not started with. No other turn inherits it.
    pub fn allow_account_switch(&self) {
        lock(&self.state).account_switch = true;
    }

    pub fn account_switch_allowed(&self) -> bool {
        lock(&self.state).account_switch
    }

    pub fn cancelled_by_supervisor(&self) -> bool {
        lock(&self.state).cancelled_by_supervisor
    }

    pub fn is_preemptible(&self) -> bool {
        let state = lock(&self.state);
        state.ended_at.is_none() && self.kind == Kind::Machine && !state.mutated
    }

    /// Where messages for the running turn go. Nothing once it is over.
    pub fn set_input(&self, input: Option<Arc<TurnInput>>) {
        lock(&self.state).input = input;
    }

    /// True when the running turn took the message.
    pub fn inject(&self, text: &str) -> bool {
        self.inject_after(text, || Ok::<(), ()>(())) == Ok(true)
    }

    /// The same, with [`TurnInput::push_after`]. `write` may use the turn.
    pub fn inject_after<E>(
        &self,
        text: &str,
        write: impl FnOnce() -> Result<(), E>,
    ) -> Result<bool, E> {
        let input = lock(&self.state).input.clone();
        input.map_or(Ok(false), |input| input.push_after(text, write))
    }

    /// Keeps whose words these are, for when the turn ends without them.
    pub fn note_external(&self, text: &str) {
        lock(&self.state).external_texts.push(text.into());
    }

    /// Whether another program started it or spoke into it.
    pub fn heard_external(&self) -> bool {
        self.external || !lock(&self.state).external_texts.is_empty()
    }

    pub fn is_external(&self, text: &str) -> bool {
        lock(&self.state).external_texts.iter().any(|t| t == text)
    }

    pub fn set_on_preempted(&self, f: Preempted) {
        lock(&self.state).on_preempted = Some(f);
    }

    pub fn preempted(&self) {
        let f = lock(&self.state).on_preempted.take();
        if let Some(f) = f {
            f();
        }
    }

    fn send(&self, state: &mut State, event: &Event) {
        state.subscribers.retain(|s| s.push(event));
    }
}

/// Does this allowed call change the workspace? Anything uncertain does: the
/// cost of a wrong "no" is a turn cut in the middle of an edit (ADR-0069).
pub fn is_mutating_call(tool: &str, input: &Value) -> bool {
    static READ_ONLY: LazyLock<Option<Regex>> = LazyLock::new(|| {
        let pattern = r"^\s*(git\s+(status|log|diff|show|branch|rev-parse)|ls|cat|head|tail|grep|rg|find|wc|pwd|echo|which|stat|file|du|df)(?-u:\b)";
        Regex::new(pattern).ok()
    });
    if matches!(tool, "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
        return true;
    }
    if tool != "Bash" {
        return false;
    }
    match input.get("command").and_then(Value::as_str) {
        Some(command) if !command.is_empty() => {
            !READ_ONLY.as_ref().is_some_and(|r| r.is_match(command))
        }
        _ => true,
    }
}

#[derive(Default)]
struct Registry {
    live: HashMap<String, Arc<LiveTurn>>,
    /// Each with the project it reads, or all.
    feeds: Vec<(Option<String>, Sender)>,
}

impl Registry {
    fn announce(&mut self, event: &ProjectEvent) {
        let project = event.data.get("projectId").and_then(Value::as_str);
        self.feeds.retain(|(of, sender)| {
            if of.as_deref().is_some_and(|of| Some(of) != project) {
                return !sender.tx.is_closed();
            }
            sender.push(event)
        });
    }

    fn purge(&mut self) {
        let now = Instant::now();
        self.live.retain(|_, turn| {
            lock(&turn.state)
                .ended_at
                .is_none_or(|at| now.duration_since(at) < ENDED_KEPT)
        });
    }
}

#[derive(Default)]
pub struct Turns {
    registry: Mutex<Registry>,
    keep_awake: Option<Arc<KeepAwake>>,
}

fn terminal_data(turn: &LiveTurn, terminal: &Terminal) -> Value {
    let mut out = Map::new();
    out.insert("marvinSessionId".into(), turn.session.clone().into());
    out.insert("projectId".into(), turn.project.clone().into());
    out.insert("turnId".into(), turn.turn.clone().into());
    let outcome = if terminal.name == "turn.completed" {
        "completed"
    } else {
        "error"
    };
    out.insert("outcome".into(), outcome.into());
    out.insert("kind".into(), turn.kind.as_str().into());
    if turn.by_supervisor {
        out.insert("author".into(), "supervisor".into());
    }
    let data = &terminal.data;
    if let Some(error) = data.get("error").filter(|e| e.is_string()) {
        out.insert("error".into(), error.clone());
    }
    if data.get("cancelled") == Some(&Value::Bool(true)) {
        out.insert("cancelled".into(), true.into());
    }
    if data.get("cancelledBy").and_then(Value::as_str) == Some("supervisor") {
        out.insert("cancelledBy".into(), "supervisor".into());
    }
    if let Some(cost) = data.get("costUsd").filter(|c| c.is_number()) {
        out.insert("costUsd".into(), cost.clone());
    }
    Value::Object(out)
}

impl Turns {
    pub fn new(keep_awake: Option<Arc<KeepAwake>>) -> Self {
        Self {
            registry: Mutex::default(),
            keep_awake,
        }
    }

    fn ended_one(&self) {
        if let Some(keep_awake) = &self.keep_awake {
            keep_awake.turn_ended();
        }
    }

    /// Ends a turn still running for the session, then announces the new one.
    pub fn register(&self, new: NewTurn) -> Arc<LiveTurn> {
        let mut registry = lock(&self.registry);
        registry.purge();
        if let Some(old) = registry.live.get(&new.session) {
            let mut state = lock(&old.state);
            if state.ended_at.is_none() {
                state.ended_at = Some(Instant::now());
                self.ended_one();
                old.abort();
                let replaced = Event {
                    name: "turn.error",
                    data: Arc::new(json!({ "error": REPLACED_MESSAGE })),
                };
                old.send(&mut state, &replaced);
                state.subscribers.clear();
            }
        }
        let turn = Arc::new(LiveTurn {
            turn: new.turn,
            session: new.session,
            project: new.project,
            started_at: js::now_ms(),
            kind: new.kind,
            by_supervisor: new.by_supervisor,
            external: new.external,
            abort: watch::Sender::new(false),
            hurry: watch::Sender::new(false),
            state: Mutex::default(),
            order: Mutex::default(),
        });
        registry.live.insert(turn.session.clone(), turn.clone());
        if let Some(keep_awake) = &self.keep_awake {
            keep_awake.turn_started();
        }
        let mut data = json!({
            "marvinSessionId": turn.session,
            "projectId": turn.project,
            "turnId": turn.turn,
            "startedAt": turn.started_at,
            "kind": turn.kind.as_str(),
        });
        if turn.by_supervisor {
            data["author"] = "supervisor".into();
        }
        registry.announce(&Event {
            name: "turn.registered",
            data: Arc::new(data),
        });
        turn
    }

    /// Also an ended one, for [`ENDED_KEPT`].
    pub fn get(&self, session: &str) -> Option<Arc<LiveTurn>> {
        let mut registry = lock(&self.registry);
        registry.purge();
        registry.live.get(session).cloned()
    }

    pub fn by_turn_id(&self, turn: &str) -> Option<Arc<LiveTurn>> {
        let mut registry = lock(&self.registry);
        registry.purge();
        registry.live.values().find(|t| t.turn == turn).cloned()
    }

    /// Newest first, never ended.
    pub fn live_in(&self, project: &str) -> Vec<Arc<LiveTurn>> {
        let mut out: Vec<_> = lock(&self.registry)
            .live
            .values()
            .filter(|t| t.project == project && !t.ended())
            .cloned()
            .collect();
        out.sort_by_key(|t| std::cmp::Reverse(t.started_at));
        out
    }

    /// Every turn still running.
    pub fn running(&self) -> Vec<Arc<LiveTurn>> {
        let registry = lock(&self.registry);
        registry
            .live
            .values()
            .filter(|t| !t.ended())
            .cloned()
            .collect()
    }

    pub fn emit(&self, turn: &LiveTurn, name: &'static str, data: Arc<Value>) {
        turn.send(&mut lock(&turn.state), &Event { name, data });
    }

    /// [`Turns::emit`], then `after`, before anyone can subscribe.
    pub fn emit_and(
        &self,
        turn: &LiveTurn,
        name: &'static str,
        data: Arc<Value>,
        after: impl FnOnce(),
    ) {
        let mut state = lock(&turn.state);
        turn.send(&mut state, &Event { name, data });
        after();
    }

    /// False: the turn was already over.
    pub fn end(&self, turn: &LiveTurn, terminal: Terminal) -> bool {
        self.finish(turn, terminal, false)
    }

    fn finish(&self, turn: &LiveTurn, mut terminal: Terminal, only_preemptible: bool) -> bool {
        if terminal.name == "turn.error"
            && let Some(author) = turn.author()
        {
            terminal.data["author"] = author.into();
        }
        let mut registry = lock(&self.registry);
        let announced = terminal_data(turn, &terminal);
        {
            let mut state = lock(&turn.state);
            let preemptible = turn.kind == Kind::Machine && !state.mutated;
            if state.ended_at.is_some() || (only_preemptible && !preemptible) {
                return false;
            }
            state.ended_at = Some(Instant::now());
            self.ended_one();
            let event = Event {
                name: terminal.name,
                data: Arc::new(terminal.data),
            };
            turn.send(&mut state, &event);
        }
        registry.announce(&Event {
            name: "turn.ended",
            data: Arc::new(announced),
        });
        true
    }

    /// The Stop button, and the other callers that stop a turn.
    pub fn cancel(&self, session: &str, source: &str) -> bool {
        let Some(turn) = self.get(session).filter(|t| !t.ended()) else {
            return false;
        };
        crate::telemetry::log(json!({
            "kind": "turn.cancelled",
            "marvinSessionId": session,
            "turnId": turn.turn,
            "source": source,
        }));
        let by_supervisor = source == "supervisor";
        if by_supervisor {
            lock(&turn.state).cancelled_by_supervisor = true;
        }
        let data = if by_supervisor {
            json!({"error": SUPERVISOR_CANCEL_MESSAGE, "cancelled": true, "cancelledBy": "supervisor"})
        } else {
            json!({"error": "cancelled by user", "cancelled": true})
        };
        // Ended before it is told: its own task must not end it first.
        let ended = self.end(
            &turn,
            Terminal {
                name: "turn.error",
                data,
            },
        );
        turn.abort();
        ended
    }

    /// Ends a machine turn that has written nothing, for a person's message.
    /// Atomic with [`LiveTurn::claim_write`]: one of the two wins.
    pub fn preempt(&self, turn: &LiveTurn) -> bool {
        let data = json!({"error": PREEMPTED_MESSAGE, "code": "preempted"});
        let terminal = Terminal {
            name: "turn.error",
            data,
        };
        if !self.finish(turn, terminal, true) {
            return false;
        }
        turn.abort();
        true
    }

    fn with_running(&self, session: &str, f: impl FnOnce(&mut State)) {
        if let Some(turn) = self.get(session) {
            let mut state = lock(&turn.state);
            if state.ended_at.is_none() {
                f(&mut state);
            }
        }
    }

    pub fn mark_mutated(&self, session: &str) {
        self.with_running(session, |s| {
            s.mutated = true;
            s.mutated_at = Some(js::now_ms());
        });
    }

    pub fn mark_files_edited(&self, session: &str) {
        self.with_running(session, |s| s.files_edited = true);
    }

    pub fn announce(&self, event: ProjectEvent) {
        lock(&self.registry).announce(&event);
    }

    /// One project's events from now on, lossless and in order.
    pub fn feed(&self, project: &str) -> Feed {
        self.subscribe_feed(Some(project.to_string()))
    }

    /// Every project's events.
    pub fn feed_all(&self) -> Feed {
        self.subscribe_feed(None)
    }

    fn subscribe_feed(&self, project: Option<String>) -> Feed {
        let (sender, subscription) = Subscription::pair();
        lock(&self.registry).feeds.push((project, sender));
        subscription
    }
}
