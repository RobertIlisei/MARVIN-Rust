//! Shell words — the quote-, escape- and `$(…)`-aware splitter shared by the
//! graphify-first read classifier and the gate's git / gh / glab parser. One
//! tokenizer, so the two can never disagree about where a command starts.

use crate::js;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    pub text: String,
    /// 0 for the first stage of a pipeline; >0 downstream of a `|`.
    pub pipe_index: usize,
}

/// Split into pipeline stages at `&&`, `||`, `;`, `&`, newline and `|`,
/// honouring quotes, escapes and `$(…)` nesting.
pub fn split_stages(command: &str) -> Vec<Stage> {
    let cs: Vec<char> = command.chars().collect();
    let mut stages = Vec::new();
    let mut buf = String::new();
    let mut quote: Option<char> = None;
    let mut depth: i64 = 0;
    let mut pipe_index = 0;
    let mut flush = |buf: &mut String, pipe_index: &mut usize, next_pipe: usize| {
        let text = js::trim(buf);
        if !text.is_empty() {
            stages.push(Stage {
                text: text.to_string(),
                pipe_index: *pipe_index,
            });
        }
        buf.clear();
        *pipe_index = next_pipe;
    };
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let n = cs.get(i + 1).copied();
        if let Some(q) = quote {
            if c == '\\' && q == '"' {
                buf.push(c);
                buf.extend(n);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            buf.push(c);
        } else if c == '\\' {
            buf.push(c);
            buf.extend(n);
            i += 2;
            continue;
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            buf.push(c);
        } else if c == '$' && n == Some('(') {
            depth += 1;
            buf.push_str("$(");
            i += 2;
            continue;
        } else if depth > 0 {
            if c == '(' {
                depth += 1;
            }
            if c == ')' {
                depth -= 1;
            }
            buf.push(c);
        } else if (c == '&' && n == Some('&')) || (c == '|' && n == Some('|')) {
            flush(&mut buf, &mut pipe_index, 0);
            i += 2;
            continue;
        } else if c == '|' {
            let next = pipe_index + 1;
            flush(&mut buf, &mut pipe_index, next);
        } else if c == ';'
            || c == '\n'
            || (c == '&' && n != Some('>') && (i == 0 || (cs[i - 1] != '>' && cs[i - 1] != '<')))
        {
            flush(&mut buf, &mut pipe_index, 0);
        } else {
            buf.push(c);
        }
        i += 1;
    }
    flush(&mut buf, &mut pipe_index, 0);
    stages
}

/// Where each quoted span of a command ends, worked out once. A pattern that
/// looks for the closing quote from every opening one reads a command with many
/// unclosed quotes once per quote.
pub struct Quoted {
    /// For a quote at the index: the index after its closing one, or 0.
    ends: Vec<usize>,
}

impl Quoted {
    /// `"(?:[^"\\]|\\.)*"|'[^']*'`, where `.` stops at a line terminator.
    pub fn of(cs: &[char]) -> Quoted {
        let n = cs.len();
        let mut ends = vec![0; n];
        // `walk[p]`: where a double-quoted span that has got to `p` ends.
        let mut walk = vec![0; n + 2];
        let mut single = 0;
        for i in (0..n).rev() {
            let c = cs[i];
            walk[i] = match c {
                '"' => i + 1,
                '\\' => match cs.get(i + 1) {
                    Some('\n' | '\r' | '\u{2028}' | '\u{2029}') | None => 0,
                    Some(_) => walk[i + 2],
                },
                _ => walk[i + 1],
            };
            match c {
                '"' => ends[i] = walk[i + 1],
                '\'' => {
                    ends[i] = single;
                    single = i + 1;
                }
                _ => {}
            }
        }
        Quoted { ends }
    }

    /// The end of the span that opens at `at`, when one does and closes.
    pub fn end(&self, at: usize) -> Option<usize> {
        self.ends.get(at).copied().filter(|end| *end > 0)
    }
}

/// Quote-aware word split; quotes are removed.
pub fn stage_words(text: &str) -> Vec<String> {
    let cs: Vec<char> = text.chars().collect();
    let quoted = Quoted::of(&cs);
    let bare = |c: char| !js::is_space(c) && c != '"' && c != '\'';
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut last: Option<usize> = None;
    let mut i = 0;
    while i < cs.len() {
        let (from, to, end) = if let Some(end) = quoted.end(i) {
            (i + 1, end - 1, end)
        } else if bare(cs[i]) {
            let mut j = i + 1;
            while j < cs.len() && bare(cs[j]) {
                j += 1;
            }
            (i, j, j)
        } else {
            i += 1;
            continue;
        };
        let piece = cs.get(from..to).unwrap_or_default();
        // Adjacent pieces (`--glob='*.ts'`) belong to one word.
        if last == Some(i) && !cur.is_empty() {
            cur.extend(piece);
        } else {
            if !cur.is_empty() || last.is_some() {
                out.push(std::mem::take(&mut cur));
            }
            cur = piece.iter().collect();
        }
        last = Some(end);
        i = end;
    }
    if last.is_some() {
        out.push(cur);
    }
    let mut i = 0;
    out.retain(|w| {
        i += 1;
        !w.is_empty() || i > 1
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pattern the scan replaces, on random text of the characters it reads.
    #[test]
    fn words_are_the_patterns_words() {
        let re = regex::Regex::new(&format!(
            r#""((?:[^"\\]|\\[^\n\r\x{{2028}}\x{{2029}}])*)"|'([^']*)'|([^{}"']+)"#,
            r"\t-\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}"
        ))
        .unwrap_or_else(|e| panic!("{e}"));
        let alphabet = [
            'a', 'b', ' ', '"', '\'', '\\', '\n', '\r', '\u{2028}', '\u{feff}', '=',
        ];
        let mut seed: u64 = 7;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..200_000 {
            let text: String = (0..rnd(14))
                .map(|_| alphabet[rnd(alphabet.len())])
                .collect();
            let cs: Vec<char> = text.chars().collect();
            let quoted = Quoted::of(&cs);
            let spans: Vec<(usize, &str)> = re
                .find_iter(&text)
                .map(|m| (m.start(), m.as_str()))
                .collect();
            for (at, span) in spans.iter().filter(|(_, s)| s.starts_with(['"', '\''])) {
                let at = text[..*at].chars().count();
                assert_eq!(quoted.end(at), Some(at + span.chars().count()), "{text:?}");
            }
            let mut words: Vec<String> = Vec::new();
            let mut last = None;
            for c in re.captures_iter(&text) {
                let whole = c.get(0).map_or((0, 0), |m| (m.start(), m.end()));
                let piece = c
                    .get(1)
                    .or_else(|| c.get(2))
                    .or_else(|| c.get(3))
                    .map_or("", |m| m.as_str());
                match words.last_mut() {
                    Some(w) if last == Some(whole.0) && !w.is_empty() => w.push_str(piece),
                    _ => words.push(piece.to_string()),
                }
                last = Some(whole.1);
            }
            let mut i = 0;
            words.retain(|w| {
                i += 1;
                !w.is_empty() || i > 1
            });
            assert_eq!(stage_words(&text), words, "{text:?}");
        }
    }
}
