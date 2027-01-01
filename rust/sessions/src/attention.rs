//! The two silent stops, a question in prose and the limit of automatic turns.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;
use serde_json::{Value, json};

use crate::ending::{Ending, classify_turn_ending};
use crate::meta::Meta;

pub const ATTENTION_EXCERPT_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised {
    /// `prose-question` or `chain-cap`.
    pub kind: &'static str,
    pub excerpt: String,
    pub turn_id: String,
    /// Of a `chain-cap`: `refused` (a job or wakeup), `limit` (the last
    /// automatic turn ended with plan steps open) or `dropped` (a wakeup that
    /// never found the tab free).
    pub reason: Option<&'static str>,
}

impl Raised {
    /// The item on the session's record.
    pub fn record(&self, at_ms: i64) -> Value {
        let mut item = json!({
            "kind": self.kind,
            "excerpt": self.excerpt,
            "turnId": self.turn_id,
            "since": js::iso(at_ms),
        });
        if let Some(reason) = self.reason {
            item["reason"] = reason.into();
        }
        item
    }
}

/// Where a `chain-cap` waits while the tab does work of its own.
pub const ASIDE: &str = "pausedAside";

/// A patch of the session's record.
pub type Patch = Vec<(&'static str, Option<Value>)>;

/// The job or wakeup the chain cap turned away.
#[derive(Debug, Clone)]
pub struct ChainCapRefusal {
    pub job: bool,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct Facts<'a> {
    pub turn_id: &'a str,
    pub final_text: &'a str,
    pub asked_user_question: bool,
    pub scope_met: bool,
    /// The session has a job or wakeup of its own pending.
    pub waiting_on_own: bool,
    pub chain_cap: Option<ChainCapRefusal>,
    /// `builtin:prose-question` is switched off.
    pub prose_question_off: bool,
    /// No automatic turn may follow this one.
    pub at_limit: bool,
    /// The plan's open steps, or none without a plan.
    pub plan_open: Option<u64>,
}

static BLANK_LINE: LazyLock<Regex> = LazyLock::new(|| {
    let ws = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";
    // INFALLIBLE: a constant pattern the tests compile.
    #[allow(clippy::unwrap_used)]
    Regex::new(&format!(r"\n[{ws}]*\n")).unwrap()
});

fn last_paragraph(text: &str) -> &str {
    js::trim(BLANK_LINE.split(js::trim(text)).last().unwrap_or_default())
}

fn cap(text: &str) -> String {
    if js::len(text) > ATTENTION_EXCERPT_MAX {
        format!("{}…", js::slice_to(text, ATTENTION_EXCERPT_MAX - 1))
    } else {
        text.to_string()
    }
}

fn paused(reason: &'static str, turn_id: &str, excerpt: &str) -> Raised {
    Raised {
        kind: "chain-cap",
        excerpt: cap(excerpt),
        turn_id: turn_id.to_string(),
        reason: Some(reason),
    }
}

/// The item for a wakeup the engine gave up on.
pub fn dropped(label: &str, turn_id: &str, at_ms: i64) -> Value {
    let what = format!("Given up because the tab stayed busy: “{label}”");
    paused("dropped", turn_id, &what).record(at_ms)
}

/// Where that item goes: behind the running turn, or to the user at once. None:
/// something waits there already.
pub fn drop_patch(item: Value, busy: bool, meta: &Meta) -> Option<(&'static str, Option<Value>)> {
    let key = if busy { ASIDE } else { "attention" };
    let taken = meta.get(key).is_some_and(|held| !held.is_null());
    (!taken).then_some((key, Some(item)))
}

pub fn decide_attention(facts: &Facts) -> Option<Raised> {
    // A refusal outranks a question from the same turn.
    if let Some(refused) = &facts.chain_cap {
        let what = if refused.job {
            "background job"
        } else {
            "wakeup"
        };
        let what = format!("Not started: the {what} “{}”", refused.label);
        return Some(paused("refused", facts.turn_id, &what));
    }
    if facts.scope_met || facts.waiting_on_own {
        return None;
    }
    // Only the last paragraph is the turn's ending.
    let last = last_paragraph(facts.final_text);
    if !facts.prose_question_off
        && !facts.asked_user_question
        && matches!(
            classify_turn_ending(last),
            Ending::Asked | Ending::BlockedOnHuman
        )
    {
        return Some(Raised {
            kind: "prose-question",
            excerpt: cap(last),
            turn_id: facts.turn_id.to_string(),
            reason: None,
        });
    }
    (facts.at_limit && facts.plan_open.is_some_and(|open| open > 0)).then(|| {
        let what = "The last automatic turn ended with plan steps open.";
        paused("limit", facts.turn_id, what)
    })
}

/// What a turn's end leaves for the user. An item kept `aside` comes back as it
/// was, once the tab has nothing of its own pending and its work is not done.
pub fn settle(facts: &Facts, aside: Option<&Value>, at_ms: i64) -> Patch {
    let raised = decide_attention(facts).map(|r| (r.reason, r.record(at_ms)));
    if let Some((Some("refused") | None, item)) = raised {
        return vec![("attention", Some(item)), (ASIDE, None)];
    }
    let done = facts.scope_met || facts.plan_open == Some(0);
    if done {
        return vec![(ASIDE, None)];
    }
    let of_the_limit = || {
        let free = Facts {
            waiting_on_own: false,
            ..facts.clone()
        };
        let raised = decide_attention(&free).filter(|r| r.reason.is_some());
        raised.map(|r| r.record(at_ms))
    };
    let item = aside.cloned().or_else(of_the_limit);
    if facts.waiting_on_own {
        return vec![(ASIDE, item)];
    }
    let mut patch = vec![(ASIDE, None)];
    if item.is_some() {
        patch.push(("attention", item));
    }
    patch
}
