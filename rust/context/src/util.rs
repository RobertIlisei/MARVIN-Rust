//! Small things every part needs.

use marvin_files::nodefs;

/// A constant pattern; the tests reach each.
pub(crate) fn re(pattern: &str) -> regex::Regex {
    // INFALLIBLE: constant patterns only.
    #[allow(clippy::unwrap_used)]
    regex::Regex::new(pattern).unwrap()
}

/// `path.join(a, b)` for an absolute `a`.
pub(crate) fn join(a: &str, b: &str) -> String {
    nodefs::normalize(&format!("{a}/{b}"))
}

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
