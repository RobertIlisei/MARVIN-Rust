//! The one path by which a shell command runs without asking (ADR-0030).
//!
//! A command is proven only when every part of it is in a small grammar, every
//! program is in a short table with its options listed one by one, and every
//! path it names is checked. Anything else leaves it where it was: a confirm,
//! or a refusal for a turn that may only read. Nothing here refuses anything.
//!
//! The limits are counted, never timed, so a command always gets the same
//! answer.

use crate::work;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::time::Duration;

use unicode_normalization::UnicodeNormalization;

use crate::fs_constants::is_secret_file_name;
use crate::git_index::{Tracked, each_entry};
use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, expand_path, lexical_path, may_be_within, physical_path, within};
use crate::posix;
use crate::read_only_commands::branch_only_lists;

/// What a session may read.
#[derive(Debug, Clone, Copy)]
pub struct ReadScope<'a> {
    /// The session's directory: its worktree, or the project.
    pub cwd: &'a str,
    /// The project root.
    pub project: &'a str,
    /// The home folder.
    pub home: &'a str,
    /// MARVIN's data folder.
    pub data_dir: &'a str,
    /// No folders are known: only what a name alone settles is proven.
    pub blind: bool,
}

impl<'a> ReadScope<'a> {
    pub fn new(cwd: &'a str, project: &'a str, home: &'a str, data_dir: &'a str) -> Self {
        ReadScope {
            cwd,
            project,
            home,
            data_dir,
            blind: false,
        }
    }

    /// The scope when no session's folders are known.
    pub fn no_session(home: &'a str, data_dir: &'a str) -> Self {
        ReadScope {
            blind: true,
            ..Self::new("/.marvin-no-session", "/.marvin-no-session", home, data_dir)
        }
    }
}

// ── Limits ──────────────────────────────────────────────────────────────────

/// In UTF-16 units.
const MAX_LENGTH: usize = 4_000;
const MAX_WORDS: usize = 300;
/// Commands run, counting every turn of every loop.
const MAX_RUNS: usize = 100;
/// Paths resolved.
const MAX_PATHS: usize = 2_000;
/// Directory entries looked at.
const MAX_ENTRIES: usize = 20_000;
/// Steps spent matching file names.
const MAX_STEPS: usize = 500_000;
/// In UTF-16 units.
const MAX_PATTERN: usize = 100;

/// Why something is not proven, for the message.
mod why {
    pub const SYNTAX: &str = "shell syntax this rule does not read";
    pub const LONG: &str = "the command is too long for this rule";
    pub const TOOL: &str = "not one of the programs this rule knows";
    pub const OPTION: &str = "an option that is not on the list";
    pub const ORDER: &str = "an option after a file name";
    pub const OPERAND: &str = "an argument this rule does not allow";
    pub const OUTSIDE: &str = "a path outside the project";
    pub const SECRET: &str = "it can show a secret file";
    pub const PATCH: &str =
        "its patch can show a secret file; name each file after `--`, or use --stat";
    pub const ID: &str =
        "an id can be a secret file's own; write `'<id>^{commit}'`, which only a commit is";
    pub const MANY: &str = "too many files to look through";
    pub const REPOSITORY: &str =
        "not the session's own git repository, or its config starts programs";
    pub const LOOP: &str = "a loop value that would change the command";
}

/// The part of a command that keeps it from being proven, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Unproven {
    pub at: String,
    pub why: &'static str,
}

#[derive(Default)]
struct Fault {
    at: Option<String>,
    why: Option<&'static str>,
}

// ── The grammar ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Word {
    /// Quotes removed. A loop variable stands as `\u{1}name\u{1}`.
    text: String,
    /// Holds an unquoted `*`, `?` or `[`, which the shell would expand.
    glob: bool,
}

#[derive(Debug, Clone)]
enum Command {
    Simple {
        words: Vec<Word>,
        piped: bool,
    },
    Loop {
        each: String,
        over: Vec<Word>,
        body: Vec<Command>,
    },
}

/// Ends an unquoted word.
fn breaks(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')'
    )
}

/// Every character an unquoted word may be made of.
fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_.,:@%+=/-".contains(c)
}

struct Parser<'a> {
    text: Vec<char>,
    i: usize,
    count: usize,
    home: &'a str,
    fault: &'a mut Fault,
}

impl Parser<'_> {
    fn at(&self, i: usize) -> Option<char> {
        self.text.get(i).copied()
    }

    fn peek(&self) -> Option<char> {
        self.at(self.i)
    }

    fn done(&self) -> bool {
        self.i >= self.text.len()
    }

    fn slice(&self, from: usize, len: usize) -> String {
        let from = from.min(self.text.len());
        let to = (from + len).min(self.text.len());
        self.text[from..to].iter().collect()
    }

    fn no<T>(&mut self, from: usize) -> Option<T> {
        if self.fault.at.is_none() {
            let shown = js::head16(&self.slice(from, 30), 30);
            let line = shown.split('\n').next().unwrap_or_default();
            self.fault.at = Some(if line.is_empty() {
                "the end of the command".to_string()
            } else {
                line.to_string()
            });
        }
        None
    }

    fn blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => self.i += 1,
                Some('\\') if self.at(self.i + 1) == Some('\n') => self.i += 2,
                Some('#') => {
                    while !self.done() && self.peek() != Some('\n') {
                        self.i += 1;
                    }
                }
                _ => return,
            }
        }
    }

    /// `$name` or `${name}`, lower case only.
    fn variable(&mut self) -> Option<String> {
        let window: Vec<char> = self.slice(self.i, 64).chars().collect();
        if window.first() != Some(&'$') {
            return None;
        }
        let braced = window.get(1) == Some(&'{');
        let from = if braced { 2 } else { 1 };
        if !window.get(from).is_some_and(char::is_ascii_lowercase) {
            return None;
        }
        let end = from
            + window[from..]
                .iter()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || **c == '_')
                .count();
        let name: String = window[from..end].iter().collect();
        let used = if braced {
            if window.get(end) != Some(&'}') {
                return None;
            }
            end + 1
        } else {
            if window
                .get(end)
                .is_some_and(|c| c.is_ascii_alphanumeric() || "_[:".contains(*c))
            {
                return None;
            }
            end
        };
        self.i += used;
        Some(format!("\u{1}{name}\u{1}"))
    }

    fn word(&mut self) -> Option<Word> {
        let from = self.i;
        let mut out = String::new();
        let mut glob = false;
        let mut quoted_meta = false;
        let meta = |c: char| matches!(c, '*' | '?' | '[');
        // zsh expands `=name` to a path, and `=(…)` runs a command.
        if self.peek() == Some('=') && !breaks(self.at(self.i + 1).unwrap_or(' ')) {
            return self.no(self.i);
        }
        if self.peek() == Some('~') && self.at(self.i + 1) == Some('/') {
            out.push_str(self.home);
            self.i += 1;
        }
        while let Some(c) = self.peek().filter(|&c| !breaks(c)) {
            match c {
                '\'' => {
                    let Some(end) = (self.i + 1..self.text.len()).find(|&k| self.text[k] == '\'')
                    else {
                        return self.no(from);
                    };
                    for &q in &self.text[self.i + 1..end] {
                        quoted_meta |= meta(q);
                        out.push(q);
                    }
                    self.i = end + 1;
                }
                '"' => {
                    self.i += 1;
                    loop {
                        let q = match self.peek() {
                            None | Some('`') => return self.no(from),
                            Some('"') => break,
                            Some(q) => q,
                        };
                        if q == '$' {
                            // `"^x$"`: a dollar with nothing to name stays one.
                            if self.at(self.i + 1).is_some_and(|n| "\"|)".contains(n)) {
                                out.push('$');
                                self.i += 1;
                                continue;
                            }
                            let Some(v) = self.variable() else {
                                return self.no(from);
                            };
                            out.push_str(&v);
                            continue;
                        }
                        if q == '\\'
                            && let Some(next) =
                                self.at(self.i + 1).filter(|&n| "\"\\$`\n".contains(n))
                        {
                            if next != '\n' {
                                out.push(next);
                            }
                            self.i += 2;
                            continue;
                        }
                        quoted_meta |= meta(q);
                        out.push(q);
                        self.i += 1;
                    }
                    self.i += 1;
                }
                '\\' => {
                    // `find . \( … \)`, and a line carried on.
                    let next = self.at(self.i + 1);
                    let Some(next) = next.filter(|&n| matches!(n, '(' | ')' | '\n')) else {
                        return self.no(from);
                    };
                    if next != '\n' {
                        out.push(next);
                    }
                    self.i += 2;
                }
                '$' => {
                    let Some(v) = self.variable() else {
                        return self.no(from);
                    };
                    out.push_str(&v);
                }
                '*' | '?' | '[' | ']' => {
                    // `[` and `]` on their own are the test command.
                    glob |= c != ']';
                    out.push(c);
                    self.i += 1;
                }
                '~' => {
                    // `HEAD~2`. Any other use is zsh's to expand.
                    let window: Vec<char> = self.slice(self.i, 12).chars().collect();
                    let end = 1 + window[1..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .count();
                    let ends = window
                        .get(end)
                        .is_none_or(|&c| js::is_space(c) || ";&|<>)~.:/".contains(c));
                    if out.is_empty() || !ends {
                        return self.no(from);
                    }
                    out.push(c);
                    self.i += 1;
                }
                '!' if self.i == from && breaks(self.at(self.i + 1).unwrap_or(' ')) => {
                    out.push(c);
                    self.i += 1;
                }
                '!' if self.i == from && self.at(self.i + 1) == Some('=') => {
                    out.push_str("!=");
                    self.i += 2;
                }
                _ if plain(c) => {
                    out.push(c);
                    self.i += 1;
                }
                _ => return self.no(from),
            }
        }
        // `test -v 'a[$(id)]'` runs a substitution held in a quoted word, and a
        // quoted `*` beside a bare one cannot be told apart afterwards.
        if out.contains("$(") || out.contains('`') || (glob && quoted_meta) {
            return self.no(from);
        }
        self.count += 1;
        if self.count > MAX_WORDS {
            return self.no(from);
        }
        Some(Word { text: out, glob })
    }

    /// `>/dev/null`, `2>&1`, `&>/dev/null`: the only redirections, of 1 and 2.
    fn redirection(&mut self) -> bool {
        let window = self.slice(self.i, 40);
        let ends = |end: usize| {
            window[end..]
                .chars()
                .next()
                .is_none_or(|c| " \t\n;&|)<>".contains(c))
        };
        let found = js_re!(r"^[12&]?>>?[ \t]*/dev/null")
            .find(&window)
            .filter(|m| ends(m.end()))
            .or_else(|| {
                js_re!(r"^[12]?>&[ \t]*[12]")
                    .find(&window)
                    .filter(|m| ends(m.end()))
            });
        match found {
            Some(m) => {
                self.i += window[..m.end()].chars().count();
                true
            }
            None => false,
        }
    }

    fn simple(&mut self) -> Option<Command> {
        let mut words = Vec::new();
        loop {
            self.blanks();
            // `0>/dev/null` or `>&-` closes or moves a stream a program may look at.
            if js_re!(r"^(?:\d\d|[03-9])[<>]").is_match(&self.slice(self.i, 3)) {
                return self.no(self.i);
            }
            if self.redirection() {
                continue;
            }
            match self.peek() {
                None | Some('\n' | ';' | '|' | '&') => break,
                Some(c) if breaks(c) => return self.no(self.i),
                _ => words.push(self.word()?),
            }
        }
        if words.is_empty() {
            return self.no(self.i);
        }
        Some(Command::Simple {
            words,
            piped: false,
        })
    }

    fn keyword(&mut self, name: &str) -> bool {
        let n = name.len();
        let rest = self.slice(self.i, n + 1);
        if !rest
            .strip_prefix(name)
            .is_some_and(|r| r.chars().next().is_none_or(breaks))
        {
            return false;
        }
        self.i += n;
        true
    }

    fn separators(&mut self) {
        loop {
            self.blanks();
            if matches!(self.peek(), Some(';' | '\n')) {
                self.i += 1;
            } else {
                return;
            }
        }
    }

    fn for_loop(&mut self, depth: usize) -> Option<Command> {
        self.blanks();
        let name = self.word();
        self.blanks();
        // zsh ties `path`, `fpath`, `cdpath`… to the search paths: only names
        // known to be plain.
        let Some(name) = name.filter(|n| {
            js_re!(r"^(?:[a-z]|file|fn|dir|name|entry|item|src|doc|mod|pkg)$").is_match(&n.text)
        }) else {
            return self.no(self.i);
        };
        if !self.keyword("in") {
            return self.no(self.i);
        }
        let mut over = Vec::new();
        loop {
            self.blanks();
            if matches!(self.peek(), Some(';' | '\n')) {
                break;
            }
            if self.peek().is_none_or(breaks) {
                return self.no(self.i);
            }
            let Some(word) = self.word().filter(|w| !w.text.contains('\u{1}')) else {
                return self.no(self.i);
            };
            over.push(word);
        }
        self.separators();
        if !self.keyword("do") {
            return self.no(self.i);
        }
        match self.list(depth + 1, Some("done")) {
            Some(body) if !over.is_empty() => Some(Command::Loop {
                each: name.text,
                over,
                body,
            }),
            _ => self.no(self.i),
        }
    }

    fn list(&mut self, depth: usize, until: Option<&str>) -> Option<Vec<Command>> {
        let mut out = Vec::new();
        if depth > 3 {
            return self.no(self.i);
        }
        let mut piped = false;
        loop {
            self.separators();
            if self.done() {
                return if until.is_none() && !out.is_empty() {
                    Some(out)
                } else {
                    self.no(self.i)
                };
            }
            if until.is_some_and(|u| self.keyword(u)) {
                return if out.is_empty() {
                    self.no(self.i)
                } else {
                    Some(out)
                };
            }
            let mut command = if self.keyword("for") {
                self.for_loop(depth)?
            } else {
                self.simple()?
            };
            if let Command::Simple { piped: p, .. } = &mut command {
                *p = piped;
            }
            out.push(command);
            self.blanks();
            // A loop may be followed by the redirections of the whole loop.
            while self.redirection() {
                self.blanks();
            }
            let two = self.slice(self.i, 2);
            if matches!(two.as_str(), "&&" | "||" | "|&") {
                self.i += 2;
            } else if matches!(self.peek(), Some('|' | ';' | '\n')) {
                self.i += 1;
            } else if !self.done() {
                return self.no(self.i);
            } else {
                continue;
            }
            piped = two == "|&" || (two != "||" && two.starts_with('|'));
            // `a &&` or `a |` with nothing after it is not a command.
            if two == "&&" || two.starts_with('|') {
                self.separators();
                if self.done() {
                    return self.no(self.i);
                }
            }
        }
    }
}

/// The commands of `text`, or None if anything in it is outside the grammar.
fn parse(text: &str, home: &str, fault: &mut Fault) -> Option<Vec<Command>> {
    if js::len16(text) > MAX_LENGTH {
        fault.at = Some("a command this long".into());
        fault.why = Some(why::LONG);
        return None;
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\t' && c != '\n')
    {
        fault.at = Some("a control character".into());
        return None;
    }
    Parser {
        text: text.chars().collect(),
        i: 0,
        count: 0,
        home,
        fault,
    }
    .list(0, None)
}

// ── The table ───────────────────────────────────────────────────────────────

/// What a value may be. `Text` is any word the shell leaves as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    List,
    Char,
    Text,
}

use Kind::{Char as C, List as I, Number as N, Text as T};

#[derive(Clone, Copy)]
struct Reader {
    /// Letters that take no value.
    flags: &'static str,
    /// Letters that take the rest of the word, or the next one.
    values: &'static [(char, Kind)],
    /// Letters whose value is only ever in the same word.
    glued: &'static [(char, Kind)],
    /// Whole options that take no value, as written.
    exact: &'static str,
    /// Long names that take no value, written without their dashes.
    long: &'static str,
    /// Long options written `--name=value`, never in two words.
    named: &'static [(&'static str, Kind)],
    /// `-20`, the old way to give a count.
    counts: bool,
}

const NONE: Reader = Reader {
    flags: "",
    values: &[],
    glued: &[],
    exact: "",
    long: "",
    named: &[],
    counts: false,
};

const fn flags(flags: &'static str) -> Reader {
    Reader { flags, ..NONE }
}

/// The programs read by their options alone, each as its manual has it.
fn reader(tool: &str) -> Option<Reader> {
    Some(match tool {
        "ls" => Reader {
            exact: "--color",
            named: &[("color", T)],
            ..flags("1AaCcdFfGghiklmnOopqRrSsTtUux@")
        },
        "cat" => flags("belnstuv"),
        "head" => Reader {
            values: &[('n', N), ('c', N)],
            counts: true,
            ..NONE
        },
        "tail" => Reader {
            values: &[('n', N), ('c', N), ('b', N)],
            counts: true,
            ..flags("qr")
        },
        "wc" => flags("clmwL"),
        "grep" => Reader {
            values: &[('e', T), ('m', N), ('A', N), ('B', N), ('C', N)],
            long: "color colour line-number ignore-case recursive count files-with-matches files-without-match only-matching word-regexp line-regexp fixed-strings extended-regexp quiet silent no-messages no-filename with-filename null text invert-match line-buffered",
            named: &[
                ("include", T),
                ("exclude", T),
                ("exclude-dir", T),
                ("color", T),
                ("colour", T),
                ("context", N),
                ("after-context", N),
                ("before-context", N),
                ("max-count", N),
                ("regexp", T),
            ],
            counts: true,
            ..flags("abcEFGHhIiLlnoqrsvwx")
        },
        "rg" => Reader {
            values: &[
                ('e', T),
                ('g', T),
                ('t', T),
                ('T', T),
                ('A', N),
                ('B', N),
                ('C', N),
                ('m', N),
                ('M', N),
                ('d', N),
            ],
            long: "hidden files stats count count-matches line-number no-line-number ignore-case smart-case case-sensitive word-regexp fixed-strings files-with-matches files-without-match no-heading heading multiline multiline-dotall pcre2 only-matching column trim invert-match with-filename no-filename quiet no-messages vimgrep null",
            named: &[
                ("glob", T),
                ("type", T),
                ("type-not", T),
                ("max-depth", N),
                ("context", N),
                ("after-context", N),
                ("before-context", N),
                ("max-count", N),
                ("color", T),
                ("max-columns", N),
                ("regexp", T),
                ("sort", T),
            ],
            ..flags("aciFHIlnNoPqsSUvwx.0")
        },
        "sort" => Reader {
            values: &[('k', T), ('t', C)],
            long: "reverse numeric-sort unique ignore-case human-numeric-sort version-sort stable check",
            ..flags("bcCdfghiMnRrsuVz")
        },
        "uniq" => Reader {
            values: &[('f', N), ('s', N)],
            ..flags("cdiu")
        },
        "cut" => Reader {
            values: &[('b', I), ('c', I), ('f', I), ('d', C)],
            ..flags("nsw")
        },
        "tr" => flags("cCdsu"),
        "diff" => Reader {
            values: &[('U', N), ('C', N)],
            long: "brief ignore-space-change ignore-all-space ignore-blank-lines side-by-side color report-identical-files text",
            named: &[("unified", N), ("context", N), ("color", T)],
            ..flags("abBdiqstuwy")
        },
        "basename" => Reader {
            values: &[('s', T)],
            ..flags("a")
        },
        "dirname" => NONE,
        "realpath" => flags("q"),
        "pwd" => flags("LP"),
        "file" => Reader {
            long: "brief mime mime-type mime-encoding",
            ..flags("bhiIL")
        },
        "stat" => Reader {
            values: &[('f', T), ('t', T)],
            ..flags("FLlnqrsx")
        },
        "du" => Reader {
            values: &[('d', N)],
            ..flags("acghkmsx")
        },
        _ => return None,
    })
}

const LOG: Reader = Reader {
    values: &[('n', N), ('S', T), ('G', T)],
    glued: &[('U', N)],
    long: "oneline stat shortstat numstat name-only name-status graph decorate all no-merges merges first-parent follow reverse patch no-patch abbrev-commit no-decorate date-order topo-order left-right branches remotes tags no-color color summary cached staged word-diff check quiet exit-code ignore-space-change ignore-all-space merge-base pretty abbrev",
    named: &[
        ("max-count", N),
        ("since", T),
        ("until", T),
        ("author", T),
        ("grep", T),
        ("format", T),
        ("pretty", T),
        ("date", T),
        ("decorate", T),
        ("stat", T),
        ("abbrev", N),
        ("color", T),
        ("diff-filter", T),
        ("unified", N),
        ("word-diff", T),
    ],
    counts: true,
    ..flags("pwb")
};

fn git_reader(sub: &str) -> Option<Reader> {
    Some(match sub {
        "status" => Reader {
            exact: "-uno -uall -unormal",
            long: "short branch porcelain long untracked-files ignored show-stash ahead-behind no-ahead-behind",
            named: &[("porcelain", T), ("untracked-files", T), ("ignored", T)],
            ..flags("sbz")
        },
        "log" | "show" | "diff" => LOG,
        "rev-list" => Reader {
            values: &[('n', N)],
            long: "count all reverse no-merges merges first-parent left-right",
            named: &[("max-count", N), ("since", T), ("until", T)],
            counts: true,
            ..NONE
        },
        "rev-parse" => Reader {
            long: "abbrev-ref show-toplevel verify short is-inside-work-tree git-dir quiet show-prefix symbolic-full-name all",
            named: &[("short", N), ("abbrev-ref", T)],
            ..flags("q")
        },
        "merge-base" => Reader {
            long: "is-ancestor octopus all fork-point independent",
            ..NONE
        },
        "describe" => Reader {
            long: "tags always dirty long all exact-match contains",
            named: &[("abbrev", N), ("match", T)],
            ..NONE
        },
        "blame" => Reader {
            values: &[('L', I)],
            long: "porcelain line-porcelain show-name show-number",
            named: &[("abbrev", N), ("date", T)],
            ..flags("eflnstw")
        },
        "ls-files" => Reader {
            long: "others modified cached deleted stage exclude-standard error-unmatch ignored",
            named: &[("exclude", T)],
            ..flags("cdikmostz")
        },
        "grep" => Reader {
            values: &[('e', T), ('A', N), ('B', N), ('C', N)],
            long: "line-number count files-with-matches name-only ignore-case word-regexp fixed-strings extended-regexp perl-regexp heading break show-function",
            counts: true,
            ..flags("cEFhHiIlLnopPqvw")
        },
        "tag" => Reader {
            exact: "--list",
            named: &[
                ("sort", T),
                ("contains", T),
                ("merged", T),
                ("points-at", T),
                ("format", T),
            ],
            ..flags("ln")
        },
        _ => return None,
    })
}

/// The members every JavaScript object has: the original finds one where a
/// long option is named after it, and throws.
const INHERITED: &[&str] = &[
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
    "__proto__",
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
];

const VERSIONED: &[&str] = &["node", "npm", "python3", "rg", "git"];

/// Readers whose operands are words, not files.
const WORDS_ONLY: &[&str] = &["basename", "dirname", "tr", "pwd"];
/// Readers that show what a file holds. A folder handed to one is read through.
const SHOWS_CONTENT: &[&str] = &[
    "cat", "head", "tail", "wc", "grep", "rg", "sort", "uniq", "cut", "diff",
];
/// They name files and show nothing of them.
const NAMES_ONLY: &[&str] = &["ls", "stat", "du", "file", "realpath"];

// ── Paths and secrets ───────────────────────────────────────────────────────

const SECRET_DIRS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".azure",
    ".password-store",
    "keychains",
    "gcloud",
    "secrets",
    ".secrets",
];

/// A name as the Mac's volume compares it: `ſ` is `s`, `ß` is `ss`.
fn folded(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    name.nfd()
        .collect::<String>()
        .to_uppercase()
        .to_lowercase()
        .nfc()
        .collect()
}

fn secret_name(name: &str) -> bool {
    let mut n = folded(name);
    if js_re!(r"^\.env\.(?:example|sample|template)$").is_match(&n) {
        return false;
    }
    let backup = js_re!(r"(?:~|\.(?:bak|backup|old|orig|save|swp|swo|copy|tmp|\d+))$");
    // One pass from the end: each suffix starts where the one before it ends.
    let mut stripped = 0;
    while let Some(start) = backup.find(&n).map(|m| m.start()) {
        n.truncate(start);
        stripped += 1;
        if stripped > 64 {
            // No real name has this many: called a secret rather than looked into.
            return true;
        }
    }
    is_secret_file_name(&n)
        || js_re!(r"^(?:\.netrc|\.npmrc|\.pypirc|\.pgpass|\.git-credentials|\.vault-token|\.htpasswd|\.?(?:credentials|secrets?)(?:\.(?:json|ya?ml|toml|ini|env|xml|properties|conf|csv|txt))?|id_(?:rsa|dsa|ecdsa|ed25519)(?:[._-].*)?|.*service[-_.]?account.*\.json|.*\.(?:key|keystore|jks|kdbx|ppk|asc|gpg|tfvars|tfstate|p8|p12|pfx|pem)|\.env.*|.*\.env|auth\.json|token(?:\.(?:json|txt))?|\.dockerconfigjson|\.yarnrc\.yml|\.?kubeconfig(?:\.ya?ml)?|\.mcp\.json|\..*history|.*_history|passwords?(?:\.(?:txt|json|ya?ml|csv))?|private[-_]?key(?:\.txt)?)$").is_match(&n)
}

/// Is this path a secret by where it is or what it is called?
fn secret_path(path: &str) -> bool {
    let folded = folded(path);
    let parts: Vec<&str> = folded.split('/').collect();
    let last = parts.last().copied().unwrap_or_default();
    let parent = parts.len().checked_sub(2).map_or("", |i| parts[i]);
    if parts.contains(&".git") && (last == "config" || last == "credentials") {
        return true;
    }
    if (parent == ".m2" && last == "settings.xml") || (parent == "gh" && last == "hosts.yml") {
        return true;
    }
    parts.iter().any(|p| SECRET_DIRS.contains(p)) || secret_name(last)
}

struct Where<'a> {
    scope: ReadScope<'a>,
    /// Every directory the shell can be in: the session's, and each `cd` target.
    cwds: Vec<String>,
    paths: usize,
    entries: usize,
    steps: usize,
    runs: usize,
    /// File words already answered, so that one written many times costs once.
    answered: HashMap<String, Vec<String>>,
    /// The tracked secrets of a checkout already asked for them.
    tracked: HashMap<String, Option<Vec<Secret>>>,
    /// Whether an id of a checkout is a commit's.
    commits: HashMap<(String, String), bool>,
    fault: Fault,
}

impl Where<'_> {
    fn spent(&self) -> bool {
        self.paths > MAX_PATHS || self.entries > MAX_ENTRIES || self.steps > MAX_STEPS
    }

    fn not<T>(&mut self, what: &str, why: &'static str) -> Option<T> {
        if self.fault.at.is_none() {
            self.fault.at = Some(js::head16(what, 60));
            self.fault.why = Some(why);
        }
        None
    }

    /// `not`, for a function that answers yes or no.
    fn no(&mut self, what: &str, why: &'static str) -> bool {
        self.not::<()>(what, why);
        false
    }
}

/// The absolute paths a word can name, if every one may be read.
fn readable(word: &str, at: &mut Where, names_only: bool) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let home = at.scope.home;
    // A `$` or `~` still standing was quoted: the file is not the one it looks like.
    if word.contains(['$', '~']) && !word.starts_with(&format!("{home}/")) {
        return at.not(word, why::OPERAND);
    }
    for n in 0..at.cwds.len() {
        at.paths += 1;
        if at.spent() {
            return at.not(word, why::MANY);
        }
        let path = expand_path(word, PathAt::new(home, Some(&at.cwds[n])));
        let Some(path) = path.filter(|p| inside_path(word, p, at.scope)) else {
            return at.not(word, why::OUTSIDE);
        };
        if !names_only {
            // Both readings before either is judged, as the original: the walk
            // is what spends the budget.
            let real = physical_path(&path, false).unwrap_or_else(|| path.clone());
            if secret_path(&lexical_path(&path)) || secret_path(&real) {
                return at.not(word, why::SECRET);
            }
        }
        out.push(path);
    }
    Some(out)
}

/// `/(?:^|\/)\.\.(?:\/|$)/`
fn climbs(path: &str) -> bool {
    path.split('/').any(|s| s == "..")
}

fn temporary(path: &str) -> bool {
    js_re!(r"^(?:/private)?(?:/tmp|/var/tmp|/var/folders)/").is_match(path)
}

/// In the session's tree, the project or scratch space, and not MARVIN's own data.
fn inside_path(word: &str, path: &str, scope: ReadScope) -> bool {
    if js::len16(path) > 1_024 {
        return false;
    }
    let lexical = lexical_path(path);
    if lexical == "/dev/null" {
        return true;
    }
    let spellings = [physical_path(path, false), physical_path(&lexical, false)];
    let scratch = temporary(&lexical)
        && spellings
            .iter()
            .all(|p| p.as_deref().is_some_and(temporary));
    if !scratch && !within(path, scope.cwd, false) && !within(path, scope.project, false) {
        return false;
    }
    // The shell may have moved since: a `..` must stay inside from the top too.
    if climbs(word)
        && !word.starts_with('/')
        && !within(&format!("{}/{word}", scope.project), scope.project, false)
    {
        return false;
    }
    !may_be_within(path, scope.data_dir, false)
        && !may_be_within(path, &format!("{}/.marvin", scope.home), false)
}

enum Token {
    Star,
    Any,
    One(char),
    /// `[…]`: inclusive ranges of ASCII, in either case.
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

fn class_takes(negated: bool, ranges: &[(char, char)], c: char) -> bool {
    let either = [c.to_ascii_lowercase(), c.to_ascii_uppercase()];
    let listed = ranges
        .iter()
        .any(|&(lo, hi)| either.iter().any(|&e| lo <= e && e <= hi));
    listed != negated
}

/// `*`, `?` and `[…]` against one name, in steps that are counted.
fn matches(pattern: &[Token], name: &str, at: &mut Where) -> bool {
    let chars: Vec<char> = name.chars().collect();
    let (mut p, mut n, mut resume) = (0, 0, 0);
    let mut star: Option<usize> = None;
    while n < chars.len() {
        at.steps += 1;
        if at.steps > MAX_STEPS {
            return true;
        }
        let c = chars[n];
        let token = pattern.get(p);
        if matches!(token, Some(Token::Star)) {
            star = Some(p);
            p += 1;
            resume = n;
            continue;
        }
        let takes = match token {
            Some(Token::Any) => true,
            Some(Token::One(o)) => *o == c,
            // Upper or lower case: a shell may be set to take either for the other.
            Some(Token::Class { negated, ranges }) => class_takes(*negated, ranges, c),
            Some(Token::Star) | None => false,
        };
        if takes {
            p += 1;
            n += 1;
        } else if let Some(s) = star {
            p = s + 1;
            resume += 1;
            n = resume;
        } else {
            return false;
        }
    }
    while matches!(pattern.get(p), Some(Token::Star)) {
        p += 1;
    }
    p == pattern.len()
}

/// One path segment as a list of characters, `*`, `?` and classes.
fn tokens(segment: &str) -> Option<Vec<Token>> {
    if js::len16(segment) > MAX_PATTERN {
        return None;
    }
    // By character, as names are matched: an astral one is not two.
    let chars: Vec<char> = segment.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '[' {
            out.push(match c {
                '*' => Token::Star,
                '?' => Token::Any,
                c => Token::One(c),
            });
            i += 1;
            continue;
        }
        let end = (i + 2..chars.len()).find(|&k| chars[k] == ']')?;
        let body: String = chars[i + 1..end].iter().collect();
        if !js_re!(r"^!?(?:\w-\w|[\w.])+$").is_match(&body) {
            return None;
        }
        let (negated, listed) = match body.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, body.as_str()),
        };
        let listed: Vec<char> = listed.chars().collect();
        let mut ranges = Vec::new();
        let mut k = 0;
        while k < listed.len() {
            let range = listed.get(k + 1) == Some(&'-') && k + 2 < listed.len();
            let (lo, hi) = (listed[k], listed[if range { k + 2 } else { k }]);
            // `[z-a]`
            if lo > hi {
                return None;
            }
            ranges.push((lo, hi));
            k += if range { 3 } else { 1 };
        }
        out.push(Token::Class { negated, ranges });
        i = end + 1;
    }
    Some(out)
}

struct Entry {
    name: String,
    folder: bool,
}

fn entries(dir: &str, at: &mut Where) -> Option<Vec<Entry>> {
    let Ok(read) = fs::read_dir(dir) else {
        return Some(Vec::new());
    };
    let mut list = Vec::new();
    for entry in read {
        let Ok(entry) = entry else {
            return Some(Vec::new());
        };
        list.push(Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            folder: entry.file_type().is_ok_and(|t| t.is_dir()),
        });
        // Past the budget the answer is the same however many are left.
        if list.len() > MAX_ENTRIES {
            break;
        }
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    at.entries += list.len() + 1;
    if at.spent() {
        at.not(dir, why::MANY)
    } else {
        Some(list)
    }
}

/// The words a glob stands for now, itself when nothing matches.
fn globbed(word: &str, at: &mut Where, names_only: bool) -> Option<Vec<String>> {
    // `**` differs between shells, and a dot-glob can match `..`.
    if word.contains("**") || js::len16(word) > MAX_PATTERN * 4 {
        return at.not(word, why::OPERAND);
    }
    let mut found = vec![if word.starts_with('/') { "/" } else { "" }.to_string()];
    let join = |base: &str, name: &str| {
        if base.is_empty() {
            name.to_string()
        } else if base.ends_with('/') {
            format!("{base}{name}")
        } else {
            format!("{base}/{name}")
        }
    };
    for (n, segment) in word.split('/').enumerate() {
        if n == 0 && segment.is_empty() {
            continue;
        }
        if !segment.contains(['*', '?', '[']) {
            found = found.iter().map(|base| join(base, segment)).collect();
            continue;
        }
        let pattern = if segment.starts_with('.') {
            None
        } else {
            tokens(segment)
        };
        let Some(pattern) = pattern else {
            return at.not(word, why::OPERAND);
        };
        let mut next = Vec::new();
        let mut seen = HashSet::new();
        for base in &found {
            // Only folders that may be read are looked into.
            let dirs = readable(if base.is_empty() { "." } else { base }, at, names_only)?;
            for dir in dirs {
                for entry in entries(&dir, at)? {
                    if !entry.name.starts_with('.') && matches(&pattern, &entry.name, at) {
                        let joined = join(base, &entry.name);
                        if seen.insert(joined.clone()) {
                            next.push(joined);
                        }
                    }
                }
            }
        }
        if next.len() > MAX_PATHS || at.spent() {
            return at.not(word, why::MANY);
        }
        next.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        found = next;
        if found.is_empty() {
            return Some(vec![word.to_string()]);
        }
    }
    Some(found)
}

/// Every file the operand words name may be read; the paths.
fn files(words: &[Word], at: &mut Where, names_only: bool) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for word in words {
        if word.text == "-" {
            continue;
        }
        let key = format!(
            "{names_only} {} {}\n{}",
            word.glob,
            at.cwds.join("\n"),
            word.text
        );
        if let Some(known) = at.answered.get(&key) {
            out.extend(known.iter().cloned());
        } else {
            let from = out.len();
            let names = if word.glob {
                globbed(&word.text, at, names_only)?
            } else {
                vec![word.text.clone()]
            };
            for name in &names {
                // A file called `-delete` would be read as an option.
                if word.glob && name.starts_with('-') {
                    return at.not(name, why::OPERAND);
                }
                out.extend(readable(name, at, names_only)?);
            }
            at.answered.insert(key, out[from..].to_vec());
        }
        // The original throws past this many; no real command comes near.
        if out.len() > js::SPREAD_LIMIT {
            return at.not(&word.text, why::MANY);
        }
    }
    Some(out)
}

/// What a search opens: every file, or those with one of these extensions.
#[derive(Default)]
struct Search {
    include: Vec<String>,
}

/// An address with a password or token in it, which a repository's config may hold.
fn has_credential(config: &str) -> bool {
    match fs::read(config) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
            js_re!(r#"://[^/\s"]*:[^/\s"@]*@|extraheader"#).is_match(&text)
        }
        Err(_) => fs::metadata(config).is_ok(),
    }
}

/// Would reading everything under `dir` read a secret? Also yes when it is too
/// big to look through. Nothing is skipped, and `--exclude` / `--exclude-dir`
/// excuse nothing: the shell's `grep` lets an ignore file's `!` line override
/// them.
fn holds_secret(dir: &str, at: &mut Where, search: &Search, seen: &mut HashSet<String>) -> bool {
    if !seen.insert(physical_path(dir, false).unwrap_or_else(|| dir.to_string())) {
        return false;
    }
    let Some(list) = entries(dir, at) else {
        return true;
    };
    for entry in list {
        let path = posix::join(&[dir, &entry.name]);
        // A search follows no link it meets, so a link counts by its own name.
        if entry.folder {
            let name = folded(&entry.name);
            if SECRET_DIRS.contains(&name.as_str()) {
                return true;
            }
            // git's objects are compressed; its config is the part that reads as text.
            if name == ".git" {
                if search.include.is_empty() && has_credential(&format!("{path}/config")) {
                    return true;
                }
                continue;
            }
            if holds_secret(&path, at, search, seen) {
                return true;
            }
            continue;
        }
        if !secret_path(&path) {
            continue;
        }
        if !search.include.is_empty() {
            let name = folded(&entry.name);
            if !search
                .include
                .iter()
                .any(|ext| name.ends_with(&format!(".{ext}")))
            {
                continue;
            }
        }
        return true;
    }
    false
}

fn is_folder(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir())
}

/// Every folder among `roots` may be read all the way down.
fn reads_through(roots: &[String], at: &mut Where, search: &Search) -> bool {
    let through = roots.iter().all(|root| {
        !is_folder(root)
            || (!may_be_within(at.scope.data_dir, root, false)
                && !secret_path(&lexical_path(root))
                && !holds_secret(&lexical_path(root), at, search, &mut HashSet::new()))
    });
    if through {
        return true;
    }
    let why = if at.spent() { why::MANY } else { why::SECRET };
    at.no(roots.first().map_or("", String::as_str), why)
}

/// May a command of this kind be handed `path` to look at, wherever it is? Not
/// a secret, not MARVIN's own data, not a folder that holds the home folder,
/// and nothing that walks a tree or writes its own output.
pub fn harmless_look<S: AsRef<str>>(tool: &str, args: &[S], path: &str, home: &str) -> bool {
    const LOOKS_AT: &[&str] = &[
        "[", "test", "ls", "cat", "head", "tail", "wc", "grep", "stat", "file", "cut", "cmp", "jq",
        "basename", "dirname", "realpath", "readlink",
    ];
    // `grep -d recurse` walks a folder without saying `-r`.
    let walks = args.iter().any(|a| {
        let a = a.as_ref();
        js_re!(r"^-[a-zA-Z]*[rRo]|^--(?:recursive|output|dereference-recursive|directories)")
            .is_match(a)
            || (tool == "grep" && js_re!(r"^-[a-zA-Z]*d").is_match(a))
    });
    if !LOOKS_AT.contains(&tool) || walks {
        return false;
    }
    let full = lexical_path(path);
    if may_be_within(home, &full, false)
        || may_be_within(&full, &posix::join(&[home, ".marvin"]), false)
        || may_be_within(&full, &posix::join(&[home, ".config"]), false)
    {
        return false;
    }
    !secret_path(&full)
}

// ── One command ─────────────────────────────────────────────────────────────

struct Parsed {
    options: Vec<(String, String)>,
    operands: Vec<Word>,
}

fn fits(value: &str, kind: Kind) -> bool {
    match kind {
        N => js_re!(r"^[+-]?\d+[kKmMgG]?$").is_match(value),
        // `^(?=.*\d)[\d,+-]+$`
        I => {
            value.bytes().any(|b| b.is_ascii_digit())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b",+-".contains(&b))
        }
        C => js::len16(value) == 1,
        T => true,
    }
}

/// `--include=*.ts` names no file, so no glob changes it.
fn kept_glob(word: &str) -> bool {
    js_re!(r"^--(?:include|exclude)=\*\.[A-Za-z0-9]+$").is_match(word)
}

/// Split a program's words into listed options and operands; None on anything
/// unlisted. BSD tools read an option after the first operand as a file name, so
/// only git (`anywhere`) may have one there, and never after `--`.
fn options(
    words: &[Word],
    spec: &Reader,
    at: &mut Where,
    anywhere: bool,
) -> Result<Option<Parsed>, Unreadable> {
    let mut out = Parsed {
        options: Vec::new(),
        operands: Vec::new(),
    };
    let mut ended = false;
    let mut i = 0;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        let w = word.text.as_str();
        if ended || !w.starts_with('-') || w == "-" {
            out.operands.push(word.clone());
            continue;
        }
        if !out.operands.is_empty() && !anywhere {
            return Ok(at.not(w, why::ORDER));
        }
        if w == "--" {
            ended = true;
            continue;
        }
        // An option that the shell would expand could become any other.
        if word.glob && !kept_glob(w) {
            return Ok(at.not(w, why::OPTION));
        }
        let listed = spec.exact.split(' ').any(|o| !o.is_empty() && o == w)
            || w.strip_prefix("--")
                .is_some_and(|n| spec.long.split(' ').any(|o| !o.is_empty() && o == n));
        if listed {
            out.options.push((w.to_string(), String::new()));
            continue;
        }
        if let Some(rest) = w.strip_prefix("--") {
            let Some((name, value)) = rest.split_once('=') else {
                return Ok(at.not(w, why::OPTION));
            };
            if INHERITED.contains(&name) {
                return Err(Unreadable);
            }
            if !spec
                .named
                .iter()
                .any(|(o, k)| *o == name && fits(value, *k))
            {
                return Ok(at.not(w, why::OPTION));
            }
            out.options.push((format!("--{name}"), value.to_string()));
            continue;
        }
        if spec.counts && js_re!(r"^-\d+$").is_match(w) {
            continue;
        }
        for (k, letter) in w.char_indices().skip(1) {
            let rest = &w[k + letter.len_utf8()..];
            let kind_of =
                |list: &[(char, Kind)]| list.iter().find(|(c, _)| *c == letter).map(|(_, k)| *k);
            if kind_of(spec.glued).is_some_and(|kind| fits(rest, kind)) {
                out.options.push((format!("-{letter}"), rest.to_string()));
                break;
            }
            let Some(kind) = kind_of(spec.values) else {
                if !spec.flags.contains(letter) {
                    return Ok(at.not(w, why::OPTION));
                }
                out.options.push((format!("-{letter}"), String::new()));
                continue;
            };
            let (value, expands) = if rest.is_empty() {
                let next = words.get(i);
                i += 1;
                (next.map(|n| n.text.as_str()), next.is_some_and(|n| n.glob))
            } else {
                (Some(rest), false)
            };
            match value {
                Some(v) if !expands && fits(v, kind) => {
                    out.options.push((format!("-{letter}"), v.to_string()));
                }
                _ => return Ok(at.not(w, why::OPTION)),
            }
            break;
        }
    }
    Ok(Some(out))
}

/// `sed -n`, with scripts that print lines by their number.
fn sed_reads(words: &[Word], at: &mut Where) -> bool {
    let mut quiet = false;
    let mut scripts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        match words[i].text.as_str() {
            "-n" | "-nE" | "-En" => quiet = true,
            "-E" => {}
            "-e" => {
                i += 1;
                match words.get(i) {
                    Some(script) if !script.glob => scripts.push(script.text.clone()),
                    _ => return false,
                }
            }
            _ => break,
        }
        i += 1;
    }
    let mut operands = words.get(i..).unwrap_or_default();
    if scripts.is_empty() {
        let Some(first) = operands.first().filter(|w| !w.glob) else {
            return false;
        };
        scripts.push(first.text.clone());
        operands = &operands[1..];
    }
    if let Some(late) = operands
        .iter()
        .find(|w| w.text.starts_with('-') && w.text != "-")
    {
        return at.no(&late.text, why::ORDER);
    }
    let print = js_re!(r"^ *(?:(?:\d+|\$)(?: *, *(?:\d+|\$))?)? *p *$");
    let unread = scripts.iter().find(|s| {
        !s.split([';', '\n'])
            .all(|part| js::trim(part).is_empty() || print.is_match(part))
    });
    if !quiet || unread.is_some() {
        return at.no(unread.map_or("sed", String::as_str), why::OPERAND);
    }
    files(operands, at, false).is_some_and(|paths| reads_through(&paths, at, &Search::default()))
}

/// `find`: start folders, then tests and prints.
fn find_reads(words: &[Word], at: &mut Where) -> bool {
    let mut i = 0;
    while words
        .get(i)
        .is_some_and(|w| js_re!(r"^-[Edsx]+$").is_match(&w.text))
    {
        i += 1;
    }
    let mut starts = Vec::new();
    while i < words.len() && !js_re!(r"^(?:-.|!$|\($)").is_match(&words[i].text) {
        starts.push(words[i].clone());
        i += 1;
    }
    if starts.is_empty() {
        starts.push(Word {
            text: ".".into(),
            glob: false,
        });
    }
    if files(&starts, at, false).is_none() {
        return false;
    }
    while i < words.len() {
        let word = &words[i];
        i += 1;
        if js_re!(r"^(?:-(?:empty|print|print0|prune|not|a|o|and|or|depth|xdev)|!|\(|\)|,)$")
            .is_match(&word.text)
            && !word.glob
        {
            continue;
        }
        if word.text == "-newer" {
            let other = words.get(i);
            i += 1;
            match other {
                Some(o) if files(std::slice::from_ref(o), at, false).is_some() => continue,
                _ => return false,
            }
        }
        // An unquoted pattern would be expanded by the shell before `find` saw it.
        let with_value = js_re!(r"^-(?:name|iname|path|ipath|regex|iregex|type|size|mtime|mmin|ctime|cmin|atime|amin|maxdepth|mindepth)$")
            .is_match(&word.text);
        if !with_value || !words.get(i).is_some_and(|v| !v.glob) {
            return at.no(&word.text, why::OPTION);
        }
        i += 1;
    }
    true
}

/// `jq`'s options that open no file.
fn jq_reads(words: &[Word], at: &mut Where) -> bool {
    let flag = js_re!(
        r"^(?:-[rcesnSCMjaR]+|--(?:raw-output|compact-output|slurp|null-input|sort-keys|raw-input|tab|join-output|exit-status|color-output|monochrome-output|ascii-output))$"
    );
    let i = words.iter().take_while(|w| flag.is_match(&w.text)).count();
    let filter = words.get(i);
    // `env` and `$ENV` hand out every variable, secrets included.
    let hands_out = js_re!(r"\benv\b|ENV|\$__|\$\{|\b(?:import|include)\b");
    if !filter.is_some_and(|f| !f.glob && !f.text.starts_with('-') && !hands_out.is_match(&f.text))
    {
        return at.no(filter.map_or("jq", |f| f.text.as_str()), why::OPERAND);
    }
    let operands = words.get(i + 1..).unwrap_or_default();
    if let Some(late) = operands
        .iter()
        .find(|w| w.text.starts_with('-') && w.text != "-")
    {
        return at.no(&late.text, why::ORDER);
    }
    files(operands, at, false).is_some_and(|paths| reads_through(&paths, at, &Search::default()))
}

/// `test` and `[`: does one file exist and of what kind, or are two words the same.
fn test_reads(tool: &str, words: &[Word], at: &mut Where) -> bool {
    let mut args = words;
    if tool == "[" {
        match args.split_last() {
            Some((last, rest)) if last.text == "]" => args = rest,
            _ => return false,
        }
    }
    if args.first().is_some_and(|w| w.text == "!") {
        args = &args[1..];
    }
    if args.iter().any(|w| w.glob) {
        return false;
    }
    match args {
        [a, b] if js_re!(r"^-[efdsrL]$").is_match(&a.text) => readable(&b.text, at, true).is_some(),
        [a, b, c] => {
            (b.text == "=" || b.text == "!=")
                && !a.text.starts_with('-')
                && !c.text.starts_with('-')
        }
        _ => false,
    }
}

// ── git ─────────────────────────────────────────────────────────────────────

fn exists(path: &str) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn read(path: &str) -> String {
    whole(path).unwrap_or_default()
}

/// Longer than any config that somebody wrote.
const MAX_CONFIG: u64 = 1 << 20;

/// The text of a file, `""` without one; None when it is not read whole.
fn whole(path: &str) -> Option<String> {
    let Ok(meta) = fs::metadata(path) else {
        return Some(String::new());
    };
    if !meta.is_file() || meta.len() > MAX_CONFIG {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// JavaScript's `^` and `$` see these as line ends too.
fn lines(text: &str) -> String {
    text.replace(['\r', '\u{2028}', '\u{2029}'], "\n")
}

/// Only a partial clone fetches what it misses in the middle of a read, and
/// only there does a read start the programs of a connection. Elsewhere a key
/// or a login helper of one repository is an everyday setting.
fn in_partial_clone(lower: &str) -> bool {
    js_re!(r"\b(?:promisor|partialclone(?:filter)?)\s*(?:=|\n|$)").is_match(lower)
}

/// Does this config have git start a program or look elsewhere?
fn starts_programs(text: &str) -> bool {
    let text = lines(text).to_ascii_lowercase();
    js_re!(r"(?m)\[\s*(?:include|includeif|filter|pager)\b|(?:^|[\]\s])(?:fsmonitor|textconv|external|pager|showsignature|worktree|command|process|clean|smudge|program)\s*(?:=|$)").is_match(&text)
        || in_partial_clone(&text) && js_re!(r#"(?:^|[\]\s])(?:sshcommand|gitproxy|askpass|alternaterefscommand|helper|uploadpack|vcs)\s*(?:=|$)|[a-z0-9]::"#).is_match(&text)
        || js_re!(r#"\[\s*alias[^\]]*\](?:[^\[]*?)\b(?:status|log|diff|show|ls-files|branch|rev-parse|merge-base|rev-list|describe|tag|stash|worktree|blame|grep)\s*=|\[\s*alias\s+""#).is_match(&text)
}

/// Where the repository found at `dir` keeps its config files.
fn config_files(dir: &str) -> [String; 2] {
    let dot = format!("{dir}/.git");
    let mut git = dir.to_string();
    if exists(&dot) {
        git = if is_folder(&dot) {
            dot
        } else {
            let text = read(&dot);
            posix::resolve(
                dir,
                &[js::trim(text.strip_prefix("gitdir: ").unwrap_or(&text))],
            )
        };
    }
    let common = read(&format!("{git}/commondir"));
    let common = js::trim(&common);
    let shared = if common.is_empty() {
        git.clone()
    } else {
        posix::resolve(&git, &[common])
    };
    [format!("{shared}/config"), format!("{git}/config.worktree")]
}

/// Is there a `post-index-change` hook, the one a reading command starts, in the
/// folder git would take?
fn index_hook(top: &str, files: &[String; 2], home: &str) -> bool {
    let mut folder = posix::join(&[&posix::dirname(&files[0]), "hooks"]);
    let configs = [
        "/etc/gitconfig".to_string(),
        "/opt/homebrew/etc/gitconfig".to_string(),
        format!("{home}/.config/git/config"),
        format!("{home}/.gitconfig"),
        files[0].clone(),
        files[1].clone(),
    ];
    let line = js_re!(r"(?m)(?:^|\])[ \t]*hookspath[ \t]*=(.*)$");
    let quoted = js_re!(r#"^\s*"([^"\\]*)"\s*(?:[#;].*)?$"#);
    for file in &configs {
        let Some(text) = whole(file) else {
            return true;
        };
        let text = lines(&text);
        // ASCII lowercasing keeps every offset.
        let lower = text.to_ascii_lowercase();
        for found in line.captures_iter(&lower) {
            let raw = found.get(1).map_or("", |m| &text[m.range()]);
            let value = match quoted.captures(raw).and_then(|c| c.get(1)) {
                Some(inner) => inner.as_str(),
                None => js::trim(raw.split(['#', ';']).next().unwrap_or_default()),
            };
            // A value this reading cannot follow counts as a hook.
            if value.is_empty() || js_re!(r#"["\\]|^%\(|^~[^/]"#).is_match(value) {
                return true;
            }
            folder = match value.strip_prefix("~/") {
                Some(rest) => posix::resolve(top, &[&format!("{home}/{rest}")]),
                None => posix::resolve(top, &[value]),
            };
        }
    }
    exists(&format!("{folder}/post-index-change"))
}

/// git runs what a repository's config names, so it is only read-only in the
/// session's own repository, and only when its config starts nothing.
fn own_repository(at: &Where, refreshes: bool) -> bool {
    // No folders are known to look in: the caller has no session to protect.
    if at.scope.blind {
        return true;
    }
    let roots = [at.scope.cwd, at.scope.project]
        .map(|r| folded(&physical_path(r, false).unwrap_or_else(|| r.to_string())));
    at.cwds.iter().all(|start| {
        let mut dir = physical_path(start, false).unwrap_or_else(|| start.clone());
        while !exists(&format!("{dir}/.git")) && !exists(&format!("{dir}/HEAD")) {
            let parent = posix::dirname(&dir);
            if parent == dir {
                return false;
            }
            dir = parent;
        }
        let found = folded(&dir);
        let below = format!("{found}/");
        if !roots.iter().any(|r| *r == found || r.starts_with(&below)) {
            return false;
        }
        starts_nothing(&dir, refreshes, at.scope.home, 0)
    })
}

/// Submodules inside submodules; real ones stop at two or three.
const MAX_NESTED: usize = 8;

/// Does a reading git start no program in the checkout at `dir`? With
/// `refreshes` git also looks into each submodule, as a git of its own.
fn starts_nothing(dir: &str, refreshes: bool, home: &str, depth: usize) -> bool {
    let files = config_files(dir);
    let [Some(shared), Some(own)] = files.each_ref().map(|file| whole(file)) else {
        return false;
    };
    let mut text = format!("{shared}\n{own}");
    if depth > 0 {
        text = without_own_place(&text, dir, &posix::dirname(&files[0]));
    }
    if starts_programs(&text) {
        return false;
    }
    if !refreshes {
        return true;
    }
    if index_hook(dir, &files, home) {
        return false;
    }
    let mut submodules = Vec::new();
    let listed = each_entry(&index_file(&files), id_length(&text), |entry| {
        if entry.submodule {
            submodules.push(format!("{dir}/{}", entry.path));
        }
    });
    listed.is_some()
        && submodules
            .iter()
            .filter(|sub| exists(&format!("{sub}/.git")))
            .all(|sub| depth < MAX_NESTED && starts_nothing(sub, true, home, depth + 1))
}

/// A submodule's config says where its checkout is. That place is no other one.
fn without_own_place(config: &str, dir: &str, git: &str) -> String {
    js_re!(r"(?mi)^[ \t]*worktree[ \t]*=[ \t]*([^\r\n]*?)[ \t]*$")
        .replace_all(config, |found: &regex::Captures| {
            let place = posix::resolve(git, &[&found[1]]);
            if within(&place, dir, false) && within(dir, &place, false) {
                String::new()
            } else {
                found[0].to_string()
            }
        })
        .into_owned()
}

/// The index of the checkout whose config files these are.
fn index_file(files: &[String; 2]) -> String {
    format!("{}/index", posix::dirname(&files[1]))
}

/// How long the ids of a repository with this config are.
fn id_length(config: &str) -> usize {
    let sha256 = js_re!(r#"(?i)\bobjectformat\s*=\s*"?sha256"#).is_match(config);
    if sha256 { 32 } else { 20 }
}

/// The ids that a word of `git show` can name: `abc123`, `v1-3-gabc123` as
/// `git describe` gives it, and both ends of a range. One that git can only
/// read as a commit (`abc123^`, `abc123~2`, `abc123^{commit}`) is none.
fn ids_in(word: &str) -> Vec<String> {
    word.split("..")
        .filter_map(|side| {
            let side = side.trim_start_matches(['.', '^']);
            let (name, how) = side.split_at(side.find(['^', '~']).unwrap_or(side.len()));
            if js_re!(r"^(?:~|\^(?:$|[0-9@!~^-]|\{commit\}))").is_match(how) {
                return None;
            }
            let id = name.rsplit_once("-g").map_or(name, |(_, id)| id);
            (id.len() >= 4 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| id.to_ascii_lowercase())
        })
        .collect()
}

/// How many ids one command may ask git about.
const MAX_IDS: usize = 12;
const GIT_PATIENCE: Duration = Duration::from_secs(2);

/// Does git know this id as a commit? The one question here that git's files do
/// not answer in a line. It is asked in the session's own repository, whose
/// config was already found to start nothing, and reads one object's header.
fn is_commit(top: &str, id: &str) -> bool {
    let mut command = marvin_base::spawn::command("git", None);
    command
        .args(["-C", top, "cat-file", "-t", id])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    marvin_base::proc::output(command, GIT_PATIENCE, 100).is_ok_and(|kind| kind.trim() == "commit")
}

/// Could what `git show`, `git diff` or `git log` prints hold what is in a
/// secret file? Only a patch does. git's list of files settles it for changes
/// that are not staged. A patch of anything else may show a file that is in no
/// list, so it has to name files; a folder may have held a secret once.
fn shows_a_secret(
    sub: &str,
    parsed: &Parsed,
    said: &[&str],
    at: &mut Where,
) -> Option<&'static str> {
    let has = |names: &[&str]| {
        parsed
            .options
            .iter()
            .any(|(o, _)| names.contains(&o.as_str()))
    };
    let patch = has(&["-p", "--patch", "-U", "--unified", "--word-diff", "--check"]);
    let list = has(&[
        "--stat",
        "--shortstat",
        "--numstat",
        "--name-only",
        "--name-status",
        "--summary",
        "--no-patch",
        "--quiet",
    ]);
    let listed = !patch && (list || sub == "log");
    // `git show <id of a file>` prints the file, whatever the options are.
    let ids: Vec<String> = parsed
        .operands
        .iter()
        .filter(|_| sub == "show")
        .flat_map(|w| ids_in(&w.text))
        .collect();
    if at.scope.blind || listed && ids.is_empty() {
        return None;
    }
    // The words after `--` are paths, and no others.
    let ended = said.iter().position(|w| *w == "--");
    let first_path = ended.map(|i| parsed.operands.len().saturating_sub(said.len() - i - 1));
    let cwds = at.cwds.clone();
    cwds.iter().find_map(|cwd| {
        let mut top = physical_path(cwd, false).unwrap_or_else(|| cwd.clone());
        let mut below = String::new();
        while !exists(&format!("{top}/.git")) {
            let parent = posix::dirname(&top);
            if parent == top {
                // A repository without a checkout has no index to ask.
                return Some(why::PATCH);
            }
            below = format!("{}/{below}", posix::basename(&top));
            top = parent;
        }
        for id in &ids {
            let key = (top.clone(), id.clone());
            if !at.commits.contains_key(&key) && at.commits.len() < MAX_IDS {
                at.commits.insert(key.clone(), is_commit(&top, id));
            }
            if at.commits.get(&key) != Some(&true) {
                return Some(why::ID);
            }
        }
        if listed {
            return None;
        }
        // Where the patch may go, from the top; and what it is of.
        let (mut limits, mut objects) = (Vec::new(), Vec::new());
        let mut trees = false;
        for (i, word) in parsed.operands.iter().enumerate() {
            let w = word.text.as_str();
            if first_path.map_or_else(|| exists(&posix::resolve(cwd, &[w])), |first| i >= first) {
                limits.push(if w.starts_with('/') {
                    let full = physical_path(w, false).unwrap_or_else(|| w.to_string());
                    let within = full.strip_prefix(&format!("{top}/"));
                    format!("/{}", within.unwrap_or(""))
                } else {
                    posix::resolve("/", &[&below, w])
                });
            } else if let Some((_, path)) = w.split_once(':') {
                // `git show <rev>:<path>` is that file alone, and was asked about.
                if sub != "show" {
                    trees = true;
                    let from = if path.starts_with('.') { &below } else { "" };
                    limits.push(posix::resolve("/", &[from, path]));
                }
            } else {
                objects.push(w);
            }
        }
        if sub == "show" && !parsed.operands.is_empty() && limits.is_empty() && objects.is_empty() {
            return None;
        }
        // Nothing but the changes that are not staged yet.
        let unstaged = sub == "diff"
            && objects.is_empty()
            && !trees
            && !has(&["--cached", "--staged", "--merge-base"]);
        if !unstaged {
            let is_file = |limit: &String| {
                fs::symlink_metadata(format!("{top}{limit}")).is_ok_and(|meta| !meta.is_dir())
            };
            // A followed file had another name before.
            if limits.is_empty() || !limits.iter().all(is_file) || has(&["--follow"]) {
                return Some(why::PATCH);
            }
            return None;
        }
        let limits: Vec<String> = limits.iter().map(|l| folded(&l[1..])).collect();
        // A loop asks many times about the same files.
        let secrets = at
            .tracked
            .entry(top)
            .or_insert_with_key(|top| tracked_secrets(top));
        let shown = secrets.as_ref().is_none_or(|secrets| {
            secrets.iter().any(|secret| {
                let inside = limits.is_empty()
                    || limits.iter().any(|l| {
                        l.is_empty()
                            || secret.path == *l
                            || secret.path.starts_with(&format!("{l}/"))
                    });
                inside && secret.changed
            })
        });
        shown.then_some(why::PATCH)
    })
}

/// A tracked file that is a secret.
struct Secret {
    path: String,
    /// Not as git last saw it, so that `git diff` may show it.
    changed: bool,
}

/// The tracked secrets of the checkout at `top`; None when its list of files
/// cannot be read.
fn tracked_secrets(top: &str) -> Option<Vec<Secret>> {
    let files = config_files(top);
    let mut found = Vec::new();
    each_entry(&index_file(&files), id_length(&read(&files[0])), |entry| {
        if !entry.submodule && tracked_secret(entry.path) {
            found.push(Secret {
                path: folded(entry.path),
                changed: !unchanged(top, &entry),
            });
        }
    })?;
    Some(found)
}

/// Is the file as git last saw it? Then `git diff` does not show it.
fn unchanged(top: &str, entry: &Tracked) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(format!("{top}/{}", entry.path)).is_ok_and(|meta| {
        u32::try_from(meta.mtime()) == Ok(entry.modified.0)
            // Not every git keeps the part of a second.
            && (entry.modified.1 == 0 || u32::try_from(meta.mtime_nsec()) == Ok(entry.modified.1))
            && u32::try_from(meta.size()) == Ok(entry.size)
    })
}

/// A secret by its name or folder. These three are commonly shared through git:
/// with them every patch would ask.
fn tracked_secret(path: &str) -> bool {
    let shared = [".npmrc", ".yarnrc.yml", ".mcp.json"];
    match path.rsplit_once('/') {
        _ if shared.contains(&path) => false,
        Some((folder, name)) if shared.contains(&name) => secret_path(&format!("{folder}/x")),
        _ => secret_path(path),
    }
}

/// A revision, `<rev>:<path>` or a plain path: nothing git would expand, nothing
/// secret, nothing outside.
fn git_operand(sub: &str, operand: &str, at: &mut Where) -> bool {
    let tilde = operand.match_indices('~').any(|(i, _)| {
        operand[i + 1..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_ascii_digit() && !".^:/".contains(c))
    });
    if operand.contains(['*', '?', '[', ']', '$', '\\']) || tilde {
        return at.no(operand, why::OPERAND);
    }
    let colon = operand.find(':');
    // `:0:path` and `:(glob)…` are git's own languages.
    if colon.is_some_and(|c| c == 0 || Some(c) != operand.rfind(':') || c == operand.len() - 1) {
        return at.no(operand, why::OPERAND);
    }
    let path = colon.map_or(operand, |c| &operand[c + 1..]);
    if secret_path(path) {
        return at.no(operand, why::SECRET);
    }
    if !path.starts_with('/') && !climbs(path) {
        return true;
    }
    // Outside the repository `git diff` compares plain files and folders.
    let dir = if sub == "diff" {
        at.scope.cwd
    } else {
        at.scope.project
    };
    at.cwds
        .iter()
        .all(|cwd| within(&posix::resolve(cwd, &[path]), dir, false))
        || at.no(operand, why::OUTSIDE)
}

fn git_reads(words: &[Word], at: &mut Where) -> Result<bool, Unreadable> {
    let sub = words.first().map_or("", |w| w.text.as_str());
    let rest = words.get(1..).unwrap_or_default();
    let said: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    let spec = git_reader(sub);
    if !matches!(sub, "stash" | "worktree" | "branch") && spec.is_none() {
        return Ok(at.no(&format!("git {sub}"), why::TOOL));
    }
    if let Some(glob) = rest.iter().find(|w| w.glob && !kept_glob(&w.text)) {
        return Ok(at.no(&glob.text, why::OPERAND));
    }
    let refreshes = sub == "status"
        || sub == "diff"
        || (sub == "describe"
            && said
                .iter()
                .any(|w| w.starts_with("--dirty") || w.starts_with("--broken")));
    if !own_repository(at, refreshes) {
        return Ok(at.no(&format!("git {sub}"), why::REPOSITORY));
    }
    let joined = said.join(" ");
    if sub == "stash" {
        return Ok(joined == "list" || joined == "list --oneline");
    }
    if sub == "worktree" {
        return Ok(js_re!(r"^list(?: (?:-v|--porcelain|--verbose))?$").is_match(&joined));
    }
    if sub == "branch" {
        let first = said.iter().position(|a| !a.starts_with('-'));
        return Ok(
            first.is_none_or(|n| said[n..].iter().all(|a| !a.starts_with('-')))
                && branch_only_lists(&said),
        );
    }
    let Some(spec) = spec else {
        return Ok(false);
    };
    let Some(parsed) = options(rest, &spec, at, true)? else {
        return Ok(false);
    };
    let operands: Vec<&str> = parsed.operands.iter().map(|w| w.text.as_str()).collect();
    let has = |name: &str| parsed.options.iter().any(|(o, _)| o == name);
    // A bare word after `git tag` makes a tag, unless it is told to list.
    if sub == "tag" {
        return Ok(operands.is_empty() || has("-l") || has("--list"));
    }
    let pattern_given = has("-e");
    let named = if sub == "grep" && !pattern_given {
        operands.get(1..).unwrap_or_default()
    } else {
        &operands[..]
    };
    if sub == "ls-files" {
        return Ok(true);
    }
    if !named.iter().all(|a| git_operand(sub, a, at)) {
        return Ok(false);
    }
    if matches!(sub, "show" | "diff" | "log")
        && let Some(why) = shows_a_secret(sub, &parsed, &said, at)
    {
        return Ok(at.no(&format!("git {sub}"), why));
    }
    if sub != "grep" {
        return Ok(true);
    }
    if !pattern_given && operands.is_empty() {
        return Ok(false);
    }
    // Tracked files of the working tree only: each path is one that is there,
    // so it cannot be taken for a revision.
    let here = ["."];
    let roots: Vec<String> = if named.is_empty() { &here[..] } else { named }
        .iter()
        .flat_map(|p| at.cwds.iter().map(|cwd| posix::resolve(cwd, &[p])))
        .collect();
    if named.iter().any(|p| p.contains(':')) || !roots.iter().all(|p| fs::metadata(p).is_ok()) {
        return Ok(at.no(&named.join(" "), why::OPERAND));
    }
    Ok(reads_through(&roots, at, &Search::default())
        && (roots.iter().all(|p| !secret_path(p)) || at.no(&named.join(" "), why::SECRET)))
}

// ── Every command ───────────────────────────────────────────────────────────

fn command_reads(words: &[Word], piped: bool, at: &mut Where) -> Result<bool, Unreadable> {
    let Some((name, args)) = words.split_first() else {
        return Ok(false);
    };
    let tool = name.text.as_str();
    if name.glob && tool != "[" {
        return Ok(false);
    }
    let said: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
    let plain = args.iter().all(|w| !w.glob);
    if said == ["--version"] && VERSIONED.contains(&tool) {
        return Ok(true);
    }
    Ok(match tool {
        "true" => args.is_empty(),
        "echo" => plain,
        "date" => {
            plain
                && said
                    .iter()
                    .all(|w| w.starts_with('+') || *w == "-u" || *w == "-R")
        }
        "command" => {
            plain
                && said.len() == 2
                && said[0] == "-v"
                && js_re!(r"^[\w.][\w.-]*$").is_match(said[1])
        }
        "test" | "[" => test_reads(tool, args, at),
        "cd" => {
            let to = if args.len() == 1 && !said[0].starts_with('-') {
                files(args, at, false)
            } else {
                None
            };
            match to {
                Some(to) if !to.is_empty() => {
                    // Kept beside the old ones: the `cd` may fail, or be one
                    // side of a pipe.
                    for path in to {
                        let path = lexical_path(&path);
                        if !at.cwds.contains(&path) {
                            at.cwds.push(path);
                        }
                    }
                    at.cwds.len() <= 4
                }
                _ => false,
            }
        }
        "sed" => sed_reads(args, at),
        "find" => find_reads(args, at),
        "jq" => jq_reads(args, at),
        "git" => git_reads(args, at)?,
        _ => return tool_reads(tool, words, args, piped, at),
    })
}

fn tool_reads(
    tool: &str,
    words: &[Word],
    args: &[Word],
    piped: bool,
    at: &mut Where,
) -> Result<bool, Unreadable> {
    let Some(spec) = reader(tool) else {
        return Ok(at.no(tool, why::TOOL));
    };
    let Some(parsed) = options(args, &spec, at, false)? else {
        return Ok(false);
    };
    let has = |names: &[&str]| {
        parsed
            .options
            .iter()
            .any(|(o, _)| names.contains(&o.as_str()))
    };
    let values_of = |names: &[&str]| {
        parsed
            .options
            .iter()
            .filter(|(o, _)| names.contains(&o.as_str()))
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
    };
    let searching = tool == "rg" || tool == "grep";
    // `rg --files` names files and shows nothing of them. A later option that
    // searches wins over it, so only these may stand with it.
    let listing = tool == "rg" && has(&["--files"]);
    let beside_listing = [
        "--files",
        "--hidden",
        "-.",
        "--null",
        "-0",
        "-g",
        "--glob",
        "--sort",
        "--max-depth",
    ];
    if listing
        && !parsed
            .options
            .iter()
            .all(|(o, _)| beside_listing.contains(&o.as_str()))
    {
        return Ok(at.no("rg --files", why::OPERAND));
    }
    if at.scope.blind && words.iter().any(|w| w.glob) {
        return Ok(false);
    }
    if WORDS_ONLY.contains(&tool) {
        return Ok(tool != "pwd" || parsed.operands.is_empty());
    }

    let mut operands = &parsed.operands[..];
    if searching && !has(&["-e", "--regexp", "--files"]) {
        // The first operand is the pattern: a word, never a file.
        match operands.split_first() {
            Some((pattern, rest)) if !pattern.glob => operands = rest,
            _ => return Ok(false),
        }
    }
    let globs = operands.iter().any(|w| w.glob);
    // Its second file is where `uniq` writes, and a glob may be two.
    if tool == "uniq" && (operands.len() > 1 || globs) {
        return Ok(at.no("uniq", why::OPERAND));
    }
    if tool == "diff" && (operands.len() != 2 || globs) {
        return Ok(at.no("diff", why::OPERAND));
    }
    let Some(paths) = files(operands, at, NAMES_ONLY.contains(&tool)) else {
        return Ok(false);
    };

    // Only `*.ext`, and only an extension no secret goes by.
    let mut search = Search::default();
    let mut values = values_of(&["--include"]);
    if tool == "rg" {
        values.extend(values_of(&["-g", "--glob"]));
    }
    for value in values {
        let ext = value
            .strip_prefix("*.")
            .filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()));
        match ext {
            Some(ext) if !secret_name(&format!("x.{ext}")) => search.include.push(folded(ext)),
            _ => return Ok(at.no(value, why::OPERAND)),
        }
    }
    let recursive = tool == "grep" && has(&["-r", "--recursive"]);
    // `rg` with no path after a pipe searches what comes down it.
    let from_here = paths.is_empty() && ((tool == "rg" && !(piped && !listing)) || recursive);
    // With no directories known, what a search would open cannot be looked at.
    if at.scope.blind
        && !listing
        && (tool == "diff" || (searching && (from_here || !paths.is_empty())))
    {
        return Ok(false);
    }
    if listing {
        return Ok(true);
    }
    if from_here && !reads_through(&at.cwds.clone(), at, &search) {
        return Ok(false);
    }
    // `diff` of folders walks them, links included.
    if tool == "diff" && paths.iter().any(|p| is_folder(p)) {
        return Ok(at.no("diff", why::OPERAND));
    }
    // Any folder is read through: the shell's `grep` searches one without `-r`.
    Ok(!SHOWS_CONTENT.contains(&tool) || reads_through(&paths, at, &search))
}

/// The word with its loop variables filled in; None when one has no value here.
fn filled(word: &Word, vars: &HashMap<String, String>) -> Option<Word> {
    if !word.text.contains('\u{1}') {
        return (js::len16(&word.text) <= 1_024).then(|| word.clone());
    }
    let marked = js_re!("\u{1}(\\w+)\u{1}");
    let mut text = String::new();
    let mut last = 0;
    for found in marked.captures_iter(&word.text) {
        let (Some(whole), Some(name)) = (found.get(0), found.get(1)) else {
            continue;
        };
        text.push_str(&word.text[last..whole.start()]);
        text.push_str(vars.get(name.as_str())?);
        last = whole.end();
        if text.len() > 4_096 {
            return None;
        }
    }
    text.push_str(&word.text[last..]);
    (js::len16(&text) <= 1_024).then_some(Word {
        text,
        glob: word.glob,
    })
}

/// Each command as if it had been typed with its values in place.
fn run(
    commands: &[Command],
    at: &mut Where,
    vars: &mut HashMap<String, String>,
) -> Result<bool, Unreadable> {
    for command in commands {
        at.runs += 1;
        if at.runs > MAX_RUNS || at.spent() {
            return Ok(at.no("so long a command", why::LONG));
        }
        match command {
            Command::Simple { words, piped } => {
                let typed: Vec<Word> = words.iter().filter_map(|w| filled(w, vars)).collect();
                let said = typed
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                if typed.len() != words.len() {
                    return Ok(at.no(&said, why::SYNTAX));
                }
                if !command_reads(&typed, *piped, at)? {
                    return Ok(at.no(&said, why::OPERAND));
                }
            }
            Command::Loop { each, over, body } => {
                let mut values = Vec::new();
                for word in over {
                    if word.glob {
                        let Some(names) = globbed(&word.text, at, false) else {
                            return Ok(false);
                        };
                        values.extend(names);
                    } else {
                        values.push(word.text.clone());
                    }
                    if values.len() > js::SPREAD_LIMIT {
                        return Err(Unreadable);
                    }
                }
                for value in values {
                    // Empty, split, expanded or read as an option: another command.
                    if value.is_empty()
                        || value.starts_with('-')
                        || value.contains(|c: char| js::is_space(c) || "*?[]$~`".contains(c))
                    {
                        return Ok(at.no(&value, why::LOOP));
                    }
                    vars.insert(each.clone(), value);
                    if !run(body, at, vars)? {
                        return Ok(false);
                    }
                }
                vars.remove(each);
            }
        }
    }
    Ok(true)
}

/// What keeps this command from being proven to only read what the session may
/// read; `None` when nothing does.
pub fn unproven_part(command: &str, scope: ReadScope) -> Result<Option<Unproven>, Unreadable> {
    work::classifying(|| {
        let unproven = first_unproven(command, scope)?;
        if !work::out_of_work() {
            return Ok(unproven);
        }
        Ok(Some(Unproven {
            at: unproven.map_or_else(|| js::head16(command, 60), |u| u.at),
            why: "the command is too long for this rule",
        }))
    })
}

fn first_unproven(command: &str, scope: ReadScope) -> Result<Option<Unproven>, Unreadable> {
    let mut fault = Fault::default();
    let commands = parse(command, scope.home, &mut fault);
    let mut at = Where {
        scope,
        cwds: vec![scope.cwd.to_string()],
        paths: 0,
        entries: 0,
        steps: 0,
        runs: 0,
        answered: HashMap::new(),
        tracked: HashMap::new(),
        commits: HashMap::new(),
        fault,
    };
    if let Some(commands) = commands
        && run(&commands, &mut at, &mut HashMap::new())?
        && !at.spent()
    {
        return Ok(None);
    }
    Ok(Some(Unproven {
        at: at.fault.at.unwrap_or_else(|| js::head16(command, 60)),
        why: at.fault.why.unwrap_or(why::SYNTAX),
    }))
}

/// May this command run without asking: does it, provably, only read what this
/// session may read?
pub fn is_proven_read(command: &str, scope: ReadScope) -> bool {
    matches!(unproven_part(command, scope), Ok(None))
}
