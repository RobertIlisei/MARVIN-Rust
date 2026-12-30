//! The files a shell command writes, each resolved as far as the text allows:
//! redirections in every spelling, the operands of the tools that change files,
//! a relative name read after the `cd` before it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, expand_path, expand_word};
use crate::posix;
use crate::shell_commands::{ShellCommand, read_shell, resolve_path};
use crate::work;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellWrite {
    /// As written.
    pub raw: String,
    /// Absolute, or relative to the start; None when the text does not say.
    pub path: Option<String>,
    /// `rm` / `mv` / `ln` act on a link itself, not on where it leads.
    pub keep_last: bool,
}

/// Every operand is a target.
const ALL_OPERANDS: &[&str] = &[
    "rm", "rmdir", "mkdir", "touch", "chmod", "chown", "chgrp", "truncate", "shred", "unlink",
    "mkfifo", "tee", "patch",
];
/// Only the destination is written.
const DESTINATION: &[&str] = &["cp", "mv", "ln", "install", "rsync", "scp", "ditto"];
const ON_THE_LINK: &[&str] = &["rm", "rmdir", "unlink", "mv", "ln"];

/// How much path text one command may make this build.
const MAX_WORK: usize = 512 << 20;

/// The `name=value` of a command, as written.
fn assigned() -> &'static regex::Regex {
    js_re!(
        r#"(?:^|[\n;&|({]|\b(?:export|local|readonly|then|do|else)\s)[^\S\n]*([A-Za-z_]\w*)=("[^"\n]*"|'[^'\n]*'|\$\(mktemp(?:\s+-[du]+)?\)|[^\s;&|()]*)"#
    )
}

fn looped() -> &'static regex::Regex {
    js_re!(r"\bfor\s+([A-Za-z_]\w*)\s+in\s+([^;\n]*)")
}

/// `/^(["'])(.*)\1$/` replaced by its middle.
fn unquoted(word: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|q| word.strip_prefix(q)?.strip_suffix(q))
        .filter(|inner| !inner.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
        .unwrap_or(word)
}

/// A loop word as written, its quotes off.
fn loop_words(list: &str) -> Vec<&str> {
    js::split_spaces(js::trim(list))
        .into_iter()
        .map(unquoted)
        .collect()
}

#[derive(Default)]
struct Variables {
    vars: HashMap<String, String>,
    /// The names holding several values, in the order first set.
    choices: Vec<(String, Vec<String>)>,
}

#[derive(Default)]
struct Setting {
    vars: HashMap<String, String>,
    order: Vec<String>,
    values: HashMap<String, (Vec<String>, HashSet<String>)>,
    unknown: Vec<String>,
    unknown_set: HashSet<String>,
    work: usize,
}

impl Setting {
    fn set(&mut self, name: &str, value: Option<String>) {
        self.work = self
            .work
            .saturating_add(value.as_ref().map_or(0, String::len));
        let value = value.filter(|_| self.work <= MAX_WORK);
        let Some(value) = value else {
            if self.unknown_set.insert(name.to_string()) {
                self.unknown.push(name.to_string());
            }
            return;
        };
        if !self.values.contains_key(name) {
            self.order.push(name.to_string());
        }
        let (list, seen) = self.values.entry(name.to_string()).or_default();
        if seen.insert(value.clone()) {
            list.push(value.clone());
        }
        self.vars.insert(name.to_string(), value);
    }

    fn expanded(&self, word: &str, at: PathAt) -> Option<String> {
        expand_word(
            word,
            PathAt {
                vars: Some(&self.vars),
                ..at
            },
        )
    }
}

/// What the variables a command sets can hold, as far as the text shows: one
/// value in `vars`, several in `choices`, and neither when any one of them
/// cannot be read.
fn shell_variables(command: &str, at: PathAt) -> Variables {
    let mut s = Setting::default();
    for m in assigned().captures_iter(command) {
        let name = m.get(1).map_or("", |g| g.as_str());
        let value = m.get(2).map_or("", |g| g.as_str());
        let value = if value.starts_with("$(mktemp") {
            Some("/tmp/mktemp".to_string())
        } else if value.starts_with('\'') {
            let mut chars = value.chars();
            chars.next();
            chars.next_back();
            Some(chars.as_str().to_string())
        } else {
            let value = value.strip_prefix('"').unwrap_or(value);
            let value = value.strip_suffix('"').unwrap_or(value);
            s.expanded(value, at)
        };
        s.set(name, value);
    }
    for m in looped().captures_iter(command) {
        let name = m.get(1).map_or("", |g| g.as_str());
        let words = loop_words(m.get(2).map_or("", |g| g.as_str()));
        let literal = words
            .iter()
            .all(|w| !w.is_empty() && !w.contains(['$', '`', '\\', '\'', '"', '(', ')', '{', '}']));
        // Plain relative names are each a name below the folder; any other word
        // is looked at itself.
        if !literal {
            s.set(name, None);
        } else if words
            .iter()
            .all(|w| !w.starts_with(['/', '~', '-']) && !w.contains(".."))
        {
            s.set(name, Some("__each__".into()));
        } else {
            for w in words {
                let value = s.expanded(w, at);
                s.set(name, value);
            }
        }
    }
    // `while read -r f`: each line is taken for a name below the folder.
    let read = js_re!(r"\bwhile +(?:IFS=\S* +)?read(?: +-r)? +((?:[A-Za-z_]\w* *)+)");
    for m in read.captures_iter(command) {
        let names = js::trim(m.get(1).map_or("", |g| g.as_str()));
        for name in names.split(' ').filter(|n| !n.is_empty()) {
            s.set(name, Some("__each__".into()));
        }
    }
    let mut choices = Vec::new();
    for name in &s.order {
        let Some((list, _)) = s.values.get(name) else {
            continue;
        };
        let unknown = s.unknown_set.contains(name);
        if list.len() < 2 && !unknown {
            continue;
        }
        s.vars.remove(name);
        if !unknown {
            choices.push((name.clone(), list.clone()));
        }
    }
    for name in &s.unknown {
        s.vars.remove(name);
    }
    // What the command redefines is no longer what the shell started with.
    let redefined = s.unknown.iter().chain(choices.iter().map(|(n, _)| n));
    for name in redefined {
        if matches!(name.as_str(), "HOME" | "PWD" | "OLDPWD" | "TMPDIR") {
            s.vars.insert(name.clone(), "$?".into());
        }
    }
    Variables {
        vars: s.vars,
        choices,
    }
}

/// `$(date +%Y%m%d)`, quoted or not.
fn numeric_date() -> &'static regex::Regex {
    js_re!(
        r#"\$\(date(?: +-u)? +(?:"\+%[YmdHMSsjF](?:[-_.T:]*%[YmdHMSsjF])*"|'\+%[YmdHMSsjF](?:[-_.T:]*%[YmdHMSsjF])*'|\+%[YmdHMSsjF](?:[-_.T:]*%[YmdHMSsjF])*)\)"#
    )
}

/// `D=${D:-dist}`: the value the text names.
fn own_defaults(command: &str) -> String {
    let re = js_re!(r#"\b(\w+)=("?)\$\{(\w+):?[-=]([\w./-]+)\}"#);
    let mut out = String::with_capacity(command.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(m) = re.captures_at(command, from) {
        let group = |n| m.get(n).map_or("", |g: regex::Match| g.as_str());
        let (start, end) = m.get(0).map_or((0, 0), |g| (g.start(), g.end()));
        let quote = group(2);
        if group(1) == group(3) && command[end..].starts_with(quote) {
            out.push_str(&command[copied..start]);
            out.push_str(group(1));
            out.push('=');
            out.push_str(group(4));
            copied = end + quote.len();
            from = copied;
        } else {
            from = start + 1;
        }
        if from > command.len() || !command.is_char_boundary(from) {
            break;
        }
    }
    out.push_str(&command[copied..]);
    out
}

/// The expansions whose outcome the text itself shows, written out.
fn literal_forms(command: &str) -> String {
    // `$0` of a `-c` shell is its own name, so its folder is this one. In a
    // script written by a heredoc it is the script's, which is not.
    let named = if command.contains("<<") {
        Cow::Borrowed(command)
    } else {
        js_re!(r#"\$\(dirname +"?\$0"?\)"#).replace_all(command, ".")
    };
    // The top of the tree the shell is in: at or above the current directory.
    let text = named.replace("$(git rev-parse --show-toplevel)", "$PWD");
    // A new name in a scratch folder.
    let text = js_re!(r"\$\(mktemp(?: +-[dqu]+| +-t +[\w.-]+| +(?:/private)?/tmp/[\w./-]+)*\)")
        .replace_all(&text, |m: &regex::Captures| {
            let whole = m.get(0).map_or("", |g| g.as_str());
            let climbs = whole.trim_end_matches(')').split(' ').any(|w| {
                w.strip_prefix("/private")
                    .unwrap_or(w)
                    .strip_prefix("/tmp/")
                    .is_some_and(|rest| rest.contains(".."))
            });
            if climbs { whole } else { "/tmp/mktemp" }.to_string()
        });
    let text = js_re!(r#"\$\(dirname +"?([\w./-]+)"?\)"#)
        .replace_all(&text, |m: &regex::Captures| {
            posix::dirname(m.get(1).map_or("", |g| g.as_str()))
        });
    // A date of numbers holds no slash.
    let text = numeric_date().replace_all(&text, "0");
    // An ending taken off a name leaves it in its folder; a folder taken off
    // leaves a plain name.
    let text = js_re!(r"\$\{(\w+)%%?\.[^{}/$`]*\}").replace_all(&text, "$${${1}}");
    let text = js_re!(r"\$\{\w+##\*/\}").replace_all(&text, "__name__");
    let text = text.replace("${TMPDIR:-/tmp}", "/tmp");
    own_defaults(&text)
}

/// `a/{b,c}` as the words it becomes; itself when there are too many.
fn braces(word: &str) -> Vec<String> {
    let group = js_re!(r"\{([^{}$`\s]*,[^{}$`\s]*)\}");
    let mut out = vec![word.to_string()];
    for _ in 0..4 {
        let mut next = Vec::new();
        for w in &out {
            let found = group
                .captures(w)
                .and_then(|m| Some((m.get(0)?, m.get(1)?)))
                .filter(|(whole, _)| !w[..whole.start()].ends_with('$'));
            let Some((whole, parts)) = found else {
                next.push(w.clone());
                continue;
            };
            // Counted before it is built: one word can hold thousands of parts.
            if next.len() + parts.as_str().split(',').count() > MAX_SPELLINGS {
                return vec![word.to_string()];
            }
            for part in parts.as_str().split(',') {
                next.push(format!(
                    "{}{part}{}",
                    &w[..whole.start()],
                    &w[whole.end()..]
                ));
            }
        }
        if next.len() > MAX_SPELLINGS {
            return vec![word.to_string()];
        }
        out = next;
    }
    out
}

struct Reading {
    text: String,
    commands: Vec<ShellCommand>,
    values: Variables,
}

impl Reading {
    fn here<'a>(&'a self, home: &'a str, c: &'a ShellCommand) -> PathAt<'a> {
        PathAt {
            home,
            cwd: c.cwd.as_deref(),
            old_cwd: c.old_cwd.as_deref(),
            vars: Some(&self.values.vars),
        }
    }
}

/// The commands of `command` with its variables filled in.
fn reading(command: &str, at: PathAt) -> Result<Rc<Reading>, Unreadable> {
    // The gate asks several questions of one command in a row.
    let key = serde_json::json!([at.home, at.cwd, at.old_cwd, command]).to_string();
    work::remembered("writes", key, || parsed(command, at))
}

fn parsed(command: &str, at: PathAt) -> Result<Reading, Unreadable> {
    let text = literal_forms(command);
    let start = PathAt { vars: None, ..at };
    let values = shell_variables(&text, start);
    let shell = read_shell(
        &text,
        PathAt {
            vars: Some(&values.vars),
            ..start
        },
    )?;
    Ok(Reading {
        text,
        commands: shell.commands,
        values,
    })
}

/// At most this many spellings of one word are tried; with more, it cannot be
/// told.
const MAX_SPELLINGS: usize = 32;

/// `/\$(?:name(?!\w)|\{name\})/`
fn names_variable(raw: &str, name: &str) -> bool {
    raw.match_indices('$').any(|(i, _)| {
        let rest = &raw[i + 1..];
        let bare = rest.strip_prefix(name).is_some_and(|after| {
            !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        });
        bare || rest
            .strip_prefix('{')
            .and_then(|r| r.strip_prefix(name))
            .is_some_and(|r| r.starts_with('}'))
    })
}

type Readings<'a> = Vec<Cow<'a, HashMap<String, String>>>;

/// The variables `raw` is read under, once for each value they can hold.
fn spellings<'a>(
    raw: &str,
    values: &'a Variables,
    work: &mut usize,
) -> Result<Option<Readings<'a>>, Unreadable> {
    let mut out = vec![Cow::Borrowed(&values.vars)];
    for (name, choices) in &values.choices {
        if !work::charge(1 + out.len() * values.vars.len()) {
            return Ok(None);
        }
        if !names_variable(raw, name) {
            continue;
        }
        if out.len() * choices.len() > MAX_SPELLINGS {
            return Ok(None);
        }
        let mut next = Vec::new();
        for vars in &out {
            for value in choices {
                let mut vars = vars.as_ref().clone();
                vars.insert(name.clone(), value.clone());
                *work = work.saturating_add(vars.len() * 64);
                if *work > MAX_WORK {
                    return Err(Unreadable);
                }
                next.push(Cow::Owned(vars));
            }
        }
        out = next;
    }
    Ok(Some(out))
}

/// `/tmp/c-$1.md` and `/tmp/x.$$`: a name begun in a scratch folder, the rest of
/// it unread.
fn scratch_name(raw: &str) -> Option<String> {
    let m = js_re!(r"^((?:/private)?/tmp/(?:[^$`]*/)?[^$`/]+)\$[^/]*$").captures(raw)?;
    Some(format!("{}_", m.get(1)?.as_str()))
}

/// Every file the command writes. `at.vars` is not read: the command's own are.
pub fn shell_writes(command: &str, at: PathAt) -> Result<Vec<ShellWrite>, Unreadable> {
    let read = reading(command, at)?;
    let mut out = Vec::new();
    let mut work = 0usize;
    for c in &read.commands {
        let here = read.here(at.home, c);
        let on_link = ON_THE_LINK.contains(&c.tool.as_str());
        let redirected = c.writes.iter().map(|raw| (raw.clone(), false));
        let operands = operands_written(c).into_iter().map(|raw| (raw, on_link));
        for (written, keep_last) in redirected.chain(operands) {
            for raw in braces(&written) {
                let paths = match spellings(&raw, &read.values, &mut work)? {
                    Some(all) => all
                        .iter()
                        .map(|vars| {
                            expand_path(
                                &raw,
                                PathAt {
                                    vars: Some(vars),
                                    ..here
                                },
                            )
                        })
                        .collect(),
                    None => vec![None],
                };
                if !work::hold(paths.len()) {
                    continue;
                }
                for path in paths {
                    let path = path.or_else(|| scratch_name(&raw));
                    work = work.saturating_add(raw.len() + path.as_ref().map_or(0, String::len));
                    if work > MAX_WORK || out.len() > MAX_TARGETS {
                        return Err(Unreadable);
                    }
                    // `""` names no file: the shell refuses to open it.
                    if !raw.is_empty() {
                        out.push(ShellWrite {
                            raw: raw.clone(),
                            path,
                            keep_last,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Past this many targets the original would not answer in usable time.
const MAX_TARGETS: usize = 200_000;

/// A place a command names, for judging a target that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShellPlace {
    /// Absolute, `..` still in it.
    pub path: String,
    /// It is gone into or built upon (`cd`, a value, the start of a longer
    /// name), so what is under it is in reach.
    pub folder: bool,
}

struct Places<'a> {
    values: &'a Variables,
    out: Vec<ShellPlace>,
    work: usize,
}

impl<'a> Places<'a> {
    fn of(read: &'a Reading) -> Self {
        Places {
            values: &read.values,
            out: Vec::new(),
            work: 0,
        }
    }

    fn add_words(&mut self, c: &ShellCommand, here: PathAt) -> Result<(), Unreadable> {
        let moves = c.tool == "cd" || c.tool == "pushd";
        let args: &[String] = if c.tool == "echo" || c.tool == "printf" {
            &[]
        } else {
            &c.args
        };
        for w in args.iter().chain(&c.reads).chain(&c.writes) {
            let w = if w == "-" && moves { "$OLDPWD" } else { w };
            self.add(w, here, moves)?;
        }
        Ok(())
    }

    fn add(&mut self, raw: &str, here: PathAt, folder: bool) -> Result<(), Unreadable> {
        let all = spellings(raw, self.values, &mut self.work)?;
        let all: Vec<Option<&HashMap<String, String>>> = match &all {
            Some(all) => all.iter().map(|v| Some(v.as_ref())).collect(),
            None => vec![here.vars],
        };
        let word = js_re!(r"^(?:-{1,2}[\w-]+|[A-Za-z_]\w*)=").replace(raw, "");
        for vars in all {
            if !work::hold(1) {
                return Ok(());
            }
            let s = PathAt { vars, ..here };
            // Fill in what is known, then stop at the first thing that is not.
            let mut filled = String::new();
            let mut last = 0;
            for m in js_re!(r"\$(?:\{[A-Za-z_]\w*\}|[A-Za-z_]\w*)").find_iter(&word) {
                filled.push_str(&word[last..m.start()]);
                filled.push_str(
                    &expand_word(m.as_str(), s).unwrap_or_else(|| m.as_str().to_string()),
                );
                last = m.end();
                if filled.len() > MAX_WORK {
                    return Err(Unreadable);
                }
            }
            filled.push_str(&word[last..]);
            self.work = self.work.saturating_add(filled.len());
            let stop = filled.find(['$', '`']);
            let mut known = match stop {
                None => filled.as_str(),
                Some(stop) => &filled[..filled[..stop].rfind('/').map_or(0, |i| i + 1)],
            };
            // `/$x`, or a pattern that begins with a slash: that names no folder.
            if stop.is_some() && known == "/" {
                known = "";
            }
            let path = if known.is_empty() {
                None
            } else {
                expand_path(known, s)
            };
            if let Some(path) = path {
                self.work = self.work.saturating_add(path.len());
                let up = word.as_ref() == ".." || word.starts_with("../");
                self.out.push(ShellPlace {
                    path,
                    folder: folder || stop.is_some() || up,
                });
            }
            if self.work > MAX_WORK || self.out.len() > MAX_TARGETS {
                return Err(Unreadable);
            }
        }
        Ok(())
    }
}

/// Asks `each` about every simple command, with the places its words name.
/// `echo` and `printf` only print theirs.
pub(crate) fn each_command(
    command: &str,
    at: PathAt,
    mut each: impl FnMut(&ShellCommand, &[ShellPlace]),
) -> Result<(), Unreadable> {
    let read = reading(command, at)?;
    let mut places = Places::of(&read);
    for c in &read.commands {
        let from = places.out.len();
        places.add_words(c, read.here(at.home, c))?;
        each(c, &places.out[from..]);
    }
    Ok(())
}

/// Every place the command itself names: its words, the values it gives
/// variables and loops, and the readable start of a word that goes on into
/// something unreadable.
pub fn shell_places(command: &str, at: PathAt) -> Result<Vec<ShellPlace>, Unreadable> {
    let read = reading(command, at)?;
    let mut places = Places::of(&read);
    for c in &read.commands {
        places.add_words(c, read.here(at.home, c))?;
    }
    if let Some(first) = read.commands.first() {
        let from = PathAt {
            cwd: at.cwd,
            old_cwd: at.old_cwd,
            ..read.here(at.home, first)
        };
        for m in assigned().captures_iter(&read.text) {
            places.add(unquoted(m.get(2).map_or("", |g| g.as_str())), from, true)?;
        }
        for m in looped().captures_iter(&read.text) {
            for w in loop_words(m.get(2).map_or("", |g| g.as_str())) {
                places.add(w, from, true)?;
            }
        }
    }
    Ok(places.out)
}

/// A build or install in the command and the directory it runs in.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShellBuild {
    pub run: String,
    pub cwd: Option<String>,
}

/// Where each build or install in the command runs.
pub fn shell_builds(command: &str, at: PathAt) -> Result<Vec<ShellBuild>, Unreadable> {
    let read = reading(command, at)?;
    let mut out = Vec::new();
    for c in &read.commands {
        let tool = c.tool.as_str();
        // `make -C dir`, `npm --prefix dir`: the build runs there.
        let elsewhere = match tool {
            "make" => Some("--directory"),
            "npm" => Some("--prefix"),
            "pnpm" => Some("--dir"),
            _ => None,
        };
        if let Some(dir) =
            elsewhere.and_then(|long| values_of(&c.args, 'C', Some(long)).into_iter().next())
        {
            out.push(ShellBuild {
                run: format!("{tool} in {dir}"),
                cwd: resolve_path(&dir, at.home, c.cwd.as_deref()),
            });
            continue;
        }
        let verbs: Option<&regex::Regex> = match tool {
            "make" | "mvn" | "mvnw" | "gradle" | "gradlew" => None,
            "cargo" => Some(js_re!(
                r"^(?:build|test|run|bench|clean|add|remove|fix|fmt|update|install)$"
            )),
            "go" => Some(js_re!(r"^(?:build|test|generate|mod|get|install)$")),
            "npm" | "pnpm" | "yarn" | "bun" => Some(js_re!(
                r"^(?:install|i|ci|add|remove|uninstall|run|test|build|exec|update|upgrade|dlx|rebuild)$"
            )),
            _ => continue,
        };
        let run = match verbs {
            None => tool.to_string(),
            Some(verbs) => match c.args.iter().find(|a| !a.starts_with('-')) {
                Some(verb) if verbs.is_match(verb) => format!("{tool} {verb}"),
                _ => continue,
            },
        };
        out.push(ShellBuild {
            run,
            cwd: c.cwd.clone(),
        });
        if out.len() > 10_000 {
            return Err(Unreadable);
        }
    }
    Ok(out)
}

/// A word that names a place through the home folder, with what reads it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HomeReference {
    pub raw: String,
    pub path: Option<String>,
    #[serde(skip)]
    pub command: ShellCommand,
}

/// The words that name a place through `~`, `$HOME` or `$OLDPWD`.
pub fn shell_home_references(command: &str, at: PathAt) -> Result<Vec<HomeReference>, Unreadable> {
    let read = reading(command, at)?;
    let mut out = Vec::new();
    let mut work = 0usize;
    for c in &read.commands {
        if c.tool == "echo" || c.tool == "printf" {
            continue;
        }
        let here = read.here(at.home, c);
        for raw in c.args.iter().chain(&c.reads) {
            if !js_re!(r"^(?:~|\$\{?(?:HOME|OLDPWD)\b)").is_match(raw) {
                continue;
            }
            let path = expand_path(raw, here);
            work = work.saturating_add(raw.len() + path.as_ref().map_or(0, String::len));
            if work > MAX_WORK {
                return Err(Unreadable);
            }
            work = work.saturating_add(c.stage.len());
            out.push(HomeReference {
                raw: raw.clone(),
                path,
                command: c.clone(),
            });
        }
    }
    Ok(out)
}

/// `git config --global name value` and its kin write a file outside any
/// repository.
fn config_written(args: &[String]) -> Vec<String> {
    let Some(at) = args.iter().position(|a| a == "config") else {
        return vec![];
    };
    let rest = &args[at + 1..];
    let has = |w: &str| rest.iter().any(|a| a == w);
    let file = if has("--global") {
        "~/.gitconfig"
    } else if has("--system") {
        "/etc/gitconfig"
    } else {
        return vec![];
    };
    let edits =
        js_re!(r"^(?:-e|--edit|--unset(?:-all)?|--add|--replace-all|--(?:remove|rename)-section)$");
    let changes = rest.iter().any(|a| edits.is_match(a))
        || rest.iter().filter(|a| !a.starts_with('-')).count() >= 2;
    let reads = js_re!(r"^(?:--get(?:-all|-regexp)?|--list|-l)$");
    if changes && !rest.iter().any(|a| reads.is_match(a)) {
        vec![file.to_string()]
    } else {
        vec![]
    }
}

/// `/^-[a-zA-Z]*?o(.*)$/`: what follows the first `letter` of a bundle.
fn bundled(word: &str, letter: char) -> Option<&str> {
    let letters = word.strip_prefix('-')?;
    let at = letters.find(|c: char| c == letter || !c.is_ascii_alphabetic())?;
    let value = letters[at..].strip_prefix(letter)?;
    (!value.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(value)
}

/// The values of an option, as `-o X`, `-oX`, `-zo X`, `--long X` or `--long=X`.
fn values_of(args: &[String], short: char, long: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, a) in args.iter().enumerate() {
        if let Some(value) = long.and_then(|l| a.strip_prefix(l)?.strip_prefix('=')) {
            out.push(value.to_string());
            continue;
        }
        let glued = if Some(a.as_str()) == long {
            Some("")
        } else {
            bundled(a, short)
        };
        match glued {
            None => {}
            Some("") => out.extend(args.get(k + 1).cloned()),
            Some(value) => out.push(value.to_string()),
        }
    }
    out
}

/// Where a program is told to put what it writes.
fn output_named(tool: &str, args: &[String]) -> Vec<String> {
    // Old `tar` takes its letters without a dash.
    let letters = args
        .first()
        .map(String::as_str)
        .filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_alphabetic()))
        .unwrap_or("");
    let tar_has = |letter: char| {
        letters.contains(letter)
            || args.iter().any(|a| {
                a.strip_prefix('-').is_some_and(|rest| {
                    rest.chars()
                        .take_while(char::is_ascii_alphabetic)
                        .any(|c| c == letter)
                })
            })
    };
    match tool {
        "tar" | "bsdtar" | "gtar" => {
            if tar_has('x') {
                return values_of(args, 'C', Some("--directory"));
            }
            if !tar_has('c') {
                return vec![];
            }
            let mut out = values_of(args, 'f', Some("--file"));
            if letters.contains('f') {
                out.extend(args.get(1).cloned());
            }
            out
        }
        "unzip" => values_of(args, 'd', None),
        "curl" => values_of(args, 'o', Some("--output")),
        "wget" => {
            let mut out = values_of(args, 'O', Some("--output-document"));
            out.extend(values_of(args, 'P', Some("--directory-prefix")));
            out
        }
        // `git clone <from> <to>`.
        "git" => {
            let operands: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
            match operands.first() {
                Some(verb) if *verb == "clone" => {
                    operands.get(2).map(|w| (*w).clone()).into_iter().collect()
                }
                _ => vec![],
            }
        }
        "find" => {
            if !args.iter().any(|a| a == "-delete") {
                return vec![];
            }
            let end = args.iter().position(|a| a.starts_with(['-', '(', '!']));
            args[..end.unwrap_or(args.len())].to_vec()
        }
        _ => vec![],
    }
}

fn operands_written(c: &ShellCommand) -> Vec<String> {
    let (tool, args) = (c.tool.as_str(), &c.args);
    let operands: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    let named = output_named(tool, args);
    if !named.is_empty() {
        return named;
    }
    if ALL_OPERANDS.contains(&tool) {
        // The first word of `chmod` / `chown` is a mode or an owner.
        if matches!(tool, "chmod" | "chown" | "chgrp") {
            return operands.into_iter().skip(1).collect();
        }
        if tool == "patch" && operands.is_empty() {
            return vec![".".into()];
        }
        return operands;
    }
    if DESTINATION.contains(&tool) {
        for (k, a) in args.iter().enumerate() {
            if a == "-t" || a == "--target-directory" {
                return args.get(k + 1).cloned().into_iter().collect();
            }
            if let Some(dir) = a.strip_prefix("--target-directory=") {
                return vec![dir.to_string()];
            }
        }
        if operands.len() < 2 {
            return vec![];
        }
        // What is moved leaves where it was.
        if tool == "mv" {
            return operands;
        }
        let Some(last) = operands.last() else {
            return vec![];
        };
        // `host:path` is another machine's.
        let remote = matches!(tool, "rsync" | "scp") && js_re!(r"^[\w.@-]+:").is_match(last);
        return if remote { vec![] } else { vec![last.clone()] };
    }
    if tool == "dd" {
        return args
            .iter()
            .filter_map(|a| a.strip_prefix("of="))
            .map(str::to_string)
            .collect();
    }
    // `-oFILE`, `-uo FILE` and any short form of `--output`.
    if tool == "sort" {
        let long = js_re!(r"^--o[a-z]*=");
        let short_long = js_re!(r"^--o[a-z]*$");
        let mut out = Vec::new();
        for (k, a) in args.iter().enumerate() {
            if long.is_match(a) {
                out.extend(a.split_once('=').map(|(_, v)| v.to_string()));
                continue;
            }
            match bundled(a, 'o') {
                Some("") => out.extend(args.get(k + 1).cloned()),
                Some(value) => out.push(value.to_string()),
                None if short_long.is_match(a) => out.extend(args.get(k + 1).cloned()),
                None => {}
            }
        }
        return out;
    }
    // `uniq in out`.
    if tool == "uniq" {
        return operands.into_iter().skip(1).take(1).collect();
    }
    if tool == "git" {
        return config_written(args);
    }
    let in_place = js_re!(r"^-[a-zA-Z0-9]*i|^--in-place");
    if (tool == "sed" || tool == "perl") && args.iter().any(|a| in_place.is_match(a)) {
        // The first operand is the script, unless an option already gave it.
        let given = js_re!(r"^-[a-zA-Z0-9]*[ef]$|^--(?:expression|file)");
        if !args.iter().any(|a| given.is_match(a)) {
            return operands.into_iter().skip(1).collect();
        }
        // The word after `-e` or `-f` is that script. (`-ie` is a backup suffix.)
        let takes = js_re!(r"^-[a-hj-zA-Z0-9]*[ef]$|^--(?:expression|file)$");
        return args
            .iter()
            .enumerate()
            .filter(|(k, a)| !a.starts_with('-') && !(*k > 0 && takes.is_match(&args[k - 1])))
            .map(|(_, a)| a.clone())
            .collect();
    }
    vec![]
}
