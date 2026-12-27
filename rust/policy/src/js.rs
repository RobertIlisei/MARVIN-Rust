//! The pieces of JavaScript the original relies on: its regex dialect, `trim`,
//! `\s`, UTF-16 `length` / `slice`, and the places where it throws.

use std::fmt::Write as _;

use regex::Regex;

/// The original throws here (a JavaScript `TypeError` or `RangeError`), so the
/// tool call never runs. Every caller must treat this as a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MARVIN could not read this command, so it was not run.")
    }
}

impl std::error::Error for Unreadable {}

/// Most elements JavaScript can spread into one `push(...)` before it throws.
pub(crate) const SPREAD_LIMIT: usize = 100_000;

/// What `\s` matches in JavaScript. Rust's own `\s` adds U+0085 and lacks U+FEFF.
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

const SPACES: &str =
    r"\t-\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";

pub(crate) fn trim(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `s.split(/\s+/)`: empty strings at both ends are kept.
pub(crate) fn split_spaces(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut in_run) = (0, false);
    for (i, c) in s.char_indices() {
        if is_space(c) {
            if !in_run {
                out.push(&s[start..i]);
                in_run = true;
            }
        } else if in_run {
            start = i;
            in_run = false;
        }
    }
    out.push(if in_run { "" } else { &s[start..] });
    out
}

/// `s.length`.
pub(crate) fn len16(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)`. A surrogate pair cut in half becomes U+FFFD, which is what
/// the half turns into as soon as the string is written as UTF-8.
pub(crate) fn head16(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        if units >= n {
            break;
        }
        units += c.len_utf16();
        out.push(if units > n { '\u{fffd}' } else { c });
    }
    out
}

/// A JavaScript regex source (no flags) as a Rust regex with the same meaning:
/// `\s \S \w \d \b` and `.` are JavaScript's. Lookaround and backreferences are
/// rewritten by hand at each place, and `/i` patterns run on lowercased text.
pub(crate) fn re(source: &str) -> Regex {
    let mut out = String::with_capacity(source.len() * 2);
    let mut chars = source.chars();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') if in_class => out.push_str(SPACES),
                Some('s') => {
                    let _ = write!(out, "[{SPACES}]");
                }
                Some('S') => {
                    let _ = write!(out, "[^{SPACES}]");
                }
                Some('w') if in_class => out.push_str("0-9A-Za-z_"),
                Some('w') => out.push_str("[0-9A-Za-z_]"),
                Some('d') if in_class => out.push_str("0-9"),
                Some('d') => out.push_str("[0-9]"),
                Some('b') => out.push_str(r"(?-u:\b)"),
                Some(e) => {
                    out.push('\\');
                    out.push(e);
                }
                None => out.push('\\'),
            },
            '.' if !in_class => out.push_str(r"[^\n\r\x{2028}\x{2029}]"),
            '[' if !in_class => {
                in_class = true;
                out.push('[');
            }
            // Literal in a JavaScript class, an operator in a Rust one.
            '[' | '&' | '~' if in_class => {
                out.push('\\');
                out.push(c);
            }
            ']' => {
                in_class = false;
                out.push(']');
            }
            _ => out.push(c),
        }
    }
    // INFALLIBLE: every pattern is a constant of this crate and each one is run by the tests.
    #[allow(clippy::expect_used)]
    Regex::new(&out).expect("constant pattern")
}

/// A lazily compiled [`re`].
macro_rules! js_re {
    ($source:expr) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::js::re($source));
        &*RE
    }};
}
pub(crate) use js_re;

/// `String(value)`; an absent value is `undefined`.
pub(crate) fn to_string(value: Option<&serde_json::Value>) -> String {
    use serde_json::Value;
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{f:.0}"),
            _ => n.to_string(),
        },
        Some(Value::Array(a)) => {
            let parts: Vec<String> = a
                .iter()
                .map(|v| {
                    if v.is_null() {
                        String::new()
                    } else {
                        to_string(Some(v))
                    }
                })
                .collect();
            parts.join(",")
        }
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}
