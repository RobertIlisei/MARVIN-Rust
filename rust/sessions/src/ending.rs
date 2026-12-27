//! How a turn's closing text reads: the scope-met marker
//! (`workflow-guard.ts`) and the ending classifier (`practice-extractors.ts`).

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

pub const SCOPE_MET_SENTINEL: &str = "<!-- marvin:scope-met -->";

const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

fn constant(pattern: &str) -> Regex {
    // INFALLIBLE: constant patterns, each compiled by this module's tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

// Matched against ASCII-lowercased text: the `i` flag without `u` folds no more.
static NOT_MET: LazyLock<Regex> = LazyLock::new(|| {
    let s = format!("[{WS}]");
    constant(&format!(
        r"\*\*{s}*(?:scope (?:is )?not(?: yet)? met|not scope met|not done(?: yet)?)(?-u:\b)|(?-u:\b)scope (?:is |has )?(?:not|n[o']t)(?: yet)? (?:been )?met(?-u:\b)|(?-u:\b)scope isn['’]t(?: yet)? met(?-u:\b)"
    ))
});
static BACKGROUND: LazyLock<Regex> = LazyLock::new(|| {
    constant("wakeup|background job|pick back up automatically|polling|watching (for|the|it)")
});
static BLOCKED: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        "waiting on you|waiting for you|let me know when|once (that|it)'?s (pushed|merged|approved|done)|needs? your (go-ahead|review|approval|read|sign-off|audit)|your call|before i touch|i('| wi)ll wait for your|when you('|')?ve|after you (push|merge|approve|review)|blocked on you|i'll check with you before|wait for your go-ahead",
    )
});
static ASKED: LazyLock<Regex> =
    LazyLock::new(|| constant("want me to|approve to|should i |or handle a subset|shall i "));

pub fn states_scope_not_met(text: &str) -> bool {
    NOT_MET.is_match(&text.to_ascii_lowercase())
}

/// The marker counts only when the text doesn't say the opposite.
pub fn has_scope_met(text: &str) -> bool {
    text.contains(SCOPE_MET_SENTINEL) && !states_scope_not_met(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Background,
    BlockedOnHuman,
    Asked,
    ScopeMet,
    ScopeNotMet,
    Stopped,
    Empty,
}

impl Ending {
    pub fn as_str(self) -> &'static str {
        match self {
            Ending::Background => "background",
            Ending::BlockedOnHuman => "blocked-on-human",
            Ending::Asked => "asked",
            Ending::ScopeMet => "scope-met",
            Ending::ScopeNotMet => "scope-not-met",
            Ending::Stopped => "stopped",
            Ending::Empty => "empty",
        }
    }
}

pub fn classify_turn_ending(last_text: &str) -> Ending {
    let e = last_text.to_lowercase();
    if js::trim(last_text).is_empty() {
        return Ending::Empty;
    }
    if states_scope_not_met(last_text) {
        Ending::ScopeNotMet
    } else if has_scope_met(last_text) || last_text.to_ascii_lowercase().contains("**scope met:**")
    {
        Ending::ScopeMet
    } else if BACKGROUND.is_match(&e) {
        Ending::Background
    } else if BLOCKED.is_match(&e) {
        Ending::BlockedOnHuman
    } else if js::trim_end(last_text).ends_with('?') || ASKED.is_match(&e) {
        Ending::Asked
    } else {
        Ending::Stopped
    }
}
