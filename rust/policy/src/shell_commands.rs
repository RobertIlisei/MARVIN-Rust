//! Every simple command in a shell text, with what it was given.
//!
//! The walker behind the gate's destructive checks. It reads stages, `$(…)`,
//! `<(…)`, backticks and the scripts handed to a shell (`bash -c '…'`, `eval`,
//! `bash <<EOF`, `bash <<< '…'`, `echo '…' | sh`), takes redirections out, and
//! steps over what stands in front of the binary (`sudo`, `env X=1`,
//! `command`, a path, a backslash, quotes). Text that only MENTIONS a command
//! yields nothing for it.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, expand_path, lexical_path};
use crate::posix;
use crate::shell_words::{Quoted, split_stages, stage_words};
use crate::vcs_command::{
    SUBST, basename, clean_arg, command_index, take_heredocs, take_substitutions,
};
use crate::work;

#[derive(Debug, Clone)]
pub struct ShellCommand {
    /// Basename of what runs; `""` for a stage that only redirects.
    pub tool: String,
    /// The same word as written, path included.
    pub word: String,
    /// Quotes, escapes and redirections removed.
    pub args: Vec<String>,
    /// The directory it runs in, as far as the text says; None when it does not.
    pub cwd: Option<String>,
    /// The directory before the last `cd`, for `$OLDPWD`.
    pub old_cwd: Option<String>,
    /// The stage it is in, for the refusal.
    pub stage: String,
    /// Files it writes through `>`.
    pub writes: Vec<String>,
    /// Files it reads through `<`.
    pub reads: Vec<String>,
    /// Its stdin is given on its own line, so not the pipe's.
    pub redirected: bool,
    /// Its arguments come from stdin (`xargs`, `parallel`).
    pub fed: bool,
    /// The earlier commands of the same pipeline; see [`Shell::before`].
    pub pipeline: Option<usize>,
}

/// One `$(…)` / `<(…)` / backtick span: the word standing for it, and its commands.
#[derive(Debug, Clone)]
pub struct Substitution {
    pub marker: String,
    pub commands: Range<usize>,
}

/// A pipeline up to one of its commands. Each shares the earlier ones with the
/// next: a list copied per command made a long pipeline quadratic.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pipeline {
    pub last: usize,
    pub older: Option<usize>,
    /// The first of them that prints paths, for `… | xargs rm`.
    pub printer: Option<usize>,
    /// One of them is `curl` or `wget`.
    pub fetched: bool,
    /// The `cat`s among them, newest first.
    pub cats: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cat {
    pub command: usize,
    pub older: Option<usize>,
}

pub(crate) const PRINTS_PATHS: &[&str] = &["find", "echo", "printf", "ls"];

pub(crate) fn fetches(c: &ShellCommand) -> bool {
    c.tool == "curl" || c.tool == "wget"
}

/// Pipeline links kept outside a classification, where nothing else bounds them.
const MAX_LINKS_KEPT: usize = 8_000_000;

/// What [`read_shell`] found: the commands in reading order.
#[derive(Debug, Default)]
pub struct Shell {
    pub commands: Vec<ShellCommand>,
    pub substitutions: Vec<Substitution>,
    pipelines: Vec<Pipeline>,
    cats: Vec<Cat>,
}

impl Shell {
    /// The earlier commands of `c`'s pipeline, the nearest first.
    pub fn before<'a>(&'a self, c: &ShellCommand) -> impl Iterator<Item = &'a ShellCommand> {
        let mut at = c.pipeline;
        std::iter::from_fn(move || {
            let link = self.pipelines.get(at?)?;
            at = link.older;
            self.commands.get(link.last)
        })
    }

    pub(crate) fn pipeline(&self, at: Option<usize>) -> Option<Pipeline> {
        self.pipelines.get(at?).copied()
    }

    pub(crate) fn cat(&self, at: Option<usize>) -> Option<Cat> {
        self.cats.get(at?).copied()
    }

    fn piped(&mut self, before: Option<usize>, index: usize) -> Result<Option<usize>, Unreadable> {
        let held = self.pipeline(before);
        let Some(command) = self.commands.get(index) else {
            return Ok(before);
        };
        let mut cats = held.and_then(|p| p.cats);
        let printer = held.and_then(|p| p.printer).or_else(|| {
            PRINTS_PATHS
                .contains(&command.tool.as_str())
                .then_some(index)
        });
        let fetched = held.is_some_and(|p| p.fetched) || fetches(command);
        if command.tool == "cat" {
            self.cats.push(Cat {
                command: index,
                older: cats,
            });
            cats = Some(self.cats.len() - 1);
        }
        if self.pipelines.len() >= MAX_LINKS_KEPT {
            return Err(Unreadable);
        }
        self.pipelines.push(Pipeline {
            last: index,
            older: before,
            printer,
            fetched,
            cats,
        });
        Ok(Some(self.pipelines.len() - 1))
    }
}

pub const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "ksh"];
const MAX_DEPTH: usize = 6;
/// Each substitution is read on its own and stands in the text as a longer
/// word, so tens of thousands of them cost far more memory than their length.
const HELD_BY_SUBSTITUTION: usize = 8;

/// The commands of `command`, in reading order; a substitution's come before
/// the command that uses it.
pub fn shell_commands(command: &str, at: PathAt) -> Result<Vec<ShellCommand>, Unreadable> {
    Ok(read_shell(command, at)?.commands)
}

pub fn read_shell(command: &str, at: PathAt) -> Result<Shell, Unreadable> {
    read_following(command, at, &mut NoFollow)
}

/// Told of each command as it is read, before a `cd` in it is taken: the
/// variables it then holds apply from there on.
pub(crate) trait Follow {
    fn on_command(&mut self, command: &ShellCommand) -> Result<(), Unreadable>;
    fn vars(&self) -> Option<&HashMap<String, String>>;
}

struct NoFollow;

impl Follow for NoFollow {
    fn on_command(&mut self, _: &ShellCommand) -> Result<(), Unreadable> {
        Ok(())
    }
    fn vars(&self) -> Option<&HashMap<String, String>> {
        None
    }
}

pub(crate) fn read_following(
    command: &str,
    at: PathAt,
    follow: &mut dyn Follow,
) -> Result<Shell, Unreadable> {
    let mut out = Shell::default();
    walk(command, at, 0, &mut out, follow)?;
    Ok(out)
}

/// A shell that reads a heredoc, or a heredoc piped into one.
fn has_shell_heredoc(command: &str) -> bool {
    // The shell is the word itself: `cat > run.sh <<EOF` writes a file and runs
    // nothing.
    js_re!(r"(?:^|[^\w.-])(?:ba|z|da|k)?sh(?:<<|[^\w.\-\n|;&][^\n|;&]*<<)|<<[^\n]*\|\s*(?:ba|z|da|k)?sh(?:$|[^\w.-])")
        .is_match(command)
}

/// Commands one walk may find. The work budget ends a classification first.
const MAX_COMMANDS: usize = 200_000;
/// Directory text one walk may copy: each command keeps its own here. More
/// than the work budget lets a command ask for, with plain directory names.
const MAX_TEXT: usize = 256 << 20;

fn walk(
    command: &str,
    at: PathAt,
    depth: usize,
    out: &mut Shell,
    follow: &mut dyn Follow,
) -> Result<(), Unreadable> {
    if depth > MAX_DEPTH || !work::charge(js::len16(command)) {
        return Ok(());
    }
    let (without_bodies, heredocs) = take_heredocs(command);
    let first = out.commands.len();
    // Asked of the command without its bodies: a body may only mention a shell.
    if has_shell_heredoc(&without_bodies) {
        for body in &heredocs {
            walk(body, at, depth + 1, out, follow)?;
        }
    }
    let (marked, bodies) =
        take_substitutions(&without_comments(&without_bodies.replace("\\\n", "")));
    if !work::hold(HELD_BY_SUBSTITUTION.saturating_mul(bodies.len())) {
        return Ok(());
    }
    let mut markers = Vec::with_capacity(bodies.len());
    for body in &bodies {
        let from = out.commands.len();
        walk(body, at, depth + 1, out, follow)?;
        let marker = format!("$__subst{}__", out.substitutions.len());
        out.substitutions.push(Substitution {
            marker: marker.clone(),
            commands: from..out.commands.len(),
        });
        markers.push(marker);
    }
    let mut text = String::with_capacity(marked.len());
    let mut pieces = marked.split(SUBST);
    text.extend(pieces.next());
    for (n, piece) in pieces.enumerate() {
        text.push_str(markers.get(n).map_or(SUBST, String::as_str));
        text.push_str(piece);
    }

    let mut cwd: Option<String> = at.cwd.map(str::to_string);
    let mut old_cwd: Option<String> = at.old_cwd.map(str::to_string);
    // Paths and directory text built so far.
    let mut copied = 0usize;
    let mut pipeline: Option<usize> = None;
    let mut stack: Vec<Option<String>> = Vec::new();
    // Where each open group or loop starts in `out`, and for a subshell the
    // directory to come back to.
    let mut groups: Vec<(usize, Option<Option<Rc<str>>>)> = Vec::new();
    // `>|` is a redirection, where the splitter would read a pipe; `|&` is one
    // pipe, and a pipe goes on over a line end.
    let joined = text.replace(">|", ">").replace("|&", "|");
    let joined = js_re!(r"\|[ \t]*\n\s*").replace_all(&joined, "| ");
    for stage in split_stages(&joined) {
        if !work::charge(js::len16(&stage.text)) {
            break;
        }
        if stage.pipe_index == 0 {
            pipeline = None;
        }
        let (opens, closes) = group_marks(&stage.text);
        let back = js_re!(r"^\s*\(")
            .is_match(&stage.text)
            .then(|| cwd.as_deref().map(Rc::<str>::from));
        for _ in 0..opens {
            groups.push((out.commands.len(), back.clone()));
        }
        let Redirections {
            rest,
            writes,
            reads,
            redirected,
            strings,
        } = take_redirections(&stage.text);
        let words = stage_words(&lead_in().replace(&rest, ""));
        if !work::hold(1 + words.len() + writes.len() + reads.len()) {
            break;
        }
        let i = runs_at(&words)?;
        let word = i.map_or_else(String::new, |i| clean_arg(&words[i]));
        let tool = basename(&word).to_string();
        let args: Vec<String> = i.map_or_else(Vec::new, |i| {
            words[i + 1..]
                .iter()
                .map(|w| clean_arg(w))
                .filter(|a| !a.is_empty())
                .collect()
        });
        let fed = words[..i.unwrap_or(0)]
            .iter()
            .any(|w| basename(w) == "xargs");
        let split_env = i.is_some_and(|i| {
            i > 0 && words[i - 1] == "-S" && i >= 2 && basename(&words[i - 2]) == "env"
        });
        let index = out.commands.len();
        copied = copied.saturating_add(
            cwd.as_deref().map_or(0, str::len) + old_cwd.as_deref().map_or(0, str::len),
        );
        if index >= MAX_COMMANDS || copied > MAX_TEXT {
            return Err(Unreadable);
        }
        out.commands.push(ShellCommand {
            tool: tool.clone(),
            word: word.clone(),
            args: args.clone(),
            cwd: cwd.clone(),
            old_cwd: old_cwd.clone(),
            stage: stage.text.clone(),
            writes,
            reads,
            redirected,
            fed,
            pipeline,
        });
        follow.on_command(&out.commands[index])?;
        // `env -S 'rm …'` splits one word into a command.
        let inside = PathAt {
            cwd: cwd.as_deref(),
            old_cwd: old_cwd.as_deref(),
            ..at
        };
        if split_env {
            walk(&word, inside, depth + 1, out, follow)?;
        }
        if tool == "pushd" {
            copied = copied.saturating_add(cwd.as_deref().map_or(0, str::len));
            if copied > MAX_TEXT {
                return Err(Unreadable);
            }
            stack.push(cwd.clone());
        }
        if tool == "cd" || tool == "pushd" {
            let to = args
                .iter()
                .find(|a| *a == "-" || !a.starts_with('-'))
                .map_or("~", String::as_str);
            let next = if to == "-" {
                old_cwd.clone()
            } else {
                let vars = follow.vars().or(at.vars);
                expand_path(to, PathAt { vars, ..inside })
            };
            // A directory deeper than any real one is not followed.
            let next = next
                .filter(|n| js::len16(n) <= 1_024)
                .map(|n| lexical_path(&n));
            old_cwd = std::mem::replace(&mut cwd, next);
        } else if tool == "popd" {
            old_cwd = std::mem::replace(&mut cwd, stack.pop().flatten());
        } else if tool == "eval" {
            walk(&args.join(" "), inside, depth + 1, out, follow)?;
        } else if SHELLS.contains(&tool.as_str()) {
            for script in scripts_of(out, index, strings) {
                walk(&script, inside, depth + 1, out, follow)?;
            }
        }
        pipeline = out.piped(pipeline, index)?;
        // `{ curl x; } | sh`: the whole group is what the next pipe reads.
        if closes > 0 {
            let keep = groups.len().saturating_sub(closes);
            let closed = groups.split_off(keep);
            // The outermost of those closed here says where the shell is left.
            if let Some(back) = closed.iter().find_map(|(_, back)| back.as_ref()) {
                cwd = back.as_deref().map(str::to_string);
            }
            if let Some(&(from, _)) = closed.first()
                && work::charge(out.commands.len() - from)
            {
                pipeline = None;
                for index in from..out.commands.len() {
                    pipeline = out.piped(pipeline, index)?;
                }
            }
        }
    }
    // Written to a file that the same line then runs, a body is a script after all.
    if heredocs.is_empty() || has_shell_heredoc(&without_bodies) {
        return Ok(());
    }
    let run = files_run(out, first);
    let written = heredoc_targets(&without_bodies);
    let found = js_re!(r"\bfind\b[^\n|&]*\s-(?:exec|execdir|ok)\s+(?:\S*/)?(?:ba|z|da)?sh\s")
        .is_match(&without_bodies);
    for (n, body) in heredocs.iter().enumerate() {
        let files = written.get(n).map_or(&[][..], Vec::as_slice);
        // The script starts where the shell that runs it stands.
        let from = match files.iter().find_map(|f| run.get(f)) {
            Some(cwd) => cwd.as_deref(),
            None if found && !files.is_empty() => None,
            None => continue,
        };
        walk(body, PathAt { cwd: from, ..at }, depth + 1, out, follow)?;
    }
    Ok(())
}

/// The files each heredoc is written to, read off the line that opens it, in
/// the bodies' order.
fn heredoc_targets(without_bodies: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in without_bodies.split('\n') {
        let opened = js_re!(r#"<<-?\s*["']?[A-Za-z_]"#)
            .find_iter(line)
            .filter(|m| !line[..m.start()].ends_with('<'))
            .count();
        if opened == 0 {
            continue;
        }
        let files: Vec<String> = js_re!(r#"(?:>>?\|?|\btee(?:\s+-a)?)\s*["']?([^\s"'<>;|&()]+)"#)
            .captures_iter(line)
            .filter_map(|m| m.get(1))
            .map(|m| basename(m.as_str()).to_string())
            .collect();
        // Every body of a line has the same files: a budget, not a copy each.
        out.extend(std::iter::repeat_n(
            files,
            opened.min(MAX_HEREDOCS - out.len().min(MAX_HEREDOCS)),
        ));
    }
    out
}

/// Heredocs one command is followed for; the original copies the file list per
/// body and has no bound.
const MAX_HEREDOCS: usize = 10_000;

/// The names of the files a shell among these commands runs, and of the programs
/// named by a path, each with where it runs from; also the names they had before
/// being moved, copied or linked.
fn files_run(out: &Shell, first: usize) -> HashMap<String, Option<String>> {
    let commands = &out.commands[first..];
    let mut names = HashMap::new();
    for c in commands {
        let shell = SHELLS.contains(&c.tool.as_str()) || c.tool == "source" || c.tool == ".";
        let mut add = |file: &str| {
            names.insert(basename(file).to_string(), c.cwd.clone());
        };
        if c.word.contains('/') {
            add(&c.word);
        }
        if !shell {
            continue;
        }
        c.reads.iter().for_each(|f| add(f));
        c.args
            .iter()
            .filter(|a| !a.starts_with('-'))
            .for_each(|f| add(f));
        let mut at = out.pipeline(c.pipeline).and_then(|p| p.cats);
        while let Some(cat) = out.cat(at) {
            let args = &out.commands[cat.command].args;
            if !work::charge(1 + args.len()) {
                break;
            }
            args.iter().for_each(|f| add(f));
            at = cat.older;
        }
    }
    // Backwards, so that one pass follows a chain of renames.
    for c in commands.iter().rev() {
        if !matches!(c.tool.as_str(), "mv" | "cp" | "ln") {
            continue;
        }
        let mut operands: Vec<&String> = c.args.iter().filter(|a| !a.starts_with('-')).collect();
        let to = operands.pop().map_or("", |a| basename(a));
        let Some(cwd) = names.get(to).cloned() else {
            continue;
        };
        for from in operands {
            names.insert(basename(from).to_string(), cwd.clone());
        }
    }
    names
}

/// How many groups, subshells and loops a stage opens and closes.
fn group_marks(stage: &str) -> (usize, usize) {
    let bare = unquoted(stage);
    let opens = js_re!(
        r"\(|^\s*\{|\)\s*\{|\b(?:do|then)\s+\{|^\s*(?:(?:do|then|else)\s+)*(?:for|while|until|if|case)\b"
    );
    let closes = js_re!(r"\)|^\s*\}|^\s*(?:done|fi|esac)\b");
    (
        opens.find_iter(&bare).count(),
        closes.find_iter(&bare).count(),
    )
}

/// The stage without its `\x` pairs and closed quotes.
fn unquoted(stage: &str) -> String {
    let cs: Vec<char> = stage.chars().collect();
    let quoted = Quoted::of(&cs);
    let mut out = String::with_capacity(stage.len());
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '\\'
            && cs
                .get(i + 1)
                .is_some_and(|n| !matches!(n, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        {
            i += 2;
        } else if let Some(end) = quoted.end(i) {
            i = end;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// What a stage may open with and still run the next word: `(rm …`,
/// `f() { rm …`, `if rm …`, `a) rm …`.
fn lead_in() -> &'static regex::Regex {
    js_re!(
        r#"^(?:(?:function\s+)?[\w-]+\s*\(\)|(?:if|elif|while|until)\s|case\s.*?\sin\s|[^\s()'"$]+\)\s|[({!\s])*"#
    )
}

/// Index of the word a stage runs, past `command -p`, `exec -a name` and
/// `time -p` as well.
fn runs_at(words: &[String]) -> Result<Option<usize>, Unreadable> {
    let mut from = 0;
    loop {
        let Some(i) = command_index(&words[from.min(words.len())..])?.at else {
            return Ok(None);
        };
        let at = from + i;
        if i < 1
            || !words[at].starts_with('-')
            || !matches!(words[at - 1].as_str(), "command" | "exec" | "time")
        {
            return Ok(Some(at));
        }
        from = at + if words[at] == "-a" { 2 } else { 1 };
    }
}

/// The script texts a shell command is handed on its own line.
fn scripts_of(out: &Shell, index: usize, strings: Vec<String>) -> Vec<String> {
    let c = &out.commands[index];
    if let Some(at) = c
        .args
        .iter()
        .position(|a| js_re!(r"^-[a-z]*c$").is_match(a))
    {
        return vec![c.args.get(at + 1).cloned().unwrap_or_default()];
    }
    // `echo 'rm …' | sh` and `sh <<< 'rm …'`: the text is the script.
    let mut scripts = strings;
    if let Some(printed) = out.before(c).next()
        && (printed.tool == "echo" || printed.tool == "printf")
    {
        scripts.push(printed.args.join(" "));
    }
    scripts
}

/// Drop `# …` to the end of the line, outside quotes: it may mention anything,
/// and hold a lone apostrophe.
fn without_comments(text: &str) -> String {
    let cs: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && quote != Some('\'') {
            out.push(c);
            out.extend(cs.get(i + 1));
            i += 2;
            continue;
        }
        if quote.is_none()
            && c == '#'
            && i.checked_sub(1)
                .is_none_or(|p| js::is_space(cs[p]) || ";(&|".contains(cs[p]))
        {
            let Some(end) = cs[i..].iter().position(|&c| c == '\n') else {
                break;
            };
            i += end + 1;
            out.push('\n');
            continue;
        }
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && (c == '\'' || c == '"') {
            quote = Some(c);
        }
        out.push(c);
        i += 1;
    }
    out
}

/// `~`, `$HOME`, `x/..`, `x/.` and `x/*` as the folder they stand for.
pub fn resolve_path(raw: &str, home: &str, cwd: Option<&str>) -> Option<String> {
    let mut p = raw.to_string();
    if let Some(m) = js_re!(r"^(?:~|\$HOME\b|\$\{HOME[^}]*\})").find(raw) {
        let after = &raw[m.end()..];
        if after.is_empty() || after.starts_with('/') {
            p = format!("{home}{after}");
        }
    }
    if let Some(cwd) = cwd
        && let Some(m) = js_re!(r"^(?:\$PWD\b|\$\{PWD\})").find(&p)
    {
        let after = p[m.end()..].to_string();
        if after.is_empty() || after.starts_with('/') {
            p = format!("{cwd}{after}");
        }
    }
    // Everything in a folder is the folder.
    let mut p = js_re!(r"/(?:\*\*?|\.\*|\{[^}/]*\*[^}/]*\})$")
        .replace(&p, "/")
        .into_owned();
    if p == "*" || p == ".*" {
        p = ".".into();
    }
    if !p.starts_with('/') {
        // `host:/path` is another machine's; an expansion is not readable here.
        let cwd = cwd?;
        if js_re!(r"^[\w.@-]+:").is_match(&p) || p.starts_with('$') || p.starts_with('~') {
            return None;
        }
        p = format!("{cwd}/{p}");
    }
    let mut n = posix::normalize(&p);
    if n.len() > 1 && n.ends_with('/') {
        n.pop();
    }
    Some(n)
}

struct Redirections {
    rest: String,
    writes: Vec<String>,
    reads: Vec<String>,
    strings: Vec<String>,
    redirected: bool,
}

/// Take `> x`, `2>>x`, `&> x`, `< x` and `<<< x` out of a stage.
fn take_redirections(stage: &str) -> Redirections {
    let redirection =
        js_re!(r#"^(?:&|\d+)?(>>?&?|<{1,3}&?|<>)\s*((?:"[^"]*"|'[^']*'|\\.|[^\s"'\\<>;|&()])*)"#);
    let mut r = Redirections {
        rest: String::new(),
        writes: vec![],
        reads: vec![],
        strings: vec![],
        redirected: false,
    };
    let mut quote: Option<char> = None;
    let mut i = 0;
    while let Some(c) = stage[i..].chars().next() {
        if c == '\\' && quote != Some('\'') {
            r.rest.push(c);
            i += 1;
            if let Some(n) = stage[i..].chars().next() {
                r.rest.push(n);
                i += n.len_utf8();
            }
            continue;
        }
        if quote.is_some() || c == '\'' || c == '"' {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(c);
            }
            r.rest.push(c);
            i += c.len_utf8();
            continue;
        }
        // A digit is a file descriptor only at the start of a word.
        let opens = c == '>'
            || c == '<'
            || c == '&'
            || (c.is_ascii_digit() && r.rest.chars().next_back().is_none_or(js::is_space));
        let found = if opens {
            redirection.captures(&stage[i..])
        } else {
            None
        };
        let Some(m) = found else {
            r.rest.push(c);
            i += c.len_utf8();
            continue;
        };
        // `2>&1` duplicates a descriptor; it names no file.
        let op = m.get(1).map_or("", |g| g.as_str());
        let target = stage_words(m.get(2).map_or("", |g| g.as_str()))
            .into_iter()
            .next();
        // `/^<{1,3}$/`
        if matches!(op, "<" | "<<" | "<<<") {
            r.redirected = true;
        }
        if let Some(target) = target.filter(|t| !t.is_empty())
            && !(op.ends_with('&') && target.chars().all(|c| c.is_ascii_digit() || c == '-'))
        {
            if op.contains('>') {
                r.writes.push(target);
            } else if op == "<<<" {
                r.strings.push(target);
            } else if op == "<" {
                r.reads.push(target);
            }
        }
        r.rest.push(' ');
        i += m.get(0).map_or(1, |g| g.end());
    }
    r
}
