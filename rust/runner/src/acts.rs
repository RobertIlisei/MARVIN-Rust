//! `supervisor-acts.ts`: the human-only acts (ADR-0127 §4), read from the act.

use std::path::Path;
use std::sync::LazyLock;

use marvin_policy::mcp_words::mcp_tool_words;
use marvin_policy::metered_ci::classify_metered_ci_risk;
use marvin_policy::policy::{PLAYWRIGHT_SERVER_KEY, is_trusted_mcp_name};
use marvin_policy::shared_tree::classify_shared_tree_risk;
use marvin_policy::vcs_command::vcs_invocations;
use regex::Regex;
use serde_json::Value;

pub struct Act {
    /// What the act is, for the card: built from the input, never from model
    /// text.
    pub label: String,
}

fn act(label: impl Into<String>) -> Option<Act> {
    Some(Act {
        label: label.into(),
    })
}

fn compiled(patterns: &[(&str, &'static str)]) -> Vec<(Regex, &'static str)> {
    patterns
        .iter()
        .filter_map(|(p, label)| Some((Regex::new(p).ok()?, *label)))
        .collect()
}

static INTEGRATION: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    compiled(&[
        (r"(?-u:\b)git\s+push(?-u:\b)", "git push"),
        (r"(?-u:\b)git\s+merge(\s|$)", "git merge"),
        (
            r"(?-u:\b)(gh\s+pr|glab\s+mr)\s+(create|merge)(?-u:\b)",
            "a merge / pull request",
        ),
    ])
});

static HARD_RESET: &str = r"(?-u:\b)git\s+reset(?-u:\b)[^|;&\n]*--hard(?-u:\b)";

static DISCARD: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    compiled(&[
        (HARD_RESET, "git reset --hard"),
        (
            r"(?-u:\b)git\s+checkout\s+(--\s|\.(\s|$))",
            "git checkout -- (discards changes)",
        ),
        (r"(?-u:\b)git\s+clean\s+-[a-zA-Z]*f", "git clean -f"),
        (
            r"(?-u:\b)git\s+worktree\s+remove(?-u:\b)",
            "git worktree remove",
        ),
        (
            r"(?-u:\b)git\s+branch\s+[^|;&\n]*-D(?-u:\b)",
            "git branch -D",
        ),
        (
            r"(?-u:\b)git\s+stash\s+(drop|clear)(?-u:\b)",
            "git stash drop / clear",
        ),
    ])
});

/// `git restore` without `--staged` on the same line: the original's
/// look-ahead, which this engine has not.
fn restores(command: &str) -> bool {
    static RESTORE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?-u:\b)git\s+restore(?-u:\b)([^|;&\n]*)").ok());
    static STAGED: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"--staged(?-u:\b)").ok());
    let (Some(restore), Some(staged)) = (RESTORE.as_ref(), STAGED.as_ref()) else {
        return true;
    };
    let mut from = 0;
    while let Some(found) = restore.captures_at(command, from) {
        let Some(all) = found.get(0) else { break };
        let rest = found.get(1).map_or("", |m| m.as_str());
        if !staged.is_match(rest) {
            return true;
        }
        from = all.start() + 1;
    }
    false
}

/// git's global options removed, so they cannot hide the subcommand.
fn without_git_global_options(command: &str) -> String {
    static GLOBALS: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"(?-u:\b)git((?:\s+(?:-C|-c|--git-dir|--work-tree|--namespace|--exec-path|--super-prefix|--config-env)(?:=\S+|\s+\S+)|\s+(?:--no-pager|--paginate|-p|-P|--bare|--no-replace-objects|--literal-pathspecs|--glob-pathspecs|--noglob-pathspecs|--icase-pathspecs|--no-optional-locks))+)(\s|$)").ok()
    });
    match GLOBALS.as_ref() {
        Some(g) => g.replace_all(command, "git$2").into_owned(),
        None => command.to_string(),
    }
}

fn unquote(s: &str) -> &str {
    let s = s.strip_prefix(['\'', '"']).unwrap_or(s);
    s.strip_suffix(['\'', '"']).unwrap_or(s)
}

/// A repo-relative path for the ship list; a path outside the tree stays as it
/// is.
fn relative_to(cwd: &str, path: &str) -> String {
    let raw = unquote(path);
    let raw = raw.strip_prefix("./").unwrap_or(raw);
    match Path::new(raw).strip_prefix(cwd) {
        Ok(rel) if Path::new(raw).is_absolute() && !rel.as_os_str().is_empty() => {
            let rel = rel.display().to_string();
            if rel.starts_with("..") {
                raw.into()
            } else {
                rel
            }
        }
        _ => raw.into(),
    }
}

/// The paths a plain shell command writes.
fn shell_write_targets(command: &str) -> Vec<String> {
    static SPLIT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"&&|\|\||[;|\n]").ok());
    static REDIRECT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r">{1,2}\s*([^\s;&|<>()]+)").ok());
    let (Some(split), Some(redirect)) = (SPLIT.as_ref(), REDIRECT.as_ref()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for segment in split.split(command) {
        for found in redirect.captures_iter(segment) {
            // The original's look-around: not `<>`, `&>`, `2>` or `>&`.
            let at = found.get(0).map_or(0, |m| m.start());
            let before = segment[..at].chars().next_back();
            if before.is_some_and(|c| "<>&".contains(c) || c.is_ascii_digit()) {
                continue;
            }
            out.extend(found.get(1).map(|m| m.as_str().to_string()));
        }
        let words: Vec<&str> = segment.split_whitespace().collect();
        let Some((cmd, rest)) = words.split_first() else {
            continue;
        };
        let args: Vec<&str> = rest
            .iter()
            .filter(|w| !w.starts_with(['-', '<', '>']))
            .copied()
            .collect();
        let last = args.last().map(|w| (*w).to_string());
        match *cmd {
            "tee" => out.extend(args.iter().map(|w| (*w).to_string())),
            "cp" | "mv" | "install" if args.len() >= 2 => out.extend(last),
            "sed" if words.iter().any(|w| w.starts_with("-i")) => out.extend(last),
            _ => {}
        }
    }
    out.iter()
        .map(|w| unquote(w).to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// `boundary` is the ship-review gate's path list (P4). A command this reader
/// cannot read is a human-only act. `foreign`: the server of an MCP tool is not
/// MARVIN's, whatever it is called.
pub fn human_only_act(
    tool: &str,
    input: &Value,
    cwd: &str,
    own_worktree: bool,
    foreign: bool,
    boundary: impl Fn(&str) -> Option<String>,
) -> Option<Act> {
    if tool.starts_with("mcp__") {
        return match tool {
            _ if foreign => act(mcp_tool_words(tool, input, true)),
            "mcp__marvin-control__worktree_merge" => act("merge a worktree branch"),
            "mcp__marvin-control__worktree_remove" => act("remove a worktree"),
            _ if is_trusted_mcp_name(tool)
                || tool.starts_with(&format!("mcp__{PLAYWRIGHT_SERVER_KEY}__")) =>
            {
                None
            }
            _ => act(mcp_tool_words(tool, input, true)),
        };
    }
    let text = |key: &str| input.get(key).filter(|v| !v.is_null());
    if matches!(tool, "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
        let raw = text("file_path")
            .or_else(|| text("notebook_path"))
            .or_else(|| text("path"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())?;
        let rel = relative_to(cwd, raw);
        return boundary(&rel).and_then(|label| act(format!("{tool} {rel} ({label})")));
    }
    if tool != "Bash" {
        return None;
    }
    let raw = marvin_base::js::trim(input.get("command").and_then(Value::as_str).unwrap_or(""));
    if raw.is_empty() {
        return None;
    }
    let command = without_git_global_options(raw);
    let Ok(invocations) = vcs_invocations(raw) else {
        return act("a git command that cannot be read");
    };
    let mut probes = vec![command.clone()];
    probes.extend(invocations.into_iter().map(|i| i.line));
    let hit = |re: &Regex| probes.iter().any(|p| re.is_match(p));
    if let Some((_, label)) = INTEGRATION.iter().find(|(re, _)| hit(re)) {
        return act(*label);
    }
    match classify_metered_ci_risk(raw) {
        Ok(Some(ci)) => return act(ci.verb),
        Ok(None) => {}
        Err(_) => return act("a command that cannot be read"),
    }
    for (re, label) in DISCARD.iter() {
        // `git restore` stands second to last in the original's list.
        if *label == "git clean -f" && probes.iter().any(|p| restores(p)) {
            return act("git restore (discards changes)");
        }
        if hit(re) {
            return act(*label);
        }
    }
    if !own_worktree && let Some(head) = classify_shared_tree_risk(&command) {
        return act(format!("{} in a shared checkout", head.verb));
    }
    shell_write_targets(&command).iter().find_map(|target| {
        let rel = relative_to(cwd, target);
        boundary(&rel).and_then(|label| act(format!("shell write to {rel} ({label})")))
    })
}
