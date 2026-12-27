//! One line of the program's output, read as the original reads it. The program
//! writes what `JSON.stringify` writes and the SDK reads it with `JSON.parse`,
//! which takes things a strict reader refuses: half a surrogate pair, deep
//! nesting, numbers past the largest, bytes that are no UTF-8.

use serde_json::{Map, Value};

/// Deeper than any tool input, and shallow enough for the stack.
const MAX_DEPTH: usize = 512;

pub(crate) enum Line {
    Object(String, Map<String, Value>),
    /// Nothing of the protocol; the SDK passes over it too.
    Other,
    /// It looks like a message and cannot be read. Carries the text.
    Unreadable(String),
}

pub(crate) fn read(bytes: &[u8]) -> Line {
    let strict = std::str::from_utf8(bytes)
        .ok()
        .map(|t| t.trim_end_matches('\r'))
        .and_then(|t| Some((t, serde_json::from_str::<Value>(t).ok()?)));
    if let Some((text, value)) = strict {
        return object(text.to_owned(), value);
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if !text.starts_with('{') {
        return Line::Other;
    }
    match mend(text).and_then(|mended| Some((deep(&mended)?, mended))) {
        Some((value, mended)) => object(mended, value),
        None => Line::Unreadable(text.to_owned()),
    }
}

fn object(text: String, value: Value) -> Line {
    match value {
        Value::Object(map) => Line::Object(text, map),
        _ => Line::Other,
    }
}

fn deep(text: &str) -> Option<Value> {
    let mut reader = serde_json::Deserializer::from_str(text);
    reader.disable_recursion_limit();
    let mut values = reader.into_iter::<Value>();
    let value = values.next()?.ok()?;
    values.next().is_none().then_some(value)
}

/// Half a surrogate pair becomes U+FFFD and a number with no finite value
/// becomes `null`, as `JSON.stringify` writes it. Nothing when it nests too
/// deeply.
fn mend(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut kept, mut depth, mut quoted) = (0, 0, 0_usize, false);
    let unit = |at: usize| {
        let hex = text.get(at..at + 6)?.strip_prefix("\\u")?;
        u16::from_str_radix(hex, 16).ok()
    };
    while at < bytes.len() {
        match bytes[at] {
            b'"' => quoted = !quoted,
            b'\\' if quoted => match unit(at) {
                Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => {
                    at += 12;
                    continue;
                }
                Some(0xD800..=0xDFFF) => {
                    out.push_str(&text[kept..at]);
                    out.push_str("\\ufffd");
                    at += 6;
                    kept = at;
                    continue;
                }
                _ => {
                    at += 2;
                    continue;
                }
            },
            b'[' | b'{' if !quoted => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return None;
                }
            }
            b']' | b'}' if !quoted => depth = depth.saturating_sub(1),
            b'-' | b'0'..=b'9' if !quoted => {
                let end = bytes[at..]
                    .iter()
                    .position(|b| !matches!(b, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'))
                    .map_or(bytes.len(), |n| at + n);
                if text[at..end].parse::<f64>().is_ok_and(f64::is_infinite) {
                    out.push_str(&text[kept..at]);
                    out.push_str("null");
                    kept = end;
                }
                at = end;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    out.push_str(text.get(kept..)?);
    Some(out)
}

/// The id a line carries before its payload, when it can be told.
pub(crate) fn request_id(text: &str) -> Option<&str> {
    let at = text.find("\"request_id\"")?;
    if text.find("\"request\"").is_some_and(|payload| payload < at) {
        return None;
    }
    let rest = text[at + "\"request_id\"".len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('"')?;
    let id = &rest[..rest.find('"')?];
    (!id.is_empty() && !id.contains('\\')).then_some(id)
}
