//! `supervisor-loop.ts`, and what starts the queue's opener and the merge
//! pass: the session feed wakes the supervisor. Nothing here polls, and a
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
use marvin_turns::registry::Event;
use serde_json::{Map, Value, json};
use tokio::task::AbortHandle;

use crate::dispatch::{Abort, Host, WakeResult};
use crate::facts::{self, FactContext};
use crate::inbox::{Draft, build_raw_act};
use crate::locks::{MERGE_LOCK, QUEUE_LOCK};
use crate::merge_pass::MergeState;
use crate::util::{lock, str_of, warn};
use crate::verbs::live::Live;
use crate::verbs::{Context, Deps, Verbs, WakeCount, WakeFollow};
use crate::{Loop, Supervisor, status};

pub const MESSAGE_RETRY_BACKOFF_MS: [u64; 3] = [10_000, 60_000, 300_000];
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
            _ => self.tool_use.clone(),
        }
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
    listener: Option<AbortHandle>,
    /// In the order first seen, as a JavaScript `Map` keeps them.
    queues: HashMap<String, Vec<(String, Ref)>>,
    queued_at: HashMap<String, i64>,
    timers: HashMap<String, AbortHandle>,
    running: HashMap<String, Abort>,
    current: HashMap<String, Value>,
    running_wake: HashMap<String, (Arc<Verbs>, Vec<String>)>,
    idle: HashMap<(String, String), AbortHandle>,
    idle_woken: HashMap<(String, String), String>,
    scope_woken: HashMap<(String, String), String>,
    attention_woken: HashMap<(String, String), String>,
    retry: HashMap<String, Retry>,
    opening: HashSet<String>,
    open_again: HashSet<String>,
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
}

fn rank(level: &str) -> usize {
    DELEGATION_LEVELS
        .iter()
        .position(|l| *l == level)
        .unwrap_or(0)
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

impl Runtime {
    /// The supervisor of one engine, with what wakes it. Nothing listens until
    /// a route asks for it, as in the original.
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

    /// The original's `runWake` dependency: every later wake calls this in
    /// place of the model's turn. For tests; once.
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
        if let Some(listener) = inner.listener.take() {
            listener.abort();
        }
        let idle = std::mem::take(&mut inner.idle);
        let retries = std::mem::take(&mut inner.retry);
        let timers: Vec<AbortHandle> = inner
            .timers
            .drain()
            .map(|(_, t)| t)
            .chain(idle.into_values())
            .chain(retries.into_values().filter_map(|r| r.timer))
            .collect();
        for timer in timers {
            timer.abort();
        }
        for wake in inner.running.values().chain(inner.merging.values()) {
            wake.abort();
        }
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
                    ]
                    .contains(&change)))
        {
            self.kick_opener(&project);
        }
        if merge_on {
            if event.name == "supervisor.merge" {
                if change == "revoked" {
                    self.stop_merge(&project);
                }
                if ["approved", "released"].contains(&change) {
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
    }

    fn dequeue(&self, project: &str, key: &str) {
        if let Some(queue) = lock(&self.inner).queues.get_mut(project) {
            queue.retain(|(k, _)| k != key);
        }
    }

    fn loop_event(&self, s: &Arc<Supervisor>, event: &Event) {
        let d = &event.data;
        let project = str_of(d, "projectId");
        let session = str_of(d, "marvinSessionId");
        let turn = str_of(d, "turnId");
        let started_by_person = d["kind"] == "human" || d["author"] == "supervisor";
        match event.name {
            "confirm.pending" => {
                let tool_use = str_of(d, "toolUseId");
                if !Self::eligible(s, project, session) {
                    return;
                }
                let rule = s
                    .engine()
                    .and_then(|e| e.confirms.raised(turn, tool_use))
                    .and_then(|(_, rule)| rule);
                match rule {
                    Some(Rule::AskUserQuestion) => {
                        self.enqueue(project, Ref::new("question", session, turn, tool_use));
                        self.schedule(project);
                    }
                    Some(rule) => {
                        s.note_heuristic_miss(project, session, turn, rule);
                        if rule == Rule::Gated
                            && rank(&Self::delegation(s, project, session))
                                >= rank("answer-confirms")
                        {
                            self.enqueue(project, Ref::new("confirm", session, turn, tool_use));
                            self.schedule(project);
                        }
                    }
                    None => {}
                }
            }
            "confirm.resolved" => {
                let tool_use = str_of(d, "toolUseId");
                self.dequeue(project, tool_use);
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
                if !Self::eligible(s, project, session) || d["cancelled"] == true {
                    return;
                }
                self.arm_idle(project, session, turn);
                if !Self::actionable(s, project, session) {
                    return;
                }
                let Some(facts) = Self::tab_facts(s, project, session) else {
                    return;
                };
                if facts.stopped || facts.live {
                    return;
                }
                let key = (project.to_string(), session.to_string());
                if let Some((_, since)) = facts.attention {
                    let mut inner = lock(&self.inner);
                    if inner.attention_woken.get(&key) == Some(&since) {
                        return;
                    }
                    inner.attention_woken.insert(key, since.clone());
                    drop(inner);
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
                    let mut inner = lock(&self.inner);
                    if inner.scope_woken.get(&key) == Some(&at) {
                        return;
                    }
                    inner.scope_woken.insert(key, at);
                    drop(inner);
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
        if !Self::eligible(&s, project, session) {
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
                s.propose_close_keep(project, session, &at);
            }
            return;
        }
        if !Self::actionable(&s, project, session) {
            return;
        }
        let Some(signature) = f.plan_signature.filter(|_| f.plan_open > 0) else {
            return;
        };
        let key = (project.to_string(), session.to_string());
        {
            let mut inner = lock(&self.inner);
            // Once per plan signature.
            if inner.idle_woken.get(&key) == Some(&signature) {
                return;
            }
            inner.idle_woken.insert(key, signature.clone());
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
        if state["mode"] == "off" || state["paused"] == true {
            return;
        }
        let abort = Abort::default();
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
            (candidates, messages)
        };
        let wake = uuid::Uuid::new_v4().to_string();
        let (ran, outcome, error) = self
            .wake(&s, project, &wake, candidates, &messages, &abort)
            .await;
        {
            let mut inner = lock(&self.inner);
            inner.running.remove(project);
            inner.current.remove(project);
            inner.running_wake.remove(project);
        }
        s.followups.ledger.set_wake_origin(&wake, None);
        if ran {
            let mut last = json!({"wakeId": wake, "at": s.now_iso(), "outcome": outcome});
            if let Some(error) = error {
                last["error"] = error;
            }
            if let Err(why) = s.update_runtime(project, &json!({"lastWake": last})) {
                warn(&format!("[marvin.supervisor] bookkeeping failed: {why}"));
            }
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
        for r in candidates {
            if r.trigger == "message" {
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
            if f.live || f.stopped {
                continue;
            }
            let keep = match r.trigger {
                "attention" => f
                    .attention
                    .is_some_and(|(_, since)| since == r.attention_since),
                "scope-met" => f.scope_met,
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
            json!({"wakeId": wake, "startedAt": s.now_iso(), "itemCount": refs.len()}),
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
        });
        let items = self.build_items(s, &live, &refs).await;
        if abort.aborted() {
            return (true, "aborted", None);
        }
        // Stopped or paused while the packet was built: no turn starts, and
        // what was taken waits for the user's resume.
        let state = s.state(project);
        if state["mode"] == "off" || state["paused"] == true {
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
        for r in refs {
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
                    return json!({
                        "trigger": "message", "marvinSessionId": "", "title": null,
                        "delegation": "", "turnId": "", "toolUseId": r.tool_use, "question": null,
                        "message": message.map_or_else(
                            || json!({"id": r.tool_use, "text": "(the message could not be read)"}),
                            |m| json!({"id": m["id"], "text": m["text"]}),
                        ),
                        "status": facts::status_lines(&delegated_rows),
                        "waitingForUser": facts::waiting_for_user_lines(&s.open_inbox(project), now),
                        "openFollows": open, "brief": null, "plan": null, "transcriptTail": "",
                        "ledgerTail": named.iter().take(3).flat_map(|id| tail_of_ledger(id)).collect::<Vec<_>>(),
                    });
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
                if let Some(attention) = row
                    .map(|x| &x["attention"])
                    .filter(|a| r.trigger == "attention" && a.is_object())
                {
                    put("attention", attention.clone());
                }
                put("follow", follow.map_or(Value::Null, |f| json!({"id": f.id, "until": f.until})));
                put("brief", brief.clone().map_or(Value::Null, Value::from));
                put(
                    "plan",
                    row.map(|x| &x["plan"])
                        .filter(|p| p.is_object())
                        .map_or(Value::Null, |p| json!({"total": p["total"], "seeded": p["seeded"]})),
                );
                put("transcriptTail", tail.as_str().into());
                if let Some(row) = row {
                    let exists = |path: &str| std::path::Path::new(path).exists();
                    let context = FactContext {
                        brief: brief.as_deref(),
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

    fn pending_questions(&self, project: &str) -> Vec<Ref> {
        let Some(engine) = self.get().and_then(|s| s.engine()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for turn in engine.turns.live_in(project) {
            if turn.ended() {
                continue;
            }
            for card in engine.confirms.open(&turn.turn) {
                let raised = engine.confirms.raised(&turn.turn, &card.tool_use);
                if raised.and_then(|(_, rule)| rule) == Some(Rule::AskUserQuestion) {
                    out.push(Ref::new(
                        "question",
                        &turn.session,
                        &turn.turn,
                        &card.tool_use,
                    ));
                }
            }
        }
        out
    }

    fn wake_now(&self, project: &str) {
        self.requeue_unanswered(project);
        let Some(s) = self.get() else { return };
        for question in self.pending_questions(project) {
            if Self::eligible(&s, project, &question.session) {
                self.enqueue(project, question);
            }
        }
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
    }

    fn start_loop(&self) {
        let Some(s) = self.get() else { return };
        if !self.listen() {
            return;
        }
        {
            let mut inner = lock(&self.inner);
            if inner.loop_on {
                return;
            }
            inner.loop_on = true;
        }
        for project in s.enabled_projects() {
            self.requeue_unanswered(&project);
            self.schedule(&project);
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
    fn ensure(&self) {
        self.start_loop();
        self.start_opener();
        self.start_merger();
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

    fn control(&self, project: &str, action: &str) {
        if !lock(&self.inner).loop_on {
            return;
        }
        match action {
            "kill" | "stop" | "disable" => self.kill(project),
            "pause" => self.clear_timer(project),
            "wakeNow" => self.wake_now(project),
            "resume" | "start" | "delegate" => {
                if action != "delegate" {
                    self.requeue_unanswered(project);
                }
                self.schedule(project);
            }
            _ => {}
        }
    }

    fn ensure_queue_opener(&self) {
        self.start_opener();
    }

    fn ensure_merge_runner(&self) {
        self.start_merger();
    }

    fn stop_merge(&self, project: &str) {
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
    pub fn propose_close_keep(&self, project: &str, session: &str, scope_met_at: &str) {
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
        draft.recommendation = json!({"actionId": "perform",
            "text": "The tab met its scope and has been idle since. Closing keeps its branch for integration."});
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
