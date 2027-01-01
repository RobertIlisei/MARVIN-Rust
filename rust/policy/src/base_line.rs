//! ADR-0104: what is on the line a tab was cut from counts as reviewed, so a
//! shell command in the tab that moves or deletes that line is the user's to
//! allow.

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::git::{GitHead, head_commit};

use crate::env::PolicyEnv;
use crate::js::Unreadable;
use crate::paths::{PathAt, expand_path, may_be_within, physical_path};
use crate::posix;
use crate::shell_commands::{ShellCommand, read_shell};
use crate::vcs_command::{basename, git_args};
use crate::work;

/// What a command does to the line.
#[derive(Clone, Copy)]
enum Act {
    Move,
    Delete,
    Rename,
    /// Another name stands for it, or it for another.
    Tie,
    /// Which branch it means is not in the command.
    Unread,
}

/// Why the user is asked about `command`, run in the tab's tree `worktree` of
/// the project `work_dir`; None when it leaves `line` alone.
pub fn base_line_question(
    env: &PolicyEnv,
    command: &str,
    worktree: &str,
    work_dir: &str,
    line: &str,
) -> Option<String> {
    if line.is_empty() || !command.contains("git") {
        return None;
    }
    let found = work::classifying(|| {
        let found = first_act(env, command, worktree, work_dir, line);
        match found {
            Ok(None) if work::out_of_work() => Err(Unreadable),
            found => found,
        }
    });
    let does = match found {
        Ok(None) => return None,
        Ok(Some((verb, act))) => {
            let does = match act {
                Act::Move => format!("put `{line}` on another commit"),
                Act::Delete => format!("delete `{line}`"),
                Act::Rename => format!("give `{line}` another name"),
                Act::Tie => format!("tie `{line}` to another name, so that one moves the other"),
                Act::Unread => format!(
                    "move or delete a branch that cannot be told from the command and can be `{line}`"
                ),
            };
            format!("`git {verb}` would {does}")
        }
        Err(_) => format!("This command is too much to read, and it can move `{line}`"),
    };
    Some(format!(
        "{does}. `{line}` is the line this tab was cut from: other tabs start from it, and what is on it counts as \
         reviewed. Allow it only if you want `{line}` changed this way, or deny and keep the work on this tab's branch."
    ))
}

fn first_act(
    env: &PolicyEnv,
    command: &str,
    worktree: &str,
    work_dir: &str,
    line: &str,
) -> Result<Option<(String, Act)>, Unreadable> {
    let own = posix::resolve(&env.cwd, &[worktree]);
    let root = posix::resolve(&env.cwd, &[work_dir]);
    let at = PathAt {
        old_cwd: Some(&root),
        ..PathAt::new(&env.home, Some(&own))
    };
    let mut places = Places {
        home: &env.home,
        root: &root,
        project: repository(&root),
        // It names the repository for every git after it.
        told_apart: !["GIT_DIR", "GIT_COMMON_DIR"]
            .iter()
            .any(|name| command.contains(name)),
        made: Vec::new(),
    };
    let line = Line(format!("refs/heads/{line}"));
    for c in &read_shell(command, at)?.commands {
        let Some(words) = git_words(c) else { continue };
        let args = git_args(&words);
        let Some((verb, rest)) = args.split_first() else {
            continue;
        };
        let dir = places.of(c, words.get(..words.len() - args.len()).unwrap_or_default());
        if matches!(verb.as_str(), "init" | "clone") {
            places.makes(verb, rest, dir.as_deref());
            continue;
        }
        let on_line = |dir: &str| {
            head_commit(Path::new(dir))
                .and_then(|head| head.branch)
                .is_some_and(|b| line.is(&format!("refs/heads/{b}")))
        };
        let act = match verb.as_str() {
            "update-ref" => update_ref(rest, &line, c.fed, || dir.as_deref().is_some_and(on_line)),
            "symbolic-ref" => symbolic_ref(rest, &line),
            "branch" => branch(rest, &line, c.fed),
            "fetch" | "pull" => fetch(rest, &line),
            "checkout" => forced(rest, 'B', &line),
            "switch" => forced(rest, 'C', &line),
            "worktree" if rest.first().is_some_and(|a| a == "add") => forced(rest, 'B', &line),
            _ => None,
        };
        if let Some(act) = act
            && !places.elsewhere(dir.as_deref())
        {
            return Ok(Some((verb.clone(), act)));
        }
    }
    Ok(None)
}

/// What git is given, also as `git-branch`.
fn git_words(c: &ShellCommand) -> Option<Vec<String>> {
    if c.tool == "git" {
        return Some(c.args.clone());
    }
    let verb = c.tool.strip_prefix("git-")?;
    Some([&[verb.to_string()], c.args.as_slice()].concat())
}

// ── Which repository ────────────────────────────────────────────────────────

fn repository(dir: &str) -> Option<PathBuf> {
    let GitHead { common_dir, .. } = head_commit(Path::new(&physical_path(dir, false)?))?;
    fs::canonicalize(common_dir).ok()
}

struct Places<'a> {
    home: &'a str,
    root: &'a str,
    project: Option<PathBuf>,
    /// The folder of a command says which repository it is about.
    told_apart: bool,
    /// Where the command makes repositories of its own; None for a folder that
    /// only the running shell could tell.
    made: Vec<Option<String>>,
}

impl Places<'_> {
    fn path(&self, raw: &str, from: Option<&str>) -> Option<String> {
        expand_path(raw, PathAt::new(self.home, from))
    }

    /// The folder git works in, None when it cannot be told.
    fn of(&self, c: &ShellCommand, globals: &[String]) -> Option<String> {
        let mut dir = c.cwd.clone();
        let mut globals = globals.iter();
        while let Some(option) = globals.next() {
            let named = match option.as_str() {
                "-C" | "--git-dir" => globals.next().map(String::as_str),
                other => other.strip_prefix("--git-dir="),
            };
            if let Some(named) = named {
                dir = self.path(named, dir.as_deref());
            }
        }
        dir
    }

    /// `git init` and `git clone`: every word that can be the new folder.
    fn makes(&mut self, verb: &str, args: &[String], dir: Option<&str>) {
        let valued = ["-b", "--initial-branch", "--template", "--object-format"];
        let mut named = Vec::new();
        let mut words = args.iter();
        while let Some(word) = words.next() {
            if verb == "init" && valued.contains(&word.as_str()) {
                words.next();
            } else if !word.starts_with('-') {
                named.push(word.as_str());
            }
        }
        if verb == "init" && named.is_empty() {
            self.made.push(dir.map(str::to_string));
        }
        for word in named {
            self.made.push(self.path(word, dir));
            if verb == "clone" {
                let name = basename(word.trim_end_matches('/'));
                let name = name.strip_suffix(".git").unwrap_or(name);
                self.made.push(self.path(name, dir));
            }
        }
    }

    /// Another repository than the tab's: one beside the project, or one that
    /// the command made before.
    fn elsewhere(&self, dir: Option<&str>) -> bool {
        if !self.told_apart {
            return false;
        }
        let Some(dir) = dir else {
            return !self.made.is_empty();
        };
        // `git init` in a checkout makes nothing new.
        let new = |made: &&str| !Path::new(made).join(".git").exists();
        let made = self.made.iter().flatten().map(String::as_str);
        if made.filter(new).any(|made| may_be_within(dir, made, false)) {
            return true;
        }
        match &self.project {
            Some(project) => repository(dir).as_ref() != Some(project),
            None => !may_be_within(dir, self.root, false),
        }
    }
}

// ── Which branch ────────────────────────────────────────────────────────────

/// The full name of the line.
struct Line(String);

impl Line {
    /// Letter case is the disk's, and on a Mac it makes no difference.
    fn is(&self, name: &str) -> bool {
        self.0.eq_ignore_ascii_case(name)
    }

    /// Whether `name` is the line, or can be: a pattern, a variable.
    fn named(&self, name: &str, then: Act) -> Option<Act> {
        if let Some(open) = name.find(['$', '`', '{', '*', '?', '[']) {
            let can_be = self
                .0
                .get(..open)
                .zip(name.get(..open))
                .is_some_and(|(line, start)| line.eq_ignore_ascii_case(start));
            return can_be.then_some(Act::Unread);
        }
        self.is(name).then_some(then)
    }

    /// The same for the short name of a branch.
    fn branch(&self, name: &str, then: Act) -> Option<Act> {
        // `@{-1}` is the branch before this one.
        if name.starts_with("@{") {
            return Some(Act::Unread);
        }
        self.named(&format!("refs/heads/{name}"), then)
    }
}

/// A long option, also cut short as git allows.
fn is_long(arg: &str, option: &str) -> bool {
    arg.len() > 3 && option.starts_with(arg)
}

fn has_short(arg: &str, letters: &[char]) -> bool {
    arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letters)
}

fn plain(args: &[String]) -> Vec<&str> {
    let words = args.iter().map(String::as_str);
    words.filter(|a| !a.starts_with('-')).collect()
}

/// The arguments without `-m <reason>`.
fn without_reason(args: &[String]) -> Vec<String> {
    let mut args = args.iter();
    let mut out = Vec::new();
    while let Some(a) = args.next() {
        if a == "-m" {
            args.next();
        } else {
            out.push(a.clone());
        }
    }
    out
}

fn update_ref(
    args: &[String],
    line: &Line,
    fed: bool,
    on_line: impl FnOnce() -> bool,
) -> Option<Act> {
    let args = without_reason(args);
    if fed || args.iter().any(|a| is_long(a, "--stdin")) {
        return Some(Act::Unread);
    }
    let then = if args.iter().any(|a| a == "-d") {
        Act::Delete
    } else {
        Act::Move
    };
    let name = *plain(&args).first()?;
    let lower = name.to_ascii_lowercase();
    // The HEAD of another checkout, `main-worktree/HEAD`.
    if lower.ends_with("/head") && !lower.starts_with("refs/") {
        return Some(Act::Unread);
    }
    if lower == "head" {
        return on_line().then_some(then);
    }
    line.named(name, then)
}

fn symbolic_ref(args: &[String], line: &Line) -> Option<Act> {
    let args = without_reason(args);
    let names = plain(&args);
    let deletes = args.iter().any(|a| a == "-d" || is_long(a, "--delete"));
    if !deletes && names.len() < 2 {
        return None;
    }
    let then = if deletes { Act::Delete } else { Act::Tie };
    names.iter().find_map(|name| line.named(name, then))
}

fn branch(args: &[String], line: &Line, fed: bool) -> Option<Act> {
    let has = |letters: &[char], long: &str| {
        args.iter()
            .any(|a| has_short(a, letters) || is_long(a, long))
    };
    let deletes = has(&['d', 'D'], "--delete");
    let moves = has(&['m', 'M'], "--move");
    let copies = has(&['c', 'C'], "--copy");
    let forced = has(&['f', 'M', 'C'], "--force");
    if has(&['r'], "--remotes") || !(deletes || moves || copies || forced) {
        return None;
    }
    if fed {
        return Some(Act::Unread);
    }
    let names = plain(args);
    if deletes {
        return names.iter().find_map(|name| line.branch(name, Act::Delete));
    }
    if !moves && !copies {
        return line.branch(names.first()?, Act::Move);
    }
    let old = names.first().filter(|_| moves && names.len() > 1);
    old.and_then(|old| line.branch(old, Act::Rename))
        .or_else(|| line.branch(names.last().filter(|_| forced)?, Act::Move))
}

/// Behind the repository come the refspecs; what is after the `:` is written.
fn fetch(args: &[String], line: &Line) -> Option<Act> {
    plain(args).iter().skip(1).find_map(|spec| {
        let (_, to) = spec.rsplit_once(':')?;
        if to.starts_with("refs/") {
            line.named(to, Act::Move)
        } else {
            line.branch(to.strip_prefix("heads/").unwrap_or(to), Act::Move)
        }
    })
}

/// The branch that `-B` or `-C` makes or overwrites.
fn forced(args: &[String], letter: char, line: &Line) -> Option<Act> {
    let at = args.iter().position(|a| {
        has_short(a, &[letter])
            || (letter == 'C' && a.len() > "--force".len() && {
                let option = a.split('=').next().unwrap_or(a);
                is_long(option, "--force-create")
            })
    })?;
    let (glued, next) = (args.get(at)?, args.get(at + 1));
    let glued = if glued.starts_with("--") {
        glued.split_once('=').map_or("", |(_, name)| name)
    } else {
        glued.split_once(letter).map_or("", |(_, name)| name)
    };
    let name = Some(glued)
        .filter(|name| !name.is_empty())
        .or(next.map(String::as_str))?;
    line.branch(name, Act::Move)
}
