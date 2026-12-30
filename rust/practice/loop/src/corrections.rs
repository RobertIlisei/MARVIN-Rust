//! ADR-0156 rule 6: a short instruction the user typed again and again. Plain
//! patterns, so it misses more than it finds, and it never guesses.

use std::sync::LazyLock;

use marvin_base::js;
use marvin_sessions::secrets::contains_secret_shape;
use regex::Regex;

const MESSAGE_MAX: usize = 200;
const WORDS: std::ops::RangeInclusive<usize> = 3..=16;

/// Words that point into the conversation: what follows is not meant for good.
const POINTING: [&str; 22] = [
    "this", "that", "it", "its", "these", "those", "them", "now", "yet", "today", "tomorrow",
    "again", "above", "below", "here", "there", "still", "anymore", "mind", "worry", "sorry",
    "bother",
];

/// `None` for a pattern that does not compile; a test asks for each.
fn re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}
static OPENING: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"^(?:(?:no|please|and|also|hey|ok|again)[,:]? +)+"));
static RULE: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"^(?:never|always|do not|avoid) [a-z0-9]"));
static ONE_NOT_OTHER: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"^(?:use|run|call|write|put|keep|name|prefer) [^ ].* not [^ ]"));

/// The words that are compared: small letters, no quotes, one way to say "not".
fn normalised(sentence: &str) -> String {
    let lower = sentence.to_lowercase().replace('’', "'");
    let plain: String = lower
        .chars()
        .filter(|c| !matches!(c, '`' | '"' | '“' | '”' | '*'))
        .collect();
    let mut s = format!("{} ", js::trim(&js::collapse_ws(&plain)));
    if let Some(opening) = OPENING.as_ref() {
        s = opening.replace(&s, "").into_owned();
    }
    for (from, to) in [
        ("don't ", "do not "),
        (", not ", " not "),
        (" instead of ", " not "),
        (" rather than ", " not "),
        (" and not ", " not "),
        (" please ", " "),
    ] {
        s = s.replace(from, to);
    }
    let s = js::trim(&s).trim_end_matches([',', ':', '!', '.', ' ']);
    s.to_string()
}

fn slug(words: &str) -> String {
    let mut out = String::new();
    for c in words.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    js::slice_to(out.trim_matches('-'), 80)
}

/// The standing instructions of one typed message: a stable name for each, and
/// the user's own words.
pub fn corrections(message: &str) -> Vec<(String, String)> {
    let message = js::trim(message);
    let long = js::len(message) > MESSAGE_MAX;
    if long || message.contains("```") || message.contains('?') || contains_secret_shape(message) {
        return Vec::new();
    }
    let mut out: Vec<(String, String)> = Vec::new();
    // A dot inside a name (`config.yml`, `v1.2`) does not end a sentence.
    let marked = message.replace(". ", ".\n").replace("! ", "!\n");
    for sentence in marked.split(['\n', ';']) {
        let words = normalised(sentence);
        let list: Vec<&str> = words.split(' ').collect();
        let is =
            |shape: &LazyLock<Option<Regex>>| shape.as_ref().is_some_and(|re| re.is_match(&words));
        if !WORDS.contains(&list.len())
            || list
                .iter()
                .any(|w| POINTING.contains(&w.trim_matches([',', ':', '(', ')'])))
            || !(is(&RULE) || is(&ONE_NOT_OTHER))
        {
            continue;
        }
        let name = slug(&words);
        if name.is_empty() || out.iter().any(|(n, _)| *n == name) {
            continue;
        }
        out.push((name, own_words(sentence)));
    }
    out
}

/// The sentence as it was typed, without what opened or ended it.
fn own_words(sentence: &str) -> String {
    let one = js::trim(&js::collapse_ws(sentence)).to_string();
    let lower = one.to_ascii_lowercase();
    let from = OPENING
        .as_ref()
        .and_then(|re| re.find(&lower))
        .map_or(0, |m| m.end());
    let rest = one.get(from..).unwrap_or(&one);
    rest.trim_end_matches(['.', '!', ',', ' ']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        for shape in [&OPENING, &RULE, &ONE_NOT_OTHER] {
            assert!(shape.is_some());
        }
    }

    #[test]
    fn one_wish_in_other_words_has_one_name() {
        let name = |m: &str| corrections(m).first().map(|c| c.0.clone());
        for m in [
            "Use pnpm, not npm.",
            "no, please use `pnpm` instead of npm",
            "use pnpm rather than npm!",
        ] {
            assert_eq!(name(m).as_deref(), Some("use-pnpm-not-npm"), "{m}");
        }
        assert_eq!(
            name("Don't edit config.yml by hand. Thanks!").as_deref(),
            Some("do-not-edit-config-yml-by-hand")
        );
        assert_eq!(name("use the other branch"), None);
        assert_eq!(name("do not commit"), Some("do-not-commit".into()));
    }
}
