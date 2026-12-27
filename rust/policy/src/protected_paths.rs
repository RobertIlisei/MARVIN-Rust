//! Commands that move, overwrite or delete a folder nobody meant to lose: the
//! user's home, a system folder, a device, another tab's tree.
//!
//! Text that only MENTIONS such a command is not one. Only the folder ITSELF is
//! protected, never what is in it. Beyond a static read, like the rest of the
//! gate: a value only a shell could tell, a target that comes from stdin, a
//! script file. A variable the same command line sets to a value the text shows
//! is followed, and so is `$OLDPWD`.

use crate::work;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, expand_word, physical_path};
use crate::posix;
use crate::shell_commands::{Follow, ShellCommand, read_following, resolve_path, shell_commands};
use crate::vcs_command::basename;

/// Roots of the system, and the folders that hold the homes.
const SYSTEM_ROOTS: &[&str] = &[
    "/",
    "/users",
    "/home",
    "/root",
    "/etc",
    "/usr",
    "/system",
    "/library",
    "/bin",
    "/sbin",
    "/opt",
    "/var",
    "/dev",
    "/applications",
    "/volumes",
    "/private",
    "/private/var",
    "/private/etc",
];

/// What one command would move, overwrite or delete, as written.
struct Targets<'a> {
    /// The tool, or `>`, with the word.
    words: Vec<(Cow<'a, str>, String)>,
    cwd: Option<Cow<'a, str>>,
    stage: Cow<'a, str>,
}

fn targets_of(c: &ShellCommand) -> Targets<'_> {
    let writes = c.writes.iter().map(|raw| (Cow::Borrowed(">"), raw.clone()));
    let lost = lost_by(&c.tool, &c.args);
    let lost = lost
        .into_iter()
        .map(|raw| (Cow::from(c.tool.as_str()), raw));
    Targets {
        words: writes.chain(lost).collect(),
        cwd: c.cwd.as_deref().map(Cow::Borrowed),
        stage: Cow::Borrowed(&c.stage),
    }
}

/// The first path the commands would lose that `wanted` accepts, with its stage.
fn first_loss<'a>(
    commands: impl Iterator<Item = Targets<'a>>,
    home: &str,
    wanted: impl Fn(&str, &str) -> bool,
) -> Result<Option<(String, String)>, Unreadable> {
    let mut work = 0usize;
    for c in commands {
        for (tool, raw) in &c.words {
            work = work.saturating_add(raw.len() + c.cwd.as_deref().map_or(1, str::len));
            if work > 512 << 20 {
                return Err(Unreadable);
            }
            if let Some(path) = resolve_path(raw, home, c.cwd.as_deref())
                && wanted(tool, &path)
            {
                return Ok(Some((path, fragment(&c.stage))));
            }
        }
    }
    Ok(None)
}

/// Why this command must not run, or None.
pub fn protected_path_denial(command: &str, home: &str) -> Result<Option<String>, Unreadable> {
    work::classifying(|| Ok(first_protected(command, home)?.or_else(too_much)))
}

fn too_much() -> Option<String> {
    work::out_of_work().then(|| work::TOO_MUCH_TO_READ.to_string())
}

fn first_protected(command: &str, home: &str) -> Result<Option<String>, Unreadable> {
    let lower_home = home.to_lowercase();
    // As written first. The reading with variables filled in only adds refusals.
    let commands = shell_commands(command, PathAt::new(home, None))?;
    let as_written = || commands.iter().map(targets_of);
    let mut hit = protected_loss(as_written, home, &lower_home)?;
    if hit.is_none() && command.contains('$') {
        let followed = followed_targets(command, home)?;
        let filled_in = || followed.iter().map(Targets::borrowed);
        hit = protected_loss(filled_in, home, &lower_home)?;
    }
    Ok(hit.map(|(path, stage)| {
        let what = if js_re!(r"^/dev/.").is_match(&path) { "a device" } else { "the user's home folder or a system folder" };
        format!(
            "Refused: `{stage}` would move, overwrite or delete {path}, which is {what} (home is {home}). \
             Name the exact file or folder inside it that you mean. To drop output, redirect it (`> /dev/null`); to throw a file away, `rm` that file."
        )
    }))
}

/// By name, or by where a link in it leads (`rm -rf ./link-to-home/`).
fn protected_loss<'a, I: Iterator<Item = Targets<'a>>>(
    commands: impl Fn() -> I,
    home: &str,
    lower_home: &str,
) -> Result<Option<(String, String)>, Unreadable> {
    let by_name = first_loss(commands(), home, |tool, path| {
        is_protected(path, lower_home, tool)
    })?;
    if by_name.is_some() {
        return Ok(by_name);
    }
    first_loss(commands(), home, |tool, path| {
        !js_re!(r"^/(?:dev|tmp|var)(?:/|$)").is_match(path) && {
            let real = physical_path(path, tool == "rm" || tool == "mv");
            is_protected(real.as_deref().unwrap_or(path), lower_home, tool)
        }
    })
}

/// A value longer than this, or made of more variables than that, is not
/// followed: each could double the last.
const MAX_VALUE: usize = 4_096;
const MAX_PARTS: usize = 8;
/// What the followed reading may keep.
const MAX_FOLLOWED: usize = 64 << 20;

/// The targets again, their variables filled in from the assignments before
/// them on the line.
struct Followed<'h> {
    home: &'h str,
    vars: HashMap<String, String>,
    out: Vec<Targets<'static>>,
    held: usize,
}

impl Targets<'_> {
    fn borrowed(&self) -> Targets<'_> {
        Targets {
            words: self
                .words
                .iter()
                .map(|(tool, raw)| (Cow::Borrowed(tool.as_ref()), raw.clone()))
                .collect(),
            cwd: self.cwd.as_deref().map(Cow::Borrowed),
            stage: Cow::Borrowed(&self.stage),
        }
    }
}

fn followed_targets(command: &str, home: &str) -> Result<Vec<Targets<'static>>, Unreadable> {
    let mut followed = Followed {
        home,
        vars: HashMap::new(),
        out: Vec::new(),
        held: 0,
    };
    read_following(command, PathAt::new(home, None), &mut followed)?;
    Ok(followed.out)
}

impl Follow for Followed<'_> {
    fn on_command(&mut self, c: &ShellCommand) -> Result<(), Unreadable> {
        if !work::charge(js::len16(&c.stage)) {
            return Ok(());
        }
        let old_cwd = c.old_cwd.as_deref();
        // Which words are targets is read off the words as written.
        let words: Vec<(Cow<'static, str>, String)> = targets_of(c)
            .words
            .into_iter()
            .map(|(tool, raw)| {
                let raw = filled(&raw, &self.vars, old_cwd);
                (Cow::Owned(tool.into_owned()), raw)
            })
            .collect();
        if !words.is_empty() {
            let bytes: usize = words.iter().map(|(_, raw)| raw.len()).sum();
            self.held = self
                .held
                .saturating_add(bytes + c.cwd.as_deref().map_or(0, str::len));
            if self.held > MAX_FOLLOWED {
                return Err(Unreadable);
            }
            self.out.push(Targets {
                words,
                cwd: c.cwd.clone().map(Cow::Owned),
                stage: Cow::Owned(fragment(&c.stage)),
            });
        }
        learn(c, self.home, &mut self.vars);
        Ok(())
    }

    fn vars(&self) -> Option<&HashMap<String, String>> {
        Some(&self.vars)
    }
}

/// What `c` leaves in the variables: a value the text shows, or nothing for a
/// name it changes any other way.
fn learn(c: &ShellCommand, home: &str, vars: &mut HashMap<String, String>) {
    let tool = c.tool.as_str();
    if tool == "source" || tool == "." {
        vars.clear();
    }
    if matches!(tool, "read" | "unset" | "getopts" | "mapfile" | "readarray") {
        for name in &c.args {
            vars.remove(name);
        }
    }
    if tool == "printf" && c.args.first().is_some_and(|a| a == "-v") {
        vars.remove(c.args.get(1).map_or("", String::as_str));
    }
    let looped = js_re!(r"(?:^|\s)for\s+([A-Za-z_]\w*)");
    if let Some(name) = looped.captures(&c.stage).and_then(|m| m.get(1)) {
        vars.remove(name.as_str());
    }
    // `d+=…` adds to what is there, and reads as a command word.
    for m in js_re!(r"(?:^|[\s;({])([A-Za-z_]\w*)\+=").captures_iter(&c.stage) {
        if let Some(name) = m.get(1) {
            vars.remove(name.as_str());
        }
    }
    // `d=x rm "$d"` hands `d` to `rm` alone: only a stage of assignments sets it.
    if !matches!(
        tool,
        "" | "export" | "local" | "readonly" | "declare" | "typeset"
    ) {
        return;
    }
    let mut rest = &c.stage[before_assignments(&c.stage)..];
    while let Some((name, written, after)) = assignment(rest) {
        let at = PathAt {
            home,
            cwd: c.cwd.as_deref(),
            old_cwd: c.old_cwd.as_deref(),
            vars: Some(vars),
        };
        match assigned(written, at).filter(|v| js::len16(v) <= MAX_VALUE) {
            Some(value) => vars.insert(name.to_string(), value),
            None => vars.remove(name),
        };
        rest = after;
    }
}

/// How much of `stage` stands before its assignments: blanks, group openers,
/// the words that declare them and their flags.
fn before_assignments(stage: &str) -> usize {
    let blank = js_re!(r"^(?:\s|[({])");
    let keyword = js_re!(r"^(?:then|do|else|export|local|readonly|declare|typeset)");
    let flag = js_re!(r"^-\w+");
    let goes_on = js_re!(r"^[\w=+]");
    let space = js_re!(r"^\s");
    let mut at = 0;
    loop {
        let rest = &stage[at..];
        let end = blank
            .find(rest)
            .or_else(|| {
                keyword
                    .find(rest)
                    .filter(|m| !goes_on.is_match(&rest[m.end()..]))
            })
            .or_else(|| flag.find(rest).filter(|m| space.is_match(&rest[m.end()..])));
        match end {
            Some(m) => at += m.end(),
            None => return at,
        }
    }
}

/// The `name=value` at the start of `text`, and what follows it.
fn assignment(text: &str) -> Option<(&str, &str, &str)> {
    let head = js_re!(r"^\s*([A-Za-z_]\w*)=").captures(text)?;
    let name = head.get(1)?.as_str();
    let value = &text[head.get(0)?.end()..];
    let ends = |n: usize| js_re!(r"^(?:[\s;&|)}<>]|$)").is_match(&value[n..]);
    let quoted = js_re!(r#"^(?:"[^"]*"|'[^']*')"#)
        .find(value)
        .map(|m| m.end())
        .filter(|n| ends(*n));
    let end = match quoted {
        Some(n) => n,
        None => {
            let bare = js_re!(r#"^[^\s;&|()<>"'`]*"#).find(value)?.end();
            // A `}` inside the word ends it when nothing after the word does.
            if ends(bare) {
                bare
            } else {
                value[..bare].rfind('}')?
            }
        }
    };
    Some((name, &value[..end], &value[end..]))
}

/// What an assigned word holds; None when the text does not show it. A quoted
/// `~` is not the home.
fn assigned(written: &str, at: PathAt) -> Option<String> {
    let quote = written.chars().next().filter(|c| matches!(c, '"' | '\''));
    let text = match quote {
        Some(_) => written.get(1..written.len() - 1)?,
        None => written,
    };
    if quote.is_some() && text.starts_with('~') {
        return None;
    }
    if quote == Some('\'') {
        return (!text.contains('$')).then(|| text.to_string());
    }
    if text.split('$').count() > MAX_PARTS + 1 {
        return None;
    }
    expand_word(text, at)
}

/// `raw` with the known variables put in; as written when that is too long, or
/// nothing at all.
fn filled(raw: &str, vars: &HashMap<String, String>, old_cwd: Option<&str>) -> String {
    let variable = js_re!(r"\$(?:\{([A-Za-z_]\w*)\}|([A-Za-z_]\w*))");
    let mut size = js::len16(raw);
    let mut out = String::new();
    let mut last = 0;
    for m in variable.captures_iter(raw) {
        let (Some(whole), Some(name)) = (m.get(0), m.get(1).or_else(|| m.get(2))) else {
            continue;
        };
        let value = vars
            .get(name.as_str())
            .map(String::as_str)
            .or(old_cwd.filter(|_| name.as_str() == "OLDPWD"));
        let Some(value) = value else { continue };
        size += js::len16(value);
        if size > MAX_VALUE {
            return raw.to_string();
        }
        out.push_str(&raw[last..whole.start()]);
        out.push_str(value);
        last = whole.end();
    }
    out.push_str(&raw[last..]);
    // What is put in is work as well: a short line can name a long value many times.
    if out.is_empty() || (out != raw && !work::charge(js::len16(&out))) {
        return raw.to_string();
    }
    out
}

/// ADR-0107 — `mv` / `rm` of what belongs to every tab, from a tab with its own
/// worktree: another tab's tree, or the project's root, `.git` or `.marvin`.
/// `exists` says whether a sibling tree is there.
pub fn sibling_tree_denial(
    command: &str,
    worktree: &str,
    work_dir: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, Unreadable> {
    work::classifying(|| {
        let found = first_sibling(command, worktree, work_dir, home, exists)?;
        Ok(found.or_else(too_much))
    })
}

fn first_sibling(
    command: &str,
    worktree: &str,
    work_dir: &str,
    home: &str,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, Unreadable> {
    let root = posix::normalize(work_dir);
    let own = posix::normalize(worktree);
    let trees = format!("{root}/.marvin/worktrees");
    let shared = [
        root.clone(),
        format!("{root}/.git"),
        format!("{root}/.marvin"),
        trees.clone(),
    ];
    let trees_prefix = format!("{trees}/");
    let own_prefix = format!("{own}/");
    // The shell keeps its directory between calls, so a relative path is a guess
    // from the tree's root. It counts only when it lands in a tree that exists.
    let asked: RefCell<HashMap<String, bool>> = RefCell::default();
    let there = |path: String| {
        let known = asked.borrow().get(&path).copied();
        known.unwrap_or_else(|| {
            let answer = work::lookup(format!("e{path}"), || exists(&path), false);
            asked.borrow_mut().insert(path, answer);
            answer
        })
    };
    let another = |path: &str| {
        let Some(rest) = path.strip_prefix(&trees_prefix) else {
            return false;
        };
        if path == own || path.starts_with(&own_prefix) {
            return false;
        }
        there(format!("{trees}/{}", rest.split('/').next().unwrap_or("")))
    };
    let commands = shell_commands(command, PathAt::new(home, Some(&own)))?;
    let hit = first_loss(commands.iter().map(targets_of), home, |tool, path| {
        ((tool == "mv" || tool == "rm") && (shared.iter().any(|s| s == path) || another(path)))
            || (tool == ">" && another(path))
    })?;
    Ok(hit.map(|(path, stage)| {
        format!(
            "Refused (ADR-0107): `{stage}` would move or delete {path}, which belongs to another tab or to the whole project. \
             Work inside this tab's own tree ({own}). A tab's worktree is removed by closing the tab, or by `git worktree remove` once its work is merged."
        )
    }))
}

fn is_protected(path: &str, lower_home: &str, tool: &str) -> bool {
    let p = path.to_lowercase();
    if p.starts_with("/dev/shm/") {
        return false; // memory files, on Linux
    }
    if p.starts_with("/dev/") {
        // Redirection targets under /dev that are streams or sockets, not devices.
        let streams = js_re!(r"^/dev/(?:null|stdout|stderr|tty|fd/\d+|(?:tcp|udp)/.*)$");
        return !(matches!(tool, ">" | "dd" | "truncate") && streams.is_match(&p));
    }
    SYSTEM_ROOTS.contains(&p.as_str())
        || p == lower_home
        || js_re!(r"^/(?:users|home)/[^/]+$").is_match(&p)
}

fn fragment(stage: &str) -> String {
    js::head16(&js_re!(r"\s+").replace_all(stage, " "), 80)
}

/// The operands `tool` would move, overwrite or delete.
fn lost_by(tool: &str, args: &[String]) -> Vec<String> {
    let flag = |re: &regex::Regex| args.iter().any(|a| re.is_match(a));
    // `--target-directory=~` names a path as well.
    let operands = || {
        let long = js_re!(r"^--[\w-]+=");
        args.iter()
            .map(|a| {
                if long.is_match(a) {
                    a.split_once('=').map_or("", |(_, v)| v)
                } else {
                    a.as_str()
                }
            })
            .filter(|a| !a.starts_with('-'))
            .map(str::to_string)
            .collect()
    };
    match tool {
        "mv" | "rm" | "truncate" => operands(),
        "chmod" | "chown" if flag(js_re!(r"^-[a-zA-Z]*R|^--recursive$")) => operands(),
        "rsync" if flag(js_re!(r"^--(?:remove-source-files|del(?:ete[\w-]*)?)$")) => operands(),
        "dd" => args
            .iter()
            .filter_map(|a| a.strip_prefix("of="))
            .map(str::to_string)
            .collect(),
        "find" => {
            let flags = js_re!(r"^-[HLPEXdsx]+$");
            let exec = js_re!(r"^-(?:exec|execdir|ok|okdir)$");
            let deletes = args.iter().any(|a| a == "-delete")
                || args.iter().enumerate().any(|(k, a)| {
                    exec.is_match(a)
                        && matches!(
                            basename(args.get(k + 1).map_or("", String::as_str)),
                            "rm" | "mv"
                        )
                });
            if !deletes {
                return vec![];
            }
            args.iter()
                .filter(|a| !flags.is_match(a))
                .take_while(|a| !a.starts_with(['-', '(', '!', '\\']))
                .cloned()
                .collect()
        }
        _ => vec![],
    }
}
