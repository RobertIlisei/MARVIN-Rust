//! `transient-errors.ts`: which failed turns are worth continuing by themselves.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

type Patterns = LazyLock<Vec<(&'static str, Regex)>>;

#[allow(clippy::unwrap_used)] // the patterns are constants, compiled by a test
fn compile(sources: &[&'static str], insensitive: bool) -> Vec<(&'static str, Regex)> {
    sources
        .iter()
        .map(|source| {
            // JavaScript's `\b` and `\d` are ASCII ones.
            let pattern = source.replace(r"\b", r"(?-u:\b)").replace(r"\d", "[0-9]");
            let flag = if insensitive { "(?i)" } else { "" };
            (*source, Regex::new(&format!("{flag}{pattern}")).unwrap())
        })
        .collect()
}

static TRANSIENT: Patterns = LazyLock::new(|| {
    compile(
        &[
            "stream idle timeout",
            "partial response received",
            "socket hang ?up",
            r"\bECONNRESET\b",
            r"\bECONNREFUSED\b",
            r"\bETIMEDOUT\b",
            r"\bEPIPE\b",
            r"\bENETDOWN\b",
            r"\bENOTFOUND\b",
            "fetch failed",
            "network (?:error|timeout)",
            "request timed? ?out",
            r"\b(?:429|5\d{2})\b.*\b(?:error|status)\b|\b(?:error|status)\b.*\b(?:429|5\d{2})\b",
            r"\boverloaded\b",
            "rate.?limit",
            "service unavailable",
            "bad gateway",
            "gateway timeout",
            "connection (?:closed|reset|error)",
            "ended this turn while work was still running",
        ],
        true,
    )
});

static TERMINAL: Patterns = LazyLock::new(|| {
    let mut all = compile(
        &[
            "prompt is too long",
            "context (?:length|window) exceeded",
            "too many tokens",
            r"\babort(?:ed|error)?\b",
            "cancell?ed by user",
            "user (?:cancelled|canceled|stopped)",
        ],
        true,
    );
    all.extend(compile(&[r"\b401\b|\b403\b"], false));
    all.extend(compile(
        &[
            "unauthori[sz]ed",
            "authentication (?:failed|error)",
            "invalid api key",
            "permission denied",
            "credit balance is too low",
            "quota exceeded",
        ],
        true,
    ));
    all
});

#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub transient: bool,
    pub reason: String,
}

fn verdict(transient: bool, reason: impl Into<String>) -> Verdict {
    Verdict {
        transient,
        reason: reason.into(),
    }
}

pub fn classify(message: &str) -> Verdict {
    let text = js::trim(message);
    if text.is_empty() {
        return verdict(false, "empty error message");
    }
    if let Some((source, _)) = TERMINAL.iter().find(|(_, p)| p.is_match(text)) {
        return verdict(false, format!("terminal:{source}"));
    }
    if let Some((source, _)) = TRANSIENT.iter().find(|(_, p)| p.is_match(text)) {
        return verdict(true, format!("transient:{source}"));
    }
    verdict(false, "unrecognised — treated as terminal")
}

pub const MAX_AUTO_CONTINUES: i64 = 3;

pub fn delay_seconds(attempt: i64) -> i64 {
    [60, 180, 420][attempt.clamp(0, 2) as usize]
}

pub fn continue_prompt(error: &str, attempt: i64) -> String {
    format!(
        "[auto-continue {attempt}/{MAX_AUTO_CONTINUES}] The previous turn ended on an interruption, not on a decision: {}\n\nPick up exactly where you left off. Check what actually landed before redoing anything — the interrupted turn may have completed some of its work. Do not restart the task from the beginning, and do not treat this as a new instruction.",
        js::slice_to(error, 200)
    )
}
