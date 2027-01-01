//! Whether every word of a command that commits is understood, so that what the
//! commit will seal is known before it runs.

use marvin_base::js;
use marvin_policy::paths::PathAt;
use marvin_policy::shell_commands::{ShellCommand, read_shell};
use marvin_policy::shell_words::{split_stages, stage_words};
use marvin_policy::vcs_command::{git_args, take_heredocs, take_substitutions};
use marvin_policy::work::{classifying, out_of_work};

/// Programs that change no file, whatever they are given.
const LOOKS: &[&str] = &[
    "cat", "cd", "date", "echo", "grep", "head", "ls", "pwd", "tail", "true", "wc",
];
const GIT_LOOKS: &[&str] = &["diff", "log", "ls-files", "rev-parse", "show", "status"];
const ADD_WHOLE: &[&str] = &["-A", "--all", "-u", "--update"];
const COMMIT_PLAIN: &[&str] = &[
    "all",
    "allow-empty",
    "allow-empty-message",
    "include",
    "no-edit",
    "no-gpg-sign",
    "no-verify",
    "only",
    "quiet",
    "signoff",
    "verbose",
];
const COMMIT_VALUED: &[&str] = &["author", "cleanup", "date", "file", "message", "trailer"];
/// The reader goes this deep into substitutions and no further.
const SUBSTITUTIONS: usize = 6;

/// How sure it is that what the command names for the commit is staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Staging {
    /// Before the commit, or there is no commit.
    Certain,
    /// A step can fail and the commit still run, or less is staged than the
    /// command seems to say.
    Likely,
}

/// The command as one commit with nothing beside it but `git add` and looks.
/// Nothing when a part of it is anything else. `at_root`: it runs at the top of
/// the repository, so that `.` is all of it.
pub(crate) fn staging(command: &str, cwd: &str, at_root: bool) -> Option<Staging> {
    if command.matches("$(").count() + command.matches('`').count() > SUBSTITUTIONS {
        return None;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let commands = classifying(|| {
        let shell = read_shell(command, PathAt::new(&home, Some(cwd))).ok()?;
        (!out_of_work()).then_some(shell.commands)
    })?;
    let mut places = Vec::new();
    let mut commits = 0;
    let mut whole = true;
    for c in &commands {
        let args = understood(c)?;
        if c.tool != "git" {
            continue;
        }
        match args.split_first()? {
            (sub, rest) if sub == "add" => whole &= adds(rest, at_root)?,
            (sub, rest) if sub == "commit" => {
                commits += 1;
                commit_read(rest).then_some(())?;
            }
            (sub, rest) if GIT_LOOKS.contains(&sub.as_str()) => {
                // `--output=<file>`, also cut short.
                if rest.iter().any(|a| a.starts_with("--ou")) {
                    return None;
                }
                continue;
            }
            _ => return None,
        }
        let globals = c.args.get(..c.args.len() - args.len())?;
        if !matches!(globals, []) && !matches!(globals, [c, _] if c == "-C") {
            return None;
        }
        places.push((c.cwd.as_deref()?, globals));
    }
    let one_place = places.windows(2).all(|two| two[0] == two[1]);
    (commits == 1 && one_place).then(|| {
        if whole && chained(command) {
            Staging::Certain
        } else {
            Staging::Likely
        }
    })
}

/// The arguments of a command that is a look or a git call, without git's own
/// options. What stands in front of it can change what it does, and so can a
/// file it writes.
fn understood(c: &ShellCommand) -> Option<Vec<String>> {
    let first = stage_words(&c.stage).into_iter().next()?;
    let bare = first == c.tool && first == c.word && !c.fed;
    if !bare || c.writes.iter().any(|to| to != "/dev/null") {
        return None;
    }
    if c.tool == "git" {
        return Some(git_args(&c.args));
    }
    LOOKS.contains(&c.tool.as_str()).then(Vec::new)
}

/// `git add`: whether it takes the whole tree or just what it names. Nothing
/// for an option that is not read.
fn adds(args: &[String], at_root: bool) -> Option<bool> {
    let whole = args.iter().any(|a| ADD_WHOLE.contains(&a.as_str()));
    let mut named = true;
    for a in args {
        let a = a.as_str();
        if a == "." {
            named &= at_root;
        } else if !a.starts_with('-') {
            named &= !whole;
        } else if !ADD_WHOLE.contains(&a) && !matches!(a, "-v" | "--verbose" | "--") {
            return None;
        }
    }
    Some(named)
}

/// Whether every option of `git commit` is one that is read. Its paths are the
/// commit reader's.
fn commit_read(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str);
    while let Some(a) = args.next() {
        if a == "--" {
            return true;
        }
        let valued = if let Some(long) = a.strip_prefix("--") {
            match long.split_once('=') {
                Some((name, _)) if COMMIT_VALUED.contains(&name) => false,
                None if COMMIT_PLAIN.contains(&long) => false,
                None if COMMIT_VALUED.contains(&long) => true,
                _ => return false,
            }
        } else if let Some(short) = a.strip_prefix('-') {
            // `-qam msg`, `-qamfix`.
            match short.trim_start_matches(['a', 'i', 'n', 'o', 'q', 's', 'v']) {
                "" if short.is_empty() => return false,
                "" => false,
                "m" | "F" => true,
                value if value.starts_with(['m', 'F']) => false,
                _ => return false,
            }
        } else {
            false
        };
        // An empty value is not among the words; the next one would be taken
        // for it.
        if valued && args.next().is_none_or(|v| v.starts_with('-') && v != "-") {
            return false;
        }
    }
    true
}

/// Whether everything up to the commit is joined by `&&`.
fn chained(command: &str) -> bool {
    let (flat, _) = take_substitutions(&take_heredocs(command).0);
    let mut rest = flat.as_str();
    for (n, stage) in split_stages(&flat).iter().enumerate() {
        let Some((between, after)) = rest.split_once(&stage.text) else {
            return false;
        };
        if n > 0 && js::trim(between) != "&&" {
            return false;
        }
        let words = stage_words(&stage.text);
        let sub = git_args(words.get(1..).unwrap_or_default());
        if words.first().is_some_and(|w| w == "git") && sub.first().is_some_and(|s| s == "commit") {
            return true;
        }
        rest = after;
    }
    false
}
