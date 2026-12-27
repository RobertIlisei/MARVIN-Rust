//! Finds the string values of a JSON body and the key each one sits under.
//! Not a validator: it has no depth limit and accepts lone surrogates, so no
//! body the original can parse goes unread.

/// Calls `found(key, value)` for every string value. Array items carry the
/// key of the array.
pub fn strings(body: &str, mut found: impl FnMut(&str, &str)) {
    let mut keys: Vec<String> = vec![String::new()];
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => keys.push(String::new()),
            '[' => keys.push(keys.last().cloned().unwrap_or_default()),
            '}' | ']' => {
                if keys.len() > 1 {
                    keys.pop();
                }
            }
            '"' => {
                let value = string(&mut chars);
                while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                    chars.next();
                }
                if chars.peek() == Some(&':') {
                    if let Some(key) = keys.last_mut() {
                        *key = value;
                    }
                } else if let Some(key) = keys.last() {
                    found(key, &value);
                }
            }
            _ => {}
        }
    }
}

fn string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    let mut high: Option<u32> = None;
    while let Some(c) = chars.next() {
        let unit = match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    u32::from_str_radix(&hex, 16).unwrap_or(0xfffd)
                }
                Some('n') => u32::from('\n'),
                Some('t') => u32::from('\t'),
                Some('r') => u32::from('\r'),
                Some('b') => 8,
                Some('f') => 12,
                Some(other) => u32::from(other),
                None => break,
            },
            c => u32::from(c),
        };
        match (high.take(), unit) {
            (Some(h), 0xdc00..=0xdfff) => {
                let code = 0x10000 + ((h - 0xd800) << 10) + (unit - 0xdc00);
                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
            }
            (pending, _) => {
                if pending.is_some() {
                    out.push('\u{fffd}');
                }
                if (0xd800..=0xdbff).contains(&unit) {
                    high = Some(unit);
                } else {
                    out.push(char::from_u32(unit).unwrap_or('\u{fffd}'));
                }
            }
        }
    }
    if high.is_some() {
        out.push('\u{fffd}');
    }
    out
}
