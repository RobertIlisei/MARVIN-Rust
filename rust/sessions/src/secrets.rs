//! The secret shapes a transcript never keeps, the same list in the same order
//! as `session.ts`, and the lone-surrogate scrub.

use std::borrow::Cow;
use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;
use serde_json::{Map, Value};

const REDACTED: &str = "[REDACTED]";

enum Pattern {
    Plain(Regex),
    /// `(?<![…])` in front: the class of characters that may not precede.
    After(fn(char) -> bool, Regex),
    /// The password of `scheme://user:password@host`: lookarounds by hand.
    Password,
}

fn alnum(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn word_or_dash(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// JavaScript's `\s`, inside a class.
const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

static PATTERNS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    // INFALLIBLE: constant patterns; every test of this module compiles them.
    #[allow(clippy::unwrap_used)]
    let re = |p: &str| Regex::new(p).unwrap();
    let gap = format!(r"(?:[{WS}]|\\+[nrt]|[0-9]{{1,6}}(?:\t|\\+t|→))*");
    let pem = format!(
        "-----BEGIN [A-Z ]*PRIVATE KEY-----(?:{gap}(?:Proc-Type|DEK-Info): [A-Za-z0-9_,-]+)*(?:{gap}[A-Za-z0-9+/]{{40,}}={{0,2}})*(?:{gap}(?:[A-Za-z0-9+/]{{1,64}}={{0,2}}{gap})?-----END [A-Z ]*PRIVATE KEY-----)?"
    );
    use Pattern::{After, Plain};
    vec![
        Plain(re("sk-ant-[a-zA-Z0-9_-]{20,}")),
        After(alnum, re("sk-(?:proj|svcacct|admin)-[a-zA-Z0-9_-]{24,}")),
        After(
            alnum,
            re("sk-[a-zA-Z0-9_-]{0,200}T3BlbkFJ[a-zA-Z0-9_-]{16,}"),
        ),
        After(alnum, re("sk-or-v1-[a-f0-9]{32,}")),
        Plain(re("[sr]k_(?:org_)?(?:live|test)_[a-zA-Z0-9]{20,}")),
        Plain(re("pk_live_[a-zA-Z0-9]{20,}")),
        Plain(re("whsec_[a-zA-Z0-9+/]{24,}={0,2}")),
        Plain(re("ghp_[a-zA-Z0-9]{30,}")),
        Plain(re("gho_[a-zA-Z0-9]{30,}")),
        Plain(re("ghu_[a-zA-Z0-9]{30,}")),
        Plain(re("ghs_[a-zA-Z0-9]{30,}")),
        Plain(re("ghr_[a-zA-Z0-9]{30,}")),
        Plain(re("github_pat_[a-zA-Z0-9_]{30,}")),
        After(
            alnum,
            re(
                r"(?:glpat|gldt|glrtr?|glcbt|gljsrt|glptt|glft|glimt|glagent|glwt|gloas|glsoat|glffct|glhcat)-[a-zA-Z0-9_-]{20,}(?:\.[a-zA-Z0-9_-]+)*",
            ),
        ),
        Plain(re("_gitlab_session=[a-f0-9]{32,}")),
        After(word_or_dash, re("AIza[a-zA-Z0-9_-]{35}")),
        Plain(re(r"(?-u:\b)A[KS]IA[A-Z0-9]{16}(?-u:\b)")),
        Plain(re("xox[abprs]-[a-zA-Z0-9-]{10,}")),
        Plain(re(
            r"(?-u:\b)eyJ[a-zA-Z0-9_-]+\.[a-zA-Z0-9_-]+\.[a-zA-Z0-9_-]{6,}(?-u:\b)",
        )),
        Plain(re(&pem)),
        Pattern::Password,
    ]
});

/// The byte ranges one pattern matches, left to right, as a `/g` replace finds
/// them.
fn matches(pattern: &Pattern, s: &str) -> Vec<(usize, usize)> {
    match pattern {
        Pattern::Plain(re) => re.find_iter(s).map(|m| (m.start(), m.end())).collect(),
        Pattern::After(not_before, re) => {
            let mut out = Vec::new();
            let mut at = 0;
            while let Some(m) = re.find_at(s, at) {
                if s[..m.start()].chars().next_back().is_some_and(*not_before) {
                    // Every one of these starts with an ASCII letter.
                    at = m.start() + 1;
                } else {
                    out.push((m.start(), m.end()));
                    at = m.end();
                }
            }
            out
        }
        Pattern::Password => passwords(s),
    }
}

fn address_char(c: char) -> bool {
    !(js::is_ws(c) || "/?#\"'`<>()\\".contains(c))
}

fn passwords(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut last_end = 0;
    for scheme in memchr::memmem::find_iter(s.as_bytes(), b"://") {
        // The user: at most 256 units, then the colon.
        let mut units = 0;
        let mut colon = None;
        for (i, c) in s[scheme + 3..].char_indices() {
            if c == ':' {
                colon = Some(scheme + 3 + i);
                break;
            }
            units += c.len_utf16();
            if units > 256 || c == '@' || !address_char(c) {
                break;
            }
        }
        let Some(start) = colon.map(|c| c + 1) else {
            continue;
        };
        if start < last_end {
            continue;
        }
        if let Some(end) = password_at(s, start) {
            out.push((start, end));
            last_end = end;
        }
    }
    out
}

/// The end of the password that starts at `start`, if one does.
fn password_at(s: &str, start: usize) -> Option<usize> {
    let rest = &s[start..];
    let named = ["%s", "%d", "%(", "%{", "***", "...", REDACTED];
    if rest.starts_with(['$', '{', '<']) || named.iter().any(|n| rest.starts_with(n)) {
        return None;
    }
    for word in ["password@", "pass@", "token@", "secret@"] {
        if let Some(after) = rest.strip_prefix(word) {
            // `(?![^\s/]*@)`
            let another = after
                .chars()
                .take_while(|c| !js::is_ws(*c) && *c != '/')
                .any(|c| c == '@');
            if !another {
                return None;
            }
        }
    }
    // Greedy: the last `@` within reach that a host follows.
    let mut units = 0;
    let mut end = None;
    for (i, c) in rest.char_indices() {
        if c == '@' && units >= 1 && host_follows(&rest[i + 1..]) {
            end = Some(start + i);
        }
        units += c.len_utf16();
        if units > 256 || !address_char(c) {
            break;
        }
    }
    end
}

/// `(?!sha\d+:)[\w.[$%{<-]`
fn host_follows(after: &str) -> bool {
    if let Some(digits) = after.strip_prefix("sha") {
        let count = digits.bytes().take_while(u8::is_ascii_digit).count();
        if count > 0 && digits.as_bytes().get(count) == Some(&b':') {
            return false;
        }
    }
    after
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || "_.[$%{<-".contains(c))
}

pub fn contains_secret_shape(s: &str) -> bool {
    PATTERNS.iter().any(|p| match p {
        Pattern::Plain(re) => re.is_match(s),
        other => !matches(other, s).is_empty(),
    })
}

pub fn redact_secrets(s: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(s);
    for pattern in PATTERNS.iter() {
        let found = matches(pattern, &out);
        if found.is_empty() {
            continue;
        }
        let mut next = String::with_capacity(out.len());
        let mut from = 0;
        for (start, end) in found {
            next.push_str(&out[from..start]);
            next.push_str(REDACTED);
            from = end;
        }
        next.push_str(&out[from..]);
        out = Cow::Owned(next);
    }
    out
}

/// Every string of a value redacted; keys and shape as they are.
pub fn redact_deep(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::from(redact_secrets(s).into_owned()),
        Value::Array(items) => Value::Array(items.iter().map(redact_deep).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                // Assigning `__proto__` sets no property: the original drops it.
                if k != "__proto__" {
                    out.insert(k.clone(), redact_deep(v));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// A `\uD8xx`…`\uDFxx` escape in serialised JSON becomes `�`; one behind
/// an escaped backslash is text and stays.
pub fn scrub_lone_surrogates(json: &str) -> Cow<'_, str> {
    let b = json.as_bytes();
    let mut out = String::new();
    let mut from = 0;
    for at in memchr::memmem::find_iter(b, b"\\u") {
        let hex = b.get(at + 2..at + 6);
        let surrogate = hex.is_some_and(|h| {
            matches!(h[0], b'd' | b'D')
                && matches!(h[1], b'8' | b'9' | b'a'..=b'f' | b'A'..=b'F')
                && h[2].is_ascii_hexdigit()
                && h[3].is_ascii_hexdigit()
        });
        if !surrogate || b[..at].iter().rev().take_while(|c| **c == b'\\').count() % 2 != 0 {
            continue;
        }
        out.push_str(&json[from..at]);
        out.push_str("\\ufffd");
        from = at + 6;
    }
    if from == 0 {
        return Cow::Borrowed(json);
    }
    out.push_str(&json[from..]);
    Cow::Owned(out)
}
