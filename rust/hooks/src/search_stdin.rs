//! A search with a pattern and no path reads stdin, which here never closes.

const NO_INPUT_FLAGS: [&str; 8] = [
    "--files",
    "--type-list",
    "-h",
    "--help",
    "-V",
    "--version",
    "--pcre2-version",
    "--generate",
];
const PATTERN_FLAGS: [&str; 4] = ["-e", "--regexp", "-f", "--file"];
const RG_VALUE_FLAGS: [&str; 46] = [
    "-e",
    "--regexp",
    "-f",
    "--file",
    "-g",
    "--glob",
    "--iglob",
    "-t",
    "--type",
    "-T",
    "--type-not",
    "-m",
    "--max-count",
    "-A",
    "--after-context",
    "-B",
    "--before-context",
    "-C",
    "--context",
    "-M",
    "--max-columns",
    "-E",
    "--encoding",
    "-r",
    "--replace",
    "-j",
    "--threads",
    "-d",
    "--max-depth",
    "--color",
    "--colors",
    "--sort",
    "--sortr",
    "--engine",
    "--pre",
    "--pre-glob",
    "--max-filesize",
    "--path-separator",
    "--type-add",
    "--type-clear",
    "--dfa-size-limit",
    "--regex-size-limit",
    "--context-separator",
    "--field-context-separator",
    "--field-match-separator",
    "--ignore-file",
];
const GREP_VALUE_FLAGS: [&str; 25] = [
    "-e",
    "--regexp",
    "-f",
    "--file",
    "-m",
    "--max-count",
    "-A",
    "--after-context",
    "-B",
    "--before-context",
    "-C",
    "--context",
    "-d",
    "--directories",
    "-D",
    "--devices",
    "--include",
    "--exclude",
    "--exclude-dir",
    "--include-dir",
    "--color",
    "--colour",
    "--binary-files",
    "--label",
    "--group-separator",
];

struct Word {
    text: String,
    op: bool,
}

/// The index of the `)` that closes the `$(` at `start`.
fn substitution_end(cmd: &[char], start: usize) -> usize {
    let mut depth = 0i64;
    let mut quote = None;
    let mut i = start + 1;
    while let Some(&ch) = cmd.get(i) {
        if let Some(q) = quote {
            if ch == '\\' && q == '"' {
                i += 1;
            } else if ch == q {
                quote = None;
            }
        } else if ch == '\\' {
            i += 1;
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    cmd.len().saturating_sub(1)
}

fn shell_words(cmd: &[char]) -> (Vec<Word>, Vec<String>) {
    let mut out = Vec::new();
    let mut nested = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut has = false;
    fn flush(out: &mut Vec<Word>, cur: &mut String, has: &mut bool) {
        if *has {
            out.push(Word {
                text: std::mem::take(cur),
                op: false,
            });
        }
        cur.clear();
        *has = false;
    }
    let mut i = 0;
    while let Some(&ch) = cmd.get(i) {
        let next = cmd.get(i + 1).copied();
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == '\\' && q == '"' && next.is_some() {
                i += 1;
                cur.extend(next);
            } else if ch == '$' && q == '"' && next == Some('(') {
                let end = substitution_end(cmd, i);
                nested.push(
                    cmd.get(i + 2..end)
                        .unwrap_or_default()
                        .iter()
                        .collect::<String>(),
                );
                cur.push_str("$(…)");
                i = end;
            } else {
                cur.push(ch);
            }
            has = true;
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            has = true;
        } else if ch == '\\' && next.is_some() {
            i += 1;
            cur.extend(next);
            has = true;
        } else if ch == '$' && next == Some('(') {
            flush(&mut out, &mut cur, &mut has);
            out.push(Word {
                text: "(".into(),
                op: true,
            });
            i += 1;
        } else if matches!(ch, '|' | '&' | ';' | '\n' | '(' | ')' | '`') {
            flush(&mut out, &mut cur, &mut has);
            let two = matches!((ch, next), ('|', Some('|')) | ('&', Some('&')));
            let text = if two {
                i += 1;
                format!("{ch}{ch}")
            } else {
                ch.to_string()
            };
            out.push(Word { text, op: true });
        } else if ch == ' ' || ch == '\t' {
            flush(&mut out, &mut cur, &mut has);
        } else {
            cur.push(ch);
            has = true;
        }
        i += 1;
    }
    flush(&mut out, &mut cur, &mut has);
    (out, nested)
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The search a simple command is when it has no path to read.
fn without_path(seg: &[&str], fed_by_pipe: bool) -> Option<String> {
    let at = seg.iter().take_while(|w| is_assignment(w)).count();
    // The original strips to the last `/` of the word's first line only.
    let word = seg.get(at)?;
    let line = word
        .split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .next()
        .unwrap_or_default();
    let name = line
        .rfind('/')
        .and_then(|i| word.get(i + 1..))
        .unwrap_or(word);
    if !matches!(name, "rg" | "grep" | "egrep" | "fgrep") || fed_by_pipe {
        return None;
    }
    let takes_value = |flag: &str| {
        if name == "rg" {
            RG_VALUE_FLAGS.contains(&flag)
        } else {
            GREP_VALUE_FLAGS.contains(&flag)
        }
    };
    let mut pattern_from_flag = false;
    let mut positionals = 0i64;
    let mut after_dashes = false;
    let mut k = at + 1;
    while let Some(&w) = seg.get(k) {
        k += 1;
        if after_dashes {
            positionals += 1;
        } else if w.starts_with('<') {
            // Stdin is real: `< file`, `<<EOF`, `<(cmd)`.
            return None;
        } else if w == "--" {
            after_dashes = true;
        } else if w.starts_with("--") {
            let (flag, joined) = match w.split_once('=') {
                Some((flag, _)) => (flag, true),
                None => (w, false),
            };
            if NO_INPUT_FLAGS.contains(&flag) {
                return None;
            }
            pattern_from_flag |= PATTERN_FLAGS.contains(&flag);
            if !joined && takes_value(flag) {
                k += 1;
            }
        } else if w.len() > 1 && w.starts_with('-') {
            let last = w.chars().count() - 1;
            for (c, letter) in w.chars().enumerate().skip(1) {
                let flag = format!("-{letter}");
                if NO_INPUT_FLAGS.contains(&flag.as_str()) {
                    return None;
                }
                pattern_from_flag |= PATTERN_FLAGS.contains(&flag.as_str());
                if takes_value(&flag) {
                    // The value is the next word, or the rest of this one.
                    if c == last {
                        k += 1;
                    }
                    break;
                }
            }
        } else {
            positionals += 1;
        }
    }
    let paths = positionals - i64::from(!pattern_from_flag);
    (paths <= 0).then(|| name.to_string())
}

fn scan(cmd: &[char], depth: u32, found: &mut Vec<String>) {
    let (words, nested) = shell_words(cmd);
    if depth < 4 {
        for inner in nested {
            scan(&inner.chars().collect::<Vec<_>>(), depth + 1, found);
        }
    }
    let mut seg: Vec<&str> = Vec::new();
    let mut fed_by_pipe = false;
    for w in &words {
        if w.op {
            found.extend(without_path(&seg, fed_by_pipe));
            seg.clear();
            fed_by_pipe = w.text == "|";
        } else {
            seg.push(&w.text);
        }
    }
    found.extend(without_path(&seg, fed_by_pipe));
}

pub fn searches_without_path(cmd: &str) -> Vec<String> {
    let mut found = Vec::new();
    scan(&cmd.chars().collect::<Vec<_>>(), 0, &mut found);
    found
}
