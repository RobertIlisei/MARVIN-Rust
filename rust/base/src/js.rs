//! The parts of JavaScript's strings, numbers and dates that reach a file or an
//! answer.

use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use icu_normalizer::DecomposingNormalizerBorrowed;

/// The class `\s` stands for in a JavaScript regular expression.
pub const WS: &str = r"[\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";
/// `.` without the `s` flag: everything but a line terminator.
pub const DOT: &str = r"[^\n\r\x{2028}\x{2029}]";

pub fn is_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub fn trim(s: &str) -> &str {
    s.trim_matches(is_ws)
}

pub fn trim_end(s: &str) -> &str {
    s.trim_end_matches(is_ws)
}

/// `.replace(/\s+/g, " ")`.
pub fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if is_ws(c) {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out
}

/// `.length`: UTF-16 units.
pub fn len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `.slice(0, units)` as it reaches a file: half a pair becomes U+FFFD.
pub fn slice_to(s: &str, units: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let width = c.len_utf16();
        if used + width > units {
            if used < units {
                out.push('\u{fffd}');
            }
            break;
        }
        used += width;
        out.push(c);
    }
    out
}

/// The order of `<` on two strings: by UTF-16 units.
pub fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// ASCII punctuation and symbols in the order of the root collation.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// `(primary, secondary, tertiary)` of one decomposed character, or nothing
/// when the collation ignores it.
fn weight(c: char) -> Option<(u64, Option<u32>, u8)> {
    if ('\u{300}'..='\u{36f}').contains(&c) {
        return Some((0, Some(u32::from(c)), 0));
    }
    let primary = match c {
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' => u64::from(u32::from(c)),
        ' ' => 20,
        '0'..='9' => 1000 + u64::from(u32::from(c)),
        'a'..='z' | 'A'..='Z' => 2000 + u64::from(u32::from(c.to_ascii_lowercase())),
        _ if c.is_control() => return None,
        _ => match PUNCTUATION.chars().position(|p| p == c) {
            Some(i) => 100 + i as u64,
            None => 10_000 + u64::from(c.to_lowercase().next().map_or(0, u32::from)),
        },
    };
    Some((primary, None, u8::from(c.is_uppercase())))
}

/// `a.localeCompare(b)` under the root collation: exact for ASCII and accented
/// Latin letters; other scripts order by code point.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    let nfd = DecomposingNormalizerBorrowed::new_nfd();
    let split = |s: &str| {
        let (mut first, mut second, mut third) = (Vec::new(), Vec::new(), Vec::new());
        for c in nfd.normalize(s).chars() {
            match weight(c) {
                Some((_, Some(accent), _)) => second.push((first.len(), accent)),
                Some((primary, None, case)) => {
                    first.push(primary);
                    third.push(case);
                }
                None => {}
            }
        }
        (first, second, third)
    };
    let (a1, a2, a3) = split(a);
    let (b1, b2, b3) = split(b);
    // An accent counts after the letters; one earlier in the word weighs less
    // than none there.
    a1.cmp(&b1)
        .then_with(|| {
            let spread = |marks: &[(usize, u32)], n: usize| {
                let mut out = vec![0u64; n + 1];
                for (at, accent) in marks {
                    if let Some(slot) = out.get_mut(*at) {
                        *slot = (*slot << 16) | u64::from(*accent);
                    }
                }
                out
            };
            spread(&a2, a1.len()).cmp(&spread(&b2, b1.len()))
        })
        .then_with(|| a3.cmp(&b3))
}

/// `Number(text)`.
pub fn number(text: &str) -> f64 {
    let s = trim(text);
    if s.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if s.len() > 2 && s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case(prefix)) {
            let digits = &s[2..];
            if !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return digits.chars().fold(0.0, |n, c| {
                n * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
            });
        }
    }
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    if unsigned == "Infinity" {
        return if s.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    // Rust also reads "inf" and "nan", which JavaScript does not.
    if !unsigned
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return f64::NAN;
    }
    s.parse().unwrap_or(f64::NAN)
}

/// `String(n)` for a number.
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0.0 {
        return "0".into();
    }
    // `{:e}` gives the shortest digits that read back, as JavaScript wants.
    let exp_form = format!("{:e}", n.abs());
    let (mantissa, exp) = exp_form.split_once('e').unwrap_or((&exp_form, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let point = exp.parse::<i32>().unwrap_or(0) + 1;
    let sign = if n < 0.0 { "-" } else { "" };
    let body = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        format!(
            "{}.{}",
            &digits[..point as usize],
            &digits[point as usize..]
        )
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let e = point - 1;
        let head = &digits[..1];
        let tail = if k > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        format!("{head}{tail}e{}{}", if e < 0 { "-" } else { "+" }, e.abs())
    };
    format!("{sign}{body}")
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `Date.now()`.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// `new Date(ms).toISOString()`.
pub fn iso(ms: i64) -> String {
    let (y, m, d) = civil_from_days(ms.div_euclid(86_400_000));
    let t = ms.rem_euclid(86_400_000);
    let year = if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else {
        format!("{}{:06}", if y < 0 { '-' } else { '+' }, y.abs())
    };
    format!(
        "{year}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3_600_000,
        t / 60_000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}

pub fn now_iso() -> String {
    iso(now_ms())
}

fn digits(s: &str, n: usize) -> Option<(i64, &str)> {
    let head = s.get(..n)?;
    head.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| (head.parse().unwrap_or(0), &s[n..]))
}

/// `Date.parse` for the ISO forms: `YYYY[-MM[-DD]]`, optionally followed by a
/// time and a zone. A time without a zone is local time and a date alone is
/// UTC, as in JavaScript; the older free-text forms V8 also takes are not read
/// at all.
pub fn date_parse(text: &str) -> Option<i64> {
    let (year, mut rest) = digits(text, 4)?;
    let (mut month, mut day) = (1, 1);
    if let Some(r) = rest.strip_prefix('-') {
        (month, rest) = digits(r, 2)?;
        if let Some(r) = rest.strip_prefix('-') {
            (day, rest) = digits(r, 2)?;
        }
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut ms = days_from_civil(year, month, day) * 86_400_000;
    if rest.is_empty() {
        return Some(ms);
    }
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let (hour, rest) = digits(rest, 2)?;
    let (minute, mut rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (mut second, mut milli) = (0, 0);
    if let Some(r) = rest.strip_prefix(':') {
        (second, rest) = digits(r, 2)?;
        if let Some(r) = rest.strip_prefix('.') {
            let n = r.bytes().take_while(u8::is_ascii_digit).count();
            if n == 0 {
                return None;
            }
            let mut fraction = r[..n.min(3)].to_string();
            while fraction.len() < 3 {
                fraction.push('0');
            }
            milli = fraction.parse().ok()?;
            rest = &r[n..];
        }
    }
    if hour > 24
        || minute > 59
        || second > 59
        || (hour == 24 && (minute, second, milli) != (0, 0, 0))
    {
        return None;
    }
    ms += ((hour * 60 + minute) * 60 + second) * 1000 + milli;
    match rest {
        "" => Some(crate::tz::utc_of_local(ms)),
        "Z" | "z" => Some(ms),
        zone => {
            let sign = match zone.as_bytes().first() {
                Some(b'+') => 1,
                Some(b'-') => -1,
                _ => return None,
            };
            let (zh, r) = digits(&zone[1..], 2)?;
            let (zm, r) = digits(r.strip_prefix(':').unwrap_or(r), 2)?;
            (r.is_empty() && zh <= 23 && zm <= 59).then(|| ms - sign * (zh * 60 + zm) * 60_000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        assert_eq!(trim("\u{feff} a \u{85}"), "a \u{85}");
        assert_eq!(collapse_ws("a \t\n b"), "a b");
        assert_eq!(len("a😀"), 3);
        assert_eq!(slice_to("a😀b", 2), "a\u{fffd}");
        assert_eq!(slice_to("a😀b", 3), "a😀");
        assert_eq!(cmp_utf16("\u{e000}", "😀"), Ordering::Greater);
    }

    #[test]
    fn collation_of_ascii_and_accents() {
        let order = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789aAbBcCzZ";
        for pair in order.chars().collect::<Vec<_>>().windows(2) {
            let (a, b) = (pair[0].to_string(), pair[1].to_string());
            assert_eq!(locale_compare(&a, &b), Ordering::Less, "{a:?} {b:?}");
        }
        for (a, b, want) in [
            ("a\u{1}", "a", Ordering::Equal),
            ("a-b", "ab", Ordering::Less),
            ("é", "e", Ordering::Greater),
            ("é", "f", Ordering::Less),
            ("ea", "éa", Ordering::Less),
            ("eb", "éa", Ordering::Greater),
            ("aB", "Ab", Ordering::Less),
        ] {
            assert_eq!(locale_compare(a, b), want, "{a:?} {b:?}");
        }
    }

    #[test]
    fn numbers() {
        for (n, s) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.5, "1.5"),
            (100.0, "100"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (1e-7, "1e-7"),
            (1.5e-6, "0.0000015"),
            (-1767603600000.1235, "-1767603600000.1235"),
        ] {
            assert_eq!(number_to_string(n), s);
        }
        assert_eq!(number(""), 0.0);
        assert_eq!(number(" 0x10 "), 16.0);
        assert_eq!(number("1e2"), 100.0);
        assert!(number("inf").is_nan());
        assert!(number("1 2").is_nan());
    }

    #[test]
    fn dates() {
        assert_eq!(iso(1_767_571_200_000), "2026-01-05T00:00:00.000Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59.999Z");
        assert_eq!(date_parse("2026-01-05"), Some(1_767_571_200_000));
        assert_eq!(date_parse("2026-02-30"), Some(1_772_409_600_000));
        assert_eq!(date_parse("2026-01-05T24:00:00Z"), Some(1_767_657_600_000));
        assert_eq!(
            date_parse("2026-01-05T10:00:00+0200"),
            Some(1_767_600_000_000)
        );
        assert_eq!(date_parse("2026"), Some(1_767_225_600_000));
        for bad in ["", "nope", "2026-13-01", "2026-01-05T", "20260105", "é026"] {
            assert_eq!(date_parse(bad), None, "{bad}");
        }
    }
}
