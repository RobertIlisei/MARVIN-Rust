//! The verbs of `supervisor-mcp.ts`: all the supervisor can do. Each asks the
//! policy, writes what it is about to do to the ledger, and only then does it.

pub(crate) mod ask;
pub(crate) mod command;
pub(crate) mod investigate;
pub mod live;
pub(crate) mod look_up;
mod mandated;
pub(crate) mod notes;
pub(crate) mod pull;
mod queue;
pub(crate) mod tabs;
mod talk;
mod trees;
mod turns;

pub(crate) use mandated::plan_card;
pub(crate) use turns::send_card;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use marvin_base::js;
use marvin_sessions::posture::{ModelCost, Patch};
use marvin_sessions::secrets::redact_deep;
use marvin_turns::confirms::Rule;
use marvin_turns::host::BoxFuture;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::Draft;
use crate::perform::{Act, Performed, Under};
use crate::policy::{
    Asking, GroundContext, GroundRef, Messages, Outcome, Said, Tab, resolve_ground,
};
use crate::stop::STOP_CODE;
use crate::util::{lock, str_of};

pub const MAX_MESSAGE_CHARS: usize = crate::send::MAX_SUPERVISOR_MESSAGE_CHARS;

/// A card waiting in a tab, as the gate holds it.
#[derive(Debug, Clone)]
pub struct Pending {
    pub tool: String,
    pub rule: Option<Rule>,
    pub input: Value,
    pub user_only: bool,
    /// The tool is from an MCP server that is not MARVIN's.
    pub foreign: bool,
}

/// What the verbs read and the hands they act with. A test stands in for it.
pub trait Deps: std::marker::Send + Sync {
    /// The watch rows of the delegated tabs.
    fn list_rows(&self) -> BoxFuture<'_, Vec<Value>>;
    /// The row of a tab that is to be closed, its `unreviewed` read from the
    /// branch as a whole.
    fn reviewed(&self, row: Value) -> BoxFuture<'_, Value> {
        Box::pin(std::future::ready(row))
    }
    fn pending(&self, turn: &str, tool_use: &str) -> Option<Pending>;
    fn transcript_tail(&self, session: &str) -> String;
    /// The tab's first message that was not the supervisor's.
    fn brief(&self, session: &str) -> Option<Said>;
    fn tab_started_at(&self, session: &str) -> Option<i64>;
    fn plan_text(&self, session: &str) -> String;
    /// All the tab said since it was last spoken to.
    fn last_message(&self, session: &str) -> String;
    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>>;
    /// (code, reason).
    fn send_refusal(&self, session: &str) -> Option<(String, String)>;
    fn queued_duplicate(&self, session: &str, text: &str) -> bool;
    /// How long the tab is idle and how large its transcript is.
    fn cold_tab(&self, session: &str) -> (Option<i64>, Option<u64>);
    fn scope_met_at(&self, session: &str) -> Option<String>;
    fn failed_turns_in_a_row(&self, session: &str) -> u64;
    fn last_user_turn_at(&self, session: &str) -> Option<String>;
    fn model_label(&self, model: &str) -> BoxFuture<'_, String>;
    fn worktrees(&self) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    fn preview(&self, slugs: Option<Vec<String>>) -> BoxFuture<'_, Value>;
    /// The commits a card about branches is made on, or nothing.
    fn seen(&self, act: Value) -> BoxFuture<'_, Value>;
    fn sweep(&self) -> BoxFuture<'_, Result<Vec<Value>, String>>;
    /// The message of that id to the supervisor.
    fn message(&self, id: &str) -> Option<Said>;
    /// `posture`, `baseRef`, `baseSha` of a tab opened now.
    fn new_tab_base(&self) -> BoxFuture<'_, Option<Value>>;
    fn post_reply(
        &self,
        text: &str,
        items: &[String],
        refs: &[Value],
        follow: Option<&str>,
    ) -> Result<String, String>;
    /// The open tabs: (id, title).
    fn tabs(&self) -> Vec<(String, Option<String>)>;

    fn answer(&self, answer: Answered) -> Result<(), String>;
    /// True: it waits for the tab's turn to end.
    fn send(&self, message: Outgoing) -> BoxFuture<'_, Result<bool, (String, String)>>;
    fn cancel(&self, session: &str) -> bool;
    fn set_posture(
        &self,
        session: &str,
        patch: Patch,
    ) -> BoxFuture<'_, Result<(), (String, String)>>;
    fn confirm(&self, confirm: Confirmed) -> Result<(), String>;
    /// An act under a mandate, which is read against it once more there.
    fn perform(&self, act: Act, under: Under) -> BoxFuture<'_, Performed>;
}

pub struct Answered {
    pub turn: String,
    pub tool_use: String,
    pub answers: serde_json::Map<String, Value>,
    pub other: serde_json::Map<String, Value>,
    pub grounds: Vec<Value>,
    pub ledger_id: String,
}

pub struct Outgoing {
    pub session: String,
    pub text: String,
    pub kind: &'static str,
    pub grounds: Vec<Value>,
    pub ledger_id: String,
}

pub struct Confirmed {
    pub turn: String,
    pub tool_use: String,
    pub allow: bool,
    pub message: Option<String>,
    pub grounds: Vec<Value>,
    pub ledger_id: String,
}

/// A follow the wake carries.
#[derive(Debug, Clone)]
pub struct WakeFollow {
    pub id: String,
    pub session: String,
    pub until: String,
}

#[derive(Debug, Default)]
pub struct WakeCount {
    pub acts: u64,
    /// The tab and the key of each act.
    pub own: Vec<(String, String)>,
    pub refused: usize,
    /// The questions and cards it came to a decision about, or that a limit
    /// brings back.
    pub decided: HashSet<String>,
    /// The user wrote during this wake: acts wait for them.
    pub message_hold: bool,
    /// The verb whose brief becomes a card, and why the supervisor may not
    /// open it.
    pub asks_because: Option<(String, String)>,
}

/// One wake, or one turn of the conversation.
pub struct Context {
    pub project: String,
    pub work_dir: String,
    pub wake_id: Option<String>,
    pub wake: Mutex<WakeCount>,
    /// The user's messages that started it.
    pub conversation: Option<Vec<String>>,
    pub follows: Vec<WakeFollow>,
    /// What ended or failed, when the user is to hear of it.
    pub news: Option<&'static str>,
    pub deps: Arc<dyn Deps>,
}

pub struct Verbs {
    pub supervisor: Arc<Supervisor>,
    pub cx: Context,
}

/// What one call of a verb did, once its lines say so.
#[derive(Default)]
struct Try {
    counted: Option<(String, String)>,
    did: bool,
    refused: bool,
}

tokio::task_local! {
    static TRY: RefCell<Try>;
}

/// Why an act may not happen now, although the policy allowed it.
struct Hold {
    code: &'static str,
    reason: &'static str,
    escalate: bool,
}

/// The reply for a decision that did not change anything.
fn told(decision: &str, reason: &str) -> String {
    match decision {
        "propose" => "Recorded as a proposal (shadow mode). Nothing was answered — the question stays pending for the user, and your proposal is compared with their answer later.".into(),
        "act" => "Answered (the questions category is autonomous). The tab reads the answer as yours, not the user's, and this turn is now supervisor-touched.".into(),
        "escalate" => format!("Escalated to the user: {reason}. The question stays pending for them."),
        "refuse" => format!("Refused: {reason}."),
        _ => format!("Dropped: {reason}."),
    }
}

const UNWRITTEN: &str = "the ledger could not be written; nothing was performed";

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Adds `value` unless it is nothing.
fn put(line: &mut Value, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        line[key] = value.into();
    }
}

fn text_arg(args: &Value, key: &str) -> String {
    match args.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(v) => crate::util::show(v),
    }
}

fn trimmed_arg(args: &Value, key: &str) -> String {
    js::trim(&text_arg(args, key)).to_string()
}

fn head(text: &str, units: usize) -> String {
    js::slice_to(text, units)
}

fn escalation_code(code: Option<&str>) -> String {
    match code {
        Some(
            c @ ("heuristic"
            | "nudge-cap"
            | "repeated-failures"
            | "weak-grounds-only"
            | "ungrounded"
            | "unresolvable-citation"
            | "message-hold"
            | "delegation-observe"
            | "shadow"),
        ) => c.into(),
        _ => "human-only".into(),
    }
}

impl Verbs {
    fn state(&self) -> Value {
        self.supervisor.state(&self.cx.project)
    }

    fn mode_of(&self, state: &Value, category: &str) -> Value {
        match crate::control::category_mode(state, category) {
            "off" => state["mode"].clone(),
            mode => mode.into(),
        }
    }

    /// The tab is delegated and is not a supervisor.
    fn visible(&self, id: &str) -> bool {
        !self.supervisor.is_supervisor_session(id)
            && marvin_base::json::truthy(self.state()["delegation"].get(id))
    }

    fn message_wake(&self) -> bool {
        self.cx.conversation.as_ref().is_some_and(|m| !m.is_empty())
    }

    fn message_ids(&self) -> &[String] {
        self.cx.conversation.as_deref().unwrap_or_default()
    }

    /// The line that says what is about to be done. Without it, nothing is.
    fn intent(&self, id: &str, verb: &str, tab: Option<&str>, extra: &Value) -> bool {
        // The last look before the effect.
        if self.supervisor.stopped(&self.cx.project).is_some() {
            return false;
        }
        let mut line = json!({"id": id, "verb": verb, "tab": tab, "wakeId": self.cx.wake_id,
            "mode": self.state()["mode"], "reason": format!("about to: {verb}")});
        if let Some(extra) = extra.as_object() {
            for (k, v) in extra {
                line[k.as_str()] = v.clone();
            }
        }
        self.supervisor
            .followups
            .ledger
            .intent(&self.cx.project, &line)
            .is_ok()
    }

    fn append(&self, line: &Value) {
        let _ = TRY.try_with(|t| match str_of(line, "decision") {
            "refuse" | "drop" => t.borrow_mut().refused = true,
            "act" | "propose" | "escalate" => t.borrow_mut().did = true,
            _ => {}
        });
        self.supervisor
            .followups
            .ledger
            .append(&self.cx.project, line);
    }

    /// A line of a verb that only has a decision, and its reply.
    fn note(
        &self,
        verb: &str,
        tab: Option<&str>,
        decision: &str,
        code: &str,
        reason: &str,
        extra: Value,
    ) -> String {
        let mut line = json!({"kind": "verb", "verb": verb, "tab": tab, "wakeId": self.cx.wake_id,
            "mode": self.state()["mode"], "decision": decision, "reason": reason, "reasonCode": code});
        if let Value::Object(extra) = extra {
            for (k, v) in extra {
                line[k] = v;
            }
        }
        self.append(&line);
        told(decision, reason)
    }

    /// A card, after the line that announces it. `None`: nothing was raised.
    fn raise(&self, mut draft: Draft, mode: &str, ledger_id: &str, verb: &str) -> Option<String> {
        let asks = lock(&self.cx.wake).asks_because.take();
        if let Some((_, why)) = asks.filter(|(of, _)| of == verb) {
            draft.because = json!({"code": "human-only", "label": why, "rule": "ADR-0151"});
        }
        let follow = (!self.message_wake())
            .then_some(draft.session.as_deref())
            .flatten()
            .and_then(|s| self.cx.follows.iter().find(|f| f.session == s));
        if draft.origin.is_null()
            && let Some(f) = follow
        {
            draft.origin = json!({"kind": "follow", "followId": f.id});
        }
        draft.mode = if mode == "autonomous" {
            "autonomous"
        } else {
            "shadow"
        };
        draft.wake = self.cx.wake_id.clone();
        draft.ledger_id = Some(ledger_id.into());
        if !self.intent(
            ledger_id,
            verb,
            draft.session.as_deref(),
            &json!({"decision": "escalate"}),
        ) {
            return None;
        }
        self.supervisor
            .add_inbox_item(&self.cx.project, draft)
            .inspect_err(|why| crate::util::warn(&format!("[supervisor] card not saved: {why}")))
            .ok()
            .map(|item| str_of(&item, "id").to_string())
    }

    /// State may have changed since the wake started.
    fn act_hold(&self) -> Option<Hold> {
        let now = self.state();
        let hold = |code, reason| {
            Some(Hold {
                code,
                reason,
                escalate: false,
            })
        };
        if let Some(why) = self.supervisor.stopped(&self.cx.project) {
            return hold(STOP_CODE, why);
        }
        let budget = "the daily cap was reached during this wake; nothing was performed";
        if now["mode"] == "off" {
            return hold(
                "off",
                "the supervisor was turned off during this wake; nothing was performed",
            );
        }
        if now["paused"] == true {
            return if now["pause"]["reason"] == "budget" {
                hold("budget", budget)
            } else {
                hold(
                    "paused",
                    "the supervisor was paused during this wake; nothing was performed",
                )
            };
        }
        if self.supervisor.over_budget(&now) {
            return hold("budget", budget);
        }
        lock(&self.cx.wake).message_hold.then_some(Hold {
            code: "message-hold",
            reason: "the user wrote to you during this wake — the act waits for their decision",
            escalate: true,
        })
    }

    /// The user's own message started this wake.
    fn by_user(&self) -> bool {
        let said = |id: &String| self.cx.deps.message(id).is_some_and(|m| !m.external);
        self.message_ids().iter().any(said)
    }

    /// Counts the act against the caps, or says why it is one too many. What
    /// only has to wait wakes the supervisor once when that is over.
    fn limit(&self, tab: &str, key: &str) -> Result<(), String> {
        let caps = self.state()["caps"].clone();
        let by_user = self.by_user();
        let mut wake = lock(&self.cx.wake);
        let asking = Asking {
            acts: wake.acts,
            refused: wake.refused,
            own: &wake.own,
            by_user,
        };
        let project = &self.cx.project;
        if let Err(over) = self.supervisor.count_act(project, tab, key, asking, &caps) {
            if over.until.is_some() || over.why.starts_with("duplicate") {
                wake.decided.insert(key.into());
            }
            drop(wake);
            let Some(until) = over.until else {
                return Err(over.why);
            };
            self.supervisor.loops.held_back(project, tab, key, until);
            return Err(format!(
                "{}; you are woken once when that is over",
                over.why
            ));
        }
        wake.acts += 1;
        let act = (tab.to_string(), key.to_string());
        wake.own.push(act.clone());
        wake.decided.insert(key.into());
        let _ = TRY.try_with(|t| t.borrow_mut().counted = Some(act));
        Ok(())
    }

    /// A counted try that only refused was no act.
    fn close_try(&self, done: Try) {
        let Some((tab, key)) = done.counted.filter(|_| done.refused && !done.did) else {
            return;
        };
        let mut wake = lock(&self.cx.wake);
        wake.acts = wake.acts.saturating_sub(1);
        wake.refused += 1;
        wake.own.retain(|(t, k)| *t != tab || *k != key);
        wake.decided.remove(&key);
        drop(wake);
        self.supervisor.take_act_back(&self.cx.project, &tab, &key);
    }

    /// Runs `f` with what a ground of this tab (or of the project) is checked
    /// against.
    fn with_ground<T>(&self, row: Option<&Value>, f: impl FnOnce(&GroundContext) -> T) -> T {
        let charter = str_of(&self.state(), "charter").to_string();
        let session = row.map(|r| str_of(r, "marvinSessionId"));
        let brief = session.and_then(|s| self.cx.deps.brief(s));
        let lookup = |id: &str| self.cx.deps.message(id);
        f(&GroundContext {
            main_root: &self.cx.work_dir,
            tab: row.map(|r| {
                let tree = Some(&r["tree"]).filter(|t| t["mode"] == "worktree");
                Tab {
                    root: tree.and_then(|t| t["path"].as_str()),
                    base: tree.and_then(|t| t["base"].as_str()),
                    started_at: session.and_then(|s| self.cx.deps.tab_started_at(s)),
                }
            }),
            charter: &charter,
            brief: brief.as_ref(),
            plan_step_count: row.and_then(|r| r["plan"]["total"].as_u64()).unwrap_or(0),
            // `seededBy` names whoever it was when it was not the user.
            plan_seeded: row
                .is_some_and(|r| r["plan"]["seeded"] == true && r["plan"]["seededBy"].is_null()),
            messages: Messages {
                lookup: &lookup,
                wake_ids: self.message_ids(),
            },
        })
    }

    /// Grounds as a card keeps them.
    fn grounds(&self, args: &Value, row: Option<&Value>) -> Vec<Value> {
        let refs = GroundRef::list(args.get("grounds"));
        self.with_ground(row, |ctx| {
            refs.iter()
                .take(10)
                .map(|g| resolve_ground(g, ctx).plain())
                .collect()
        })
    }

    async fn row(&self, tab: &str) -> Option<Value> {
        if self.supervisor.is_supervisor_session(tab) {
            return None;
        }
        self.cx
            .deps
            .list_rows()
            .await
            .into_iter()
            .find(|r| r["marvinSessionId"] == tab)
    }

    /// Runs one tool.
    pub async fn call(&self, name: &str, args: &Value) -> String {
        let args = &said_beside(args);
        if let Some(why) = self.supervisor.stopped(&self.cx.project) {
            return self.note(name, None, "refuse", STOP_CODE, why, json!({}));
        }
        TRY.scope(RefCell::default(), async {
            let reply = self.run(name, args).await;
            self.close_try(TRY.with(RefCell::take));
            reply
        })
        .await
    }

    async fn run(&self, name: &str, args: &Value) -> String {
        match name {
            "sessions" => self.sessions().await,
            "read" => self.read(args).await,
            "answer" => self.answer(args).await,
            "set_posture" => self.set_posture(args).await,
            "send" => self.send(args).await,
            "cancel" => self.cancel(args).await,
            "confirm" => self.confirm(args).await,
            "post_notice" => self.post_notice(args).await,
            "worktrees" => self.worktrees(args).await,
            "close_session" => self.close_session(args).await,
            "review_scope" => self.review_scope(args).await,
            "new_session" => self.new_session(args).await,
            "propose_queue" => self.propose_queue(args).await,
            "approve_plan" => self.approve_plan(args).await,
            "propose_guard" => self.propose_guard(args),
            "lower_cap" => self.lower_cap(args),
            "restore_cap" => self.restore_cap(),
            "hold_queue_entry" => self.hold_queue_entry(args),
            "hold_merge" => self.hold_merge(args),
            "release_merge" => self.release_merge(args),
            "reply" => self.reply(args),
            "follow" => self.follow(args),
            "unfollow" => self.unfollow(args),
            "notes" => self.notes(args),
            "mark_ready" => self.mark_ready(args),
            "resolve_item" => self.resolve_item(args),
            "mandate" => self.mandate(args),
            "run_command" => self.run_command(args),
            "investigate" => self.investigate(args).await,
            "look_up" => self.look_up(args).await,
            _ => format!("Refused: {name} is not a verb of yours."),
        }
    }
}

/// What the model says beside an act stands on cards and in the ledger, so a
/// secret in it is masked before any verb cuts it.
fn said_beside(args: &Value) -> Value {
    let mut out = args.clone();
    for place in ["", "/escalate"] {
        let Some(map) = out.pointer_mut(place).and_then(Value::as_object_mut) else {
            continue;
        };
        for key in ["reason", "recommendation"] {
            if let Some(text) = map.get_mut(key) {
                *text = redact_deep(text);
            }
        }
    }
    out
}

/// The reply of a proposal for a nudge, a cancel, a confirm or a notice.
pub(crate) fn outcome_reply(verb: &str, outcome: &Outcome, denied: bool) -> String {
    match outcome.decision {
        "act" => match verb {
            "confirm" => format!(
                "{} (the confirms category is autonomous). The tab reads it as yours, and this turn is now supervisor-touched.",
                if denied { "Denied" } else { "Allowed" }
            ),
            "post_notice" => "Posted (the nudges category is autonomous). Every tab in the project carries it from its next turn, marked as the supervisor's; it is information, never consent.".into(),
            "send" => "Sent (the nudges category is autonomous). It reaches the tab marked as yours, after any live turn ends.".into(),
            _ => "Cancelled the tab's running turn (the nudges category is autonomous).".into(),
        },
        "propose" => {
            let what = match verb {
                "send" => "Nothing was sent",
                "cancel" => "Nothing was cancelled",
                "post_notice" => "Nothing was posted",
                _ => "Nothing was answered — the confirm stays pending for the user",
            };
            format!("Recorded as a proposal (shadow mode). {what}; your proposal is compared with what the user does later.")
        }
        other => told(other, &outcome.reason),
    }
}
