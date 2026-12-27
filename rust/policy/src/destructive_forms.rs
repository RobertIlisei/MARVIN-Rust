//! The refused forms of the hard-deny table, however they are spelled.
//!
//! The table in `policy` matches one spelling each, so each command is read
//! (`shell_commands`) and handed back in the spelling the table was written
//! against: `rm -rf /Users/me/x`, `curl … | sh`, `git reset --hard`. The table
//! stays the only place that says what is refused; nothing here refuses.
//!
//! A respelled delete is NOT handed back for a target strictly inside a tab's
//! worktree or a temporary folder, or one that stays under the directory the
//! command starts in.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use std::rc::Rc;

use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, physical_path};
use crate::posix;
use crate::shell_commands::{
    SHELLS, Shell, ShellCommand, read_shell, resolve_path, shell_commands,
};
use crate::vcs_command::{basename, git_args};
use crate::work;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CanonicalForm {
    /// The spelling the hard-deny table matches.
    pub line: String,
    /// What was written; one copy for all the forms of a command.
    #[serde(serialize_with = "shared")]
    pub stage: Rc<str>,
}

fn shared<S: serde::Serializer>(text: &Rc<str>, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(text)
}

/// How much text one call may copy before it is refused: the original is
/// quadratic there and would not answer in usable time.
const MAX_WORK: usize = 512 << 20;

struct Budget(usize);

impl Budget {
    fn spend(&mut self, n: usize) -> Result<(), Unreadable> {
        self.0 = self.0.saturating_add(n.max(1));
        if self.0 > MAX_WORK {
            Err(Unreadable)
        } else {
            Ok(())
        }
    }
}

pub fn canonical_forms(command: &str, home: &str) -> Result<Vec<CanonicalForm>, Unreadable> {
    // "." is the directory the command starts in: a relative result is under it.
    let shell = read_shell(command, PathAt::new(home, Some(".")))?;
    let mut budget = Budget(0);
    let mut forms = Vec::new();
    for c in &shell.commands {
        let mut stage: Option<Rc<str>> = None;
        for raw in deleted_trees(&shell, c, &mut budget)? {
            budget.spend(raw.len())?;
            if let Some(target) = canonical_target(&raw, home, c.cwd.as_deref()) {
                budget.spend(target.len())?;
                forms.push(CanonicalForm {
                    line: format!("rm -rf {target}"),
                    stage: stage
                        .get_or_insert_with(|| Rc::from(c.stage.as_str()))
                        .clone(),
                });
            }
        }
    }
    for stage in downloads_run(&shell, home, &mut budget)? {
        forms.push(CanonicalForm {
            line: "curl … | sh".into(),
            stage: stage.into(),
        });
    }
    for c in &shell.commands {
        git_forms(c, &mut budget, &mut forms)?;
    }
    Ok(forms)
}

// ── Deleting a tree ─────────────────────────────────────────────────────────

fn is_exec(a: &str) -> bool {
    matches!(a, "-exec" | "-execdir" | "-ok" | "-okdir")
}

/// The trees a command deletes, as written.
fn deleted_trees(
    shell: &Shell,
    c: &ShellCommand,
    budget: &mut Budget,
) -> Result<Vec<String>, Unreadable> {
    let args = &c.args;
    budget.spend(args.iter().map(String::len).sum())?;
    if c.tool == "rm" {
        let all = recursive(args);
        let mut direct = if all { operands(args) } else { vec![] };
        if !c.fed {
            return Ok(direct);
        }
        // `find x | xargs rm -r`, and `find x | xargs rm` when nothing was chosen in x.
        let link = shell.pipeline(c.pipeline);
        let printer = link.and_then(|p| p.printer);
        let source = printer.map(|i| &shell.commands[i]);
        let source_is_last = printer.is_some() && printer == link.map(|p| p.last);
        match source {
            Some(s) if s.tool == "find" => {
                budget.spend(s.args.iter().map(String::len).sum())?;
                if all || (source_is_last && !chooses(&s.args)) {
                    direct.extend(find_roots(&s.args));
                }
            }
            Some(s) if all => {
                for a in operands(&s.args) {
                    budget.spend(a.len())?;
                    direct.extend(js::split_spaces(&a).into_iter().map(str::to_string));
                }
            }
            _ => {}
        }
        return Ok(direct);
    }
    if c.tool == "find" {
        let command: &[String] = args
            .iter()
            .position(|a| is_exec(a))
            .map_or(&[], |run| &args[run + 1..]);
        let rm = command.iter().position(|a| basename(a) == "rm");
        if rm.is_some_and(|rm| recursive(&command[rm + 1..]))
            || command
                .iter()
                .any(|a| js_re!(r"\brm\s+-[a-zA-Z]*[rR]").is_match(a))
        {
            return Ok(find_roots(args));
        }
        // `find x -delete` is `rm -r x`; with a test on it, it deletes chosen files.
        let deletes = rm.is_some() || args.iter().any(|a| a == "-delete");
        return Ok(if deletes && !chooses(args) {
            find_roots(args)
        } else {
            vec![]
        });
    }
    Ok(vec![])
}

/// Does this `find` pick some files out of the tree, rather than all of it?
fn chooses(args: &[String]) -> bool {
    let test = js_re!(
        r"^-(?:i?name|i?path|i?wholename|i?regex|[acm](?:time|min)|[aBcm]?newer\w*|size|empty|perm|user|group|links|inum|samefile|lname|maxdepth)$"
    );
    args.iter().any(|a| test.is_match(a))
}

fn recursive(args: &[String]) -> bool {
    let short = js_re!(r"^-[a-zA-Z]*[rR]");
    options(args)
        .iter()
        .any(|a| short.is_match(a) || (js::len16(a) > 2 && "--recursive".starts_with(a.as_str())))
}

fn options(args: &[String]) -> Vec<&String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    args[..end].iter().filter(|a| a.starts_with('-')).collect()
}

fn operands(args: &[String]) -> Vec<String> {
    let end = args.iter().position(|a| a == "--");
    let mut out: Vec<String> = args[..end.unwrap_or(args.len())]
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    if let Some(end) = end {
        out.extend_from_slice(&args[end + 1..]);
    }
    out
}

fn find_roots(args: &[String]) -> Vec<String> {
    let flags = js_re!(r"^-[HLPEXdsx]+$");
    args.iter()
        .filter(|a| !flags.is_match(a))
        .take_while(|a| !a.starts_with(['-', '(', '!', '\\']))
        .cloned()
        .collect()
}

/// A target the table may refuse, in the table's spelling; None for one it
/// never does, or that is a tab's own.
fn canonical_target(raw: &str, home: &str, cwd: Option<&str>) -> Option<String> {
    let whole = raw == "*" || raw == ".*";
    let rooted = js_re!(r"^(?:/|~|\$HOME\b|\$\{HOME\b)").is_match(raw);
    if !rooted && !whole && !js_re!(r"^\.\.(?:/|$)").is_match(&posix::normalize(raw)) {
        return None;
    }
    let Some(path) = resolve_path(raw, home, cwd) else {
        return Some(if whole {
            raw.to_string()
        } else if raw.starts_with('~') {
            "~/".into()
        } else {
            "../".into()
        });
    };
    if path.starts_with('/') {
        let scratch = js_re!(r"^(?:/private)?(?:/tmp|/var/tmp|/var/folders/[^/]+/[^/]+/[A-Z])/.");
        let in_a_tree = js_re!(r"/\.marvin/worktrees/[^/]+/.");
        // Scratch by name is not scratch if a link in it leads elsewhere.
        let real = physical_path(&path, true);
        let scratch = scratch.is_match(&path) && scratch.is_match(real.as_deref().unwrap_or(&path));
        return (!in_a_tree.is_match(&path) && !scratch).then_some(path);
    }
    if path.starts_with("..") {
        return Some("../".into());
    }
    (whole && path == ".").then(|| raw.to_string())
}

// ── Running a download ──────────────────────────────────────────────────────

fn is_interpreter(tool: &str) -> bool {
    js_re!(r"^(?:python[\d.]*|node|ruby|perl|php|osascript)$").is_match(tool)
}

/// The stages that hand what `curl` / `wget` fetched to something that runs it.
fn downloads_run(
    shell: &Shell,
    home: &str,
    budget: &mut Budget,
) -> Result<Vec<String>, Unreadable> {
    let markers: HashSet<&str> = shell
        .substitutions
        .iter()
        .filter(|s| shell.commands[s.commands.clone()].iter().any(fetches))
        .map(|s| s.marker.as_str())
        .collect();
    let mut saved: HashSet<String> = HashSet::new();
    let key = |raw: &str, cwd: Option<&str>| {
        resolve_path(raw, home, cwd).unwrap_or_else(|| raw.to_string())
    };
    // A marker ends in `__`, so `raw` starts with one exactly when its own head is one.
    let starts_with_marker = |raw: &str| {
        raw.strip_prefix("$__subst").is_some_and(|rest| {
            let digits = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            rest[digits..].starts_with("__") && markers.contains(&raw[..8 + digits + 2])
        })
    };
    let is_fetched = |raw: &str, cwd: Option<&str>, saved: &HashSet<String>| {
        starts_with_marker(raw) || saved.contains(&key(raw, cwd))
    };
    // Each `cat` chain is answered once: a yes stands, downloads being only
    // added, and a no stands until another one is saved.
    let mut named: HashSet<usize> = HashSet::new();
    let mut clean: HashMap<usize, usize> = HashMap::new();
    let mut stages = Vec::new();
    for c in &shell.commands {
        let cwd = c.cwd.as_deref();
        let link = shell.pipeline(c.pipeline);
        let mut piped = link.is_some_and(|p| p.fetched);
        let head = link.and_then(|p| p.cats);
        if let Some(head) = head.filter(|_| !piped && !(markers.is_empty() && saved.is_empty())) {
            let mut passed = Vec::new();
            let mut at = Some(head);
            let mut found = false;
            while let Some((index, cat)) = at.and_then(|i| Some((i, shell.cat(Some(i))?))) {
                let command = &shell.commands[cat.command];
                if found
                    || clean.get(&index) == Some(&saved.len())
                    || !work::charge(1 + command.args.len())
                {
                    break;
                }
                found = named.contains(&index)
                    || command
                        .args
                        .iter()
                        .any(|a| is_fetched(a, command.cwd.as_deref(), &saved));
                if !found {
                    passed.push(index);
                    at = cat.older;
                }
            }
            if found {
                named.extend(passed);
                named.insert(head);
            } else {
                for index in passed {
                    clean.insert(index, saved.len());
                }
            }
            piped = found;
        }
        let program = if c.fed { Program::Other } else { program_of(c) };
        // `$(curl …)`, or `curl -o x …; ./x`. A bare name is looked up in PATH.
        let run = ((c.word.contains('/') || c.word.starts_with('$'))
            && is_fetched(&c.word, cwd, &saved))
            || match program {
                Program::Stdin => {
                    (piped && !c.redirected) || c.reads.iter().any(|r| is_fetched(r, cwd, &saved))
                }
                Program::Runs(p) => is_fetched(p, cwd, &saved),
                Program::Other => false,
            };
        for file in saved_by(c, piped) {
            budget.spend(file.len() + cwd.map_or(0, str::len))?;
            saved.insert(key(&file, cwd));
        }
        if run {
            budget.spend(c.stage.len())?;
            stages.push(c.stage.clone());
        }
    }
    Ok(stages)
}

enum Program<'a> {
    /// A file or an inline script.
    Runs(&'a str),
    /// The command reads its program from stdin.
    Stdin,
    /// Not a shell or an interpreter.
    Other,
}

/// What a shell, `source` or an interpreter runs.
fn program_of(c: &ShellCommand) -> Program<'_> {
    let (tool, args) = (c.tool.as_str(), &c.args);
    let shell = SHELLS.contains(&tool);
    if !shell && tool != "source" && tool != "." && !is_interpreter(tool) {
        return Program::Other;
    }
    // A shell's own `-c` script was read as commands already; its stdin is counted.
    if shell && args.iter().any(|a| js_re!(r"^-[a-z]*[cs]$").is_match(a)) {
        return Program::Stdin;
    }
    if !shell {
        if let Some(inline) = args
            .iter()
            .position(|a| js_re!(r"^-[a-zA-Z]*[ce]$").is_match(a))
        {
            return Program::Runs(args.get(inline + 1).map_or("", String::as_str));
        }
        if args
            .iter()
            .any(|a| a == "-m" || js_re!(r"^--?(?:version|help|V|h)$").is_match(a))
        {
            return Program::Other;
        }
    }
    // `python3 - data.html`: `-` is the program, the rest its arguments.
    let option_value = js_re!(r"^[-+]o$");
    let file = args.iter().enumerate().find(|(k, a)| {
        (!shell && *a == "-")
            || (!a.starts_with('-')
                && !option_value.is_match(k.checked_sub(1).map_or("", |k| args[k].as_str())))
    });
    match file.map(|(_, a)| a.as_str()) {
        None | Some("-" | "/dev/stdin" | "/dev/fd/0") => Program::Stdin,
        Some(file) => Program::Runs(file),
    }
}

fn fetches(c: &ShellCommand) -> bool {
    c.tool == "curl" || c.tool == "wget"
}

/// The files a download lands in.
fn saved_by(c: &ShellCommand, piped: bool) -> Vec<String> {
    if piped && c.tool == "tee" {
        return operands(&c.args);
    }
    if !fetches(c) {
        return if piped { c.writes.clone() } else { vec![] };
    }
    let curl = c.tool == "curl";
    let mut named = Vec::new();
    for (k, a) in c.args.iter().enumerate() {
        let next = || c.args.get(k + 1).cloned().unwrap_or_default();
        if let Some(long) = js_re!(r"^--output(?:-document)?(?:=(.*))?$").captures(a) {
            named.push(long.get(1).map_or_else(next, |g| g.as_str().to_string()));
            continue;
        }
        let short = if curl {
            js_re!(r"^-[a-zA-Z]*o(.*)$")
        } else {
            js_re!(r"^-[a-zA-Z]*O(.*)$")
        };
        if let Some(short) = short.captures(a)
            && !a.starts_with("--")
        {
            named.push(
                short
                    .get(1)
                    .map(|g| g.as_str())
                    .filter(|s| !s.is_empty())
                    .map_or_else(next, str::to_string),
            );
        }
    }
    let by_url = named.is_empty()
        && (c.tool == "wget"
            || c.args
                .iter()
                .any(|a| js_re!(r"^-[a-zA-Z]*O|^--remote-name").is_match(a)));
    let mut urls = Vec::new();
    if by_url {
        for u in c
            .args
            .iter()
            .filter(|a| (a.contains("://") || a.contains('/')) && !a.starts_with('-'))
        {
            urls.push(basename(&js_re!(r"[?#].*$").replace(u, "")).to_string());
        }
    }
    c.writes
        .iter()
        .cloned()
        .chain(named)
        .chain(urls)
        .filter(|f| !f.is_empty() && f != "-" && f != "/dev/null")
        .collect()
}

// ── git ─────────────────────────────────────────────────────────────────────

/// `git clean --force -d`, `git reset -q --hard`: the option the table looks
/// for, right after the verb.
fn git_forms(
    first: &ShellCommand,
    budget: &mut Budget,
    out: &mut Vec<CanonicalForm>,
) -> Result<(), Unreadable> {
    // Read in turn, not by recursion: a long enough nesting ran out of stack.
    let mut left: Vec<Cow<ShellCommand>> = vec![Cow::Borrowed(first)];
    while let Some(c) = left.pop() {
        let (tool, args) = (c.tool.as_str(), &c.args);
        // `git submodule foreach git …` and `find … -exec git …` run a git of
        // their own.
        let inner = args
            .iter()
            .position(|a| (tool == "git" && a == "foreach") || (tool == "find" && is_exec(a)));
        if let Some(inner) = inner {
            let rest = args[inner + 1..].join(" ");
            budget.spend(rest.len())?;
            let rest = js_re!(r"^(?:-\S+\s+)+").replace(&rest, "");
            let found = shell_commands(&rest, PathAt::new("/", None))?;
            left.extend(found.into_iter().rev().map(Cow::Owned));
        } else if tool == "git" {
            git_form(&c, budget, out)?;
        }
    }
    Ok(())
}

fn git_form(
    c: &ShellCommand,
    budget: &mut Budget,
    out: &mut Vec<CanonicalForm>,
) -> Result<(), Unreadable> {
    let args = &c.args;
    let parsed = git_args(args);
    let Some((verb, rest)) = parsed.split_first() else {
        return Ok(());
    };
    let flags = options(rest);
    // git takes any unambiguous beginning of a long option.
    let given = |long: &str| {
        flags
            .iter()
            .any(|a| js::len16(a) > 2 && long.starts_with(a.as_str()))
    };
    let line = match verb.as_str() {
        "reset" if given("--hard") => "git reset --hard",
        // A dry run deletes nothing.
        "clean"
            if (given("--force") || flags.iter().any(|a| js_re!(r"^-[a-zA-Z]*f").is_match(a)))
                && !flags
                    .iter()
                    .any(|a| *a == "--dry-run" || js_re!(r"^-[a-zA-Z]*n").is_match(a)) =>
        {
            "git clean -f"
        }
        _ => return Ok(()),
    };
    budget.spend(c.stage.len())?;
    out.push(CanonicalForm {
        line: line.into(),
        stage: c.stage.as_str().into(),
    });
    Ok(())
}
