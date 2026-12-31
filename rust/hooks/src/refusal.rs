//! Which of MARVIN's rules a refusal comes from, read back from its text. The
//! words are the ones the rules refuse with, so a new wording is known at once.

use crate::texts;

/// One of MARVIN's own refusals, as the result of the call carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The rule's name; none for a rule of the user's, or one in their words.
    pub gate: Option<&'static str>,
    /// Trying again does not lift it.
    pub always: bool,
}

const TEXTS: [(Option<&str>, &str); 14] = [
    // First: a rule of the user's may quote any of the others.
    (None, texts::PRACTICE_DENY),
    (Some("graphify-first"), texts::GRAPH_FIRST),
    (Some("graph-drift"), texts::DRIFT_DENY),
    (Some("graph-pointer"), texts::GP_MSG),
    (Some("ship-review"), texts::SHIP_DENY),
    (Some("ship-impact"), texts::IMPACT_DENY),
    (Some("plan-spine"), texts::SPINE_DENY),
    (Some("skills-first"), texts::FIRST_DENY),
    (Some("skills-first"), texts::PROFILE_DENY),
    (Some("advisor-on-adr-trigger"), texts::ADVISOR_ADR),
    (Some("advisor-verdict"), texts::ADVISOR_REJECT),
    (Some("advisor-verdict"), texts::RECONSULT),
    (Some("search-stdin"), texts::SEARCH_STDIN),
    (Some("numbered-files"), texts::NUMBERED_DENY),
];

/// The first words of a text that no call fills in.
fn fixed(text: &str) -> &str {
    text.split('\u{1}')
        .map(str::trim)
        .find(|part| !part.is_empty())
        .unwrap_or(text)
}

/// What refused the call with this result, when one of MARVIN's rules did.
pub fn refusal_of(result: &str) -> Option<Refusal> {
    let always = result.contains(crate::brake::EVERY_TIME);
    let known = TEXTS.iter().find(|(_, t)| result.contains(fixed(t)));
    match known {
        Some((gate, _)) => Some(Refusal {
            gate: *gate,
            always,
        }),
        None => always.then_some(Refusal { gate: None, always }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::fill;

    #[test]
    fn every_refusal_is_known_by_its_text() {
        for (gate, text) in TEXTS {
            assert!(fixed(text).len() >= 12, "{text}");
            let places = text.matches('\u{1}').count();
            let said = fill(text, &vec!["src/a.ts"; places]);
            let said = format!("PreToolUse:Bash hook error: {said}");
            let want = Refusal {
                gate,
                always: false,
            };
            assert_eq!(refusal_of(&said), Some(want), "{said}");
            let always = format!("{said}{}", crate::brake::every_time("Run it."));
            assert!(refusal_of(&always).is_some_and(|r| r.always), "{said}");
        }
        let own = format!("Ask me first.{}", crate::brake::every_time("Ask."));
        assert!(refusal_of(&own).is_some_and(|r| r.gate.is_none()));
        assert_eq!(refusal_of("error: no such file"), None);
    }

    /// A text that refuses and is missing above would read as a failed command.
    #[test]
    fn no_refusal_is_missing() {
        let own = include_str!("refusal.rs");
        let names = include_str!("texts.rs")
            .lines()
            .filter_map(|l| l.strip_prefix("pub(crate) const ")?.split_once(':'))
            .map(|(name, _)| name)
            .filter(|name| name.ends_with("_DENY"));
        let missing: Vec<&str> = names
            .filter(|name| !own.contains(&format!("texts::{name})")))
            .collect();
        assert_eq!(missing, [] as [&str; 0]);
    }
}
