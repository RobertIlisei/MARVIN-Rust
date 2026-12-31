//! What wakes the supervisor, and what starts the queue's opener and the merge
//! pass: the session feed. Nothing here polls, and a
//! wake never starts while the supervisor is off, paused or over its budget,
//! or for a tab whose delegation is off.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use marvin_base::{js, json};
use marvin_followups::Followups;
use marvin_followups::supervisor::state::DELEGATION_LEVELS;
use marvin_sessions::watch;
use marvin_turns::confirms::Rule;
use marvin_turns::host::BoxFuture;
use marvin_turns::pending::EXTERNAL;
use marvin_turns::registry::Event;
use serde_json::{Map, Value, json};
use tokio::task::AbortHandle;

use crate::command_runs::By;
use crate::dispatch::{Abort, Host, WakeResult};
use crate::facts::{self, FactContext};
use crate::inbox::{Draft, build_raw_act};
use crate::locks::{MERGE_LOCK, QUEUE_LOCK};
use crate::mandate::Category;
use crate::merge_pass::MergeState;
use crate::reasons::{Admit, SILENT_MS, Source};
use crate::util::{lock, str_of, triggers, warn};
use crate::verbs::live::Live;
use crate::verbs::{Context, Deps, Verbs, WakeCount, WakeFollow};
use crate::{Loop, Supervisor, status};

pub const MESSAGE_RETRY_BACKOFF_MS: [u64; 3] = [10_000, 60_000, 300_000];
/// How often the engine looks whether a command is due.
const COMMANDS_TICK: Duration = Duration::from_secs(20);
/// What a restart keeps waiting. A message is kept by itself; a question and a
/// confirm die with their turn.
const KEPT_TRIGGERS: [&str; 11] = [
    "attention",
    "scope-met",
    "turn-ended",
    "idle",
    "silent",
    "unqueued",
    "merge-failed",
    "job-ended",
    "command-ended",
    "question-lost",
    LIMIT_OVER,
];
/// A limit of ten minutes held something back, and is over.
const LIMIT_OVER: &str = "limit-over";
const MAX_HELD_BACK: usize = 20;
/// How often a tree git could not read is looked at again.
const LOOKS: u32 = 3;
const FOLLOW_TRIGGERS: [&str; 4] = ["turn-ended", "scope-met", "question", "confirm"];

/// Something that may wake the supervisor.
#[derive(Debug, Clone, Default)]
struct Ref {
    trigger: &'static str,
    session: String,
    turn: String,
    tool_use: String,
    plan_signature: String,
    attention_since: String,
    /// A reason of [`crate::reasons`]: what it is about, as it is now, and
    /// what the packet says of it.
    about: String,
    signature: String,
    detail: Value,
    /// The wake a restart cut off while it had this.
    cut: String,
}

impl Ref {
    fn new(trigger: &'static str, session: &str, turn: &str, tool_use: &str) -> Self {
        Self {
            trigger,
            session: session.into(),
            turn: turn.into(),
            tool_use: tool_use.into(),
            ..Self::default()
        }
    }

    fn message(id: &str) -> Self {
        Self::new("message", "", "", id)
    }

    fn key(&self) -> String {
        match self.trigger {
            "turn-ended" => format!("ended:{}", self.session),
            "idle" => format!("idle:{}", self.session),
            "scope-met" => format!("scope:{}", self.session),
            "attention" => format!("attention:{}", self.session),
            "message" => format!("message:{}", self.tool_use),
            "silent" => format!("silent:{}", self.session),
            "unqueued" => format!("unqueued:{}", self.session),
            "job-ended" => format!("job:{}", self.session),
            "merge-failed" => format!("merge:{}", self.about),
            "command-ended" => format!("command:{}", self.about),
            "question-lost" => format!("lost:{}", self.tool_use),
            LIMIT_OVER => LIMIT_OVER.into(),
            _ => self.tool_use.clone(),
        }
    }

    /// A reason with what is known about it.
    fn reason(trigger: &'static str, session: &str, signature: &str, detail: Value) -> Self {
        Self {
            signature: signature.into(),
            detail,
            ..Self::new(trigger, session, "", "")
        }
    }

    /// As `wakes.json` keeps it.
    fn stored(&self, wake: &str) -> Value {
        json!({"trigger": self.trigger, "session": self.session, "turn": self.turn,
            "toolUse": self.tool_use, "planSignature": self.plan_signature,
            "attentionSince": self.attention_since, "about": self.about,
            "signature": self.signature, "detail": self.detail,
            "wake": if self.cut.is_empty() { wake } else { &self.cut }})
    }

    fn read(kept: &Value) -> Option<Self> {
        let text = |key: &str| str_of(kept, key).to_string();
        Some(Self {
            trigger: KEPT_TRIGGERS
                .into_iter()
                .find(|t| *t == str_of(kept, "trigger"))?,
            session: text("session"),
            turn: text("turn"),
            tool_use: text("toolUse"),
            plan_signature: text("planSignature"),
            attention_since: text("attentionSince"),
            about: text("about"),
            signature: text("signature"),
            detail: kept["detail"].clone(),
            cut: text("wake"),
        })
    }
}

struct Retry {
    messages: Vec<String>,
    attempts: usize,
    next_at: Option<i64>,
    timer: Option<AbortHandle>,
}

#[derive(Default)]
struct Inner {
    loop_on: bool,
    opener_on: bool,
    merge_on: bool,
    commands_on: bool,
    /// What a restart left was told; new ones may start.
    commands_ready: bool,
    commands: Option<AbortHandle>,
    /// Why nothing new started when the engine looked last.
    machine: Option<String>,
    listener: Option<AbortHandle>,
    /// In the order first seen, as a JavaScript `Map` keeps them.
    queues: HashMap<String, Vec<(String, Ref)>>,
    queued_at: HashMap<String, i64>,
    timers: HashMap<String, AbortHandle>,
    running: HashMap<String, Abort>,
    current: HashMap<String, Value>,
    running_wake: HashMap<String, (Arc<Verbs>, Vec<String>)>,
    idle: HashMap<(String, String), AbortHandle>,
    silent: HashMap<(String, String), AbortHandle>,
    /// What a source's limit holds back, by its key.
    later: HashMap<(String, String), (Ref, AbortHandle)>,
    /// The wake that runs and what it took.
    carried: HashMap<String, (String, Vec<Ref>)>,
    retry: HashMap<String, Retry>,
    opening: HashSet<String>,
    open_again: HashSet<String>,
    /// When the opener looks again by itself.
    looks: HashMap<String, AbortHandle>,
    merging: HashMap<String, Abort>,
    merge_again: HashSet<String>,
}

/// What a tab is like now.
struct TabFacts {
    live: bool,
    pending: usize,
    plan_signature: Option<String>,
    plan_open: u64,
    scope_met: bool,
    stopped: bool,
    waiting_on_own: bool,
    scope_met_at: Option<String>,
    attention: Option<(String, String)>,
}

/// What runs in a wake's place in a test of the loop.
pub type WakeStandIn =
    Box<dyn Fn(Vec<Value>, Arc<Verbs>, Abort) -> BoxFuture<'static, WakeResult> + Send + Sync>;

pub struct Runtime {
    me: Weak<Runtime>,
    stand_in: OnceLock<WakeStandIn>,
    supervisor: OnceLock<Weak<Supervisor>>,
    host: Arc<dyn Host>,
    inner: Mutex<Inner>,
    merges: Arc<MergeState>,
    /// One look at a tree at a time.
    looks: tokio::sync::Mutex<()>,
}

fn rank(level: &str) -> usize {
    DELEGATION_LEVELS
        .iter()
        .position(|l| *l == level)
        .unwrap_or(0)
}

fn ended_at(meta: &marvin_sessions::meta::Meta) -> Option<i64> {
    js::date_parse(meta.get("lastTurn")?["endedAt"].as_str()?)
}

/// What is left of `wait` when it began at `since`.
fn left_of(wait: u64, since: Option<i64>, s: &Supervisor) -> u64 {
    let gone = since.map_or(0, |at| (s.now_ms() - at).max(0));
    wait.saturating_sub(gone.unsigned_abs())
}

fn follows_for(s: &Supervisor, project: &str, refs: &[Ref]) -> Vec<WakeFollow> {
    let tabs: HashSet<&str> = refs
        .iter()
        .filter(|r| FOLLOW_TRIGGERS.contains(&r.trigger))
        .map(|r| r.session.as_str())
        .collect();
    if tabs.is_empty() {
        return Vec::new();
    }
    s.list_follows(project, Some("open"), None)
        .iter()
        .filter(|f| tabs.contains(str_of(f, "sessionId")))
        .map(|f| WakeFollow {
            id: str_of(f, "id").into(),
            session: str_of(f, "sessionId").into(),
            until: str_of(f, "until").into(),
        })
        .collect()
}

/// The tabs a message names, by id or by a title of four units or more.
pub fn tabs_named_in(text: &str, tabs: &[(String, Option<String>)]) -> Vec<String> {
    let lower = text.to_lowercase();
    tabs.iter()
        .filter(|(id, title)| {
            lower.contains(&id.to_lowercase())
                || title
                    .as_deref()
                    .is_some_and(|t| js::len(t) >= 4 && lower.contains(&t.to_lowercase()))
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// What follows the last `assistant: ` of a tail.
pub fn last_assistant_text(tail: &str) -> &str {
    const MARK: &str = "assistant: ";
    tail.rfind(MARK).map_or("", |at| &tail[at + MARK.len()..])
}

pub(crate) fn starter(run: &Value) -> &'static str {
    let all = [By::User, By::Supervisor, By::Time, By::Event];
    let by = all.into_iter().find(|b| run["by"] == b.as_str());
    by.map_or("somebody", By::words)
}

/// How a run ended, in the engine's words.
pub(crate) fn told_run(run: &Value) -> String {
    let after = run["seconds"].as_u64().unwrap_or(0);
    let how = match (str_of(run, "state"), run["exitCode"].as_i64()) {
        ("ended", Some(code)) => format!("exit {code}"),
        ("ended", None) => str_of(run, "detail").to_string(),
        ("time-limit", _) => "ended at its time limit".into(),
        ("cut-off", _) => return "cut off when MARVIN ended; its result is not known".into(),
        _ => "ended by the user or a stop".into(),
    };
    format!("{how} after {after} s")
}

impl Runtime {
    /// The supervisor of one engine, with what wakes it. Nothing listens until
    /// a route asks for it.
    pub fn assemble(
        followups: Arc<Followups>,
        host: Arc<dyn Host>,
    ) -> (Arc<Supervisor>, Arc<Self>) {
        let runtime = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            stand_in: OnceLock::new(),
            supervisor: OnceLock::new(),
            host: host.clone(),
            inner: Mutex::default(),
            merges: Arc::default(),
            looks: tokio::sync::Mutex::default(),
        });
        let supervisor = Supervisor::new(
            followups,
            runtime.clone(),
            Box::new(move || {
                let mut info = Value::Null;
                host.with_ctx(&mut |ctx| info = status::model_info(ctx));
                info
            }),
        );
        let _ = runtime.supervisor.set(Arc::downgrade(&supervisor));
        (supervisor, runtime)
    }

    /// Every later wake calls this in place of the model's turn. For tests;
    /// once.
    pub fn stand_in_for_wakes(&self, run: WakeStandIn) {
        let _ = self.stand_in.set(run);
    }

    fn get(&self) -> Option<Arc<Supervisor>> {
        self.supervisor.get()?.upgrade()
    }

    /// The engine stops: nothing wakes, and what runs is stopped.
    pub fn stop(&self) {
        let mut inner = lock(&self.inner);
        inner.loop_on = false;
        inner.opener_on = false;
        inner.merge_on = false;
        inner.commands_on = false;
        inner.commands_ready = false;
        let tasks = [inner.listener.take(), inner.commands.take()];
        for task in tasks.into_iter().flatten() {
            task.abort();
        }
        let idle = std::mem::take(&mut inner.idle);
        let silent = std::mem::take(&mut inner.silent);
        let later = std::mem::take(&mut inner.later);
        let retries = std::mem::take(&mut inner.retry);
        let timers: Vec<AbortHandle> = inner
            .timers
            .drain()
            .map(|(_, t)| t)
            .chain(idle.into_values())
            .chain(silent.into_values())
            .chain(later.into_values().map(|(_, timer)| timer))
            .chain(retries.into_values().filter_map(|r| r.timer))
            .collect();
        for timer in timers {
            timer.abort();
        }
        for wake in inner.running.values().chain(inner.merging.values()) {
            wake.abort();
        }
        drop(inner);
        if let Some(s) = self.get() {
            s.end_project_runs(None);
        }
    }

    /// What a restart left of the named commands, once per engine.
    fn start_commands(&self) {
        let (Some(me), Some(s)) = (self.me.upgrade(), self.get()) else {
            return;
        };
        if std::mem::replace(&mut lock(&self.inner).commands_on, true) {
            return;
        }
        let runtime = self.me.clone();
        let task = tokio::spawn(async move {
            for project in s.projects_with_runs() {
                s.take_up_runs(&project).await;
            }
            lock(&me.inner).commands_ready = true;
            for project in s.projects_with_starts() {
                me.start_due_commands(&project, true);
            }
            let me = Arc::downgrade(&me);
            loop {
                tokio::time::sleep(COMMANDS_TICK).await;
                let Some(me) = me.upgrade().filter(|me| lock(&me.inner).commands_on) else {
                    return;
                };
                for project in s.projects_with_starts() {
                    me.start_due_commands(&project, false);
                }
                let at = s.clone();
                let look = tokio::task::spawn_blocking(move || {
                    at.look_at_programs();
                    for project in at.enabled_projects() {
                        at.remind(&project);
                    }
                    at.followups.machine.hold()
                });
                if let Ok(held) = look.await {
                    me.machine_is(held);
                }
                for project in s.enabled_projects() {
                    s.daily_report(&project).await;
                }
            }
        });
        if let Some(me) = runtime.upgrade() {
            lock(&me.inner).commands = Some(task.abort_handle());
        }
    }

    /// What waited for the Mac goes on by itself once there is room again.
    pub fn machine_is(&self, held: Option<String>) {
        let Some(s) = self.get() else { return };
        if lock(&self.inner).machine == held {
            return;
        }
        let free = held.is_none();
        lock(&self.inner).machine.clone_from(&held);
        for project in s.enabled_projects() {
            s.announce(
                "supervisor.machine",
                json!({"projectId": project, "held": held}),
            );
            if free {
                self.kick_opener(&project);
                self.kick_merge(&project);
            }
        }
    }

    /// Looks for what is due, away from the loop: it reads files.
    fn start_due_commands(&self, project: &str, tabs: bool) {
        let ready = {
            let inner = lock(&self.inner);
            inner.commands_on && inner.commands_ready
        };
        let (true, Some(s)) = (ready, self.get()) else {
            return;
        };
        let project = project.to_string();
        tokio::task::spawn_blocking(move || s.start_due_commands(&project, tabs));
    }

    /// Listens to the engine's session feed, once.
    fn listen(&self) -> bool {
        let Some(engine) = self.get().and_then(|s| s.engine()) else {
            return false;
        };
        let mut inner = lock(&self.inner);
        if inner.listener.is_some() {
            return true;
        }
        let mut feed = engine.turns.feed_all();
        let (me, engine) = (self.me.clone(), Arc::downgrade(&engine));
        inner.listener = Some(
            tokio::spawn(async move {
                loop {
                    while let Some(event) = feed.recv().await {
                        let Some(me) = me.upgrade() else { return };
                        me.on_event(&event);
                    }
                    let Some(engine) = engine.upgrade() else {
                        return;
                    };
                    feed = engine.turns.feed_all();
                }
            })
            .abort_handle(),
        );
        true
    }

    fn on_event(&self, event: &Event) {
        let Some(s) = self.get() else { return };
        let data = &event.data;
        let project = str_of(data, "projectId").to_string();
        let (loop_on, opener_on, merge_on) = {
            let inner = lock(&self.inner);
            (inner.loop_on, inner.opener_on, inner.merge_on)
        };
        if loop_on {
            self.loop_event(&s, event);
        }
        if project.is_empty() {
            return;
        }
        let change = str_of(data, "change");
        let moved = matches!(
            event.name,
            "session.closed" | "turn.ended" | "supervisor.state"
        );
        if moved {
            s.followups.wakeups.place_freed(&project);
        }
        if opener_on
            && (moved
                || (event.name == "supervisor.queue"
                    && [
                        "approved",
                        "released",
                        "cap",
                        "cap-restored",
                        "cap-lowered",
                        "guard",
                        "pull-policy",
                        "pull-ready",
                    ]
                    .contains(&change)))
        {
            self.kick_opener(&project);
        }
        let seen = match event.name {
            "session.closed" => true,
            "supervisor.merge" => change == "branch",
            "supervisor.commands" => change == "ended",
            _ => false,
        };
        if seen {
            self.start_due_commands(&project, event.name == "session.closed");
        }
        if merge_on {
            if event.name == "supervisor.merge" {
                if change == "revoked" {
                    self.stop_merge(&project);
                }
                if ["approved", "released", "revoked", "priority"].contains(&change) {
                    self.kick_merge(&project);
                }
            } else if moved {
                self.kick_merge(&project);
            }
        }
    }

    fn delegation(s: &Supervisor, project: &str, session: &str) -> String {
        s.followups.supervisor.delegation(project, session)
    }

    fn eligible(s: &Supervisor, project: &str, session: &str) -> bool {
        s.state(project)["mode"] != "off"
            && !s.is_supervisor_session(session)
            && rank(&Self::delegation(s, project, session)) >= rank("observe")
    }

    fn actionable(s: &Supervisor, project: &str, session: &str) -> bool {
        Self::eligible(s, project, session)
            && rank(&Self::delegation(s, project, session)) >= rank("answer-questions")
    }

    fn enqueue(&self, project: &str, what: Ref) {
        let Some(s) = self.get() else { return };
        let now = s.now_ms();
        let mut inner = lock(&self.inner);
        let empty = inner.queues.get(project).is_none_or(Vec::is_empty);
        if empty {
            inner.queued_at.insert(project.into(), now);
        }
        let queue = inner.queues.entry(project.into()).or_default();
        let key = what.key();
        match queue.iter_mut().find(|(k, _)| *k == key) {
            Some(held) => held.1 = what,
            None => queue.push((key, what)),
        }
        drop(inner);
        self.keep(project);
    }

    /// What a restart left for the wake after this one. A wake the user's
    /// message starts takes nothing else, so it is told that this waits.
    fn left_by_a_restart(&self, project: &str) -> Vec<Value> {
        let inner = lock(&self.inner);
        let queued = inner.queues.get(project).into_iter().flatten();
        queued
            .filter(|(_, r)| !r.cut.is_empty() || r.trigger == "question-lost")
            .map(|(_, r)| json!({"tab": r.session, "trigger": r.trigger, "detail": r.detail}))
            .collect()
    }

    fn dequeue(&self, project: &str, key: &str) {
        if let Some(queue) = lock(&self.inner).queues.get_mut(project) {
            queue.retain(|(k, _)| k != key);
        }
        self.keep(project);
    }

    /// Writes down what waits, is held back or is in the wake that runs, so
    /// that a restart loses none of it. Never called with `inner` held.
    fn keep(&self, project: &str) {
        let Some(s) = self.get() else { return };
        s.keep_waiting(project, || {
            let inner = lock(&self.inner);
            // An engine that stops leaves what it had for the next one.
            if !inner.loop_on {
                return None;
            }
            let queued = inner.queues.get(project).into_iter().flatten();
            let held = inner.later.iter().filter(|((p, _), _)| p == project);
            let (wake, carried) = inner
                .carried
                .get(project)
                .map_or(("", &[][..]), |(w, all)| (w.as_str(), all.as_slice()));
            let all = carried
                .iter()
                .map(|r| (r, wake))
                .chain(queued.map(|(_, r)| (r, "")))
                .chain(held.map(|(_, (r, _))| (r, "")));
            Some(
                all.filter(|(r, _)| KEPT_TRIGGERS.contains(&r.trigger))
                    .map(|(r, wake)| r.stored(wake))
                    .collect(),
            )
        });
    }

    /// A reason of [`crate::reasons`], within the limits of its source.
    fn raise(&self, project: &str, what: Ref) {
        let (Some(s), Some(source)) = (self.get(), Source::of(what.trigger)) else {
            return;
        };
        if s.state(project)["mode"] == "off" {
            return;
        }
        let key = what.key();
        let at = (project.to_string(), key.clone());
        let waiting = {
            let mut inner = lock(&self.inner);
            if let Some((_, timer)) = inner.later.remove(&at) {
                timer.abort();
            }
            let queue = inner.queues.get(project);
            queue.is_some_and(|q| q.iter().any(|(k, _)| *k == key))
        };
        if waiting {
            // It is on its way: what it says now goes in its place.
            if s.first_seen(project, &key, &what.signature) {
                self.enqueue(project, what);
            }
            return;
        }
        match s.admit(project, source, &key, &what.signature) {
            Admit::Seen => self.keep(project),
            Admit::Now => {
                self.enqueue(project, what);
                self.schedule(project);
            }
            Admit::Later(free) => {
                let wait = u64::try_from(free - s.now_ms()).unwrap_or(0);
                let (me, back, again) = (self.me.clone(), at.clone(), what.clone());
                let timer = tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    let Some(me) = me.upgrade() else { return };
                    // Not through `raise`'s own abort: this task is the timer.
                    lock(&me.inner).later.remove(&back);
                    me.raise(&back.0, again);
                });
                let timer = timer.abort_handle();
                lock(&self.inner).later.insert(at, (what, timer));
                self.keep(project);
            }
        }
    }

    /// The reason is over before it reached a wake.
    fn withdraw(&self, project: &str, key: &str) {
        let held = {
            let mut inner = lock(&self.inner);
            let later = inner.later.remove(&(project.into(), key.into()));
            if let Some((_, timer)) = &later {
                timer.abort();
            }
            let queue = inner.queues.get_mut(project);
            let queued = queue.is_some_and(|q| {
                let before = q.len();
                q.retain(|(k, _)| k != key);
                q.len() != before
            });
            queued || later.is_some()
        };
        if held {
            if let Some(s) = self.get() {
                s.unsee(project, key);
            }
            self.keep(project);
        }
    }

    /// The merges that failed and did not wake the supervisor yet.
    fn raise_failed_merges(&self, s: &Supervisor, project: &str) {
        for record in s.failed_merges(project) {
            let branch = str_of(&record, "branch");
            let session = s.tab_of_branch(project, branch).unwrap_or_default();
            let mut what = Ref::reason(
                "merge-failed",
                &session,
                &format!("{}@{}", str_of(&record, "code"), str_of(&record, "at")),
                json!({"branch": branch, "code": record["code"], "reason": record["reason"],
                    "report": record["report"], "told": record["reported"] == "sent"}),
            );
            what.about = branch.into();
            self.raise(project, what);
        }
    }

    /// A named command that is over, with what it said last.
    fn raise_ended_command(&self, s: &Supervisor, project: &str, run: &str) {
        let runs = s.command_runs(project);
        let Some(r) = runs.iter().find(|r| r["run"] == run) else {
            return;
        };
        let detail = json!({"name": r["name"], "by": starter(r), "how": told_run(r),
            "tail": r["tail"], "run": run});
        let mut what = Ref::reason("command-ended", "", run, detail);
        what.about = str_of(r, "commandId").into();
        self.raise(project, what);
    }

    fn loop_event(&self, s: &Arc<Supervisor>, event: &Event) {
        let d = &event.data;
        let project = str_of(d, "projectId");
        let session = str_of(d, "marvinSessionId");
        let turn = str_of(d, "turnId");
        let started_by_person = d["kind"] == "human" || d["author"] == "supervisor";
        match event.name {
            "supervisor.merge" if d["change"] == "branch" => self.raise_failed_merges(s, project),
            "supervisor.commands" if d["change"] == "ended" => {
                // One that ended well is told only to whom waits for it.
                if d["ok"] != true || d["by"] == "supervisor" {
                    self.raise_ended_command(s, project, str_of(d, "run"));
                }
            }
            "confirm.pending" => {
                let tool_use = str_of(d, "toolUseId");
                if s.use_grant(project, session, turn, tool_use) {
                    return;
                }
                if !Self::eligible(s, project, session) {
                    return;
                }
                let rule = s
                    .engine()
                    .and_then(|e| e.confirms.raised(turn, tool_use))
                    .and_then(|(_, rule)| rule);
                let Some(rule) = rule else { return };
                if rule != Rule::AskUserQuestion {
                    s.note_heuristic_miss(project, session, turn, rule);
                }
                match Self::its_card(s, project, session, turn, tool_use, rule) {
                    Some(card) => {
                        self.enqueue(project, card);
                        self.schedule(project);
                    }
                    None => s.note_left_card(project, session, turn, tool_use),
                }
            }
            "confirm.resolved" => {
                let tool_use = str_of(d, "toolUseId");
                self.dequeue(project, tool_use);
                s.drop_questions(project, |q| q["toolUse"] == tool_use);
                let by = d["answeredBy"].as_str().filter(|b| !b.is_empty());
                s.resolve_inbox_for_confirm(project, tool_use, by.is_some());
                if s.state(project)["mode"] != "off" {
                    let values: Vec<String> = d["answerValues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect();
                    s.pair_on_resolved(
                        project,
                        session,
                        tool_use,
                        d["decision"] == "allow",
                        by,
                        &values,
                    );
                }
            }
            "turn.registered" => {
                self.clear_idle(project, session);
                self.dequeue(project, &format!("idle:{session}"));
                self.clear_silent(project, session);
                self.withdraw(project, &format!("silent:{session}"));
                self.withdraw(project, &format!("unqueued:{session}"));
                s.drop_questions(project, |q| q["session"] == session && q["turn"] != turn);
                // Any turn that starts clears the item (ADR-0130).
                self.dequeue(project, &format!("attention:{session}"));
                if started_by_person {
                    self.dequeue(project, &format!("scope:{session}"));
                    s.supersede_inbox(
                        project,
                        |i| {
                            i["sessionId"] == session
                                && i["act"]["type"] == "close"
                                && i["act"]["worktree"] == "keep"
                        },
                        "expired",
                    );
                }
            }
            "turn.ended" => {
                s.drop_questions(project, |q| q["session"] == session);
                if !Self::eligible(s, project, session) || d["cancelled"] == true {
                    return;
                }
                self.arm_idle(project, session, turn);
                self.arm_silent(project, session, None, LOOKS);
                if !started_by_person {
                    self.look_for_job(project, session, turn);
                }
                if !Self::actionable(s, project, session) {
                    return;
                }
                let Some(facts) = Self::tab_facts(s, project, session) else {
                    return;
                };
                if facts.stopped || facts.live {
                    return;
                }
                if let Some((_, since)) = facts.attention {
                    if !s.first_seen(project, &format!("attention:{session}"), &since) {
                        return;
                    }
                    let mut what = Ref::new("attention", session, turn, "");
                    what.attention_since = since;
                    self.enqueue(project, what);
                    self.schedule(project);
                    return;
                }
                if !started_by_person {
                    return;
                }
                if facts.scope_met {
                    let Some(at) = facts.scope_met_at else { return };
                    if !s.first_seen(project, &format!("scope:{session}"), &at) {
                        return;
                    }
                    self.enqueue(project, Ref::new("scope-met", session, turn, ""));
                } else {
                    self.enqueue(project, Ref::new("turn-ended", session, turn, ""));
                }
                self.schedule(project);
            }
            _ => {}
        }
    }

    fn clear_idle(&self, project: &str, session: &str) {
        let key = (project.to_string(), session.to_string());
        if let Some(timer) = lock(&self.inner).idle.remove(&key) {
            timer.abort();
        }
    }

    fn clear_silent(&self, project: &str, session: &str) {
        let key = (project.to_string(), session.to_string());
        if let Some(timer) = lock(&self.inner).silent.remove(&key) {
            timer.abort();
        }
    }

    /// Looks at the tab's tree when it has been silent for long; `since` is
    /// when it fell silent, now without it.
    fn arm_silent(&self, project: &str, session: &str, since: Option<i64>, looks: u32) {
        self.clear_silent(project, session);
        let Some(s) = self.get() else { return };
        let caps = &s.state(project)["caps"];
        let wait = left_of(caps["silentMs"].as_u64().unwrap_or(SILENT_MS), since, &s);
        let key = (project.to_string(), session.to_string());
        let (me, at) = (self.me.clone(), key.clone());
        let mut inner = lock(&self.inner);
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let Some(me) = me.upgrade() else { return };
            lock(&me.inner).silent.remove(&at);
            // On its own: what ends the timer must not end a look half made.
            tokio::spawn(async move { me.on_silent(&at.0, &at.1, looks).await });
        });
        inner.silent.insert(key, timer.abort_handle());
    }

    async fn on_silent(&self, project: &str, session: &str, looks: u32) {
        let Some(s) = self.get() else { return };
        let quiet = |s: &Supervisor| {
            Self::eligible(s, project, session)
                && s.stopped(project).is_none()
                && Self::tab_facts(s, project, session).is_some_and(|f| {
                    !f.live && !f.stopped && !f.waiting_on_own && f.attention.is_none()
                })
        };
        let Some(meta) = s.meta(project, session).filter(|_| quiet(&s)) else {
            return;
        };
        // The end of a turn asks this too; a restart may have lost that timer.
        if json::truthy(meta.get("scopeMetAt")) {
            self.look_at_branch(project, session, LOOKS);
        }
        let (cwd, present) = marvin_sessions::meta::resolve_session_cwd(&meta);
        if !present {
            return;
        }
        let found = {
            let _one = self.looks.lock().await;
            s.uncommitted(&cwd).await
        };
        match found {
            Ok(Some((state, files, count))) if quiet(&s) => {
                let since = ended_at(&meta).map(js::iso);
                self.raise(
                    project,
                    Ref::reason(
                        "silent",
                        session,
                        &state,
                        json!({"files": files, "count": count, "since": since,
                            "shared": meta.get("tree").is_none_or(|t| t["mode"] != "worktree")}),
                    ),
                );
            }
            Ok(_) => {}
            Err(why) => self.look_failed(&s, project, session, &why, looks, |left| {
                self.arm_silent(project, session, None, left);
            }),
        }
    }

    /// Git did not say what a tree is like: again later, and after the last
    /// try the ledger says that nobody looked.
    fn look_failed(
        &self,
        s: &Supervisor,
        project: &str,
        session: &str,
        why: &str,
        looks: u32,
        again: impl FnOnce(u32),
    ) {
        if looks > 1 {
            again(looks - 1);
            return;
        }
        s.followups.ledger.append(
            project,
            &json!({"kind": "wake", "verb": "look", "tab": session, "wakeId": null,
                "decision": "drop", "reasonCode": "git-failed",
                "reason": format!("the tab's tree could not be read {LOOKS} times: {}", js::slice_to(why, 300))}),
        );
    }

    /// A finished tab whose branch nothing will merge.
    fn look_at_branch(&self, project: &str, session: &str, looks: u32) {
        let Some(me) = self.me.upgrade() else { return };
        let (project, session) = (project.to_string(), session.to_string());
        tokio::spawn(async move {
            let Some(s) = me.get() else { return };
            let (Some(meta), Some(work_dir)) = (s.meta(&project, &session), s.work_dir(&project))
            else {
                return;
            };
            let tree = meta.get("tree").cloned().unwrap_or_default();
            let branch = str_of(&tree, "branch");
            if tree["mode"] != "worktree" || branch.is_empty() || !s.unqueued(&project, branch) {
                return;
            }
            let found = {
                let _one = me.looks.lock().await;
                s.own_commits(&work_dir, branch).await
            };
            match found {
                Ok(Some((head, commits))) => {
                    let detail = json!({"branch": branch, "commits": commits});
                    let mut what = Ref::reason("unqueued", &session, &head, detail);
                    what.about = branch.into();
                    me.raise(&project, what);
                }
                Ok(None) => {}
                Err(why) => me.look_failed(&s, &project, &session, &why, looks, |left| {
                    let (me, project, session) = (me.clone(), project.clone(), session.clone());
                    let wait = s.state(&project)["caps"]["idleMs"].as_u64();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(wait.unwrap_or(600_000))).await;
                        me.look_at_branch(&project, &session, left);
                    });
                }),
            }
        });
    }

    /// The turn that ended may have been one a finished job started.
    fn look_for_job(&self, project: &str, session: &str, turn: &str) {
        let (Some(me), Some(s)) = (self.me.upgrade(), self.get()) else {
            return;
        };
        let (project, session, turn) = (project.to_string(), session.to_string(), turn.to_string());
        tokio::task::spawn_blocking(move || {
            if let Some(report) = s.job_told(&project, &session) {
                let detail = json!({"report": js::slice_to(&report, 1_000)});
                me.raise(&project, Ref::reason("job-ended", &session, &turn, detail));
            }
        });
    }

    /// Looks at every watched tab as it stands: at the start, and when the
    /// user's act lets more be watched. What is as it was wakes nothing.
    fn look_around(&self, project: &str) {
        let Some(s) = self.get() else { return };
        let state = s.state(project);
        if state["mode"] == "off" {
            return;
        }
        for (session, _) in state["delegation"].as_object().into_iter().flatten() {
            let Some(meta) = s.meta(project, session) else {
                continue;
            };
            let live = s
                .engine()
                .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()));
            let Some(since) = ended_at(&meta).filter(|_| !live) else {
                continue;
            };
            if json::truthy(meta.get("closedAt")) || !Self::eligible(&s, project, session) {
                continue;
            }
            self.arm_silent(project, session, Some(since), LOOKS);
        }
        self.raise_failed_merges(&s, project);
    }

    /// What the last engine had not finished: the wake that was cut off, what
    /// waited, and the questions whose turns ended with it.
    fn take_up(&self, s: &Supervisor, project: &str, waiting: &[Value], questions: &[Value]) {
        s.prune_reasons(project);
        let ledger = s.followups.ledger.read(project, Some(200), None);
        for mut what in waiting.iter().filter_map(Ref::read) {
            // What that wake already did for this tab is not asked for again.
            let done = !what.cut.is_empty()
                && ledger.iter().any(|l| {
                    l["wakeId"] == what.cut.as_str()
                        && l["tab"] == what.session.as_str()
                        && ["act", "propose", "escalate"].contains(&str_of(l, "decision"))
                });
            if done {
                continue;
            }
            if what.trigger == LIMIT_OVER && what.cut.is_empty() {
                self.hold_until_free(project, what);
                continue;
            }
            // Its turn is over: the restart ended it, whatever it was.
            what.turn = String::new();
            // What a limit held back is still held back.
            if Source::of(what.trigger).is_some() && !s.seen(project, &what.key(), &what.signature)
            {
                self.raise(project, what);
            } else {
                self.enqueue(project, what);
            }
        }
        for q in questions {
            let (session, turn, tool_use) = (
                str_of(q, "session"),
                str_of(q, "turn"),
                str_of(q, "toolUse"),
            );
            let open = s
                .engine()
                .is_some_and(|e| e.confirms.raised(turn, tool_use).is_some());
            if open || !Self::eligible(s, project, session) {
                continue;
            }
            let mut what = Ref::new("question-lost", session, "", tool_use);
            what.detail = json!({"question": q["question"]});
            self.enqueue(project, what);
            s.drop_questions(project, |x| x["toolUse"] == tool_use);
        }
    }

    fn arm_idle(&self, project: &str, session: &str, turn: &str) {
        self.clear_idle(project, session);
        let Some(s) = self.get() else { return };
        let wait = s.state(project)["caps"]["idleMs"]
            .as_u64()
            .unwrap_or(600_000);
        let key = (project.to_string(), session.to_string());
        let (me, at, turn) = (self.me.clone(), key.clone(), turn.to_string());
        let mut inner = lock(&self.inner);
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let Some(me) = me.upgrade() else { return };
            lock(&me.inner).idle.remove(&at);
            me.on_idle(&at.0, &at.1, &turn);
        });
        inner.idle.insert(key, timer.abort_handle());
    }

    fn on_idle(&self, project: &str, session: &str, turn: &str) {
        let Some(s) = self.get() else { return };
        if !Self::eligible(&s, project, session) || s.stopped(project).is_some() {
            return;
        }
        let Some(f) = Self::tab_facts(&s, project, session) else {
            return;
        };
        if f.live || f.pending > 0 || f.stopped || f.waiting_on_own || f.attention.is_some() {
            return;
        }
        if f.scope_met {
            if let Some(at) = f.scope_met_at {
                let (of, tab) = (project.to_string(), session.to_string());
                tokio::spawn(async move { s.propose_close_keep(&of, &tab, &at).await });
                self.look_at_branch(project, session, LOOKS);
            }
            return;
        }
        if !Self::actionable(&s, project, session) {
            return;
        }
        let Some(signature) = f.plan_signature.filter(|_| f.plan_open > 0) else {
            return;
        };
        // Once per plan signature.
        if !s.first_seen(project, &format!("idle:{session}"), &signature) {
            return;
        }
        let mut what = Ref::new("idle", session, turn, "");
        what.plan_signature = signature;
        self.enqueue(project, what);
        self.schedule(project);
    }

    fn tab_facts(s: &Supervisor, project: &str, session: &str) -> Option<TabFacts> {
        let m = s.meta(project, session)?;
        if json::truthy(m.get("closedAt")) {
            return None;
        }
        let engine = s.engine()?;
        let live = engine.turns.get(session).filter(|t| !t.ended());
        let plan = watch::plan_progress(&s.data, project, session);
        let refusal = s.tab_send_refusal(project, session);
        let text = |v: Option<&Value>, key: &str| {
            v.and_then(|v| v[key].as_str())
                .unwrap_or_default()
                .to_string()
        };
        Some(TabFacts {
            pending: live
                .as_ref()
                .map_or(0, |t| engine.confirms.open(&t.turn).len()),
            live: live.is_some(),
            plan_signature: plan.as_ref().map(|p| {
                format!(
                    "{}/{}@{}",
                    crate::util::show(&p["done"]),
                    crate::util::show(&p["total"]),
                    p["lastTodoAt"].as_str().unwrap_or("-")
                )
            }),
            plan_open: plan.as_ref().and_then(|p| p["open"].as_u64()).unwrap_or(0),
            scope_met: json::truthy(m.get("scopeMetAt")),
            stopped: m.get("lastTurn").is_some_and(|t| t["outcome"] == "stopped"),
            waiting_on_own: refusal.is_some_and(|r| r.code == "waiting-on-own"),
            scope_met_at: m
                .get("scopeMetAt")
                .and_then(Value::as_str)
                .map(str::to_string),
            attention: m
                .get("attention")
                .filter(|a| a.is_object())
                .map(|a| (text(Some(a), "kind"), text(Some(a), "since"))),
        })
    }

    fn clear_timer(&self, project: &str) {
        if let Some(timer) = lock(&self.inner).timers.remove(project) {
            timer.abort();
        }
    }

    fn spawn_flush(&self, project: &str) {
        let Some(me) = self.me.upgrade() else { return };
        let project = project.to_string();
        tokio::spawn(async move { me.flush(&project).await });
    }

    fn schedule(&self, project: &str) {
        let Some(s) = self.get() else { return };
        {
            let inner = lock(&self.inner);
            if !inner.loop_on || inner.queues.get(project).is_none_or(Vec::is_empty) {
                return;
            }
        }
        self.clear_timer(project);
        let urgent = lock(&self.inner)
            .queues
            .get(project)
            .is_some_and(|q| q.iter().any(|(_, r)| r.trigger == "message"));
        if urgent {
            self.spawn_flush(project);
            return;
        }
        let wait = s.state(project)["caps"]["debounceMs"]
            .as_u64()
            .unwrap_or(5_000);
        let (me, at) = (self.me.clone(), project.to_string());
        let mut inner = lock(&self.inner);
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let Some(me) = me.upgrade() else { return };
            lock(&me.inner).timers.remove(&at);
            me.spawn_flush(&at);
        });
        inner.timers.insert(project.into(), timer.abort_handle());
    }

    /// One wake of one project. Taking the queue and marking the project as
    /// running happen under one lock, so two wakes never run at once.
    async fn flush(&self, project: &str) {
        let Some(s) = self.get() else { return };
        let state = s.state(project);
        if state["mode"] == "off" || state["paused"] == true || s.stopped(project).is_some() {
            return;
        }
        let abort = Abort::default();
        let halt = s.halt(project);
        let wake = uuid::Uuid::new_v4().to_string();
        let (candidates, messages) = {
            let mut inner = lock(&self.inner);
            // The running wake schedules again when it ends.
            if !inner.loop_on
                || inner.running.contains_key(project)
                || inner.queues.get(project).is_none_or(Vec::is_empty)
            {
                return;
            }
            if s.over_budget(&state) {
                drop(inner);
                s.pause_for_fault(
                    project,
                    &format!(
                        "over the daily budget (${:.2} of ${})",
                        state["spend"]["usd"].as_f64().unwrap_or(0.0),
                        crate::util::show(&state["caps"]["dailyBudgetUsd"])
                    ),
                    "budget",
                );
                return;
            }
            inner.running.insert(project.into(), abort.clone());
            let queue = inner.queues.entry(project.into()).or_default();
            let urgent = queue.iter().any(|(_, r)| r.trigger == "message");
            let (taken, left): (Vec<_>, Vec<_>) = std::mem::take(queue)
                .into_iter()
                .partition(|(_, r)| !urgent || r.trigger == "message");
            *queue = left;
            if queue.is_empty() {
                inner.queued_at.remove(project);
            }
            let messages: Vec<String> = taken
                .iter()
                .filter(|(_, r)| r.trigger == "message")
                .map(|(_, r)| r.tool_use.clone())
                .collect();
            let candidates: Vec<Ref> = taken.into_iter().map(|(_, r)| r).collect();
            let carried = (wake.clone(), candidates.clone());
            inner.carried.insert(project.into(), carried);
            (candidates, messages)
        };
        self.keep(project);
        let carried = candidates.clone();
        let (ran, outcome, error) = self
            .wake(&s, project, &wake, candidates, &messages, &abort)
            .await;
        let woke = {
            let mut inner = lock(&self.inner);
            inner.running.remove(project);
            let current = inner.current.remove(project);
            inner.running_wake.remove(project);
            // An engine that stops leaves the wake's work for the next one.
            if inner.loop_on {
                inner.carried.remove(project);
            }
            current.unwrap_or_default()["triggers"].take()
        };
        self.keep(project);
        s.followups.ledger.set_wake_origin(&wake, None);
        if ran {
            let mut last = json!({"wakeId": wake, "at": s.now_iso(), "outcome": outcome,
                "triggers": woke});
            if let Some(error) = error {
                last["error"] = error;
            }
            if let Err(why) = s.update_runtime(project, &json!({"lastWake": last})) {
                warn(&format!("[marvin.supervisor] bookkeeping failed: {why}"));
            }
        }
        if halt.aborted() {
            for r in carried.into_iter().filter(|r| r.trigger != "message") {
                self.enqueue(project, r);
            }
            // The release takes up the user's messages; it may have come
            // while this wake was still ending.
            if s.stopped(project).is_none() {
                self.requeue_unanswered(project);
                self.schedule(project);
            }
            return;
        }
        if !abort.aborted() {
            if !messages.is_empty() {
                self.retry_unanswered(&s, project, &messages);
            }
            self.schedule(project);
        }
    }

    /// What is still worth a wake, then the turn. The answer: did it run, how
    /// it ended and the error to show.
    async fn wake(
        &self,
        s: &Arc<Supervisor>,
        project: &str,
        wake: &str,
        candidates: Vec<Ref>,
        messages: &[String],
        abort: &Abort,
    ) -> (bool, &'static str, Option<Value>) {
        let mut refs = Vec::new();
        let mut news = None;
        for r in candidates {
            if r.trigger == "message" {
                refs.push(r);
                continue;
            }
            if r.trigger == LIMIT_OVER {
                refs.push(r);
                continue;
            }
            // A merge and a command are the project's; there may be no open tab.
            if r.trigger == "merge-failed" || r.trigger == "command-ended" {
                news = Some(r.trigger);
                refs.push(r);
                continue;
            }
            if !Self::eligible(s, project, &r.session) {
                continue;
            }
            if r.trigger == "question" || r.trigger == "confirm" {
                let pending = s
                    .engine()
                    .is_some_and(|e| e.confirms.raised(&r.turn, &r.tool_use).is_some());
                if pending {
                    refs.push(r);
                }
                continue;
            }
            let Some(f) = Self::tab_facts(s, project, &r.session) else {
                continue;
            };
            // A job's end is news about a tab that works on, too.
            if f.stopped || (f.live && r.trigger != "job-ended") {
                // Not looked at: when the turn has ended it may come again.
                if Source::of(r.trigger).is_some() {
                    s.unsee(project, &r.key());
                }
                continue;
            }
            let keep = match r.trigger {
                "attention" => f.attention.is_some_and(|(kind, since)| {
                    let now = since == r.attention_since;
                    if now && kind == "chain-cap" {
                        news = Some("chain-cap");
                    }
                    now
                }),
                "scope-met" | "unqueued" => f.scope_met,
                "silent" | "job-ended" | "question-lost" => true,
                _ => !f.scope_met,
            };
            if keep {
                refs.push(r);
            }
        }
        if refs.is_empty() || abort.aborted() {
            return (false, "ok", None);
        }
        let Some(work_dir) = s.work_dir(project) else {
            return (false, "ok", None);
        };
        lock(&self.inner).current.insert(
            project.into(),
            json!({"wakeId": wake, "startedAt": s.now_iso(), "itemCount": refs.len(),
                "triggers": triggers(refs.iter().map(|r| r.trigger))}),
        );
        let conversation = (!messages.is_empty()).then(|| messages.to_vec());
        if conversation.is_some() {
            s.followups.ledger.set_wake_origin(wake, Some(messages));
        }
        let follows = if conversation.is_some() {
            Vec::new()
        } else {
            follows_for(s, project, &refs)
        };
        let live = Arc::new(Live {
            supervisor: s.clone(),
            project: project.into(),
            work_dir: work_dir.clone(),
            wake_id: Some(wake.into()),
            conversation: conversation.clone(),
            follows: follows.clone(),
            news,
        });
        let items = self.build_items(s, &live, &refs).await;
        if abort.aborted() {
            return (true, "aborted", None);
        }
        // Stopped or paused while the packet was built: no turn starts, and
        // what was taken waits for the user's resume or release.
        let state = s.state(project);
        if state["mode"] == "off" || state["paused"] == true || s.stopped(project).is_some() {
            for r in refs {
                self.enqueue(project, r);
            }
            return (false, "ok", None);
        }
        let verbs = Arc::new(Verbs {
            supervisor: s.clone(),
            cx: Context {
                project: project.into(),
                work_dir,
                wake_id: Some(wake.into()),
                wake: Mutex::new(WakeCount::default()),
                conversation,
                follows,
                news,
                deps: live as Arc<dyn Deps>,
            },
        });
        lock(&self.inner)
            .running_wake
            .insert(project.into(), (verbs.clone(), messages.to_vec()));
        let result = match self.stand_in.get() {
            Some(run) => run(items, verbs.clone(), abort.clone()).await,
            None => {
                s.run_wake(self.host.as_ref(), &items, verbs.clone(), abort)
                    .await
            }
        };
        if !abort.aborted() {
            for r in refs
                .iter()
                .filter(|r| r.trigger == "question" || r.trigger == "confirm")
            {
                verbs.leave_to_user(&r.session, &r.tool_use).await;
            }
            let stopped: Vec<&str> = refs
                .iter()
                .filter(|r| r.trigger == "attention")
                .map(|r| r.session.as_str())
                .collect();
            verbs.bring_to_user(&stopped);
        }
        let acts = lock(&verbs.cx.wake).acts;
        let breaker = state["caps"]["maxActionsPerWake"].as_u64().unwrap_or(5);
        if abort.aborted() {
            (true, "aborted", None)
        } else if acts >= breaker {
            (true, "breaker", None)
        } else if !result.ok {
            let why = result.error.unwrap_or_else(|| "the wake failed".into());
            (
                true,
                "failed",
                Some(json!({"message": js::slice_to(&why, 500), "detail": ""})),
            )
        } else {
            (true, "ok", None)
        }
    }

    async fn build_items(&self, s: &Arc<Supervisor>, live: &Live, refs: &[Ref]) -> Vec<Value> {
        let project = live.project.as_str();
        let state = s.state(project);
        let delegated: Vec<String> = state["delegation"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut sessions: Vec<String> = Vec::new();
        for r in refs.iter().filter(|r| !r.session.is_empty()) {
            if !sessions.contains(&r.session) {
                sessions.push(r.session.clone());
            }
        }
        let engine = s.engine();
        let rows_of = async |ids: Vec<String>| match &engine {
            Some(engine) => s
                .followups
                .watch_rows(engine, project, &live.work_dir, ids, false, None)
                .await
                .unwrap_or_else(|why| {
                    warn(&format!("[supervisor] the tabs could not be read: {why}"));
                    Vec::new()
                }),
            None => Vec::new(),
        };
        let rows = rows_of(sessions).await;
        let follows = follows_for(s, project, refs);
        let watched: Vec<String> = delegated
            .iter()
            .filter(|id| !s.is_supervisor_session(id))
            .cloned()
            .collect();
        let delegated_rows = if refs.iter().any(|r| r.trigger == "message") {
            rows_of(watched.clone()).await
        } else {
            Vec::new()
        };
        let open: Vec<Value> = s
            .list_follows(project, Some("open"), None)
            .iter()
            .map(|f| json!({"id": f["id"], "sessionId": f["sessionId"], "until": f["until"]}))
            .collect();
        let tail_of_ledger = |tab: &str| s.followups.ledger.read(project, Some(10), Some(tab));
        refs.iter()
            .map(|r| {
                if r.trigger == "message" {
                    let message = s.get_user_message(project, &r.tool_use);
                    let titled: Vec<(String, Option<String>)> = watched
                        .iter()
                        .map(|id| {
                            let title = s
                                .meta(project, id)
                                .and_then(|m| m.get("title")?.as_str().map(str::to_string));
                            (id.clone(), title)
                        })
                        .collect();
                    let named = message.as_ref().map_or_else(Vec::new, |m| {
                        tabs_named_in(str_of(m, "text"), &titled)
                    });
                    let now = s.now_ms();
                    let mut item = json!({
                        "trigger": "message", "marvinSessionId": "", "title": null,
                        "delegation": "", "turnId": "", "toolUseId": r.tool_use, "question": null,
                        "message": message.map_or_else(
                            || json!({"id": r.tool_use, "text": "(the message could not be read)"}),
                            |m| json!({"id": m["id"], "text": m["text"], "author": m["author"]}),
                        ),
                        "status": facts::status_lines(&delegated_rows),
                        "waitingForUser": facts::waiting_for_user_lines(&s.open_inbox(project), now),
                        "openFollows": open, "brief": null, "plan": null, "transcriptTail": "",
                        "ledgerTail": named.iter().take(3).flat_map(|id| tail_of_ledger(id)).collect::<Vec<_>>(),
                    });
                    // An earlier wake may have acted on it and ended before
                    // its reply.
                    let done: Vec<Value> = s
                        .followups
                        .ledger
                        .read(project, Some(200), None)
                        .into_iter()
                        .filter(|l| ["act", "propose", "escalate"].contains(&str_of(l, "decision")))
                        .filter(|l| {
                            let ids = l["origin"]["messageIds"].as_array();
                            ids.is_some_and(|ids| ids.iter().any(|id| *id == r.tool_use.as_str()))
                        })
                        .collect();
                    if !done.is_empty() {
                        item["done"] = done.into();
                    }
                    let left = self.left_by_a_restart(project);
                    if !left.is_empty() {
                        item["left"] = left.into();
                    }
                    return item;
                }
                let row = rows.iter().find(|x| x["marvinSessionId"] == r.session.as_str());
                let brief = live.brief(&r.session);
                let tail = live.transcript_tail(&r.session);
                let asked = r.trigger == "question" || r.trigger == "confirm";
                let pending = engine.as_ref().filter(|_| asked).and_then(|e| {
                    let (tool, _) = e.confirms.raised(&r.turn, &r.tool_use)?;
                    Some((tool, e.confirms.original_input(&r.turn, &r.tool_use)?))
                });
                let question = match (&pending, r.trigger) {
                    (Some((_, input)), "question") => input.clone(),
                    _ => Value::Null,
                };
                let follow = follows.iter().find(|f| f.session == r.session);
                let mut item = Map::new();
                let mut put = |key: &str, value: Value| {
                    item.insert(key.into(), value);
                };
                if let (Some((tool, input)), "confirm") = (&pending, r.trigger) {
                    put("confirm", json!({"toolName": tool, "input": input}));
                }
                put("trigger", r.trigger.into());
                put("marvinSessionId", r.session.as_str().into());
                put("title", row.map_or(Value::Null, |x| x["title"].clone()));
                put("delegation", state["delegation"][&r.session].as_str().unwrap_or("off").into());
                put("turnId", r.turn.as_str().into());
                put("toolUseId", r.tool_use.as_str().into());
                put("question", question);
                if !r.detail.is_null() {
                    put("detail", r.detail.clone());
                }
                if !r.cut.is_empty() {
                    put("cutOff", true.into());
                }
                if let Some(attention) = row
                    .map(|x| &x["attention"])
                    .filter(|a| r.trigger == "attention" && a.is_object())
                {
                    put("attention", attention.clone());
                }
                put("follow", follow.map_or(Value::Null, |f| json!({"id": f.id, "until": f.until})));
                put("brief", brief.as_ref().map_or(Value::Null, |b| b.text.as_str().into()));
                if brief.as_ref().is_some_and(|b| b.external) {
                    put("briefAuthor", EXTERNAL.into());
                }
                put(
                    "plan",
                    row.map(|x| &x["plan"])
                        .filter(|p| p.is_object())
                        .map_or(Value::Null, |p| {
                            json!({"total": p["total"], "seeded": p["seeded"],
                                "seededBy": p["seededBy"]})
                        }),
                );
                put("transcriptTail", tail.as_str().into());
                if let Some(row) = row {
                    let exists = |path: &str| std::path::Path::new(path).exists();
                    let context = FactContext {
                        brief: brief.as_ref().map(|b| b.text.as_str()),
                        last_text: last_assistant_text(&tail),
                        now: s.now_ms(),
                        file_exists: &exists,
                    };
                    put("facts", facts::fact_lines(row, &context).into());
                }
                put("ledgerTail", tail_of_ledger(&r.session).into());
                Value::Object(item)
            })
            .collect()
    }

    fn clear_retry(&self, project: &str) {
        if let Some(retry) = lock(&self.inner).retry.remove(project)
            && let Some(timer) = retry.timer
        {
            timer.abort();
        }
    }

    fn retry_unanswered(&self, s: &Supervisor, project: &str, messages: &[String]) {
        let unanswered: HashSet<String> = s
            .unanswered_user_messages(project)
            .iter()
            .map(|m| str_of(m, "id").to_string())
            .collect();
        let left: Vec<String> = messages
            .iter()
            .filter(|id| unanswered.contains(*id))
            .cloned()
            .collect();
        if left.is_empty() {
            self.clear_retry(project);
            return;
        }
        let attempts = {
            let mut inner = lock(&self.inner);
            let previous = inner.retry.get_mut(project);
            let before = previous.as_ref().map_or(0, |p| {
                if p.messages.iter().any(|id| left.contains(id)) {
                    p.attempts
                } else {
                    0
                }
            });
            if let Some(timer) = previous.and_then(|p| p.timer.take()) {
                timer.abort();
            }
            before + 1
        };
        let Some(&delay) = MESSAGE_RETRY_BACKOFF_MS.get(attempts - 1) else {
            lock(&self.inner).retry.insert(
                project.into(),
                Retry {
                    messages: left.clone(),
                    attempts,
                    next_at: None,
                    timer: None,
                },
            );
            s.followups.ledger.append(
                project,
                &json!({"kind": "wake", "verb": "unanswered", "tab": null, "wakeId": null,
                    "reason": format!("gave up after {attempts} attempts — the user's Restart retries"),
                    "reasonCode": "message-retry-cap",
                    "argSummary": format!("messages {}", left.join(", "))}),
            );
            return;
        };
        let next_at = s.now_ms() + i64::try_from(delay).unwrap_or(0);
        let (me, at, again) = (self.me.clone(), project.to_string(), left.clone());
        let mut inner = lock(&self.inner);
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let Some(me) = me.upgrade() else { return };
            if let Some(retry) = lock(&me.inner).retry.get_mut(&at) {
                retry.timer = None;
            }
            if me.get().is_none_or(|s| s.state(&at)["mode"] == "off") {
                return;
            }
            for id in &again {
                me.enqueue(&at, Ref::message(id));
            }
            me.schedule(&at);
        });
        inner.retry.insert(
            project.into(),
            Retry {
                messages: left,
                attempts,
                next_at: Some(next_at),
                timer: Some(timer.abort_handle()),
            },
        );
    }

    /// Waits until the limit is over; what else it holds back joins it.
    fn hold_until_free(&self, project: &str, what: Ref) {
        let Some(s) = self.get() else { return };
        let until = what.detail["until"].as_i64().unwrap_or(0);
        let wait = u64::try_from(until - s.now_ms()).unwrap_or(0) + 1_000;
        let key = (project.to_string(), what.key());
        let (me, at) = (self.me.clone(), key.clone());
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let Some(me) = me.upgrade() else { return };
            let held = lock(&me.inner).later.remove(&at);
            if let Some((what, _)) = held {
                me.limit_is_over(&at.0, what);
            }
        });
        let held = (what, timer.abort_handle());
        if let Some((_, old)) = lock(&self.inner).later.insert(key, held) {
            old.abort();
        }
        self.keep(project);
    }

    /// One wake for all of it: the cards that still wait, and the other acts.
    fn limit_is_over(&self, project: &str, what: Ref) {
        let cards = what.detail["cards"].as_array().cloned().unwrap_or_default();
        for card in self.waiting_cards(project) {
            if cards.iter().any(|c| *c == card.tool_use.as_str()) {
                self.enqueue(project, card);
            }
        }
        if what.detail["acts"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            self.enqueue(project, what);
        }
        self.keep(project);
        self.schedule(project);
    }

    fn requeue_unanswered(&self, project: &str) {
        self.clear_retry(project);
        let Some(s) = self.get() else { return };
        if s.state(project)["mode"] == "off" {
            return;
        }
        let carried: HashSet<String> = lock(&self.inner)
            .running_wake
            .get(project)
            .map(|(_, ids)| ids.iter().cloned().collect())
            .unwrap_or_default();
        for message in s.unanswered_user_messages(project) {
            let id = str_of(&message, "id");
            if !carried.contains(id) {
                self.enqueue(project, Ref::message(id));
            }
        }
    }

    /// A card of an eligible tab, when the supervisor may decide it.
    fn its_card(
        s: &Supervisor,
        project: &str,
        session: &str,
        turn: &str,
        tool_use: &str,
        rule: Rule,
    ) -> Option<Ref> {
        let category = s.card_category(turn, tool_use)?;
        if category == Category::Questions {
            let input = s
                .engine()
                .and_then(|e| e.confirms.original_input(turn, tool_use));
            s.keep_question(
                project,
                json!({"session": session, "turn": turn, "toolUse": tool_use, "question": input}),
            );
            return Some(Ref::new("question", session, turn, tool_use));
        }
        let mandated = || s.standing(project, category, None).is_ok();
        let may = rank(&Self::delegation(s, project, session)) >= rank("answer-confirms");
        (may && (rule == Rule::Gated || mandated()))
            .then(|| Ref::new("confirm", session, turn, tool_use))
    }

    /// The questions and cards of its tabs that wait now.
    fn waiting_cards(&self, project: &str) -> Vec<Ref> {
        let Some(s) = self.get() else {
            return Vec::new();
        };
        let Some(engine) = s.engine() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for turn in engine.turns.live_in(project) {
            if turn.ended() || !Self::eligible(&s, project, &turn.session) {
                continue;
            }
            for card in engine.confirms.open(&turn.turn) {
                let raised = engine.confirms.raised(&turn.turn, &card.tool_use);
                let rule = raised.and_then(|(_, rule)| rule);
                out.extend(rule.and_then(|rule| {
                    Self::its_card(&s, project, &turn.session, &turn.turn, &card.tool_use, rule)
                }));
            }
        }
        out
    }

    /// What waited before the supervisor was started, or before it was given
    /// the tab. What it already decided about, or handed to the user, and what
    /// the wake that runs has, is not asked again.
    fn take_waiting_cards(&self, project: &str) {
        let Some(s) = self.get() else { return };
        let mut cards = self.waiting_cards(project);
        if cards.is_empty() {
            return;
        }
        let lines = s.followups.ledger.read(project, Some(500), None);
        let known = |c: &Ref| s.dealt_with(project, &c.session, &c.turn, &c.tool_use, &lines);
        let carried: HashSet<String> = lock(&self.inner)
            .carried
            .get(project)
            .into_iter()
            .flat_map(|(_, refs)| refs)
            .map(|r| r.tool_use.clone())
            .collect();
        // The wake that runs is done with what it has proposed for.
        let proposed = |c: &Ref| {
            let of = |l: &&Value| l["toolUseId"] == c.tool_use.as_str();
            lines.iter().filter(of).any(|l| l["decision"] == "propose")
        };
        cards.retain(|c| !known(c) && (!carried.contains(&c.tool_use) || proposed(c)));
        for card in cards {
            if proposed(&card) {
                s.may_do_proposed(project, &card.session, &lines);
            }
            self.enqueue(project, card);
        }
    }

    /// The questions tabs ended their turns with, when a mandate that the user
    /// has just given hands them over. In shadow they were only proposed for.
    fn take_waiting_stops(&self, project: &str) {
        let Some(s) = self.get() else { return };
        let state = s.state(project);
        for (session, _) in state["delegation"].as_object().into_iter().flatten() {
            let Some(facts) = Self::tab_facts(&s, project, session) else {
                continue;
            };
            let Some((_, since)) = facts.attention.filter(|_| !facts.live && !facts.stopped) else {
                continue;
            };
            let left = s
                .open_inbox(project)
                .iter()
                .any(|i| i["sessionId"] == session.as_str());
            if left || !Self::eligible(&s, project, session) || !s.settles_closing(project, session)
            {
                continue;
            }
            s.first_seen(project, &format!("attention:{session}"), &since);
            let lines = s.followups.ledger.read(project, Some(500), Some(session));
            s.may_do_proposed(project, session, &lines);
            let mut what = Ref::new("attention", session, &s.last_turn_id(project, session), "");
            what.attention_since = since;
            self.enqueue(project, what);
        }
    }

    /// The messages, the questions and the cards that still wait.
    fn requeue_all(&self, project: &str) {
        self.requeue_unanswered(project);
        for card in self.waiting_cards(project) {
            self.enqueue(project, card);
        }
    }

    fn wake_now(&self, project: &str) {
        self.requeue_all(project);
        self.clear_timer(project);
        self.spawn_flush(project);
    }

    fn kill(&self, project: &str) {
        self.clear_timer(project);
        self.clear_retry(project);
        let mut inner = lock(&self.inner);
        if let Some(wake) = inner.running.get(project) {
            wake.abort();
        }
        if let Some(queue) = inner.queues.get_mut(project) {
            queue.clear();
        }
        inner.later.retain(|(of, _), (_, timer)| {
            if of == project {
                timer.abort();
            }
            of != project
        });
        drop(inner);
        self.keep(project);
    }

    /// The emergency stop: as a kill, but what waited waits for the release.
    /// The merge pass and the programs end by the stop's own signal.
    fn stop_all(&self, project: &str) {
        self.clear_timer(project);
        self.clear_retry(project);
        if let Some(wake) = lock(&self.inner).running.get(project) {
            wake.abort();
        }
    }

    fn start_loop(&self) {
        let Some(s) = self.get() else { return };
        if !self.listen() || lock(&self.inner).loop_on {
            return;
        }
        // Read before the loop hears the first event, which writes them anew.
        let left: Vec<_> = s
            .enabled_projects()
            .into_iter()
            .map(|p| {
                let (waiting, questions) = (s.kept_waiting(&p), s.kept_questions(&p));
                (p, waiting, questions)
            })
            .collect();
        {
            let mut inner = lock(&self.inner);
            if inner.loop_on {
                return;
            }
            inner.loop_on = true;
        }
        for (project, waiting, questions) in left {
            if s.state(&project)["paused"] != true {
                // The start may have found the cap not reached.
                s.supersede_inbox(&project, |i| i["kind"] == "guardrail", "expired");
            }
            self.take_up(&s, &project, &waiting, &questions);
            self.take_waiting_cards(&project);
            self.requeue_unanswered(&project);
            self.schedule(&project);
            self.look_around(&project);
        }
    }

    fn start_opener(&self) {
        let Some(s) = self.get() else { return };
        if !self.listen() {
            return;
        }
        {
            let mut inner = lock(&self.inner);
            if inner.opener_on {
                return;
            }
            inner.opener_on = true;
        }
        s.clear_stale_locks(QUEUE_LOCK);
        for project in s.enabled_projects() {
            self.kick_opener(&project);
        }
    }

    fn start_merger(&self) {
        let Some(s) = self.get() else { return };
        if !self.listen() {
            return;
        }
        {
            let mut inner = lock(&self.inner);
            if inner.merge_on {
                return;
            }
            inner.merge_on = true;
        }
        s.clear_stale_locks(MERGE_LOCK);
        for project in s.enabled_projects() {
            self.kick_merge(&project);
        }
    }

    /// One pass at a time per project; a kick during one asks for one more.
    fn kick_opener(&self, project: &str) {
        let (Some(me), Some(s)) = (self.me.upgrade(), self.get()) else {
            return;
        };
        {
            let mut inner = lock(&self.inner);
            if !inner.opening.insert(project.into()) {
                inner.open_again.insert(project.into());
                return;
            }
        }
        let project = project.to_string();
        tokio::spawn(async move {
            loop {
                lock(&me.inner).open_again.remove(&project);
                s.open_queued(&project).await;
                let mut inner = lock(&me.inner);
                if !inner.open_again.contains(&project) {
                    inner.opening.remove(&project);
                    return;
                }
            }
        });
    }
}

impl Loop for Runtime {
    fn host(&self) -> Option<Arc<dyn Host>> {
        Some(self.host.clone())
    }

    fn ensure(&self) {
        self.start_loop();
        self.start_opener();
        self.start_merger();
        self.start_commands();
    }

    fn look_again(&self, project: &str, in_ms: i64) {
        let Some(me) = self.me.upgrade() else { return };
        let wait = u64::try_from(in_ms).unwrap_or(0).max(1000);
        let name = project.to_string();
        let timer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            me.kick_opener(&name);
        });
        let old = lock(&self.inner)
            .looks
            .insert(project.into(), timer.abort_handle());
        if let Some(old) = old {
            old.abort();
        }
    }

    fn snapshot(&self, project: &str) -> Value {
        let inner = lock(&self.inner);
        let queued = inner.queues.get(project).map_or(0, Vec::len);
        let oldest = inner.queued_at.get(project).filter(|_| queued > 0);
        let retry = inner.retry.get(project).map(|r| {
            json!({
                "state": if r.next_at.is_none() { "failed" } else { "retrying" },
                "messageIds": r.messages,
                "attempts": r.attempts,
                "nextRetryAt": r.next_at.map(js::iso),
            })
        });
        json!({
            "currentWake": inner.current.get(project),
            "queuedEvents": queued,
            "oldestQueuedAt": oldest,
            "messageRetry": retry,
        })
    }

    fn note_user_message(&self, project: &str, message: &str) {
        let Some(s) = self.get() else { return };
        if s.state(project)["mode"] == "off" {
            return;
        }
        self.enqueue(project, Ref::message(message));
        if let Some((verbs, _)) = lock(&self.inner).running_wake.get(project) {
            lock(&verbs.cx.wake).message_hold = true;
        }
        self.schedule(project);
    }

    fn held_back(&self, project: &str, tab: &str, key: &str, until: i64) {
        if !lock(&self.inner).loop_on {
            return;
        }
        let held = lock(&self.inner)
            .later
            .get(&(project.to_string(), LIMIT_OVER.to_string()))
            .map(|(what, _)| what.detail.clone());
        let mut detail = held.unwrap_or_else(|| json!({"until": 0, "acts": [], "cards": []}));
        let (verb, what) = key.split_once(':').unwrap_or((key, ""));
        let (list, one) = if ["answer", "confirm"].contains(&verb) {
            ("cards", Value::from(what))
        } else {
            ("acts", json!({"verb": verb, "tab": tab}))
        };
        if let Some(all) = detail[list].as_array_mut()
            && !all.contains(&one)
            && all.len() < MAX_HELD_BACK
        {
            all.push(one);
        }
        let last = detail["until"].as_i64().unwrap_or(0).max(until);
        detail["until"] = last.into();
        self.hold_until_free(project, Ref::reason(LIMIT_OVER, "", "", detail));
    }

    fn control(&self, project: &str, action: &str) {
        if action == "stop-all" {
            self.stop_all(project);
        }
        if let Some(s) = self.get()
            && (action == "kill" || s.state(project)["mode"] == "off")
        {
            s.end_project_runs(Some(project));
        }
        if !lock(&self.inner).loop_on {
            return;
        }
        match action {
            "kill" | "stop" | "disable" => self.kill(project),
            "pause" => self.clear_timer(project),
            "wakeNow" => self.wake_now(project),
            "mandate" => {
                self.take_waiting_cards(project);
                self.take_waiting_stops(project);
                self.schedule(project);
            }
            "release" => {
                self.requeue_all(project);
                self.schedule(project);
                self.look_around(project);
            }
            "resume" | "start" | "delegate" => {
                if action != "delegate" {
                    self.requeue_unanswered(project);
                }
                self.take_waiting_cards(project);
                self.schedule(project);
                self.look_around(project);
            }
            _ => {}
        }
    }

    fn running(&self, project: &str) -> Vec<&'static str> {
        let command = self.get().is_some_and(|s| s.command_running(project));
        let inner = lock(&self.inner);
        [
            ("wake", inner.running.contains_key(project)),
            ("merge", inner.merging.contains_key(project)),
            ("opener", inner.opening.contains(project)),
            ("command", command),
        ]
        .into_iter()
        .filter_map(|(what, runs)| runs.then_some(what))
        .collect()
    }

    fn ensure_queue_opener(&self) {
        self.start_opener();
    }

    fn ensure_merge_runner(&self) {
        self.start_merger();
    }

    /// Ends the pass when the target it works on has no authorisation any more.
    /// The pass on another target goes on.
    fn stop_merge(&self, project: &str) {
        let stands = self.get().is_some_and(|s| {
            let m = s.read_merge(project);
            let target = &m["running"]["target"];
            crate::merge::authorisations(&m).any(|a| a["target"] == *target)
        });
        if stands {
            return;
        }
        if let Some(pass) = lock(&self.inner).merging.get(project) {
            pass.abort();
        }
    }

    fn kick_merge(&self, project: &str) {
        let (Some(me), Some(s)) = (self.me.upgrade(), self.get()) else {
            return;
        };
        let mut abort = Abort::default();
        {
            let mut inner = lock(&self.inner);
            if inner.merging.contains_key(project) {
                inner.merge_again.insert(project.into());
                return;
            }
            inner.merging.insert(project.into(), abort.clone());
        }
        let project = project.to_string();
        tokio::spawn(async move {
            loop {
                lock(&me.inner).merge_again.remove(&project);
                s.merge_pass(&me.merges, &project, &abort).await;
                let mut inner = lock(&me.inner);
                if !inner.merge_again.contains(&project) {
                    inner.merging.remove(&project);
                    return;
                }
                abort = Abort::default();
                inner.merging.insert(project.clone(), abort.clone());
            }
        });
    }
}

/// `proposeCloseKeep`: a tab that met its scope and stayed idle is offered to
/// the user to close. The supervisor closes nothing.
impl Supervisor {
    pub async fn propose_close_keep(&self, project: &str, session: &str, scope_met_at: &str) {
        let state = self.state(project);
        if state["mode"] == "off" {
            return;
        }
        let ledger_id = uuid::Uuid::new_v4().to_string();
        let title = self
            .meta(project, session)
            .and_then(|m| m.get("title").cloned())
            .unwrap_or(Value::Null);
        let mode = if state["mode"] == "autonomous" {
            "autonomous"
        } else {
            "shadow"
        };
        let mut draft = Draft::new(
            Some(session),
            "scope",
            json!({"code": "human-only", "label": "Closing a tab is the user's act", "rule": "§4.3 discard"}),
            mode,
        );
        draft.tab_title = title;
        draft.raw_act = build_raw_act(
            "close_session",
            &json!({"marvinSessionId": session, "worktree": "keep"}),
        );
        let row = match self.work_dir(project) {
            Some(dir) => self.closing_row(project, &dir, session).await.ok(),
            None => None,
        };
        // Git took its time, and the tab may be at work again.
        let engine = self.engine();
        if engine.is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended())) {
            return;
        }
        let text = "The tab met its scope and has been idle since. Closing keeps its branch for integration.";
        let text = facts::with_reviews(text.into(), row.as_ref().unwrap_or(&Value::Null));
        draft.recommendation = json!({"actionId": "perform", "text": text});
        draft.act = json!({"type": "close", "sessionId": session, "worktree": "keep"});
        draft.ledger_id = Some(ledger_id.clone());
        draft.dedupe_key = Some(format!("close:{session}:{scope_met_at}"));
        let item = match self.add_inbox_item(project, draft) {
            Ok(item) => item,
            Err(why) => {
                warn(&format!("[marvin.supervisor] bookkeeping failed: {why}"));
                return;
            }
        };
        if item["ledgerId"] != ledger_id.as_str() {
            return;
        }
        self.followups.ledger.append(
            project,
            &json!({"id": ledger_id, "kind": "wake", "verb": "propose-close", "tab": session,
                "wakeId": null, "mode": state["mode"], "decision": "escalate",
                "reason": "the tab met its scope and has been idle past the threshold — proposed closing it with its branch kept",
                "reasonCode": "scope-met-idle", "inboxItemId": item["id"], "argSummary": "close keep"}),
        );
    }
}
