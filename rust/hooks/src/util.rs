//! Small things every hook needs.

/// A constant pattern; the tests reach each.
pub(crate) fn re(pattern: &str) -> regex::Regex {
    // INFALLIBLE: constant patterns only.
    #[allow(clippy::unwrap_used)]
    regex::Regex::new(pattern).unwrap()
}

pub(crate) fn fancy(pattern: &str) -> fancy_regex::Regex {
    // INFALLIBLE: constant patterns only.
    #[allow(clippy::unwrap_used)]
    fancy_regex::Regex::new(pattern).unwrap()
}

/// What `^` means under the original's `m` flag: a line break of any of the
/// four kinds comes before. The break is consumed, so no match may start with
/// another's last character.
pub(crate) const BOL: &str = r"(?:\A|[\n\r\x{2028}\x{2029}])";

/// A text of `texts.rs` with its `${…}` places filled, in order. A value is
/// never read for further places.
pub(crate) fn fill(text: &str, values: &[&str]) -> String {
    let mut parts = text.split('\u{1}');
    let mut out = parts.next().unwrap_or_default().to_string();
    let mut values = values.iter();
    for part in parts {
        out.push_str(values.next().copied().unwrap_or_default());
        out.push_str(part);
    }
    out
}

/// `""` for one, `"s"` otherwise.
pub(crate) fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// A count as `JSON.stringify` writes it.
pub(crate) fn number(n: f64) -> serde_json::Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        (n as i64).into()
    } else {
        n.into()
    }
}

/// `hh:mm` local time of an ISO stamp; `?` for one that is none.
pub(crate) fn clock(iso: &str) -> String {
    let Some(utc) = marvin_base::js::date_parse(iso) else {
        return "?".into();
    };
    let offset = |ms: i64| marvin_base::tz::utc_of_local(ms) - ms;
    let guess = utc - offset(utc);
    let local = utc - offset(guess);
    let minutes = local.rem_euclid(86_400_000) / 60_000;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}
