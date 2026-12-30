//! What a one-time permission can name (ADR-0151, decision 2). The user sees
//! the exact act, so it may be one of theirs; never one that switches a check
//! off or reaches the supervisor's own rights, and never a command that is not
//! read whole.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use marvin_policy::fs_constants::is_secret_file_name;
use marvin_sessions::secrets::contains_secret_shape;
use regex::Regex;
use serde_json::Value;

use crate::ordinary::{
    Tree, decides_a_check, in_tree, is_test, only_keys, plain_words, switches_off, text_of,
};

/// Words of a command that leave a check out or reach MARVIN itself.
static NEVER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)no-?verify|skip|disabl|ignor|bypass|suppress|hookspath|^--no-|^--admin$|^--(exclude|without|allow-failure)|protection|ruleset|supervisor|mandate|marvin|\.claude|localhost|127\.|0\.0\.0\.0|::1",
    )
    .ok()
});

/// Programs whose words say what they do. The others may do what a file of the
/// folder says. The words that follow: an alias of the user's is none of them.
const BY_WORDS: [(&str, &[&str]); 5] = [
    (
        "git",
        &[
            "add",
            "branch",
            "checkout",
            "cherry-pick",
            "clean",
            "commit",
            "fetch",
            "merge",
            "mv",
            "pull",
            "push",
            "rebase",
            "reset",
            "restore",
            "revert",
            "rm",
            "stash",
            "switch",
            "tag",
            "worktree",
        ],
    ),
    (
        "gh",
        &["api", "issue", "pr", "release", "repo", "run", "workflow"],
    ),
    ("glab", &["api", "ci", "issue", "mr", "release", "repo"]),
    ("kubectl", &[]),
    ("ssh", &[]),
];

/// Programs that run what their words spell: another command, unread.
const RUNS_WORDS: [&str; 26] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "eval",
    "source",
    ".",
    "exec",
    "command",
    "builtin",
    "env",
    "xargs",
    "sudo",
    "doas",
    "nice",
    "nohup",
    "time",
    "find",
    "awk",
    "sed",
    "osascript",
    "busybox",
    "expect",
    "parallel",
];

/// Programs that run a file, or with an option a text.
const INTERPRETERS: [&str; 7] = ["python", "node", "perl", "ruby", "php", "deno", "bun"];

const MAX_ENTRIES: usize = 2_000;

fn never(text: &str) -> bool {
    NEVER.as_ref().is_none_or(|re| re.is_match(text))
}

const OFF: &str =
    "it may switch a check off or reach the supervisor's own rights, which nobody can allow ahead";

/// The path of a file that no permission can name.
fn kept_path(rel: &str) -> bool {
    let base = rel.rsplit('/').next().unwrap_or(rel);
    let hidden = rel
        .split('/')
        .any(|part| part.starts_with('.') && !(part == base && is_secret_file_name(base)));
    hidden || decides_a_check(rel) || never(rel)
}

/// Whether a folder holds a check or a test, or more than is looked at.
fn holds_kept(root: &Path, dir: &Path) -> bool {
    let mut left = vec![dir.to_path_buf()];
    let mut seen = 0;
    while let Some(dir) = left.pop() {
        let Ok(names) = marvin_base::fsx::read_dir_names(&dir) else {
            return true;
        };
        for name in names {
            seen += 1;
            let path = dir.join(name);
            let rel = path.strip_prefix(root).ok().and_then(Path::to_str);
            if seen > MAX_ENTRIES || rel.is_none_or(|rel| kept_path(rel) || is_test(rel)) {
                return true;
            }
            if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                left.push(path);
            }
        }
    }
    false
}

/// What one program of the command is told: refused, or the file it names.
fn word_names(word: &str, program: bool, tree: &Tree) -> Result<Option<PathBuf>, String> {
    let given = Path::new(word);
    if given.components().any(|c| c == Component::ParentDir) {
        return Err(format!("{word} leads out of the folder it stands in"));
    }
    let root = Path::new(tree.cwd)
        .canonicalize()
        .map_err(|_| "the tab's folder is gone")?;
    let there = root.join(given);
    match in_tree(tree.cwd, word) {
        // Its content is looked at when it is used.
        Ok((path, _)) if program => return Ok(path.is_file().then_some(path)),
        Ok((path, rel)) => {
            let exists = path.symlink_metadata().is_ok();
            let folder = path.is_dir() && holds_kept(&root, &path);
            if kept_path(&rel) || (exists && is_test(&rel)) || folder {
                return Err(format!("{rel} may decide a check; {OFF}"));
            }
            return Ok(path.is_file().then_some(path));
        }
        Err(_) if there.canonicalize().is_ok_and(|p| p == root) => {
            return Err(format!("the whole folder may decide a check; {OFF}"));
        }
        Err(_) if word.split('/').any(|part| part.starts_with('.')) => {
            return Err(format!("{word} may decide a check; {OFF}"));
        }
        Err(_) => {}
    }
    Ok(there.is_file().then_some(there))
}

fn read_program(part: &[String]) -> Result<(), String> {
    let program = part[0].rsplit('/').next().unwrap_or_default();
    let next = part.get(1).map_or("", String::as_str);
    let text_given = INTERPRETERS.iter().any(|i| program.starts_with(i)) && next.starts_with('-');
    if RUNS_WORDS.contains(&program) || text_given {
        return Err(format!("what {program} would run is not read"));
    }
    if let Some((_, known)) = BY_WORDS.iter().find(|(name, _)| *name == program)
        && !known.is_empty()
        && !known.contains(&next)
    {
        return Err(format!("\"{program} {next}\" is not a command this reads"));
    }
    let words: Vec<&str> = part.iter().flat_map(|w| w.split_whitespace()).collect();
    // `-n` leaves the hooks out, also among other letters.
    let off = |w: &&str| {
        *w == "-c"
            || *w == "config"
            || (w.starts_with('-') && !w.starts_with("--") && w.contains('n'))
    };
    if part.iter().any(|w| w.contains("git")) && words.iter().any(off) {
        return Err(OFF.into());
    }
    Ok(())
}

fn command(input: &Value, tree: &Tree) -> Result<Vec<String>, String> {
    only_keys(input, &["command", "description", "timeout"])?;
    let command = text_of(input, "command")?;
    let parts = plain_words(command).ok_or("a command that cannot be read whole")?;
    if contains_secret_shape(command) {
        return Err("the command carries what looks like a secret".into());
    }
    // The shell of a tab stays where its last command left it.
    let root = Path::new(tree.cwd).canonicalize().ok();
    let home = parts.first().filter(|p| p.len() == 2 && p[0] == "cd");
    let home =
        home.filter(|p| p[1].starts_with('/') && Path::new(&p[1]).canonicalize().ok() == root);
    if home.is_none() || parts.len() < 2 {
        return Err(format!(
            "it must say where it runs, so start it with: cd {} && ",
            tree.cwd
        ));
    }
    parts_name(&parts[1..], tree)
}

fn real(file: &Path) -> String {
    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    real.to_string_lossy().into_owned()
}

/// Each program's words say what it does; no file of the folder does.
fn only_words(parts: &[Vec<String>]) -> bool {
    let known = |p: &Vec<String>| BY_WORDS.iter().any(|(name, _)| *name == p[0]);
    parts.iter().all(known)
}

/// The files of a folder that tell a program what to do.
fn deciders(dir: &Path) -> Vec<String> {
    let names = marvin_base::fsx::read_dir_names(dir).unwrap_or_default();
    names
        .iter()
        .filter(|name| decides_a_check(name))
        .map(|name| dir.join(name))
        .filter(|path| path.is_file())
        .map(|path| real(&path))
        .collect()
}

/// The files the parts of a command name.
fn parts_name(parts: &[Vec<String>], tree: &Tree) -> Result<Vec<String>, String> {
    if parts
        .iter()
        .flatten()
        .any(|w| never(w) || switches_off("", w))
    {
        return Err(OFF.into());
    }
    let mut files = Vec::new();
    for part in parts {
        if part[0] == "cd" {
            return Err("it may change the folder only once, at the start".into());
        }
        read_program(part)?;
        for (n, word) in part.iter().enumerate() {
            files.extend(word_names(word, n == 0, tree)?);
        }
    }
    let mut files: Vec<String> = files.iter().map(|f| real(f)).collect();
    if !only_words(parts) {
        files.extend(deciders(Path::new(tree.cwd)));
    }
    files.sort();
    files.dedup();
    Ok(files)
}

/// How far the text of a named command (ADR-0152) is read.
pub(crate) enum Read {
    /// To the end, and these files decide what it does.
    Files(Vec<String>),
    Unread(String),
    /// Nobody can allow it ahead.
    Never(String),
}

/// `cwd` is a folder of `root`, the main checkout.
pub(crate) fn read_named(text: &str, cwd: &str, root: &Path) -> Read {
    if contains_secret_shape(text) {
        return Read::Never("the command carries what looks like a secret".into());
    }
    if never(text)
        || text
            .split_whitespace()
            .any(|w| never(w) || switches_off("", w))
    {
        return Read::Never(OFF.into());
    }
    let Some(parts) = plain_words(text) else {
        return Read::Unread("it is more than plain words joined by &&".into());
    };
    let tree = Tree { cwd, mode: None };
    let mut files = match parts_name(&parts, &tree) {
        Ok(files) => files,
        Err(why) if why.contains(OFF) => return Read::Never(why),
        Err(why) => return Read::Unread(why),
    };
    // A build tool also looks in the folders above.
    if !only_words(&parts) {
        for dir in Path::new(cwd)
            .ancestors()
            .skip(1)
            .take_while(|d| d.starts_with(root))
        {
            files.extend(deciders(dir));
        }
        files.sort();
        files.dedup();
    }
    Read::Files(files)
}

/// The files whose content decides what the act does, or why no permission can
/// name it.
pub(crate) fn nameable(tool: &str, input: &Value, tree: &Tree) -> Result<Vec<String>, String> {
    if tree.cwd.is_empty() || !Path::new(tree.cwd).is_dir() {
        return Err("the tab's folder is gone".into());
    }
    match tool {
        "Bash" => command(input, tree),
        "Write" | "Edit" => {
            let (path, rel) = in_tree(tree.cwd, text_of(input, "file_path")?)?;
            let (keys, before, after): (&[&str], _, _) = if tool == "Write" {
                let now = std::fs::read_to_string(&path).unwrap_or_default();
                (&["file_path", "content"], now, text_of(input, "content")?)
            } else {
                let old = text_of(input, "old_string")?.to_string();
                let keys = &["file_path", "old_string", "new_string", "replace_all"];
                (keys, old, text_of(input, "new_string")?)
            };
            only_keys(input, keys)?;
            if contains_secret_shape(after) {
                return Err("the text carries what looks like a secret".into());
            }
            let a_test = is_test(&rel) && path.symlink_metadata().is_ok();
            if a_test || kept_path(&rel) || switches_off(&before, after) {
                return Err(format!("{rel}: {OFF}"));
            }
            Ok(vec![path.to_string_lossy().into_owned()])
        }
        _ => Err(format!("what {tool} would do is not shown by its input")),
    }
}
