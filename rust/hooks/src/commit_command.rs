//! Which shell commands run `git commit`, and what they stage on the way
//! (`commit-command.ts`). Built from the gate's own shell reader, so a commit is
//! found behind `FOO=1`, `env`, `( … )`, a pipe, a shell keyword, a path to
//! git, git's global options or `bash -c '…'`. A quoted string is a script only
//! when something runs it.
//!
//! Every pass is linear in the command and is counted under the gate's work
//! budget at the original's points; past it the answer is a commit marked
//! `unread`.

use std::rc::Rc;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_files::nodefs::basename;
use marvin_policy::shell_words::{split_stages, stage_words};
use marvin_policy::vcs_command::{
    SUBST, clean_arg, command_index, git_args, take_heredocs, take_substitutions,
};
use marvin_policy::work::{charge, classifying, out_of_work};

use crate::posix;
use crate::util::re;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitCommand {
    /// Where the git command runs; `None` is the session's folder.
    pub dir: Option<String>,
    /// `git add -A` / `.` / `-u` earlier in the same command.
    pub add_all: bool,
    /// Paths the command stages or commits by name.
    pub add_paths: Vec<String>,
    /// `git commit -a`.
    pub commit_all: bool,
    /// Too much to read to its end: judged as a commit whose diff is unknown.
    pub unread: bool,
}

#[derive(Default)]
struct State {
    /// Shared: each subshell keeps the one it started in.
    dir: Option<Rc<str>>,
    add_all: bool,
    add_paths: Vec<String>,
    /// Where the commit runs, and its `-a`.
    commit: Option<(Option<Rc<str>>, bool)>,
}

/// Scripts inside scripts, past which nothing is read.
const MAX_DEPTH: usize = 6;
/// Words in front of a command that `command_index` does not know.
const LEADING: &[&str] = &[
    "if", "elif", "while", "until", "then", "do", "else", "time", "coproc", "!", "{", "setsid",
    "chronic", "unbuffer",
];
const ADD_ALL: &[&str] = &["-A", "--all", ".", "-u", "--update", ":/"];
/// `git commit` options that take the next word, so it is not a path.
const COMMIT_VALUED: &[&str] = &[
    "--message",
    "--file",
    "--reuse-message",
    "--reedit-message",
    "--fixup",
    "--squash",
    "--author",
    "--date",
    "--template",
    "--trailer",
    "--cleanup",
    "--pathspec-from-file",
];

/// `String.prototype.length`, the unit the budget counts.
fn len16(text: &str) -> usize {
    text.encode_utf16().count()
}

fn under(base: Option<&str>, path: &str) -> String {
    // Each `cd` joins onto all the ones before it.
    if !charge(base.map_or(0, len16) + len16(path)) {
        return path.to_string();
    }
    let home = |rest: &str| format!("{}{rest}", std::env::var("HOME").unwrap_or_default());
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home(rest),
        _ => path.to_string(),
    };
    match base {
        Some(base) if !path.starts_with('/') && !base.is_empty() => posix::join(base, &path),
        _ => path,
    }
}

/// The commit a (possibly compound) Bash command makes, or `None`.
pub fn parse_commit_command(command: &str) -> Option<CommitCommand> {
    let joined: String = command
        .chars()
        .filter(|c| !matches!(c, '\\' | '\'' | '"' | '\n'))
        .collect();
    if !joined.contains("commit") {
        return None;
    }
    let mut state = State::default();
    let unread = classifying(|| {
        if charge(len16(command)) {
            read_script(command, &mut state, 0);
        }
        out_of_work()
    });
    if unread {
        return Some(CommitCommand {
            dir: None,
            add_all: false,
            add_paths: Vec::new(),
            commit_all: false,
            unread,
        });
    }
    let (dir, commit_all) = state.commit?;
    Some(CommitCommand {
        dir: dir.map(|d| d.to_string()),
        add_all: state.add_all,
        add_paths: state.add_paths,
        commit_all,
        unread,
    })
}

/// A script run by the one being read: its `cd` stays inside it.
fn read_child(script: &str, state: &mut State, depth: usize) {
    let dir = state.dir.clone();
    read_script(script, state, depth + 1);
    state.dir = dir;
}

/// `\` at the end of a line, gone with its line break.
fn join_lines(script: &str) -> String {
    script.replace("\\\r\n", "").replace("\\\n", "")
}

/// Where the quoted span opening at `i` ends; `None` where none closes. Once
/// one does not close, no quote read on the way can, so none is followed twice.
#[derive(Default)]
struct Quotes {
    open_double: usize,
    open_single: bool,
}

impl Quotes {
    fn end(&mut self, cs: &[char], i: usize) -> Option<usize> {
        let width = |from: usize, to: usize| -> usize {
            cs.get(from..to)
                .map_or(0, |run| run.iter().map(|c| c.len_utf16()).sum())
        };
        match cs.get(i)? {
            '\'' => {
                if self.open_single {
                    return None;
                }
                let end = (i + 1..cs.len()).find(|&j| cs[j] == '\'');
                charge(width(i, end.unwrap_or(cs.len())));
                self.open_single = end.is_none();
                end.map(|j| j + 1)
            }
            '"' => {
                if i < self.open_double {
                    return None;
                }
                let mut j = i + 1;
                while j < cs.len() {
                    if cs[j] == '"' {
                        charge(width(i, j));
                        return Some(j + 1);
                    }
                    if cs[j] != '\\' {
                        j += 1;
                    } else if cs
                        .get(j + 1)
                        .is_some_and(|c| !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
                    {
                        j += 2;
                    } else {
                        break;
                    }
                }
                charge(width(i, j));
                self.open_double = j;
                None
            }
            _ => None,
        }
    }
}

/// `text` with each piece `read` finds replaced by what it says; the rest stays.
fn rewrite(
    text: &str,
    mut read: impl FnMut(&[char], usize, &mut Quotes, &mut String) -> Option<usize>,
) -> String {
    if !charge(len16(text)) {
        return String::new();
    }
    let cs: Vec<char> = text.chars().collect();
    let mut quotes = Quotes::default();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < cs.len() {
        match read(&cs, i, &mut quotes, &mut out) {
            Some(end) => i = end,
            None => {
                out.push(cs[i]);
                i += 1;
            }
        }
    }
    out
}

/// Comments off. A quoted span or an escaped character starts none.
fn without_comments(text: &str) -> String {
    rewrite(text, |cs, i, quotes, out| {
        let c = cs[i];
        if matches!(c, '"' | '\'') {
            let end = quotes.end(cs, i)?;
            out.extend(&cs[i..end]);
            return Some(end);
        }
        if c == '\\' {
            out.extend(cs.get(i..i + 2)?);
            return Some(i + 2);
        }
        if c != '#' || (i > 0 && !js::is_ws(cs[i - 1]) && !";&|()".contains(cs[i - 1])) {
            return None;
        }
        Some((i..cs.len()).find(|&j| cs[j] == '\n').unwrap_or(cs.len()))
    })
}

/// The end of the redirection operator at `at`, longest form first as the
/// original's alternatives are written.
fn operator_end(cs: &[char], at: usize) -> Option<usize> {
    const OPERATORS: &[&str] = &[">>", ">&", ">|", "<<<", "<<-", "<<", "<&", "<>", ">", "<"];
    OPERATORS.iter().find_map(|op| {
        op.chars()
            .enumerate()
            .all(|(k, c)| cs.get(at + k) == Some(&c))
            .then(|| at + op.len())
    })
}

/// A redirection that starts at `at`, with its target: where it ends.
fn redirection_end(cs: &[char], quotes: &mut Quotes, at: usize) -> Option<usize> {
    let mut operator = at;
    let first = *cs.get(at)?;
    if first == '&' {
        operator += 1;
    } else if first.is_ascii_digit() && (at == 0 || js::is_ws(cs[at - 1])) {
        while cs.get(operator).is_some_and(char::is_ascii_digit) {
            operator += 1;
        }
    }
    // Without the descriptor in front, the operator itself has to be here.
    let mut end = operator_end(cs, operator).or_else(|| operator_end(cs, at))?;
    while cs.get(end).is_some_and(|c| js::is_ws(*c)) {
        end += 1;
    }
    if cs.get(end).is_some_and(|c| matches!(c, '"' | '\'')) {
        return Some(quotes.end(cs, end).map_or(end, |close| close.max(end)));
    }
    while cs
        .get(end)
        .is_some_and(|c| !js::is_ws(*c) && !"\"'<>".contains(*c))
    {
        end += 1;
    }
    Some(end)
}

/// A stage without its redirections; quoted spans stay as they are.
fn without_redirections(text: &str) -> String {
    rewrite(text, |cs, i, quotes, out| {
        if matches!(cs[i], '"' | '\'') {
            let end = quotes.end(cs, i)?;
            out.extend(&cs[i..end]);
            return Some(end);
        }
        let end = redirection_end(cs, quotes, i)?;
        out.push(' ');
        Some(end)
    })
}

fn without_quoted(text: &str) -> String {
    rewrite(text, |cs, i, quotes, _| {
        matches!(cs[i], '"' | '\'')
            .then(|| quotes.end(cs, i))
            .flatten()
    })
}

fn read_script(script: &str, state: &mut State, depth: usize) {
    if depth > MAX_DEPTH || out_of_work() {
        return;
    }
    let (text, heredocs) = take_heredocs(&join_lines(script));
    let (flat, bodies) = take_substitutions(&without_comments(&text));
    let mut dirs: Vec<Option<Rc<str>>> = Vec::new();
    let mut next = 0;
    let mut heredoc_is_script = false;
    for stage in split_stages(&flat) {
        let count = stage.text.matches(SUBST).count();
        let from = next.min(bodies.len());
        let substitutions = &bodies[from..(next + count).min(bodies.len())];
        next += count;
        for body in substitutions {
            read_child(body, state, depth);
        }
        // Subshell parentheses: a `cd` inside them does not outlive them.
        let bare = without_quoted(&stage.text);
        let rest = bare.trim_start_matches(|c: char| js::is_ws(c) || c == '(');
        let opening = &bare[..bare.len() - rest.len()];
        for _ in 0..opening.matches('(').count() {
            dirs.push(state.dir.clone());
        }
        let cleaned = without_redirections(&stage.text);
        let words = stage_words(
            cleaned.trim_start_matches(|c: char| js::is_ws(c) || matches!(c, '(' | '{' | '!')),
        );
        let reads_stdin = read_stage(&words, substitutions, state, depth);
        if reads_stdin && stage.text.contains("<<") {
            heredoc_is_script = true;
        }
        let closing = rest
            .matches(')')
            .count()
            .saturating_sub(rest.matches('(').count());
        for _ in 0..closing.min(dirs.len()) {
            state.dir = dirs.pop().flatten();
        }
    }
    if heredoc_is_script {
        for body in &heredocs {
            read_child(body, state, depth);
        }
    }
}

/// Shell keywords, `case` patterns and function headers off the front.
fn strip_leading(words: &[String]) -> &[String] {
    static HEADER: LazyLock<regex::Regex> = LazyLock::new(|| re(r"\(\)\{?$"));
    let mut i = 0;
    while let Some(w) = words.get(i).map(String::as_str) {
        if LEADING.contains(&w) {
            i += 1;
            while words.get(i).is_some_and(|w| w.starts_with('-')) {
                i += 1;
            }
        } else if w == "case" {
            while words.get(i).is_some_and(|w| !w.ends_with(')')) {
                i += 1;
            }
            i += 1;
        } else if w == "function" || words.get(i + 1).is_some_and(|n| n == "()") {
            i += 2;
        } else if HEADER.is_match(w) || (w.ends_with(')') && !w.contains('(')) {
            i += 1;
        } else {
            break;
        }
    }
    words.get(i..).unwrap_or_default()
}

/// One stage. True for a shell that reads its script from standard input.
fn read_stage(all: &[String], substitutions: &[String], state: &mut State, depth: usize) -> bool {
    static SHELL: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^(?:ba|z|da|k)?sh$"));
    static C_FLAG: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[a-z]*c[a-z]*$"));
    let words = strip_leading(all);
    let at_word = |i: usize| words.get(i).map(String::as_str).unwrap_or_default();
    if at_word(0) == "command" && (at_word(1).starts_with("-v") || at_word(1).starts_with("-V")) {
        return false; // a lookup, not a run
    }
    // `command -p git`, `env -i command git`: skip wrappers and their flags.
    let mut at = 0;
    loop {
        let rest = words.get(at..).unwrap_or_default();
        let Some(found) = command_index(rest).ok().and_then(|c| c.at) else {
            return false;
        };
        let mut to = at + found;
        if !charge(to - at + 1) {
            return false;
        }
        while at_word(to).starts_with('-') {
            to += 1;
        }
        if to == at {
            break;
        }
        at = to;
    }
    let front = words.get(..at).unwrap_or_default();
    let chdir = front.iter().position(|w| w == "-C" || w == "--chdir");
    let here = match chdir {
        Some(i) if front.iter().any(|w| basename(w) == "env") => Some(Rc::from(under(
            state.dir.as_deref(),
            front.get(i + 1).map_or("", String::as_str),
        ))),
        _ => state.dir.clone(),
    };

    let unescaped = at_word(at).replace('\\', "");
    let word = unescaped.trim_start_matches(['(', '{', '!']);
    let args: Vec<String> = words
        .get(at + 1..)
        .unwrap_or_default()
        .iter()
        .map(|w| clean_arg(w))
        .collect();
    let path_elsewhere = word.contains('/') && !word.starts_with(['/', '~', '.', '$']);
    let mut name = if path_elsewhere { "" } else { basename(word) };
    // Both looks below go through every substitution of the stage.
    if !charge(substitutions.len()) {
        return false;
    }
    static WHICH: LazyLock<regex::Regex> = LazyLock::new(|| {
        let ws = js::WS;
        re(&format!(
            r"^{ws}*(?:which|command -v|type -p){ws}+git{ws}*$"
        ))
    });
    if word.contains(SUBST) && substitutions.iter().any(|s| WHICH.is_match(s)) {
        name = "git";
    }

    if name == "cd" || name == "pushd" {
        static TOP: LazyLock<regex::Regex> = LazyLock::new(|| {
            let ws = js::WS;
            re(&format!(
                r"^{ws}*git{ws}+rev-parse{ws}+--show-toplevel{ws}*$"
            ))
        });
        let target = args.iter().find(|a| !a.is_empty() && !a.starts_with('-'));
        // The repository's own top: the diff is read from there anyway.
        let to_top =
            target.is_some_and(|t| t == SUBST) && substitutions.iter().any(|s| TOP.is_match(s));
        if let Some(target) = target.filter(|_| !to_top) {
            state.dir = Some(under(state.dir.as_deref(), target).into());
        }
    } else if SHELL.is_match(name) {
        match args.iter().position(|a| C_FLAG.is_match(a)) {
            Some(flag) => {
                let script = args.iter().skip(flag + 1).find(|a| !a.starts_with('-'));
                // The script's own words were unescaped above; read it as it was
                // written.
                if let Some(script) = script {
                    let written = args
                        .iter()
                        .enumerate()
                        .skip(flag + 1)
                        .find(|(_, a)| *a == script)
                        .and_then(|(i, _)| words.get(at + 1 + i));
                    read_child(written.unwrap_or(script), state, depth);
                }
            }
            None => return args.iter().all(|a| a.is_empty() || a.starts_with('-')),
        }
    } else if name == "eval" {
        let script = words.get(at + 1..).unwrap_or_default().join(" ");
        read_child(&script, state, depth);
    } else if name == "trap" {
        read_child(at_word(at + 1), state, depth);
    } else if name == "find" {
        let is_exec = |w: &str| w == "-exec" || w == "-execdir";
        for (i, a) in args.iter().enumerate() {
            if !is_exec(a) {
                continue;
            }
            let run = words.get(at + 2 + i..).unwrap_or_default();
            // Up to the next -exec too, so a command never holds another.
            let end = run
                .iter()
                .position(|w| matches!(w.as_str(), "\\;" | ";" | "+") || is_exec(w));
            let run = run.get(..end.unwrap_or(run.len())).unwrap_or_default();
            read_stage(run, substitutions, state, depth);
        }
    } else if name == "git-commit" {
        read_commit(&args, here, state);
    } else if name == "git" {
        read_git(&args, here, state);
    }
    false
}

fn read_git(rest: &[String], here: Option<Rc<str>>, state: &mut State) {
    let args = git_args(rest);
    let globals = rest.get(..rest.len() - args.len()).unwrap_or_default();
    let sub = args.first().map(String::as_str);
    if matches!(sub, Some("add" | "stage")) {
        for a in args.iter().skip(1) {
            if ADD_ALL.contains(&a.as_str()) {
                state.add_all = true;
            } else if !a.is_empty() && !a.starts_with('-') {
                state.add_paths.push(a.clone());
            }
        }
        return;
    }
    if sub != Some("commit") {
        return;
    }
    let mut dir = here;
    let mut work_tree: Option<&str> = None;
    let mut git_dir: Option<&str> = None;
    for (i, g) in globals.iter().enumerate() {
        let next = globals.get(i + 1).map(String::as_str);
        if g == "-C" {
            dir = Some(under(dir.as_deref(), next.unwrap_or_default()).into());
        } else if g == "--work-tree" {
            work_tree = next;
        } else if let Some(v) = g.strip_prefix("--work-tree=") {
            work_tree = Some(v);
        } else if g == "--git-dir" {
            git_dir = next;
        } else if let Some(v) = g.strip_prefix("--git-dir=") {
            git_dir = Some(v);
        }
    }
    if let Some(tree) = work_tree.filter(|t| !t.is_empty()) {
        dir = Some(under(dir.as_deref(), tree).into());
    } else if let Some(git_dir) = git_dir.filter(|d| !d.is_empty() && basename(d) == ".git") {
        dir = Some(under(dir.as_deref(), marvin_files::nodefs::dirname(git_dir)).into());
    }
    read_commit(args.get(1..).unwrap_or_default(), dir, state);
}

/// `git commit`'s own words: `-a`, and the paths it names.
fn read_commit(args: &[String], dir: Option<Rc<str>>, state: &mut State) {
    let mut commit_all = state.commit.as_ref().is_some_and(|c| c.1);
    let mut i = 0;
    while let Some(a) = args.get(i).map(String::as_str) {
        if a == "--" {
            let rest = args.iter().skip(i + 1).filter(|a| !a.is_empty());
            state.add_paths.extend(rest.cloned());
            break;
        }
        if a == "--all" {
            commit_all = true;
        } else if COMMIT_VALUED.contains(&a) {
            i += 1;
        } else if a.starts_with("--") {
        } else if a.len() > 1 && a.starts_with('-') {
            // A cluster: `-am msg`, `-amfix`. What follows m/F/C/c/t is its value.
            for (k, c) in a.char_indices().skip(1) {
                if c == 'a' {
                    commit_all = true;
                }
                if "mFCct".contains(c) {
                    if k + 1 == a.len() {
                        i += 1;
                    }
                    break;
                }
                if c == 'S' || c == 'u' {
                    break;
                }
            }
        } else if !a.is_empty() {
            state.add_paths.push(a.to_string());
        }
        i += 1;
    }
    state.commit = Some((dir, commit_all));
}
