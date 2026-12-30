//! A regular expression a rule carries, read the way `new RegExp` reads it.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

const COMPILED_MAX: usize = 256;
const LINEAR_BYTES: usize = 1 << 20;

const WORD: &str = "0-9A-Za-z_";
const SPACES: &str =
    r"\t-\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";

pub enum Pattern {
    Plain(regex::Regex),
    /// Lookaround or a backreference: the backtracking engine.
    Fancy(Box<fancy_regex::Regex>),
}

impl Pattern {
    /// `None` where the pattern is not one (the original's rule never fires).
    pub fn new(source: &str, dot_all: bool) -> Option<Pattern> {
        if let Ok(re) = regex::Regex::new(&translate(source, dot_all, false)) {
            return Some(Pattern::Plain(re));
        }
        fancy_regex::Regex::new(&translate(source, dot_all, true))
            .ok()
            .map(|re| Pattern::Fancy(Box::new(re)))
    }

    /// `.test(text)`. A search that gives up counts as a match: the rule it
    /// belongs to is one that restricts.
    pub fn test(&self, text: &str) -> bool {
        match self {
            Pattern::Plain(re) => re.is_match(text),
            Pattern::Fancy(re) => re.is_match(text).unwrap_or(true),
        }
    }
}

/// Compiled patterns are few and asked for at every tool call.
pub fn cached(source: &str, dot_all: bool) -> Option<Arc<Pattern>> {
    type Compiled = HashMap<(String, bool), Option<Arc<Pattern>>>;
    static COMPILED: LazyLock<Mutex<Compiled>> = LazyLock::new(Mutex::default);
    let key = (source.to_string(), dot_all);
    let mut cache = COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = cache.get(&key) {
        return found.clone();
    }
    if cache.len() >= COMPILED_MAX {
        cache.clear();
    }
    let made = Pattern::new(source, dot_all).map(Arc::new);
    cache.insert(key, made.clone());
    made
}

/// Whether the engine without backtracking takes it, at a modest size.
pub fn is_linear(source: &str) -> bool {
    regex::RegexBuilder::new(&translate(source, true, false))
        .size_limit(LINEAR_BYTES)
        .build()
        .is_ok()
}

/// `{n}`, `{n,}` or `{n,m}` starting at `rest`.
fn is_quantifier(rest: &[char]) -> bool {
    let mut i = 0;
    let digits = |i: &mut usize| {
        let from = *i;
        while rest.get(*i).is_some_and(char::is_ascii_digit) {
            *i += 1;
        }
        *i > from
    };
    if !digits(&mut i) {
        return false;
    }
    if rest.get(i) == Some(&',') {
        i += 1;
        digits(&mut i);
    }
    rest.get(i) == Some(&'}')
}

fn translate(source: &str, dot_all: bool, fancy: bool) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::new();
    let mut class = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        i += 1;
        match c {
            '\\' => {
                let Some(&e) = chars.get(i) else {
                    out.push('\\');
                    break;
                };
                i += 1;
                match e {
                    's' if class => out.push_str(SPACES),
                    's' => out.push_str(&format!("[{SPACES}]")),
                    'S' => out.push_str(&format!("[^{SPACES}]")),
                    'w' if class => out.push_str(WORD),
                    'w' => out.push_str(&format!("[{WORD}]")),
                    'W' => out.push_str(&format!("[^{WORD}]")),
                    'd' if class => out.push_str("0-9"),
                    'd' => out.push_str("[0-9]"),
                    'D' => out.push_str("[^0-9]"),
                    'b' if class => out.push_str(r"\x08"),
                    'b' if fancy => out.push_str(&format!(
                        "(?:(?<=[{WORD}])(?![{WORD}])|(?<![{WORD}])(?=[{WORD}]))"
                    )),
                    'b' => out.push_str(r"(?-u:\b)"),
                    'B' if fancy => out.push_str(&format!(
                        "(?:(?<=[{WORD}])(?=[{WORD}])|(?<![{WORD}])(?![{WORD}]))"
                    )),
                    'B' => out.push_str(r"(?-u:\B)"),
                    'n' | 't' | 'r' | 'f' | 'v' => {
                        out.push('\\');
                        out.push(e);
                    }
                    '0' => out.push_str(r"\x00"),
                    'x' | 'u' => {
                        let want = if e == 'x' { 2 } else { 4 };
                        let hex: String = chars.iter().skip(i).take(want).collect();
                        if hex.len() == want && hex.chars().all(|h| h.is_ascii_hexdigit()) {
                            out.push_str(&format!(r"\x{{{hex}}}"));
                            i += want;
                        } else {
                            out.push(e);
                        }
                    }
                    '1'..='9' | 'k' => {
                        out.push('\\');
                        out.push(e);
                    }
                    e if e.is_ascii_alphanumeric() => out.push(e),
                    e => out.push_str(&regex::escape(e.encode_utf8(&mut [0; 4]))),
                }
            }
            '.' if !class => out.push_str(if dot_all {
                "(?s:.)"
            } else {
                r"[^\n\r\x{2028}\x{2029}]"
            }),
            '[' if !class => {
                // `[]` matches nothing and `[^]` anything.
                if chars.get(i) == Some(&']') {
                    out.push_str(r"[^\s\S]");
                    i += 1;
                } else if chars.get(i) == Some(&'^') && chars.get(i + 1) == Some(&']') {
                    out.push_str(r"[\s\S]");
                    i += 2;
                } else {
                    class = true;
                    out.push('[');
                    if chars.get(i) == Some(&'^') {
                        out.push('^');
                        i += 1;
                    }
                }
            }
            '[' | '&' | '~' if class => {
                out.push('\\');
                out.push(c);
            }
            ']' if class => {
                class = false;
                out.push(']');
            }
            '{' if !class && !is_quantifier(chars.get(i..).unwrap_or_default()) => {
                out.push_str(r"\{");
            }
            _ => out.push(c),
        }
    }
    out
}
