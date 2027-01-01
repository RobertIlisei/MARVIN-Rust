//! What a text search says beside the graph: every line that names a symbol,
//! with comments and strings left out. The graph keeps no link for many calls
//! (another crate, a macro, a closure), so its silence proves nothing alone.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use memchr::memmem;

use crate::exec::{self, Run};
use crate::path::extname;

/// What the lexer must know to tell code from comments and strings.
#[derive(Debug, PartialEq, Eq)]
pub struct Lang {
    pub family: &'static str,
    extensions: &'static [&'static str],
    line_comment: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    nested: bool,
    quotes: &'static [u8],
    /// A quoted string may run over line ends.
    multiline: bool,
    triple: bool,
    interpolation: Interpolation,
    /// The member that runs when an object is made; a member with the name of
    /// its class counts in every language.
    pub constructor: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interpolation {
    No,
    /// `${…}` between backticks.
    Backtick,
    /// `${…}` in every string.
    Dollar,
    /// `\(…)`.
    Backslash,
    /// `{…}` in a string with an `f` before it.
    FString,
}

const C_STYLE: Option<(&str, &str)> = Some(("/*", "*/"));

const fn c_like(family: &'static str, extensions: &'static [&'static str]) -> Lang {
    Lang {
        family,
        extensions,
        line_comment: &["//"],
        block_comment: C_STYLE,
        nested: false,
        quotes: b"\"'",
        multiline: false,
        triple: false,
        interpolation: Interpolation::No,
        constructor: "",
    }
}

const fn hash_like(family: &'static str, extensions: &'static [&'static str]) -> Lang {
    Lang {
        line_comment: &["#"],
        block_comment: None,
        multiline: true,
        ..c_like(family, extensions)
    }
}

/// Languages whose files call each other share a family.
const LANGS: &[Lang] = &[
    Lang {
        nested: true,
        quotes: b"\"",
        multiline: true,
        constructor: "new",
        ..c_like("Rust", &[".rs"])
    },
    Lang {
        nested: true,
        quotes: b"\"",
        triple: true,
        interpolation: Interpolation::Backslash,
        constructor: "init",
        ..c_like("Swift", &[".swift"])
    },
    Lang {
        quotes: b"\"'`",
        interpolation: Interpolation::Backtick,
        constructor: "constructor",
        ..c_like(
            "JavaScript/TypeScript",
            &[
                ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".vue", ".svelte",
                ".astro",
            ],
        )
    },
    Lang {
        multiline: false,
        triple: true,
        interpolation: Interpolation::FString,
        constructor: "__init__",
        ..hash_like("Python", &[".py", ".pyi"])
    },
    Lang {
        triple: true,
        ..c_like("JVM", &[".java", ".groovy", ".gradle", ".scala"])
    },
    Lang {
        triple: true,
        interpolation: Interpolation::Dollar,
        ..c_like("JVM", &[".kt", ".kts"])
    },
    Lang {
        quotes: b"\"'`",
        ..c_like("Go", &[".go"])
    },
    c_like(
        "C",
        &[
            ".c", ".h", ".cc", ".cpp", ".cxx", ".hpp", ".hh", ".hxx", ".ino", ".m", ".mm",
        ],
    ),
    c_like("C#", &[".cs"]),
    Lang {
        line_comment: &["//", "#"],
        multiline: true,
        constructor: "__construct",
        ..c_like("PHP", &[".php"])
    },
    Lang {
        triple: true,
        interpolation: Interpolation::Dollar,
        ..c_like("Dart", &[".dart"])
    },
    Lang {
        constructor: "initialize",
        ..hash_like("Ruby", &[".rb", ".rake"])
    },
    hash_like("Elixir", &[".ex", ".exs"]),
    hash_like("shell", &[".sh", ".bash", ".zsh"]),
    hash_like("Terraform", &[".tf", ".hcl"]),
    hash_like("PowerShell", &[".ps1", ".psm1"]),
    Lang {
        line_comment: &["--"],
        multiline: true,
        ..c_like("SQL", &[".sql"])
    },
    Lang {
        line_comment: &["--"],
        block_comment: Some(("--[[", "]]")),
        ..c_like("Lua", &[".lua"])
    },
];

pub fn lang_of(file: &str) -> Option<&'static Lang> {
    let ext = extname(file).to_ascii_lowercase();
    LANGS.iter().find(|l| l.extensions.contains(&ext.as_str()))
}

fn ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Whether `name` is one word, the only thing the search can look for.
pub fn searchable(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(ident)
        && !name.bytes().next().is_some_and(|b| b.is_ascii_digit())
}

/// Marks the bytes that are neither comment nor string.
struct Lexer<'a> {
    text: &'a [u8],
    lang: &'a Lang,
    code: Vec<bool>,
    at: usize,
    /// Bytes at which something other than plain code can begin.
    begins: [bool; 256],
}

/// The bytes [`Lexer::code`] has to look at closely.
fn begins(lang: &Lang) -> [bool; 256] {
    let mut out = [false; 256];
    let marks = lang.line_comment.iter().copied();
    let first = marks.chain(lang.block_comment.map(|(open, _)| open));
    let first = first.filter_map(|mark| mark.bytes().next());
    // Brackets for the end of a value in a string, `r` and `#` for raw strings,
    // `/` for an expression, `'` for a character.
    for b in first.chain(lang.quotes.iter().copied()).chain(*b"(){}r#/'") {
        out[usize::from(b)] = true;
    }
    out
}

impl Lexer<'_> {
    fn starts(&self, what: &str) -> bool {
        self.text[self.at..].starts_with(what.as_bytes())
    }

    fn skip_to_line_end(&mut self) {
        self.at =
            memchr::memchr(b'\n', &self.text[self.at..]).map_or(self.text.len(), |n| self.at + n);
    }

    fn skip_block(&mut self, open: &str, close: &str) {
        self.at += open.len();
        let mut depth = 1;
        while self.at < self.text.len() {
            if self.starts(close) {
                self.at += close.len();
                depth -= 1;
                if depth == 0 {
                    return;
                }
            } else if self.lang.nested && self.starts(open) {
                self.at += open.len();
                depth += 1;
            } else {
                self.at += 1;
            }
        }
    }

    /// Code up to `close` on this level, or to the end of the file.
    fn code(&mut self, pair: Option<(u8, u8)>, level: usize) {
        let mut depth = 0;
        // The last byte that is not a space: a `/` after a value divides.
        let mut last = b'\n';
        while self.at < self.text.len() {
            let b = self.text[self.at];
            if !self.begins[usize::from(b)] {
                self.code[self.at] = true;
                if !b.is_ascii_whitespace() {
                    last = b;
                }
                self.at += 1;
                continue;
            }
            if self.lang.line_comment.iter().any(|c| self.starts(c))
                && !(self.lang.family == "Lua" && self.starts("--[["))
            {
                // `$#` and `${x#y}` in a shell, `#[attribute]` in PHP.
                let inside = self.lang.family == "shell"
                    && !matches!(last_byte(self), None | Some(b' ' | b'\t' | b'\n' | b';'));
                let attribute = self.lang.family == "PHP" && self.starts("#[");
                if !inside && !attribute {
                    self.skip_to_line_end();
                    continue;
                }
            }
            if let Some((open, close)) = self.lang.block_comment
                && self.starts(open)
            {
                self.skip_block(open, close);
                continue;
            }
            if self.string(b, level) {
                last = b'"';
                continue;
            }
            if b == b'/' && self.lang.interpolation == Interpolation::Backtick && !after_value(last)
            {
                self.regex_literal();
                last = b'/';
                continue;
            }
            if let Some((open, close)) = pair {
                if b == open {
                    depth += 1;
                } else if b == close {
                    if depth == 0 {
                        self.at += 1;
                        return;
                    }
                    depth -= 1;
                }
            }
            self.code[self.at] = true;
            if !b.is_ascii_whitespace() {
                last = b;
            }
            self.at += 1;
        }
    }

    fn regex_literal(&mut self) {
        self.at += 1;
        let mut class = false;
        while self.at < self.text.len() {
            match self.text[self.at] {
                b'\\' => self.at += 1,
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => {
                    self.at += 1;
                    return;
                }
                b'\n' => return,
                _ => {}
            }
            self.at += 1;
        }
    }

    /// Steps over a string that starts here; `false` when none does.
    fn string(&mut self, b: u8, level: usize) -> bool {
        if self.lang.family == "Rust" && b == b'\'' {
            return self.rust_char();
        }
        // `r"…"`, `r#"…"#`, `#"…"#`: no escapes, closed by as many `#`.
        if matches!(b, b'r' | b'#') && matches!(self.lang.family, "Rust" | "Swift") {
            let from = self.at + usize::from(b == b'r');
            let hashes = self.text[from..].iter().take_while(|c| **c == b'#').count();
            let prefixed =
                self.at > 0 && ident(self.text[self.at - 1]) && self.text[self.at - 1] != b'b';
            let raw = (b == b'r') == (self.lang.family == "Rust") && !prefixed;
            if raw && b == b'#' && self.text.get(from + hashes) == Some(&b'"') {
                self.raw_swift(hashes, level);
                return true;
            }
            if raw && self.text.get(from + hashes) == Some(&b'"') {
                let mut close = vec![b'"'];
                close.extend(std::iter::repeat_n(b'#', hashes));
                let body = from + hashes + 1;
                self.at = memmem::find(&self.text[body..], &close)
                    .map_or(self.text.len(), |n| body + n + close.len());
                return true;
            }
        }
        if !self.lang.quotes.contains(&b) {
            return false;
        }
        let triple = self.lang.triple && self.text[self.at..].starts_with(&[b, b, b]);
        let before = &self.text[..self.at];
        let letters = before
            .iter()
            .rev()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        let prefix = &before[before.len() - letters.min(3)..];
        let formatted = match self.lang.interpolation {
            Interpolation::No => false,
            Interpolation::Backtick => b == b'`',
            Interpolation::FString => letters < 3 && prefix.iter().any(|c| c | 0x20 == b'f'),
            Interpolation::Dollar | Interpolation::Backslash => true,
        };
        let many_lines = triple || self.lang.multiline || b == b'`';
        self.at += if triple { 3 } else { 1 };
        while self.at < self.text.len() {
            let c = self.text[self.at];
            if c == b && (!triple || self.text[self.at..].starts_with(&[b, b, b])) {
                self.at += if triple { 3 } else { 1 };
                return true;
            }
            if c == b'\n' && !many_lines {
                return true;
            }
            if formatted && level < 40 {
                let (open, pair) = match self.lang.interpolation {
                    Interpolation::Backslash => ("\\(", (b'(', b')')),
                    Interpolation::FString => ("{", (b'{', b'}')),
                    _ => ("${", (b'{', b'}')),
                };
                // `{{` in a format string is a brace, not a value.
                if self.starts(open) && !(open == "{" && self.starts("{{")) {
                    self.at += open.len();
                    self.code(Some(pair), level + 1);
                    continue;
                }
            }
            let escape = c == b'\\' && !(b == b'`' && self.lang.family == "Go");
            let brace = self.lang.interpolation == Interpolation::FString && self.starts("{{");
            self.at += if escape || brace { 2 } else { 1 };
        }
        true
    }

    /// `#"…"#` and `#"""…"""#`: a value stands in it as `\#(…)`.
    fn raw_swift(&mut self, hashes: usize, level: usize) {
        let marks = "#".repeat(hashes);
        self.at += hashes;
        // `#"""#` is one quote mark, not the start of many lines.
        let many = self.starts("\"\"\"") && !self.starts(&format!("\"\"\"{marks}"));
        let quote = if many { "\"\"\"" } else { "\"" };
        let (close, open) = (format!("{quote}{marks}"), format!("\\{marks}("));
        self.at += quote.len();
        while self.at < self.text.len() {
            if self.starts(&close) {
                self.at += close.len();
                return;
            }
            if level < 40 && self.starts(&open) {
                self.at += open.len();
                self.code(Some((b'(', b')')), level + 1);
            } else if !many && self.text[self.at] == b'\n' {
                return;
            } else {
                self.at += 1;
            }
        }
    }

    /// `'x'` is a character, `'a` a lifetime.
    fn rust_char(&mut self) -> bool {
        let rest = &self.text[self.at + 1..];
        let end = match rest.first() {
            Some(b'\\') => rest[1..]
                .iter()
                .skip(1)
                .position(|c| *c == b'\'')
                .map(|n| n + 2),
            Some(b) => {
                let width = match b {
                    0..=0x7F => 1,
                    0x80..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                (rest.get(width) == Some(&b'\'')).then_some(width)
            }
            None => None,
        };
        match end {
            Some(n) => {
                self.at += n + 2;
                true
            }
            None => false,
        }
    }
}

fn last_byte(l: &Lexer) -> Option<u8> {
    l.at.checked_sub(1).map(|i| l.text[i])
}

fn after_value(last: u8) -> bool {
    ident(last) || matches!(last, b')' | b']' | b'}' | b'"' | b'$' | b'<')
}

fn code_mask(text: &[u8], lang: &Lang) -> Vec<bool> {
    let mut lexer = Lexer {
        text,
        lang,
        code: vec![false; text.len()],
        at: 0,
        begins: begins(lang),
    };
    lexer.code(None, 0);
    lexer.code
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    /// The name with an argument list after it.
    Call,
    /// `fn name`, `class Name`, `let name`: another thing with this name, or
    /// the definition itself.
    Declared,
    Imported,
    Named,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Relative to the searched folder.
    pub file: Arc<str>,
    pub line: u32,
    pub how: How,
    /// Code that only tests run.
    pub test: bool,
    /// What stands before the name: `js` in `js::parse`, `store` in
    /// `store.get`.
    pub qualifier: Option<String>,
}

const DECLARES: &[&str] = &[
    "fn",
    "def",
    "func",
    "function",
    "struct",
    "enum",
    "union",
    "trait",
    "class",
    "interface",
    "protocol",
    "extension",
    "type",
    "typealias",
    "const",
    "static",
    "let",
    "var",
    "val",
    "mod",
    "module",
    "namespace",
    "macro_rules",
    "record",
    "object",
    "actor",
    "case",
];

/// The word that ends before `end`, spaces between them skipped.
fn word_before(text: &[u8], end: usize) -> &[u8] {
    let mut to = end;
    while to > 0 && matches!(text[to - 1], b' ' | b'\t' | b'*' | b'&' | b'!') {
        to -= 1;
    }
    let from = text[..to]
        .iter()
        .rposition(|b| !ident(*b))
        .map_or(0, |i| i + 1);
    &text[from..to]
}

/// Past `<…>` and `::<…>`, on one line.
fn past_generics(text: &[u8], mut at: usize) -> usize {
    if text[at..].starts_with(b"::<") {
        at += 2;
    }
    if text.get(at) != Some(&b'<') {
        return at;
    }
    let mut depth = 0;
    for (n, b) in text[at..].iter().enumerate().take(120) {
        match b {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return at + n + 1;
                }
            }
            b'\n' | b';' => return at,
            _ => {}
        }
    }
    at
}

fn qualifier(text: &[u8], from: usize) -> Option<String> {
    let before = &text[..from];
    let end = if before.ends_with(b"::") || before.ends_with(b"?.") {
        from - 2
    } else if before.ends_with(b".") {
        from - 1
    } else {
        return None;
    };
    let start = text[..end]
        .iter()
        .rposition(|b| !ident(*b))
        .map_or(0, |i| i + 1);
    let word = std::str::from_utf8(&text[start..end]).ok()?;
    // `foo().name`: what stands before is a value without a name.
    Some(word.to_string())
}

/// The byte ranges of import statements, and where the tests of a Rust source
/// file begin.
fn statements(text: &[u8], code: &[bool], lang: &Lang) -> (Vec<(usize, usize)>, usize) {
    let mut imports = Vec::new();
    let mut tests = usize::MAX;
    let mut at = 0;
    while at < text.len() {
        let end = memchr::memchr(b'\n', &text[at..]).map_or(text.len(), |n| at + n);
        let line = &text[at..end];
        let indent = line.iter().take_while(|b| b.is_ascii_whitespace()).count();
        let mut word = &line[indent..];
        let live = code.get(at + indent) == Some(&true);
        if live && lang.family == "Rust" {
            if word.starts_with(b"#[cfg(test)]") && tests == usize::MAX {
                let next = text[end..].trim_ascii_start();
                let first = next.split(|b| *b == b'\n').next().unwrap_or_default();
                if first.starts_with(b"mod ") && first.contains(&b'{') {
                    tests = at;
                }
            }
            if let Some(rest) = word.strip_prefix(b"pub") {
                let skip = if rest.starts_with(b"(") {
                    memchr::memchr(b')', rest).map_or(0, |n| n + 1)
                } else {
                    0
                };
                word = rest[skip..].trim_ascii_start();
            }
        }
        let starts = |w: &str| {
            word.starts_with(w.as_bytes())
                && !word.get(w.len()).is_some_and(|b| ident(*b) || *b == b'(')
        };
        // `from "module"` and `;` end one that runs over lines.
        let until: Option<&[u8]> = match lang.family {
            "Rust" if starts("use") => Some(b";"),
            "JavaScript/TypeScript"
                if starts("import")
                    || (starts("export") && memmem::find(line, b" from ").is_some()) =>
            {
                Some(b"\n")
            }
            "Python" if starts("import") || starts("from") => Some(b"\n"),
            "Go" if starts("import") => Some(b"\n"),
            "C" if word.starts_with(b"#include") => Some(b"\n"),
            "Rust"
            | "JavaScript/TypeScript"
            | "Python"
            | "Go"
            | "C"
            | "SQL"
            | "shell"
            | "Terraform" => None,
            _ if starts("import") || starts("use") || starts("using") || starts("require") => {
                Some(b"\n")
            }
            _ => None,
        };
        if live && let Some(until) = until {
            let mut stop = memmem::find(&text[at..], until).map_or(text.len(), |n| at + n);
            // An open bracket on the first line: up to the line that closes it.
            let open = |b: u8| line.contains(&b);
            for (o, c) in [(b'{', b'}'), (b'(', b')')] {
                if until == b"\n" && open(o) && !open(c) {
                    let close = memchr::memchr(c, &text[at..]).map_or(text.len(), |n| at + n);
                    stop = memchr::memchr(b'\n', &text[close..]).map_or(text.len(), |n| close + n);
                }
            }
            imports.push((at, stop));
            at = memchr::memchr(b'\n', &text[stop..]).map_or(text.len(), |n| stop + n);
        } else {
            at = end;
        }
        at += 1;
    }
    (imports, tests)
}

/// `<Name …>` makes the component; the `<` of `Array<Name>` stands behind a
/// word.
fn renders(text: &[u8], from: usize) -> bool {
    let Some(before) = text[..from].strip_suffix(b"<") else {
        return false;
    };
    text[from].is_ascii_uppercase() && !before.last().is_some_and(|b| ident(*b) || *b == b'.')
}

/// The names looked for. Most words of a file are told apart from them by their
/// first letter and their length.
struct Wanted<'n> {
    names: HashSet<&'n [u8]>,
    /// By first byte: a bit for each length, all from 63 on together.
    lengths: [u64; 256],
}

impl<'n> Wanted<'n> {
    fn of(names: &[&'n str]) -> Wanted<'n> {
        let mut lengths = [0; 256];
        for name in names.iter().map(|n| n.as_bytes()) {
            if let Some(first) = name.first() {
                lengths[usize::from(*first)] |= 1 << name.len().min(63);
            }
        }
        Wanted {
            names: names.iter().map(|n| n.as_bytes()).collect(),
            lengths,
        }
    }

    fn contains(&self, word: &[u8]) -> bool {
        word.first()
            .is_some_and(|first| self.lengths[usize::from(*first)] & (1 << word.len().min(63)) != 0)
            && self.names.contains(word)
    }
}

/// One file's lines that name one of `wanted`: per name the hits, and how often
/// a comment or a string names it.
fn read_hits<'n>(
    file: &str,
    text: &[u8],
    lang: &Lang,
    wanted: &Wanted<'n>,
    out: &mut HashMap<&'n [u8], Named>,
) {
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if !ident(text[at]) {
            at += 1;
            continue;
        }
        let from = at;
        while at < text.len() && ident(text[at]) {
            at += 1;
        }
        if wanted.contains(&text[from..at]) {
            words.push((from, at));
        }
    }
    if words.is_empty() {
        return;
    }
    let shared: Arc<str> = Arc::from(file);
    let code = code_mask(text, lang);
    let (imports, tests) = statements(text, &code, lang);
    let in_test_file = is_test_path(file);
    let (mut line, mut counted) = (1, 0);
    for (from, to) in words {
        line += memchr::memchr_iter(b'\n', &text[counted..from]).count() as u32;
        counted = from;
        let Some(name) = wanted.names.get(&text[from..to]) else {
            continue;
        };
        let named = out.entry(name).or_default();
        if !code[from] {
            named.quiet += 1;
            continue;
        }
        let before = word_before(text, from);
        let mut after = past_generics(text, to);
        while matches!(text.get(after), Some(b' ' | b'\t')) {
            after += 1;
        }
        let next = text.get(after).copied();
        let macro_call =
            lang.family == "Rust" && next == Some(b'!') && text.get(after + 1) != Some(&b'=');
        let declared = std::str::from_utf8(before).is_ok_and(|w| DECLARES.contains(&w))
            // `case NAME:` compares outside Swift.
            && !(before == b"case" && lang.family != "Swift");
        let imported = imports.iter().any(|(a, b)| (*a..=*b).contains(&from));
        let shell = lang.family == "shell";
        let how = if imported {
            How::Imported
        // `name() { … }` defines it in a shell, and a bare word runs it.
        } else if declared || (shell && next == Some(b'(')) {
            How::Declared
        } else if (shell
            && next != Some(b'=')
            && !matches!(from.checked_sub(1).map(|i| text[i]), Some(b'$' | b'{')))
            || next == Some(b'(')
            || macro_call
            || (lang.family == "JavaScript/TypeScript"
                // Without JSX, `<Name>` changes the type of a value.
                && !file.ends_with("ts")
                && renders(text, from))
            || (next == Some(b'{')
                && lang.family == "Swift"
                && text.get(from.wrapping_sub(1)) == Some(&b'.'))
        {
            How::Call
        } else {
            How::Named
        };
        let hit = Hit {
            file: shared.clone(),
            line,
            how,
            test: in_test_file || from > tests,
            qualifier: qualifier(text, from),
        };
        match named.hits.last_mut() {
            // One row per line: the strongest reading of it.
            Some(held) if held.file == hit.file && held.line == line => {
                if hit.how < held.how {
                    *held = hit;
                }
            }
            _ => named.hits.push(hit),
        }
    }
}

/// `tests/…`, `x.test.ts`, `FooTests.swift`, `foo_test.go`, `FooIT.java`.
pub fn is_test_path(file: &str) -> bool {
    let mut parts: Vec<&str> = file.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    let in_dir = parts.iter().any(|d| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "e2e" | "spec" | "specs"
        ) || d.ends_with("Tests")
            || d.ends_with("_tests")
    });
    let stem = name.split('.').next().unwrap_or_default();
    in_dir
        || matches!(stem, "test" | "tests")
        || name.contains(".test.")
        || name.contains(".spec.")
        || ["Test", "Tests", "_test", "_tests", "_spec"]
            .iter()
            .any(|end| stem.ends_with(end))
        || name.ends_with("IT.java")
        || stem.starts_with("test_")
}

#[derive(Debug, Clone, Default)]
pub struct Named {
    pub hits: Vec<Hit>,
    /// Times it stands in a comment or a string.
    pub quiet: usize,
}

/// A call that runs over lines is placed at its first one: the name may stand
/// this many lines below.
pub(crate) const REACH: u32 = 8;

impl Named {
    /// For the places in one file: keeps the calls that stand for none of the
    /// `known` lines of it.
    pub(crate) fn keep_unknown_calls(&mut self, known: impl IntoIterator<Item = u32>) {
        let told: HashSet<u32> = known
            .into_iter()
            .filter_map(|line| {
                let reach = line..line + REACH;
                self.hits.iter().map(|h| h.line).find(|l| reach.contains(l))
            })
            .collect();
        self.hits
            .retain(|h| h.how == How::Call && !told.contains(&h.line));
    }

    /// The call lines that stand for none of the known places.
    pub(crate) fn unknown_calls<'a>(
        &self,
        known: impl IntoIterator<Item = (&'a str, u32)>,
    ) -> Vec<&Hit> {
        let mut by_file: HashMap<&str, Vec<&Hit>> = HashMap::new();
        for hit in &self.hits {
            by_file.entry(&hit.file).or_default().push(hit);
        }
        let mut told: HashSet<(&str, u32)> = HashSet::new();
        for (file, line) in known {
            let hit = by_file
                .get(file)
                .and_then(|hits| hits.iter().find(|h| (line..line + REACH).contains(&h.line)));
            if let Some(hit) = hit {
                told.insert((&hit.file, hit.line));
            }
        }
        self.hits
            .iter()
            .filter(|h| h.how == How::Call && !told.contains(&(&*h.file, h.line)))
            .collect()
    }
}

/// What a search looked at and found.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub names: HashMap<String, Named>,
    /// Files read.
    pub files: usize,
    /// Files too large, unreadable, or not reached in time.
    pub skipped: usize,
}

/// Tool output and dependencies, never the project's own text.
const SKIPPED_DIRS: &[&str] = &[
    "graphify-out",
    ".marvin",
    "node_modules",
    "vendor",
    "dist",
    ".next",
];

/// The project's files under `root`: tracked ones and new ones git does not
/// ignore. Nothing outside a git checkout.
pub async fn files(env: &[(String, String)], root: &str) -> Vec<String> {
    let args = ["ls-files", "-z", "-co", "--exclude-standard"].map(String::from);
    let run = exec::run(Run {
        cwd: Some(root),
        timeout: Duration::from_secs(10),
        max_buffer: 64 * 1024 * 1024,
        ..Run::new("git", &args, env)
    });
    let Ok(out) = run.await else {
        return Vec::new();
    };
    let mut files: Vec<String> = out
        .stdout
        .split('\0')
        // A repository inside this one is listed as a folder.
        .filter(|f| !f.is_empty() && !f.ends_with('/'))
        .filter(|f| !f.split('/').any(|dir| SKIPPED_DIRS.contains(&dir)))
        .map(str::to_string)
        .collect();
    // A file in a merge conflict is listed once per side.
    files.dedup();
    files
}

/// What stands at a listed path.
pub enum Place {
    Gone,
    /// A link, or a file a linked folder leads to outside the project.
    Elsewhere,
    Here(PathBuf, Metadata),
}

/// Looks at `file` (relative to `root`, a real path). A link in the repository
/// can lead to any file of the machine, so none is followed out of `root`.
pub fn place(root: &Path, file: &str) -> Place {
    let path = root.join(file);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return Place::Gone;
    };
    if meta.is_symlink() {
        return Place::Elsewhere;
    }
    match std::fs::canonicalize(&path) {
        Ok(real) if real.starts_with(root) => Place::Here(real, meta),
        Ok(_) => Place::Elsewhere,
        Err(_) => Place::Gone,
    }
}

pub(crate) const MAX_BYTES: u64 = 2 * 1024 * 1024;
const TIME: Duration = Duration::from_secs(8);
const THREADS: usize = 4;

/// Reads `files` (relative to `root`) and finds the lines that name one of
/// `names`. With `family`, only files of that family of languages; files
/// without a known language count as one text without comments.
pub fn search(root: &str, files: &[String], names: &[&str], family: Option<&str>) -> Scan {
    if names.is_empty() {
        return Scan::default();
    }
    search_each(root, files, names, family, |_, _, _| {}, |_, _, _| {})
}

/// [`search`], and every file it reads is shown to `each`, also without names.
/// `keep` drops from the places of one name in one file those that are not
/// needed: a common name stands in some million of them.
pub(crate) fn search_each(
    root: &str,
    files: &[String],
    names: &[&str],
    family: Option<&str>,
    each: impl Fn(&str, &[u8], &Lang) + Sync,
    keep: impl Fn(&str, &str, &mut Named) + Sync,
) -> Scan {
    let wanted = Wanted::of(names);
    let Ok(real_root) = std::fs::canonicalize(root) else {
        return Scan::default();
    };
    let one = (names.len() == 1).then(|| memmem::Finder::new(names[0].as_bytes()));
    let chosen: Vec<(&String, &Lang)> = files
        .iter()
        .filter_map(|f| {
            let lang = lang_of(f)?;
            family
                .is_none_or(|want| lang.family == want)
                .then_some((f, lang))
        })
        .collect();
    let (next, read, skipped) = (
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    let started = Instant::now();
    let work = || {
        let mut found: HashMap<&[u8], Named> = HashMap::new();
        let mut here: HashMap<&[u8], Named> = HashMap::new();
        while let Some((file, lang)) = chosen.get(next.fetch_add(1, Ordering::Relaxed)) {
            // Git still lists what is no longer on disk.
            let Place::Here(path, meta) = place(&real_root, file) else {
                continue;
            };
            let small = meta.is_file() && meta.len() <= MAX_BYTES;
            let text = (small && started.elapsed() < TIME)
                .then(|| std::fs::read(&path).ok())
                .flatten();
            let Some(text) = text else {
                skipped.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            read.fetch_add(1, Ordering::Relaxed);
            each(file, &text, lang);
            if one.as_ref().is_some_and(|f| f.find(&text).is_none()) {
                continue;
            }
            read_hits(file, &text, lang, &wanted, &mut here);
            for (name, mut named) in here.drain() {
                keep(
                    std::str::from_utf8(name).unwrap_or_default(),
                    file,
                    &mut named,
                );
                let held = found.entry(name).or_default();
                held.hits.append(&mut named.hits);
                held.quiet += named.quiet;
            }
        }
        found
    };
    let parts: Vec<HashMap<&[u8], Named>> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(work)).collect();
        threads.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut names: HashMap<String, Named> = HashMap::new();
    for part in parts {
        for (name, mut found) in part {
            let held = names
                .entry(String::from_utf8_lossy(name).into_owned())
                .or_default();
            held.hits.append(&mut found.hits);
            held.quiet += found.quiet;
        }
    }
    for found in names.values_mut() {
        found
            .hits
            .sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    }
    Scan {
        names,
        files: read.into_inner(),
        skipped: skipped.into_inner(),
    }
}

/// Files outside the known languages that hold `name` as a word: a page, a
/// configuration, a document.
pub fn other_files(root: &str, files: &[String], name: &str) -> Vec<String> {
    let Ok(real_root) = std::fs::canonicalize(root) else {
        return Vec::new();
    };
    let finder = memmem::Finder::new(name.as_bytes());
    let started = Instant::now();
    files
        .iter()
        .filter(|f| lang_of(f).is_none())
        .filter(|f| {
            if started.elapsed() >= TIME {
                return false;
            }
            let Place::Here(path, meta) = place(&real_root, f) else {
                return false;
            };
            meta.is_file()
                && meta.len() <= MAX_BYTES
                && std::fs::read(&path).is_ok_and(|text| {
                    memchr::memchr(0, &text[..text.len().min(1024)]).is_none()
                        && finder.find_iter(&text).any(|at| {
                            let end = at + name.len();
                            !(at > 0 && ident(text[at - 1]))
                                && !text.get(end).is_some_and(|b| ident(*b))
                        })
                })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_at_a_time_gives_the_same_unknown_calls() {
        let hit = |line, how| Hit {
            file: Arc::from("a.rs"),
            line,
            how,
            test: false,
            qualifier: None,
        };
        let hows = [How::Call, How::Named, How::Declared];
        for shape in 0..3_usize.pow(5) {
            // Lines 2, 5, 8 …: a known one reaches over two or three of them.
            let hits = (0..5).map(|i| hit(2 + 3 * i, hows[shape / 3_usize.pow(i) % 3]));
            let whole = Named {
                hits: hits.collect(),
                quiet: 0,
            };
            for known in [vec![], vec![2], vec![1, 9], vec![3, 4], vec![14, 20]] {
                let all = known.iter().map(|l| ("a.rs", *l));
                let want: Vec<Hit> = whole.unknown_calls(all).into_iter().cloned().collect();
                let mut kept = whole.clone();
                kept.keep_unknown_calls(known.iter().copied());
                assert_eq!(kept.hits, want, "{shape} {known:?}");
            }
        }
    }
}
