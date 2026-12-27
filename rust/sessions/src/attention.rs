//! `session-attention.ts`: the two silent stops, a question in prose and a
//! refusal by the chain cap.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

use crate::ending::{Ending, classify_turn_ending};

pub const ATTENTION_EXCERPT_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised {
    /// `prose-question` or `chain-cap`.
    pub kind: &'static str,
    pub excerpt: String,
    pub turn_id: String,
}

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

pub fn decide_attention(facts: &Facts) -> Option<Raised> {
    // A refusal outranks a question from the same turn.
    if let Some(refused) = &facts.chain_cap {
        let what = if refused.job {
            "background job"
        } else {
            "wakeup"
        };
        return Some(Raised {
            kind: "chain-cap",
            excerpt: cap(&format!(
                "Refused a {what} by the chain cap: {}",
                refused.label
            )),
            turn_id: facts.turn_id.to_string(),
        });
    }
    if facts.prose_question_off
        || facts.asked_user_question
        || facts.scope_met
        || facts.waiting_on_own
    {
        return None;
    }
    // Only the last paragraph is the turn's ending.
    let last = last_paragraph(facts.final_text);
    matches!(
        classify_turn_ending(last),
        Ending::Asked | Ending::BlockedOnHuman
    )
    .then(|| Raised {
        kind: "prose-question",
        excerpt: cap(last),
        turn_id: facts.turn_id.to_string(),
    })
}
