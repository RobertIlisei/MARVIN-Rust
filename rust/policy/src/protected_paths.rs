//! Commands that move, overwrite or delete a folder nobody meant to lose: the
//! user's home, a system folder, a device, another tab's tree.
//!
//! Text that only MENTIONS such a command is not one. Only the folder ITSELF is
//! protected, never what is in it. Beyond a static read, like the rest of the
//! gate: a target in a variable, one that comes from stdin, a script file.

use crate::work;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, physical_path};
use crate::posix;
use crate::shell_commands::{ShellCommand, resolve_path, shell_commands};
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

/// The first path the commands would lose that `wanted` accepts, with its stage.
fn first_loss(
    commands: &[ShellCommand],
    home: &str,
    wanted: impl Fn(&str, &str) -> bool,
) -> Result<Option<(String, String)>, Unreadable> {
    let mut work = 0usize;
    for c in commands {
        let writes = c.writes.iter().map(|raw| (">", raw.clone()));
        let lost = lost_by(&c.tool, &c.args);
        for (tool, raw) in writes.chain(lost.into_iter().map(|raw| (c.tool.as_str(), raw))) {
            work = work.saturating_add(raw.len() + c.cwd.as_deref().map_or(1, str::len));
            if work > 512 << 20 {
                return Err(Unreadable);
            }
            if let Some(path) = resolve_path(&raw, home, c.cwd.as_deref())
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
    // By name, or by where a link in it leads (`rm -rf ./link-to-home/`).
    let commands = shell_commands(command, PathAt::new(home, None))?;
    let mut hit = first_loss(&commands, home, |tool, path| {
        is_protected(path, &lower_home, tool)
    })?;
    if hit.is_none() {
        hit = first_loss(&commands, home, |tool, path| {
            !js_re!(r"^/(?:dev|tmp|var)(?:/|$)").is_match(path) && {
                let real = physical_path(path, tool == "rm" || tool == "mv");
                is_protected(real.as_deref().unwrap_or(path), &lower_home, tool)
            }
        })?;
    }
    Ok(hit.map(|(path, stage)| {
        let what = if js_re!(r"^/dev/.").is_match(&path) { "a device" } else { "the user's home folder or a system folder" };
        format!(
            "Refused: `{stage}` would move, overwrite or delete {path}, which is {what} (home is {home}). \
             Name the exact file or folder inside it that you mean. To drop output, redirect it (`> /dev/null`); to throw a file away, `rm` that file."
        )
    }))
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
    let hit = first_loss(&commands, home, |tool, path| {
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
