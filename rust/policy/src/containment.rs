//! Worktree containment — the pure gate rules of the runtime's worktrees
//! module (ADR-0081, ADR-0107, ADR-0109, ADR-0113).
//!
//! Paths are read as the shell and the kernel would read them
//! ([`crate::paths`]).

use crate::work;
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;

use serde_json::{Map, Value};

use crate::env::PolicyEnv;
use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, lexical_path, may_be_within, within};
use crate::policy::{ToolPolicyClass, tool_policy};
use crate::posix;
use crate::read_only_shell::{ReadScope, harmless_look};
use crate::shell_writes::{shell_builds, shell_home_references, shell_places, shell_writes};
use crate::vcs_command::{VcsInvocation, VcsTool, too_long_to_follow, vcs_invocations};

/// Prefix of every branch MARVIN creates for a tab or an implementer.
pub const BRANCH_PREFIX: &str = "marvin/";

/// True when `target` is `worktree` itself or strictly inside it, links
/// followed. `cwd` resolves a relative path.
pub fn is_inside_worktree(target: &str, worktree: &str, cwd: &str) -> bool {
    let absolute = |p: &str| {
        if posix::is_absolute(p) {
            p.to_string()
        } else {
            format!("{cwd}/{p}")
        }
    };
    within(&absolute(target), &absolute(worktree), false)
}

/// A dependency folder the worktree's setup links to the main checkout.
fn shared_dependency(target: &str, worktree: &str, cwd: &str) -> bool {
    let rel = posix::relative(
        cwd,
        &posix::resolve(cwd, &[worktree]),
        &posix::resolve(cwd, &[target]),
    );
    !rel.starts_with("..")
        && !posix::is_absolute(&rel)
        && js_re!(r"(?:^|/)(?:node_modules|\.venv|venv|vendor|\.cache)(?:/|$)").is_match(&rel)
}

/// Where a shell may write outside its tree.
fn scratch_write(path: &str) -> bool {
    js_re!(
        r"^/(?:dev/(?:null|stdout|stderr|tty|fd/\d+)$|(?:private/)?(?:tmp|var/tmp|var/folders)/)"
    )
    .is_match(path)
}

/// Absolute prefixes an implementer's shell may reference outside its tree.
const SHELL_SAFE_ABSOLUTE: &[&str] = &[
    "/usr/",
    "/opt/",
    "/bin/",
    "/sbin/",
    "/dev/null",
    "/etc/",
    "/private/tmp/",
    "/tmp/",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct WorktreeDecision {
    pub decision: Decision,
    pub reason: String,
    /// Rewritten input — set when a Bash command was pinned to the worktree.
    #[serde(rename = "updatedInput", skip_serializing_if = "Option::is_none")]
    pub updated_input: Option<Value>,
}

fn verdict(decision: Decision, reason: impl Into<String>) -> WorktreeDecision {
    WorktreeDecision {
        decision,
        reason: reason.into(),
        updated_input: None,
    }
}

fn is_edit(name: &str) -> bool {
    matches!(name, "Edit" | "Write" | "NotebookEdit")
}

fn str_of<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `input.file_path ?? input.notebook_path ?? input.path`.
fn target_of<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| input.get(*k).filter(|v| !v.is_null()))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Gate decision for a tool call from an implementer bound to `worktree`; None
/// for tools this rule does not govern. A Bash command is rewritten to
/// `cd '<worktree>' && (<cmd>)`.
pub fn implementer_worktree_policy(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    worktree: &str,
    work_dir: &str,
) -> Option<WorktreeDecision> {
    work::classifying(|| {
        let decision = implementer_worktree_decision(env, name, input, worktree, work_dir);
        if !work::out_of_work()
            || decision
                .as_ref()
                .is_some_and(|d| d.decision == Decision::Deny)
        {
            return decision;
        }
        Some(verdict(
            Decision::Deny,
            format!("Implementer shell: {}", work::TOO_MUCH_TO_READ),
        ))
    })
}

fn implementer_worktree_decision(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    worktree: &str,
    work_dir: &str,
) -> Option<WorktreeDecision> {
    if (is_edit(name) || name == "Bash") && input.is_null() {
        return Some(verdict(Decision::Deny, Unreadable.to_string()));
    }
    if is_edit(name) {
        let Some(raw) = target_of(input, &["file_path", "notebook_path", "path"]) else {
            return Some(verdict(
                Decision::Deny,
                format!("{name} without a target path from an implementer — refused."),
            ));
        };
        let target = if posix::is_absolute(raw) {
            raw.to_string()
        } else {
            posix::resolve(&env.cwd, &[work_dir, raw])
        };
        let written = if posix::is_absolute(raw) {
            raw.to_string()
        } else {
            format!("{}/{raw}", posix::resolve(&env.cwd, &[work_dir]))
        };
        if is_inside_worktree(&written, worktree, &env.cwd)
            || shared_dependency(&written, worktree, &env.cwd)
        {
            // What nobody may write, a weakened test among it, is refused here too.
            let base = tool_policy(env, name, input, None);
            if base.class == ToolPolicyClass::Deny {
                return Some(verdict(Decision::Deny, base.reason));
            }
            return Some(verdict(
                Decision::Allow,
                format!("Implementer write inside its worktree ({worktree})."),
            ));
        }
        return Some(verdict(
            Decision::Deny,
            format!(
                "{name} targets {target}, which is OUTSIDE your worktree. You are an implementer \
                 bound to {worktree} — every path you edit must be an ABSOLUTE path under it \
                 (relative paths resolve against the main tree, not your worktree). ADR-0081."
            ),
        ));
    }
    if name != "Bash" {
        return None;
    }
    let cmd = str_of(input, "command");
    // The destructive / publish hard-deny floor applies to everyone.
    let base = tool_policy(
        env,
        "Bash",
        input,
        Some(ReadScope::new(worktree, work_dir, &env.home, &env.data_dir)),
    );
    if base.class == ToolPolicyClass::Deny {
        return Some(verdict(Decision::Deny, base.reason));
    }
    if too_long_to_follow(cmd) {
        return Some(verdict(
            Decision::Deny,
            "Implementer shell: this command has too many parts to read for where it writes. Run it in smaller commands (ADR-0081).",
        ));
    }
    if js_re!(r#"(^|[\s"'=:/])\.\.(/|[\s"']|$)"#).is_match(cmd) {
        return Some(verdict(
            Decision::Deny,
            "Implementer shell may not use `..` — stay inside your worktree (ADR-0081).",
        ));
    }
    let outside = |a: &str| {
        verdict(
            Decision::Deny,
            format!("Implementer shell may not reference {a} — outside your worktree (ADR-0081)."),
        )
    };
    for m in js_re!(r#"(?:^|[\s"'=])((?:/|~)[^\s"'|;&)]*)"#).captures_iter(cmd) {
        let a = m.get(1).map_or("", |g| g.as_str());
        if a.starts_with('~') {
            return Some(outside(a));
        }
        if is_inside_worktree(a, worktree, &env.cwd)
            || SHELL_SAFE_ABSOLUTE
                .iter()
                .any(|p| a == *p || a.starts_with(p))
        {
            continue;
        }
        return Some(outside(a));
    }
    // `-C/dir`. Glued to an option, `/` is also a delimiter (`cut -d/`), a route
    // or a pattern, so only a place that is the user's counts.
    let main = posix::resolve(&env.cwd, &[work_dir]);
    for m in js_re!(r#"(?:^|\s)-[A-Za-z]+(/[^\s"'|;&)]+)"#).captures_iter(cmd) {
        let a = m.get(1).map_or("", |g| g.as_str());
        let theirs = [main.as_str(), &env.home, &env.data_dir]
            .iter()
            .any(|place| !place.is_empty() && within(a, place, false))
            || within(&main, a, false);
        if theirs && !is_inside_worktree(a, worktree, &env.cwd) {
            return Some(outside(a));
        }
    }
    match implementer_reach(env, cmd, worktree, work_dir) {
        Ok(None) => {}
        Ok(Some(reason)) => return Some(verdict(Decision::Deny, reason)),
        Err(unreadable) => return Some(verdict(Decision::Deny, unreadable.to_string())),
    }
    // Already pinned (e.g. our own rewrite echoed back) — leave it.
    let pinned = cmd.starts_with(&format!("cd '{worktree}' && "));
    let mut out = verdict(
        Decision::Allow,
        format!("Implementer shell pinned to its worktree ({worktree})."),
    );
    if !pinned {
        let mut rewritten: Map<String, Value> = input.as_object().cloned().unwrap_or_default();
        rewritten.insert(
            "command".into(),
            Value::String(format!("cd '{worktree}' && ({cmd})")),
        );
        out.updated_input = Some(Value::Object(rewritten));
    }
    Some(out)
}

/// What an implementer's command writes or names outside its tree, however it
/// is spelled.
fn implementer_reach(
    env: &PolicyEnv,
    cmd: &str,
    worktree: &str,
    work_dir: &str,
) -> Result<Option<String>, Unreadable> {
    // The command runs as `cd '<worktree>' && (…)`, so `$OLDPWD` is where the
    // shell was.
    let cwd = posix::resolve(&env.cwd, &[worktree]);
    let old = posix::resolve(&env.cwd, &[work_dir]);
    let at = PathAt {
        old_cwd: Some(&old),
        ..PathAt::new(&env.home, Some(&cwd))
    };
    let seen: RefCell<HashMap<(bool, String), bool>> = RefCell::default();
    let own = |path: &str, keep_last: bool| {
        remembered(&seen, path, keep_last, || {
            is_inside_worktree(path, worktree, &env.cwd)
                || within(path, worktree, keep_last)
                || shared_dependency(path, worktree, &env.cwd)
        })
    };
    for write in shell_writes(cmd, at)? {
        let raw = &write.raw;
        let Some(path) = write.path.as_deref() else {
            return Ok(Some(format!(
                "Implementer shell writes to `{raw}`, and where that is cannot be told from the command. Spell the path out, under {worktree} (ADR-0081)."
            )));
        };
        if own(path, write.keep_last)
            || (scratch_write(&lexical_path(path))
                && !may_be_within(path, work_dir, write.keep_last))
        {
            continue;
        }
        return Ok(Some(format!(
            "Implementer shell writes to `{raw}`, outside your worktree. Write under {worktree}, or to /tmp for scratch files (ADR-0081)."
        )));
    }
    for build in shell_builds(cmd, at)? {
        let Some(dir) = build.cwd.as_deref() else {
            continue;
        };
        if own(dir, false)
            || (scratch_write(&format!("{}/", lexical_path(dir)))
                && !may_be_within(dir, work_dir, false))
        {
            continue;
        }
        return Ok(Some(format!(
            "Implementer shell runs `{}` in {dir}, outside your worktree. Run it under {worktree} (ADR-0081).",
            build.run
        )));
    }
    for reference in shell_home_references(cmd, at)? {
        if let Some(path) = reference.path.as_deref()
            && (own(path, false)
                // A project under /tmp is not scratch space.
                || (SHELL_SAFE_ABSOLUTE.iter().any(|p| path.starts_with(p))
                    && !may_be_within(path, work_dir, false)))
        {
            continue;
        }
        // Looking at an ordinary file is not reaching into it.
        if let Some(path) = reference.path.as_deref()
            && harmless_look(
                &reference.command.tool,
                &reference.command.args,
                path,
                &env.home,
            )
        {
            continue;
        }
        return Ok(Some(format!(
            "Implementer shell may not reference {} — outside your worktree. Use a path under {worktree} (ADR-0081).",
            reference.raw
        )));
    }
    Ok(None)
}

/// One long command names the same places over and over.
fn remembered(
    seen: &RefCell<HashMap<(bool, String), bool>>,
    path: &str,
    keep_last: bool,
    ask: impl FnOnce() -> bool,
) -> bool {
    let key = (keep_last, path.to_string());
    let known = seen.borrow().get(&key).copied();
    known.unwrap_or_else(|| {
        let answer = ask();
        seen.borrow_mut().insert(key, answer);
        answer
    })
}

/// ADR-0107 — main-loop containment for a chat session in its own worktree:
/// an edit into the main checkout is denied, shell that writes there confirms.
pub fn session_worktree_policy(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    worktree: &str,
    work_dir: &str,
) -> Option<WorktreeDecision> {
    work::classifying(|| {
        let decision = session_worktree_decision(env, name, input, worktree, work_dir);
        if !work::out_of_work()
            || decision
                .as_ref()
                .is_some_and(|d| d.decision == Decision::Deny)
        {
            return decision;
        }
        Some(verdict(Decision::Confirm, work::TOO_MUCH_TO_READ))
    })
}

fn session_worktree_decision(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    worktree: &str,
    work_dir: &str,
) -> Option<WorktreeDecision> {
    if input.is_null() && (is_edit(name) || matches!(name, "Read" | "Grep" | "Glob" | "Bash")) {
        return Some(verdict(Decision::Deny, Unreadable.to_string()));
    }
    // ADR-0113 — the backlog copy under a worktree is a snapshot.
    if let Some(snapshot) = backlog_snapshot_target(env, name, input, worktree, work_dir) {
        return Some(verdict(
            Decision::Deny,
            format!(
                "{snapshot} is this tab's SNAPSHOT of the backlog, checked out when the branch was cut — not the live store. \
                 Use `backlog_list` / `backlog_add` / `backlog_claim` (they read and write the project's live backlog), \
                 or read the root copy by absolute path if you must. An item marked `doing · tab: …` is being worked by another tab."
            ),
        ));
    }
    if is_edit(name) {
        let raw = target_of(input, &["file_path", "notebook_path", "path"])?;
        let target = if posix::is_absolute(raw) {
            raw.to_string()
        } else {
            posix::resolve(&env.cwd, &[worktree, raw])
        };
        let written = if posix::is_absolute(raw) {
            raw.to_string()
        } else {
            format!("{}/{raw}", posix::resolve(&env.cwd, &[worktree]))
        };
        if is_inside_worktree(&written, worktree, &env.cwd)
            || shared_dependency(&written, worktree, &env.cwd)
            || !may_be_within(&written, &posix::resolve(&env.cwd, &[work_dir]), false)
        {
            return None;
        }
        return Some(verdict(
            Decision::Deny,
            format!(
                "{name} targets {target}, which is the project's MAIN checkout. This tab is isolated in \
                 its own worktree at {worktree}; edits belong there (relative paths already resolve into it). \
                 To edit the shared checkout, switch this tab to \"shared\" (ADR-0107)."
            ),
        ));
    }
    if name != "Bash" {
        return None;
    }
    let cmd = str_of(input, "command");
    if cmd.is_empty() {
        return None;
    }
    let confirm = |reason: String| Some(verdict(Decision::Confirm, reason));
    if too_long_to_follow(cmd) {
        return confirm(format!(
            "This command has too many parts to read for where it writes. Split it, or allow it if you know it stays in {worktree}."
        ));
    }
    let asked = start_up_file_written(env, cmd, worktree, work_dir).and_then(|found| match found {
        Some(start_up) => Ok((Some(start_up), None)),
        None => Ok((None, main_tree_redirect(env, cmd, work_dir, worktree)?)),
    });
    match asked {
        Err(unreadable) => Some(verdict(Decision::Deny, unreadable.to_string())),
        Ok((Some(start_up), _)) => confirm(format!(
            "This command writes {start_up}, which runs or lets someone in outside any project. Allow it only if you meant that."
        )),
        Ok((None, Some(hit))) => confirm(format!(
            "This command may reach the project's main checkout or another tab's tree ({hit}), while this tab is isolated in \
             {worktree}. Allow to run it against the shared checkout anyway, or deny and keep the work in the worktree."
        )),
        Ok((None, None)) => None,
    }
}

/// Shell start-up files, SSH's folder and what macOS starts at login, under the
/// home folder.
fn start_up(below_home: &str) -> bool {
    js_re!(r"^(?:\.(?:zshrc|zshenv|zprofile|zlogin|zlogout|bashrc|bash_profile|bash_login|bash_logout|profile)$|\.ssh(?:/|$)|library/launchagents(?:/|$))")
        .is_match(below_home)
}

/// The start-up file the command shows it writes, as written; None when none.
fn start_up_file_written(
    env: &PolicyEnv,
    cmd: &str,
    worktree: &str,
    work_dir: &str,
) -> Result<Option<String>, Unreadable> {
    let home = format!("{}/", env.home.to_lowercase());
    let own = posix::resolve(&env.cwd, &[worktree]);
    let root = posix::resolve(&env.cwd, &[work_dir]);
    let at = PathAt {
        old_cwd: Some(&root),
        ..PathAt::new(&env.home, Some(&own))
    };
    let mut seen = HashSet::new();
    Ok(shell_writes(cmd, at)?
        .into_iter()
        .find(|w| {
            seen.insert(w.path.clone())
                && w.path.as_deref().is_some_and(|path| {
                    let full = lexical_path(path).to_lowercase();
                    full.strip_prefix(&home).is_some_and(start_up)
                })
        })
        .map(|w| w.raw))
}

/// What `-t` / `--target-directory` names, else the last positional argument.
fn destination_arg<'a>(argv: &[&'a str]) -> Option<&'a str> {
    for (k, a) in argv.iter().enumerate() {
        if *a == "-t" || *a == "--target-directory" {
            return argv.get(k + 1).copied();
        }
        if let Some(m) = js_re!(r"^--target-directory=(.*)$").captures(a) {
            return m.get(1).map(|g| g.as_str());
        }
    }
    let positional: Vec<&str> = argv
        .iter()
        .copied()
        .filter(|a| !a.is_empty() && !a.starts_with('-'))
        .collect();
    if positional.len() >= 2 {
        positional.last().copied()
    } else {
        None
    }
}

/// ADR-0113 — the path a tool call aims at the worktree's backlog copy.
fn backlog_snapshot_target(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    worktree: &str,
    work_dir: &str,
) -> Option<String> {
    let cwd = &env.cwd;
    let snapshot = posix::join(&[&posix::resolve(cwd, &[worktree]), ".marvin", "backlog"]);
    let live = posix::join(&[&posix::resolve(cwd, &[work_dir]), ".marvin", "backlog"]);
    let under = |p: &str| {
        let abs = if posix::is_absolute(p) {
            posix::resolve(cwd, &[p])
        } else {
            posix::resolve(cwd, &[worktree, p])
        };
        abs == snapshot
            || abs
                .strip_prefix(&snapshot)
                .is_some_and(|r| r == ".md" || r.starts_with('/'))
    };
    if matches!(name, "Read" | "Grep" | "Glob") {
        return target_of(input, &["file_path", "path"])
            .filter(|raw| under(raw))
            .map(str::to_string);
    }
    if name == "Bash" {
        let cmd = str_of(input, "command");
        if !cmd.contains(".marvin/backlog") {
            return None;
        }
        // Every mention must be the live store's absolute path to pass.
        return backlog_mentions(cmd)
            .find(|m| {
                let abs = if posix::is_absolute(m) {
                    (*m).to_string()
                } else {
                    posix::resolve(cwd, &[worktree, m])
                };
                !m.starts_with(&live) && !is_inside_worktree(&abs, &live, cwd)
            })
            .map(str::to_string);
    }
    None
}

/// `/(\S*\.marvin\/backlog[^\s"'|;&)]*)/g`: one match per run of non-space
/// text, found by hand so a long run without it is not rescanned.
fn backlog_mentions(cmd: &str) -> impl Iterator<Item = &str> {
    let stop = |c: char| js::is_space(c) || "\"'|;&)".contains(c);
    let mut rest = cmd;
    std::iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            let end = rest.find(js::is_space).unwrap_or(rest.len());
            let run = &rest[..end];
            // `\S*` is greedy: the last occurrence in the run, then the tail.
            if let Some(at) = run.rfind(".marvin/backlog") {
                let tail = at + ".marvin/backlog".len();
                let close = run[tail..].find(stop).map_or(run.len(), |n| tail + n);
                rest = &rest[close..];
                return Some(&run[..close]);
            }
            let skip = rest[end..].chars().next().map_or(0, char::len_utf8);
            rest = &rest[end + skip..];
        }
    })
}

const TARGET_ALL_TOOLS: &[&str] = &[
    "rm", "rmdir", "mkdir", "touch", "chmod", "chown", "chgrp", "truncate", "shred", "unlink",
    "mkfifo", "tee", "patch",
];
const DEST_TOOLS: &[&str] = &["cp", "mv", "ln", "install", "rsync", "scp"];

/// How much path text one command may make the walk rebuild.
const MAX_WORK: usize = 512 << 20;

/// The fragment of `cmd` that would write into the main checkout or another
/// tab's tree, or None. Reads fall through wherever they run.
pub fn main_tree_redirect(
    env: &PolicyEnv,
    cmd: &str,
    work_dir: &str,
    worktree: &str,
) -> Result<Option<String>, Unreadable> {
    let mutating_git = js_re!(
        r"\bgit\b[^|;&]*?\s(?:add|rm|mv|checkout|restore|reset|commit|stash|apply|am|rebase|merge|cherry-pick|revert|clean|switch|branch|tag|worktree|push|pull|fetch|gc|prune)\b"
    );
    let write_api = js_re!(
        r"\b(?:writeFile(?:Sync)?|appendFile(?:Sync)?|createWriteStream|rename(?:Sync)?|unlink(?:Sync)?|rmSync|rmdir(?:Sync)?|mkdir(?:Sync)?|copyFile(?:Sync)?|truncate(?:Sync)?|shutil\.(?:copy\w*|move|rmtree)|os\.(?:remove|rename|unlink|makedirs|mkdir|rmdir)|write_text|write_bytes)\s*\("
    );
    let root = posix::resolve(&env.cwd, &[work_dir]);
    let trees = posix::join(&[&root, ".marvin", "worktrees"]);
    // MARVIN's own knowledge graph is not the user's checkout.
    let graph = posix::join(&[&root, "graphify-out"]);
    let own = posix::resolve(&env.cwd, &[worktree]);
    let root_prefix = format!("{root}/");
    let seen: RefCell<HashMap<(bool, String), bool>> = RefCell::default();
    let outside = |abs: &str, keep_last: bool| {
        remembered(&seen, abs, keep_last, || {
            if js::len16(abs) > 1_024 {
                return abs.starts_with(&root_prefix);
            }
            !within(abs, &own, keep_last)
                && !within(abs, &graph, keep_last)
                && !shared_dependency(abs, worktree, &env.cwd)
                && may_be_within(abs, &root, keep_last)
        })
    };
    let under_root = |abs: &str| outside(abs, false);

    let mut work = 0usize;
    let mut cwd = worktree.to_string();
    for segment in js_re!(r"\n|;|&&|\|\||\|").split(cmd) {
        let seg = js::trim(segment);
        if seg.is_empty() {
            continue;
        }
        let abs = |p: &str, work: &mut usize| -> Result<String, Unreadable> {
            *work = work.saturating_add(p.len() + cwd.len() + root.len() + 1);
            if *work > MAX_WORK {
                return Err(Unreadable);
            }
            Ok(if posix::is_absolute(p) {
                posix::resolve(&env.cwd, &[p])
            } else {
                posix::resolve(&env.cwd, &[&cwd, p])
            })
        };
        // `cd <path>` moves everything after it; it writes nothing itself.
        if let Some(m) =
            js_re!(r#"^cd\s+(?:-{1,2}\S+\s+)*(?:'([^'"]+)'|"([^'"]+)"|([^'"]+))$"#).captures(seg)
        {
            let target = js::trim(
                m.get(1)
                    .or_else(|| m.get(2))
                    .or_else(|| m.get(3))
                    .map_or("", |g| g.as_str()),
            );
            if !target.is_empty() && target != "-" && js::len16(&cwd) < 1_024 {
                cwd = abs(target, &mut work)?;
            }
            continue;
        }
        let words = js::split_spaces(seg);
        let mut i = 0;
        while i < words.len()
            && (js_re!(r"^[A-Za-z_][A-Za-z0-9_]*=").is_match(words[i])
                || matches!(words[i], "sudo" | "env" | "nohup" | "time" | "command"))
        {
            i += 1;
        }
        let tool = words
            .get(i)
            .map_or("", |w| w.rsplit('/').next().unwrap_or(w));
        let argv: Vec<&str> = words
            .iter()
            .skip(i + 1)
            .map(|w| {
                let w = w.strip_prefix(['\'', '"']).unwrap_or(w);
                w.strip_suffix(['\'', '"']).unwrap_or(w)
            })
            .collect();
        let positional: Vec<&str> = argv
            .iter()
            .copied()
            .filter(|a| !a.is_empty() && !a.starts_with('-'))
            .collect();
        let hits = |p: &str, work: &mut usize| Ok::<bool, Unreadable>(under_root(&abs(p, work)?));
        let first_under_root =
            |list: &[&str], work: &mut usize| -> Result<Option<String>, Unreadable> {
                for p in list {
                    if hits(p, work)? {
                        return Ok(Some((*p).to_string()));
                    }
                }
                Ok(None)
            };
        let in_main_tree = under_root(&cwd);
        // The quoted target of a `(['"]?)(…)\1` pattern, whichever way it was quoted.
        let target = |m: &regex::Captures| {
            m.get(1)
                .or_else(|| m.get(2))
                .or_else(|| m.get(3))
                .map(|g| g.as_str().to_string())
        };

        // Redirection into the main tree.
        if let Some(m) =
            js_re!(r#"(?:^|[^>\d])>>?\s*(?:'([^\s'"|;&]+)'|"([^\s'"|;&]+)"|([^\s'"|;&]+))"#)
                .captures(seg)
            && let Some(to) = target(&m)
            && hits(&to, &mut work)?
        {
            return Ok(Some(to));
        }
        // git forced onto the main tree by flag, from anywhere.
        let forced = js_re!(r#"git\s+-C\s+(?:'([^\s'"]+)'|"([^\s'"]+)"|([^\s'"]+))"#)
            .captures(seg)
            .or_else(|| {
                js_re!(r#"--git-dir=(?:'([^\s'"]+)'|"([^\s'"]+)"|([^\s'"]+))"#).captures(seg)
            })
            .or_else(|| {
                js_re!(r#"GIT_WORK_TREE=(?:'([^\s'"]+)'|"([^\s'"]+)"|([^\s'"]+))"#).captures(seg)
            });
        if let Some(m) = forced
            && let Some(to) = target(&m)
            && hits(to.strip_suffix("/.git").unwrap_or(&to), &mut work)?
            && mutating_git.is_match(seg)
        {
            return Ok(Some(
                js::trim(m.get(0).map_or("", |g| g.as_str())).to_string(),
            ));
        }
        // Every path argument is a target.
        if TARGET_ALL_TOOLS.contains(&tool)
            && let Some(hit) = first_under_root(&positional, &mut work)?
        {
            return Ok(Some(hit));
        }
        // Source → destination: only the destination writes.
        if DEST_TOOLS.contains(&tool)
            && let Some(dest) = destination_arg(&argv).filter(|d| !d.is_empty())
            && hits(dest, &mut work)?
        {
            return Ok(Some(dest.to_string()));
        }
        if tool == "dd"
            && let Some(m) =
                js_re!(r#"\bof=(?:'([^\s'"]+)'|"([^\s'"]+)"|([^\s'"]+))"#).captures(seg)
            && let Some(of) = target(&m)
            && hits(&of, &mut work)?
        {
            return Ok(Some(of));
        }
        if (tool == "sed" || tool == "perl")
            && js_re!(r"(?:^|\s)-[a-zA-Z0-9]*i").is_match(seg)
            && let Some(hit) = first_under_root(&positional, &mut work)?
        {
            return Ok(Some(hit));
        }
        // A mutating git verb: in the main checkout by cwd, or naming it by path.
        if tool == "git" && mutating_git.is_match(seg) {
            if in_main_tree {
                return Ok(Some(if js::len16(seg) > 60 {
                    format!("{}...", js::head16(seg, 57))
                } else {
                    seg.to_string()
                }));
            }
            if let Some(hit) = first_under_root(&positional, &mut work)? {
                return Ok(Some(hit));
            }
            // Git also takes the last part of a worktree's path for its name.
            if let ["worktree", "remove" | "move" | "unlock", operands @ ..] = positional.as_slice()
                && let Some(name) = operands.first()
                && !name.starts_with(['/', '.'])
            {
                let tree = posix::join(&[&trees, name]);
                if tree != own && fs::metadata(&tree).is_ok() {
                    return Ok(Some((*name).to_string()));
                }
            }
        }
        // Python / Node file APIs writing to a path in the main tree. Single and
        // double quoted runs are collected separately: one nests in the other.
        let group = |re: &regex::Regex| {
            re.captures_iter(seg)
                .filter_map(|m| m.get(1).map(|g| g.as_str()))
                .collect::<Vec<_>>()
        };
        let open_write = group(js_re!(
            r#"open\(\s*['"]([^'"]+)['"]\s*,\s*(?:mode\s*=\s*)?['"][^'"]*[wax+]"#
        ));
        if let Some(hit) = first_under_root(&open_write, &mut work)? {
            return Ok(Some(hit));
        }
        if write_api.is_match(seg) {
            let mut quoted = group(js_re!(r"'([^']*)'"));
            quoted.extend(group(js_re!(r#""([^"]*)""#)));
            if let Some(hit) = first_under_root(&quoted, &mut work)? {
                return Ok(Some(hit));
            }
        }
    }
    // The same question asked of the command as the shell reads it.
    let at = PathAt {
        old_cwd: Some(&root),
        ..PathAt::new(&env.home, Some(&own))
    };
    // This guards a tab against accidents, not against an adversary: what cannot
    // be read is asked about only when the command itself points out of the tree.
    let points_out = OnceCell::new();
    let astray = || -> Result<bool, Unreadable> {
        *points_out.get_or_init(|| {
            Ok(shell_places(cmd, at)?.iter().any(|place| {
                let path = place.path.as_str();
                // A folder above the checkout holds it, and one beside the tree
                // holds the other tabs.
                under_root(path)
                    || (place.folder
                        && !within(path, &own, false)
                        && (within(&root, path, false) || may_be_within(path, &trees, false)))
            }))
        })
    };
    for write in shell_writes(cmd, at)? {
        match write.path.as_deref() {
            None => {
                if astray()? {
                    return Ok(Some(format!(
                        "{}, a target that cannot be told from the command; spell the path out",
                        write.raw
                    )));
                }
            }
            Some(path) if outside(path, write.keep_last) => return Ok(Some(write.raw)),
            Some(_) => {}
        }
    }
    for build in shell_builds(cmd, at)? {
        let run = build.run;
        match build.cwd.as_deref() {
            None => {
                if astray()? {
                    return Ok(Some(format!(
                        "{run} in a directory that cannot be told from the command; spell the `cd` out"
                    )));
                }
            }
            Some(cwd) if under_root(cwd) => return Ok(Some(format!("{run} in {cwd}"))),
            Some(_) => {}
        }
    }
    Ok(None)
}

// ── Tab and implementer branches are integrated locally, never published alone ──

/// The tree a session works in.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum SessionTree {
    Worktree { branch: String },
    Shared,
}

/// A word of a push that only a running shell could tell.
fn unread_ref(invocation: &VcsInvocation) -> Option<String> {
    let mut i = 1;
    while i < invocation.args.len() {
        let a = invocation.args[i].as_str();
        if a == "-o" || a == "--push-option" {
            i += 1;
        } else if !a.starts_with('-') && a.contains(['$', '`']) {
            return Some(if a.contains("$__subst") {
                "$(…)".into()
            } else {
                a.into()
            });
        }
        i += 1;
    }
    None
}

fn pushes(i: &VcsInvocation) -> bool {
    i.tool == VcsTool::Git
        && match i.args.first().map(String::as_str) {
            Some("push") => true,
            Some("subtree") => i.args.iter().any(|a| a == "push"),
            _ => false,
        }
}

fn denial(reason: impl Into<String>) -> Option<WorktreeDecision> {
    Some(verdict(Decision::Deny, reason))
}

/// The branch checked out where `dir` is, read from git's own files; None when
/// detached or unreadable.
fn head_branch(dir: &str) -> Option<String> {
    let process = std::env::current_dir().ok()?;
    let mut at = posix::resolve(&process.to_string_lossy(), &[dir]);
    loop {
        let read = || -> std::io::Result<String> {
            let dot = posix::join(&[&at, ".git"]);
            // A worktree's `.git` is a file naming its git folder.
            let git = if fs::metadata(&dot)?.is_dir() {
                dot
            } else {
                let text = String::from_utf8_lossy(&fs::read(&dot)?).into_owned();
                posix::resolve(
                    &at,
                    &[js::trim(text.strip_prefix("gitdir: ").unwrap_or(&text))],
                )
            };
            let head = fs::read(posix::join(&[&git, "HEAD"]))?;
            Ok(String::from_utf8_lossy(&head).into_owned())
        };
        match read() {
            Ok(head) => {
                return js::trim(&head)
                    .strip_prefix("ref: refs/heads/")
                    .filter(|b| !b.is_empty() && !b.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
                    .map(str::to_string);
            }
            Err(_) if posix::dirname(&at) == at => return None,
            Err(_) => at = posix::dirname(&at),
        }
    }
}

/// git commands after which the branch is still the one it was.
const KEEPS_BRANCH: &[&str] = &[
    "push",
    "add",
    "commit",
    "status",
    "log",
    "diff",
    "show",
    "fetch",
    "rev-parse",
];

/// `git push origin "$(git branch --show-current)"` with the branch written in,
/// when nothing earlier in the line can have changed it or the folder.
fn with_current_branch<'a>(cmd: &'a str, cwd: Option<&str>) -> Result<Cow<'a, str>, Unreadable> {
    let current = js_re!(r#""?\$\(git (?:branch --show-current|rev-parse --abbrev-ref HEAD)\)"?"#);
    let same = Ok(Cow::Borrowed(cmd));
    let Some(cwd) = cwd.filter(|_| current.is_match(cmd)) else {
        return same;
    };
    let rest = current.replace_all(cmd, "HEAD");
    if js_re!(r"\b(?:cd|pushd|popd|eval|source)\b|`|\$\(").is_match(&rest) {
        return same;
    }
    let keeps = vcs_invocations(&rest)?.iter().all(|i| {
        i.unclear.is_none()
            && i.tool == VcsTool::Git
            && i.globals.is_empty()
            && i.args
                .first()
                .is_some_and(|a| KEEPS_BRANCH.contains(&a.as_str()))
    });
    if !keeps {
        return same;
    }
    match head_branch(cwd) {
        Some(branch) if js_re!(r"^[\w./-]+$").is_match(&branch) => {
            Ok(current.replace_all(cmd, regex::NoExpand(&branch)))
        }
        _ => same,
    }
}

/// ADR-0109 — MARVIN never publishes a tab or implementer branch on its own.
pub fn local_only_integration_policy(
    name: &str,
    input: &Value,
    session_tree: Option<&SessionTree>,
    agent_id: Option<&str>,
    cwd: Option<&str>,
) -> Option<WorktreeDecision> {
    work::classifying(|| {
        local_only_integration_decision(name, input, session_tree, agent_id, cwd).or_else(|| {
            work::out_of_work().then(|| verdict(Decision::Deny, work::TOO_MUCH_TO_READ))
        })
    })
}

fn local_only_integration_decision(
    name: &str,
    input: &Value,
    session_tree: Option<&SessionTree>,
    agent_id: Option<&str>,
    cwd: Option<&str>,
) -> Option<WorktreeDecision> {
    if name != "Bash" {
        return None;
    }
    if input.is_null() {
        return denial(Unreadable.to_string());
    }
    let written = str_of(input, "command");
    if written.is_empty() {
        return None;
    }
    let cmd = match with_current_branch(written, cwd) {
        Ok(cmd) => cmd,
        Err(unreadable) => return denial(unreadable.to_string()),
    };
    let cmd = cmd.as_ref();
    let publish_cmd = js_re!(r"\bgit\s+push\b");
    let open_or_merge = js_re!(
        r"\b(?:glab\s+mr\s+(?:create|new|for|merge|accept)|gh\s+pr\s+(?:create|new|merge))\b|merge_request\.create"
    );
    // The raw patterns, plus every invocation read with its options out of the way.
    let invocations = match vcs_invocations(cmd) {
        Ok(found) => found,
        Err(unreadable) => return denial(unreadable.to_string()),
    };
    let publishes = publish_cmd.is_match(cmd) || invocations.iter().any(pushes);
    let requests =
        open_or_merge.is_match(cmd) || invocations.iter().any(|i| open_or_merge.is_match(&i.line));
    // In a worktree tab the answer to a push is always no, so a form that
    // cannot be read gets the same answer, not a question.
    if let Some(SessionTree::Worktree { branch }) = session_tree
        && let Some((line, why)) = invocations
            .iter()
            .find_map(|i| i.unclear.as_ref().map(|why| (&i.line, why)))
    {
        return denial(format!(
            "This tab runs on its own branch ({branch}); `{line}` \
             could not be read with confidence ({why}), and a push or request from a tab branch is not MARVIN's \
             to do (ADR-0109). Spell the command out plainly — a plain `git status`, `git log` or `glab mr list` runs as usual."
        ));
    }
    if !publishes && !requests {
        return None;
    }
    let blind = invocations
        .iter()
        .filter(|i| pushes(i))
        .find_map(unread_ref);
    if let Some(blind) = blind
        && agent_id.is_none_or(str::is_empty)
        && !matches!(session_tree, Some(SessionTree::Worktree { .. }))
    {
        return denial(format!(
            "This push names what it publishes through `{blind}`, which cannot be read from the command, so it may be a \
             MARVIN tab branch (ADR-0109). Write the branch name out — `git push origin my-branch`, or `git push origin HEAD` — and run it again."
        ));
    }
    let remedy = "Tab branches are integrated locally, never published one by one (ADR-0109): each branch pushed as its own \
                  merge request costs a full pipeline. Close the tab with Merge, or use Source Control ▸ Worktrees ▸ Merge all / \
                  Prepare MR — the user squashes the finished tabs into one commit and opens one request from there.";
    if let Some(agent) = agent_id.filter(|a| !a.is_empty()) {
        return denial(format!(
            "Sub-agent ({agent}) may not push a branch or open a request — a subagent's work reaches the remote only through the user (ADR-0081). {remedy}"
        ));
    }
    if let Some(SessionTree::Worktree { branch }) = session_tree {
        let act = if requests {
            "opening or merging a request from"
        } else {
            "pushing"
        };
        return denial(format!(
            "This tab runs on its own branch ({branch}); {act} it is not MARVIN's to do. {remedy}"
        ));
    }
    // A `marvin/…` ref anywhere in the command: a tab branch by name.
    if js_re!(r#"(?:^|[\s:'"=,]|refs/heads/)marvin/[\w./-]+"#).is_match(cmd) {
        return denial(format!(
            "This command publishes a MARVIN tab or implementer branch. {remedy}"
        ));
    }
    None
}
