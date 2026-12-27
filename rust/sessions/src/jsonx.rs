//! What `JSON.parse` accepts that `serde_json` cannot hold, and JavaScript
//! strings that are not Unicode (a pair cut in half).

use std::fmt::Write;

/// Whether `JSON.parse` would accept `text`. Iterative: any nesting.
pub fn js_accepts(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    let mut open: Vec<u8> = Vec::new();
    let space = |i: &mut usize| {
        while matches!(b.get(*i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            *i += 1;
        }
    };
    let string = |i: &mut usize| -> bool {
        if b.get(*i) != Some(&b'"') {
            return false;
        }
        *i += 1;
        while let Some(&c) = b.get(*i) {
            match c {
                b'"' => {
                    *i += 1;
                    return true;
                }
                b'\\' => match b.get(*i + 1) {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => *i += 2,
                    Some(b'u') => {
                        let hex = b.get(*i + 2..*i + 6);
                        if !hex.is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) {
                            return false;
                        }
                        *i += 6;
                    }
                    _ => return false,
                },
                0..0x20 => return false,
                _ => *i += 1,
            }
        }
        false
    };
    let digits = |i: &mut usize| {
        let from = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > from
    };
    loop {
        space(&mut i);
        // One value.
        match b.get(i) {
            Some(&c @ (b'{' | b'[')) => {
                i += 1;
                space(&mut i);
                let close = if c == b'{' { b'}' } else { b']' };
                if b.get(i) == Some(&close) {
                    i += 1;
                } else {
                    open.push(close);
                    if c == b'{' {
                        if !string(&mut i) {
                            return false;
                        }
                        space(&mut i);
                        if b.get(i) != Some(&b':') {
                            return false;
                        }
                        i += 1;
                    }
                    continue;
                }
            }
            Some(b'"') => {
                if !string(&mut i) {
                    return false;
                }
            }
            Some(b'-' | b'0'..=b'9') => {
                if b[i] == b'-' {
                    i += 1;
                }
                if b.get(i) == Some(&b'0') {
                    i += 1;
                } else if !digits(&mut i) {
                    return false;
                }
                if b.get(i) == Some(&b'.') {
                    i += 1;
                    if !digits(&mut i) {
                        return false;
                    }
                }
                if matches!(b.get(i), Some(b'e' | b'E')) {
                    i += 1;
                    if matches!(b.get(i), Some(b'+' | b'-')) {
                        i += 1;
                    }
                    if !digits(&mut i) {
                        return false;
                    }
                }
            }
            _ => match ["true", "false", "null"]
                .iter()
                .find(|w| b[i.min(b.len())..].starts_with(w.as_bytes()))
            {
                Some(word) => i += word.len(),
                None => return false,
            },
        }
        // What follows it.
        loop {
            space(&mut i);
            let Some(&close) = open.last() else {
                return i == b.len();
            };
            match b.get(i) {
                Some(&c) if c == close => {
                    i += 1;
                    open.pop();
                }
                Some(b',') => {
                    i += 1;
                    if close == b'}' {
                        space(&mut i);
                        if !string(&mut i) {
                            return false;
                        }
                        space(&mut i);
                        if b.get(i) != Some(&b':') {
                            return false;
                        }
                        i += 1;
                    }
                    break;
                }
                _ => return false,
            }
        }
    }
}

/// The UTF-16 units of a string literal that `serde_json` has already checked.
pub fn units(literal: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let inner = literal
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or_default();
    let mut chars = inner.chars();
    let mut pair = [0u16; 2];
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(c.encode_utf16(&mut pair));
            continue;
        }
        match chars.next() {
            Some('b') => out.push(8),
            Some('f') => out.push(12),
            Some('n') => out.push(10),
            Some('r') => out.push(13),
            Some('t') => out.push(9),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                out.push(u16::from_str_radix(&hex, 16).unwrap_or(0xfffd));
            }
            Some(other) => out.extend_from_slice(other.encode_utf16(&mut pair)),
            None => {}
        }
    }
    out
}

/// `JSON.stringify` of a string given as UTF-16 units.
pub fn literal(units: &[u16]) -> String {
    let mut out = String::from("\"");
    for unit in char::decode_utf16(units.iter().copied()) {
        match unit {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            Ok(c) => out.push(c),
            Err(lone) => {
                let _ = write!(out, "\\u{:04x}", lone.unpaired_surrogate());
            }
        }
    }
    out.push('"');
    out
}

/// `JSON.stringify(s)`.
pub fn quote(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}
