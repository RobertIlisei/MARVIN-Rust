//! `confirm-registry.ts`: the cards waiting for an answer, per turn.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::{js, json};
use marvin_claude::PermissionResult;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::task::AbortHandle;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const ABORTED_MESSAGE: &str = "turn aborted before user confirmed";

/// `MARVIN_CONFIRM_TIMEOUT_MS`; nothing means no card times out.
pub fn timeout_from(variable: Option<&str>) -> Option<Duration> {
    match variable.map(js::number).filter(|n| n.is_finite()) {
        Some(n) if n <= 0.0 => None,
        // Node's timers run a longer delay than 2^31-1 ms at once; a card that
        // times out at once is denied, which is safe but never meant.
        Some(n) => Some(Duration::from_millis(n.max(1.0) as u64)),
        None => Some(DEFAULT_TIMEOUT),
    }
}

/// Which rule raised a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    AskUserQuestion,
    SharedTree,
    MeteredCi,
    Lane,
    SessionWorktree,
    Gated,
    SupervisorTouched,
    /// A forced worktree removal throws work away.
    Discard,
    /// A branch the tab's own implementers did not write.
    WorktreeMerge,
    /// A built-in tool in none of the gate's lists.
    UnknownTool,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AskUserQuestion => "ask-user-question",
            Self::SharedTree => "shared-tree",
            Self::MeteredCi => "metered-ci",
            Self::Lane => "lane",
            Self::SessionWorktree => "session-worktree",
            Self::Gated => "gated",
            Self::SupervisorTouched => "supervisor-touched",
            Self::Discard => "discard",
            Self::WorktreeMerge => "worktree-merge",
            Self::UnknownTool => "unknown-tool",
        }
    }
}

pub struct Card {
    pub turn: String,
    pub tool_use: String,
    pub tool_name: String,
    pub input: Value,
    pub raised_by: Option<Rule>,
    /// Nothing: the card waits for a person, however long.
    pub timeout: Option<Duration>,
    /// What the timeout answers instead of the usual text.
    pub timeout_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardSummary {
    pub turn: String,
    pub tool_use: String,
    pub tool_name: String,
    pub since_ms: i64,
    pub excerpt: Option<String>,
    /// The excerpt is the whole act: nothing folded, cut or left out.
    pub whole: bool,
    pub reason: Option<String>,
    pub raised_by: Option<Rule>,
}

impl CardSummary {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "turnId": self.turn,
            "toolUseId": self.tool_use,
            "toolName": self.tool_name,
            "since": js::iso(self.since_ms),
            "whole": self.whole,
        });
        if let Some(excerpt) = &self.excerpt {
            out["excerpt"] = excerpt.clone().into();
        }
        if let Some(reason) = &self.reason {
            out["reason"] = reason.clone().into();
        }
        if let Some(rule) = self.raised_by {
            out["raisedBy"] = rule.as_str().into();
        }
        out
    }
}

struct Entry {
    tool_use: String,
    nonce: u64,
    answer: oneshot::Sender<PermissionResult>,
    input: Value,
    tool_name: String,
    since_ms: i64,
    raised_by: Option<Rule>,
    payload: Option<Value>,
    timer: Option<AbortHandle>,
}

impl Entry {
    /// The card is answered with `result`, or withdrawn with nothing.
    fn finish(self, result: Option<PermissionResult>) {
        if let Some(timer) = self.timer {
            timer.abort();
        }
        if let Some(result) = result {
            let _ = self.answer.send(result);
        }
    }
}

#[derive(Default)]
struct Open {
    /// Each turn's cards in the order they were raised.
    turns: HashMap<String, Vec<Entry>>,
    last_nonce: u64,
}

impl Open {
    fn get(&self, turn: &str, tool_use: &str) -> Option<&Entry> {
        self.turns
            .get(turn)?
            .iter()
            .find(|e| e.tool_use == tool_use)
    }

    fn take(&mut self, turn: &str, tool_use: &str, nonce: Option<u64>) -> Option<Entry> {
        let cards = self.turns.get_mut(turn)?;
        let at = cards
            .iter()
            .position(|e| e.tool_use == tool_use && nonce.is_none_or(|n| n == e.nonce))?;
        let entry = cards.remove(at);
        if cards.is_empty() {
            self.turns.remove(turn);
        }
        Some(entry)
    }
}

fn denial(message: impl Into<String>) -> PermissionResult {
    PermissionResult::Deny {
        message: message.into(),
        interrupt: false,
    }
}

#[derive(Default, Clone)]
pub struct Confirms {
    open: Arc<Mutex<Open>>,
}

/// What a card waits on. Dropping it withdraws the card.
#[must_use = "a dropped card is withdrawn"]
pub struct PendingCard {
    confirms: Confirms,
    turn: String,
    tool_use: String,
    nonce: u64,
    answer: oneshot::Receiver<PermissionResult>,
}

impl PendingCard {
    pub async fn answer(mut self) -> PermissionResult {
        // A card replaced by another of the same id was never answered.
        (&mut self.answer)
            .await
            .unwrap_or_else(|_| denial(ABORTED_MESSAGE))
    }
}

impl Drop for PendingCard {
    fn drop(&mut self) {
        let entry = self
            .confirms
            .lock()
            .take(&self.turn, &self.tool_use, Some(self.nonce));
        if let Some(entry) = entry {
            entry.finish(None);
        }
    }
}

/// `confirmExcerpt`: the line a list shows for a card.
pub fn excerpt(payload: &Value) -> Option<String> {
    fn pick(v: Option<&Value>) -> Option<&str> {
        v.and_then(Value::as_str)
            .map(js::trim)
            .filter(|s| !s.is_empty())
    }
    let input = payload.get("input");
    let field = |name: &str| pick(input.and_then(|i| i.get(name)));
    let raw = field("command")
        .or_else(|| field("file_path"))
        .or_else(|| field("notebook_path"))
        .or_else(|| field("path"))
        .or_else(|| pick(input.and_then(|i| i.pointer("/questions/0/question"))))
        .or_else(|| pick(payload.get("description")))
        .or_else(|| pick(payload.get("title")))?;
    let one_line = js::collapse_ws(raw);
    Some(if js::len(&one_line) > 160 {
        format!("{}…", js::slice_to(&one_line, 157))
    } else {
        one_line
    })
}

/// Whether the line of [`excerpt`] is all the call would do.
fn is_whole(payload: &Value, line: &str) -> bool {
    let Some(input) = payload.get("input").and_then(Value::as_object) else {
        return false;
    };
    let shown = ["command", "file_path", "notebook_path", "path"]
        .into_iter()
        .find(|k| {
            let text = input.get(*k).and_then(Value::as_str);
            text.is_some_and(|t| !js::trim(t).is_empty())
        });
    let Some(shown) = shown else {
        return false;
    };
    // Marks that are not seen, or that turn the reading order round.
    let unseen = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    input[shown].as_str().map(js::trim) == Some(line)
        && !line.contains(unseen)
        && input.iter().all(|(k, v)| {
            k == shown || (shown == "command" && k == "description") || !json::truthy(Some(v))
        })
}

impl Confirms {
    fn lock(&self) -> MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The card is registered when this returns. Needs a runtime for its timer.
    pub fn ask(&self, card: Card) -> PendingCard {
        let (tx, rx) = oneshot::channel();
        let mut open = self.lock();
        open.last_nonce += 1;
        let nonce = open.last_nonce;
        let timer = card.timeout.map(|after| {
            let confirms = self.clone();
            let (turn, tool_use) = (card.turn.clone(), card.tool_use.clone());
            let message = card.timeout_message.unwrap_or_else(|| {
                format!(
                    "Auto-denied — no user response within {}s.",
                    (after.as_millis() + 500) / 1000
                )
            });
            let deadline = tokio::time::Instant::now() + after;
            tokio::spawn(async move {
                tokio::time::sleep_until(deadline).await;
                let entry = confirms.lock().take(&turn, &tool_use, Some(nonce));
                if let Some(mut entry) = entry {
                    // This task is the timer; it must not abort itself.
                    entry.timer = None;
                    entry.finish(Some(denial(message)));
                }
            })
            .abort_handle()
        });
        let replaced = open.take(&card.turn, &card.tool_use, None);
        open.turns
            .entry(card.turn.clone())
            .or_default()
            .push(Entry {
                tool_use: card.tool_use.clone(),
                nonce,
                answer: tx,
                input: card.input,
                tool_name: card.tool_name,
                since_ms: js::now_ms(),
                raised_by: card.raised_by,
                payload: None,
                timer,
            });
        drop(open);
        if let Some(replaced) = replaced {
            replaced.finish(None);
        }
        PendingCard {
            confirms: self.clone(),
            turn: card.turn,
            tool_use: card.tool_use,
            nonce,
            answer: rx,
        }
    }

    /// The `confirm.request` record, for a window that attaches later.
    pub fn attach_payload(&self, turn: &str, tool_use: &str, payload: Value) -> bool {
        let mut open = self.lock();
        let entry = open
            .turns
            .get_mut(turn)
            .and_then(|cards| cards.iter_mut().find(|e| e.tool_use == tool_use));
        entry.map(|e| e.payload = Some(payload)).is_some()
    }

    /// Oldest first.
    pub fn open(&self, turn: &str) -> Vec<CardSummary> {
        let open = self.lock();
        let Some(cards) = open.turns.get(turn) else {
            return Vec::new();
        };
        let mut out: Vec<CardSummary> = cards
            .iter()
            .map(|e| (e, e.payload.as_ref().and_then(excerpt)))
            .map(|(e, line)| CardSummary {
                turn: turn.to_string(),
                tool_use: e.tool_use.clone(),
                tool_name: e.tool_name.clone(),
                since_ms: e.since_ms,
                whole: matches!((&e.payload, &line), (Some(p), Some(l)) if is_whole(p, l)),
                excerpt: line,
                reason: e
                    .payload
                    .as_ref()
                    .and_then(|p| p.get("reason"))
                    .and_then(Value::as_str)
                    .filter(|r| !r.is_empty())
                    .map(str::to_string),
                raised_by: e.raised_by,
            })
            .collect();
        out.sort_by_key(|c| c.since_ms);
        out
    }

    /// The records of the announced cards, oldest first.
    pub fn payloads(&self, turn: &str) -> Vec<Value> {
        let open = self.lock();
        open.turns
            .get(turn)
            .map(|cards| cards.iter().filter_map(|e| e.payload.clone()).collect())
            .unwrap_or_default()
    }

    pub fn original_input(&self, turn: &str, tool_use: &str) -> Option<Value> {
        self.lock().get(turn, tool_use).map(|e| e.input.clone())
    }

    /// The tool and the rule of an open card.
    pub fn raised(&self, turn: &str, tool_use: &str) -> Option<(String, Option<Rule>)> {
        self.lock()
            .get(turn, tool_use)
            .map(|e| (e.tool_name.clone(), e.raised_by))
    }

    /// Whether the tool of an open card is from an MCP server that is not
    /// MARVIN's, whatever it is called. A card that does not say it counts as one.
    pub fn from_foreign_server(&self, turn: &str, tool_use: &str) -> bool {
        self.lock().get(turn, tool_use).is_some_and(|e| {
            let own = e
                .payload
                .as_ref()
                .is_some_and(|p| p["foreignServer"] == false);
            e.tool_name.starts_with("mcp__") && !own
        })
    }

    /// False when there is no such card.
    pub fn resolve(&self, turn: &str, tool_use: &str, result: PermissionResult) -> bool {
        let entry = self.lock().take(turn, tool_use, None);
        match entry {
            Some(entry) => {
                entry.finish(Some(result));
                true
            }
            None => false,
        }
    }

    /// Every card of the turn is denied.
    pub fn clear(&self, turn: &str) {
        let cards = self.lock().turns.remove(turn);
        for entry in cards.into_iter().flatten() {
            entry.finish(Some(denial(ABORTED_MESSAGE)));
        }
    }
}
