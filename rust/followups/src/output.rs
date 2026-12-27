//! The head and tail of a job's output, counted in UTF-16 units as the
//! original counts them, never cutting a character in two.

use marvin_base::js;

const HEAD_UNITS: usize = 1024;
const TAIL_UNITS: usize = 2 * 1024;

/// The first `units`, without half a character.
pub fn head(text: &str, units: usize) -> &str {
    let mut used = 0;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            used += c.len_utf16();
            used > units
        })
        .map_or(text.len(), |(i, _)| i);
    &text[..end]
}

/// The last `units`, without half a character.
pub fn tail(text: &str, units: usize) -> &str {
    let mut used = 0;
    let mut start = text.len();
    for (i, c) in text.char_indices().rev() {
        used += c.len_utf16();
        if used > units {
            break;
        }
        start = i;
    }
    &text[start..]
}

#[derive(Default)]
pub struct Output {
    head: String,
    tail: String,
    seen: usize,
}

impl Output {
    pub fn push(&mut self, chunk: &str) {
        self.seen += js::len(chunk);
        if js::len(&self.head) < HEAD_UNITS {
            let joined = format!("{}{chunk}", self.head);
            self.head = head(&joined, HEAD_UNITS).to_string();
        }
        let mut joined = std::mem::take(&mut self.tail);
        joined.push_str(chunk);
        self.tail = tail(&joined, HEAD_UNITS + TAIL_UNITS).to_string();
    }

    /// The whole output when it fits, else head, what was left out, and tail.
    pub fn excerpt(&self) -> String {
        if self.seen <= HEAD_UNITS + TAIL_UNITS {
            return self.tail.clone();
        }
        let last = tail(&self.tail, TAIL_UNITS);
        let elided = self
            .seen
            .saturating_sub(js::len(&self.head) + js::len(last));
        format!("{}\n…[{elided} bytes elided]…\n{last}", self.head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_never_keeps_half_a_character() {
        assert_eq!(head("ab\u{1fa4f}", 3), "ab");
        assert_eq!(tail("\u{1fa4f}ab", 3), "ab");
        assert_eq!(head("ab\u{1fa4f}", 4), "ab\u{1fa4f}");
        assert_eq!(tail("\u{1fa4f}ab", 4), "\u{1fa4f}ab");
    }

    #[test]
    fn a_long_output_is_head_and_tail_with_the_cut_named() {
        let mut out = Output::default();
        out.push("FIRST\n");
        for _ in 0..100 {
            out.push(&"x".repeat(100));
        }
        out.push("\u{1fa4f}\nLAST");
        let text = out.excerpt();
        assert!(text.starts_with("FIRST\n") && text.ends_with("LAST"));
        assert!(text.contains("bytes elided]"));
        assert!(js::len(&text) < 3200);
    }
}
