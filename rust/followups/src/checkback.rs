//! `checkback-guard.ts` (ADR-0055): a promise to check back with nothing armed
//! to keep it is given a wakeup. Text in, text out.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

const MIN_DELAY: f64 = 60.0;
const MAX_DELAY: f64 = 86_400.0;
const DEFAULT_DELAY: i64 = 300;

/// JavaScript's `\s`.
const WS: &str = r"[\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]";

const VERBS: &str = r"continue|resume|pick\s+(?:this|it)\s+up|follow\s+up|check|verify|confirm|validate|re-?run|rerun|run|test|retry|revisit|review|look|kick\s+off|start|finish|complete|wrap\s+up|report|act|react|respond|handle";

const NUMBER: &str = r"[0-9]+(?:\.[0-9]+)?";

/// A pattern of the original: its `\b` is ASCII, its `\s` JavaScript's.
fn js_pattern(source: &str) -> Option<Regex> {
    let source = source.replace(r"\b", r"(?-u:\b)").replace(r"\s", WS);
    Regex::new(&format!("(?i){source}")).ok()
}

static PROMISES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\bi(?:'|’)?ll\s+(?:check|circle|report|come|get)\s+back\b".to_string(),
        r"\b(?:check|circle|report)\s+back\s+(?:in|once|when|after|shortly|soon)\b".to_string(),
        r"\bi(?:'|’)?ll\s+(?:let\s+you\s+know|keep\s+you\s+posted|update\s+you|ping\s+you)\b".to_string(),
        r"\bi(?:'|’)?ll\s+keep\s+an\s+eye\b".to_string(),
        r"\bi(?:'|’)?ll\s+(?:be\s+)?(?:monitor|watch)(?:ing)?\b".to_string(),
        format!(r"\bi(?:'|’)?ll\s+(?:{VERBS})\b[^.!?\n]{{0,90}}\b(?:when|once|after|in)\b"),
        format!(r"\bi(?:'|’)?ll\s+(?:{VERBS})\b[^.!?\n]{{0,90}}\b(?:completion|completes|finishes|exits|terminates|returns)\b"),
        r"\b(?:scheduled|armed|set(?:\s+up)?|queued)\s+(?:an?\s+|the\s+)?(?:check|re-?check|wakeup|wake-?up|reminder|follow-?up|recheck)\b[^.!?\n]{0,90}\b(?:in|for|after)\b".to_string(),
        format!(r"\bi(?:'|’)?ll\s+[^.!?\n]{{0,90}}\bin\s+~?\s*{NUMBER}\s*(?:min|minute|hour|h\b|sec|second)"),
    ]
    .iter()
    .filter_map(|p| js_pattern(p))
    .collect()
});

static DURATION: LazyLock<Option<Regex>> = LazyLock::new(|| {
    js_pattern(&format!(
        r"~?\s*({NUMBER})\s*(sec|secs|seconds?|min|mins|minutes?|hours?|hrs?|hr|h)\b"
    ))
});

/// What a promise waits for: the user (group 1), or anything else.
static WAITS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    js_pattern(
        r"\b(?:when|once|after|as\s+soon\s+as)\s+(you\b)?|\b(?:on|with)\s+(your\s+(?:go|word|ok|okay|approval|signal)\b)",
    )
});

static IN_A_TIME: LazyLock<Option<Regex>> =
    LazyLock::new(|| js_pattern(&format!(r"\bin\s+~?\s*{NUMBER}\s*(?:min|hour|h\b|sec)")));

/// Only the user's word is waited for, and that word starts the next turn.
fn waits_for_the_user(sentence: &str) -> bool {
    let (Some(waits), Some(time)) = (WAITS.as_ref(), IN_A_TIME.as_ref()) else {
        return false;
    };
    let mut waits = waits.captures_iter(sentence).peekable();
    waits.peek().is_some()
        && waits.all(|m| m.get(1).or(m.get(2)).is_some())
        && !time.is_match(sentence)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// The promise sentence, quoted back into the fired turn's prompt.
    pub quote: String,
    pub delay_seconds: i64,
    /// The promise named a time.
    pub has_explicit_delay: bool,
}

/// The first "~N unit" of the text, within the scheduler's bounds.
pub fn parse_delay_seconds(text: &str) -> Option<i64> {
    let m = DURATION.as_ref()?.captures(text)?;
    let n: f64 = m.get(1)?.as_str().parse().ok()?;
    let unit = m.get(2)?.as_str().to_lowercase();
    let per = |u: &str| match u {
        "sec" | "secs" | "second" | "seconds" => Some(1.0),
        "min" | "mins" | "minute" | "minutes" => Some(60.0),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(3600.0),
        _ => None,
    };
    let per = per(&unit).or_else(|| per(unit.strip_suffix('s').unwrap_or(&unit)))?;
    if !n.is_finite() {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    Some((n * per + 0.5).floor().clamp(MIN_DELAY, MAX_DELAY) as i64)
}

fn sentence(text: &str, at: usize) -> &str {
    let before = &text[..at];
    let start = ['.', '\n', '—']
        .iter()
        .filter_map(|c| before.rfind(*c).map(|i| (i, i + c.len_utf8())))
        .max()
        .map_or(0, |(_, after)| after);
    let end = [". ", "\n", "! ", "? "]
        .iter()
        .filter_map(|p| text[at..].find(p).map(|i| at + i))
        .min()
        .unwrap_or(text.len());
    js::trim(text.get(start..end.max(start)).unwrap_or_default())
}

pub fn detect(final_text: &str) -> Option<Detection> {
    if js::len(final_text) < 4 {
        return None;
    }
    let quote = PROMISES
        .iter()
        .flat_map(|re| re.find_iter(final_text))
        .map(|found| sentence(final_text, found.start()))
        .find(|sentence| !waits_for_the_user(sentence))?;
    let parsed = parse_delay_seconds(final_text);
    let quote = if quote.is_empty() {
        js::trim(final_text)
    } else {
        quote
    };
    Some(Detection {
        quote: js::slice_to(quote, 240),
        delay_seconds: parsed.unwrap_or(DEFAULT_DELAY),
        has_explicit_delay: parsed.is_some(),
    })
}

/// A wakeup covers any promise; a background job only one without a time.
pub fn is_covered(detection: &Detection, schedule_wakeup: bool, background_job: bool) -> bool {
    schedule_wakeup || (background_job && !detection.has_explicit_delay)
}

/// The `reason` and `prompt` of the wakeup armed for it.
pub fn wakeup_for(detection: &Detection) -> (String, String) {
    (
        "auto-armed: unbacked check-back promise (ADR-0055)".into(),
        format!(
            "Earlier this session you told the user you would follow up — your words: \"{}\". The wait you set is over. Follow through NOW: check the ACTUAL status of whatever you referenced (the CI run / build / deploy / external task), read the real result, and act on it — fix a failure, confirm success, or tell the user plainly if you genuinely cannot check. Do NOT simply re-promise to check back.",
            detection.quote
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(PROMISES.len(), 9);
        assert!(DURATION.is_some() && WAITS.is_some() && IN_A_TIME.is_some());
    }
}
