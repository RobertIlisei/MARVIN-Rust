//! `JSON.parse` and `JSON.stringify` as the original uses them on files another
//! program reads.

use serde_json::{Map, Value};

use crate::js;

/// `JSON.parse`, or nothing. What this reader cannot hold as JavaScript does
/// (a lone surrogate, nesting deeper than 128, a number beyond `f64`) is also
/// nothing: the caller then treats it like a damaged document.
pub fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text)
        .ok()
        .or_else(|| serde_json::from_str(&repaired(text)?).ok())
}

/// `text` without what `JSON.parse` takes and a `Value` cannot hold: half a
/// surrogate pair becomes U+FFFD, a number past `f64` becomes `null` (what the
/// original writes back for it). Nothing when there is neither.
fn repaired(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let unit = |at: usize| {
        let hex = b.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let mut out = String::new();
    let (mut done, mut i, mut quoted) = (0, 0, false);
    while i < b.len() {
        let (end, with) = match b[i] {
            b'"' => {
                quoted = !quoted;
                i += 1;
                continue;
            }
            b'\\' if quoted => match unit(i) {
                Some(0xD800..0xDC00) if matches!(unit(i + 6), Some(0xDC00..0xE000)) => {
                    i += 12;
                    continue;
                }
                Some(0xD800..0xE000) => (i + 6, "\\ufffd"),
                _ => {
                    i += 2;
                    continue;
                }
            },
            b'-' | b'0'..=b'9' if !quoted => {
                let number = |c: &u8| matches!(c, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9');
                let end = i + b[i..].iter().take_while(|c| number(c)).count();
                if !text[i..end].parse::<f64>().is_ok_and(f64::is_infinite) {
                    i = end;
                    continue;
                }
                (end, "null")
            }
            _ => {
                i += 1;
                continue;
            }
        };
        out.push_str(&text[done..i]);
        out.push_str(with);
        (done, i) = (end, end);
    }
    (done > 0).then(|| out + &text[done..])
}

/// An array index, which JavaScript lists before every other key.
fn index_key(key: &str) -> Option<u32> {
    if key != "0" && (key.starts_with('0') || !key.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    key.parse::<u32>().ok().filter(|n| *n < u32::MAX)
}

pub fn ordered(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut indexed: Vec<(u32, (&String, &Value))> = Vec::new();
    let mut rest = Vec::new();
    for entry in map {
        match index_key(entry.0) {
            Some(n) => indexed.push((n, entry)),
            None => rest.push(entry),
        }
    }
    indexed.sort_by_key(|(n, _)| *n);
    indexed
        .into_iter()
        .map(|(_, entry)| entry)
        .chain(rest)
        .collect()
}

fn string(out: &mut String, s: &str) {
    // serde_json escapes exactly what JSON.stringify escapes.
    out.push_str(&Value::from(s).to_string());
}

fn write(out: &mut String, value: &Value, indent: usize, depth: usize) {
    let newline = |out: &mut String, depth: usize| {
        if indent > 0 {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', indent * depth));
        }
    };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let n = n.as_f64().unwrap_or(f64::NAN);
            if n.is_finite() {
                out.push_str(&js::number_to_string(n));
            } else {
                out.push_str("null");
            }
        }
        Value::String(s) => string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write(out, item, indent, depth + 1);
            }
            if !items.is_empty() {
                newline(out, depth);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in ordered(map).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                string(out, key);
                out.push(':');
                if indent > 0 {
                    out.push(' ');
                }
                write(out, item, indent, depth + 1);
            }
            if !map.is_empty() {
                newline(out, depth);
            }
            out.push('}');
        }
    }
}

/// `JSON.stringify(value)`.
pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, 0, 0);
    out
}

/// `JSON.stringify(value, null, indent)`.
pub fn stringify_indent(value: &Value, indent: usize) -> String {
    let mut out = String::new();
    write(&mut out, value, indent, 0);
    out
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, 2, 0);
    out
}

/// `value` as it stands `depth` levels inside an indented document.
pub fn stringify_pretty_at(out: &mut String, value: &Value, depth: usize) {
    write(out, value, 2, depth);
}

/// JavaScript truthiness of a property that may be missing.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `a === b` for two parsed values: two objects are never the same one.
pub fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a == b,
        (Some(Value::Number(a)), Some(Value::Number(b))) => a.as_f64() == b.as_f64(),
        (Some(Value::String(a)), Some(Value::String(b))) => a == b,
        _ => false,
    }
}

/// `{ ...value }`: arrays and strings spread into their indexes, the other
/// plain values into nothing.
pub fn spread(value: &Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map.clone(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Value::String(s) => s
            .encode_utf16()
            .enumerate()
            .map(|(i, unit)| {
                let c = String::from_utf16_lossy(&[unit]);
                (i.to_string(), Value::from(c))
            })
            .collect(),
        _ => Map::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_as_javascript_does() {
        let text = r#"{"b":1.0,"2":-0.0,"a":[1e2,1e21,12345678901234567890],"1":"é\u0007\/","x":{},"y":[]}"#;
        let value = parse(text).unwrap_or_default();
        assert_eq!(
            stringify(&value),
            r#"{"1":"é\u0007/","2":0,"b":1,"a":[100,1e+21,12345678901234567000],"x":{},"y":[]}"#
        );
        assert_eq!(
            stringify_pretty(&parse(r#"{"a":[1,{}]}"#).unwrap_or_default()),
            "{\n  \"a\": [\n    1,\n    {}\n  ]\n}"
        );
    }
}

#[cfg(test)]
mod repaired_tests {
    use super::parse;

    #[test]
    fn what_only_javascript_holds_is_still_read() {
        let v = parse(
            r#"{"a":"cut \ud83d","b":"\udc00x","c":1e400,"d":"\ud83d\ude00 \\ud800","e":-1e999}"#,
        )
        .expect("read");
        assert_eq!(v["a"], "cut \u{fffd}");
        assert_eq!(v["b"], "\u{fffd}x");
        assert!(v["c"].is_null() && v["e"].is_null());
        assert_eq!(v["d"], "\u{1f600} \\ud800");
        assert_eq!(parse("{broken"), None);
        assert_eq!(parse(r#""\ud800" x"#), None);
    }
}
