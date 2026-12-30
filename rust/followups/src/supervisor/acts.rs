//! `supervisor-acts.ts` (ADR-0127 §4): the acts only a person may consent to,
//! read from the act itself.

use marvin_base::js;
use marvin_hooks::matching_boundary;
use marvin_policy::mcp_words::mcp_tool_words;
use marvin_policy::metered_ci::classify_metered_ci_risk;
use marvin_policy::policy::{PLAYWRIGHT_SERVER_KEY, is_trusted_mcp_name};
use marvin_policy::shared_tree::classify_shared_tree_risk;
use marvin_policy::vcs_command::vcs_invocations;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanOnlyAct {
    pub item: &'static str,
    /// For the card: built from the input, never from the model's words.
    pub label: String,
}

fn act(item: &'static str, label: impl Into<String>) -> Option<HumanOnlyAct> {
    Some(HumanOnlyAct {
        item,
        label: label.into(),
    })
}

/// A pattern of the original: ASCII `\b` and `\s` as it spells them.
fn re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// JavaScript's `\s`.
const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

struct Patterns {
    integration: Vec<(Regex, &'static str)>,
    discard: Vec<(Regex, &'static str)>,
    restore: Option<Regex>,
    staged: Option<Regex>,
    global: Option<Regex>,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let s = format!("[{WS}]");
    let compile = |list: &[(&str, &'static str)]| {
        list.iter()
            .filter_map(|(p, label)| Some((re(&p.replace(r"\s", &s))?, *label)))
            .collect()
    };
    Patterns {
        integration: compile(&[
            (r"(?-u:\b)git\s+push(?-u:\b)", "git push"),
            (r"(?-u:\b)git\s+merge(\s|$)", "git merge"),
            (
                r"(?-u:\b)(gh\s+pr|glab\s+mr)\s+(create|merge)(?-u:\b)",
                "a merge / pull request",
            ),
        ]),
        discard: compile(&[
            (
                r"(?-u:\b)git\s+reset(?-u:\b)[^|;&\n]*--hard(?-u:\b)",
                "git reset --hard",
            ),
            (
                r"(?-u:\b)git\s+checkout\s+(--\s|\.(\s|$))",
                "git checkout -- (discards changes)",
            ),
            (r"(?-u:\b)git\s+clean\s+-[a-zA-Z]*f", "git clean -f"),
            (r"(?-u:\b)git\s+worktree\s+remove(?-u:\b)", "git worktree remove"),
            (r"(?-u:\b)git\s+branch\s+[^|;&\n]*-D(?-u:\b)", "git branch -D"),
            (
                r"(?-u:\b)git\s+stash\s+(drop|clear)(?-u:\b)",
                "git stash drop / clear",
            ),
        ]),
        // `git restore` with no `--staged` after it in the same command.
        restore: re(&r"(?-u:\b)git\s+restore(?-u:\b)".replace(r"\s", &s)),
        staged: re(r"^[^|;&\n]*--staged"),
        global: re(&r"(?-u:\b)git((?:\s+(?:-C|-c|--git-dir|--work-tree|--namespace|--exec-path|--super-prefix|--config-env)(?:=[^WS]+|\s+[^WS]+)|\s+(?:--no-pager|--paginate|-p|-P|--bare|--no-replace-objects|--literal-pathspecs|--glob-pathspecs|--noglob-pathspecs|--icase-pathspecs|--no-optional-locks))+)(\s|$)".replace("[^WS]", &format!("[^{WS}]")).replace(r"\s", &s)),
    }
});

/// `git -C dir push` is `git push`.
pub fn without_git_global_options(command: &str) -> String {
    let Some(global) = &PATTERNS.global else {
        return command.to_string();
    };
    // The space after stands for the original's `(?=\s|$)`.
    global.replace_all(command, "git${2}").into_owned()
}

fn is_js_space(c: char) -> bool {
    js::trim(c.encode_utf8(&mut [0; 4])).is_empty()
}

/// `(?<![<>&\d])>{1,2}(?!&)\s*([^\s;&|<>()]+)`.
fn redirect_targets(segment: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = segment.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let before_ok = i == 0 || !matches!(chars[i - 1], '<' | '>' | '&' | '0'..='9');
        if chars[i] != '>' || !before_ok {
            i += 1;
            continue;
        }
        let two = chars.get(i + 1) == Some(&'>');
        // Greedy, then back to one `>` when `&` follows both.
        let mut lengths = if two { vec![2, 1] } else { vec![1] };
        lengths.retain(|n| chars.get(i + n) != Some(&'&'));
        let mut matched = false;
        for n in lengths {
            let mut j = i + n;
            while j < chars.len() && is_js_space(chars[j]) {
                j += 1;
            }
            let start = j;
            while j < chars.len() && !is_js_space(chars[j]) && !";&|<>()".contains(chars[j]) {
                j += 1;
            }
            if j > start {
                out.push(chars[start..j].iter().collect());
                i = j;
                matched = true;
                break;
            }
        }
        if !matched {
            i += 1;
        }
    }
}

fn unquote(s: &str) -> &str {
    let s = s.strip_prefix(['\'', '"']).unwrap_or(s);
    s.strip_suffix(['\'', '"']).unwrap_or(s)
}

/// The paths a plain shell command writes.
pub fn shell_write_targets(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for segment in command
        .split("&&")
        .flat_map(|s| s.split("||"))
        .flat_map(|s| s.split([';', '|', '\n']))
    {
        redirect_targets(segment, &mut out);
        let words: Vec<&str> = segment
            .split(is_js_space)
            .filter(|w| !w.is_empty())
            .collect();
        let Some(&cmd) = words.first() else {
            continue;
        };
        let args: Vec<&str> = words[1..]
            .iter()
            .copied()
            .filter(|w| !w.starts_with(['-', '<', '>']))
            .collect();
        if cmd == "tee" {
            out.extend(args.iter().map(|a| a.to_string()));
        }
        let last = args.last().map(|a| a.to_string());
        if matches!(cmd, "cp" | "mv" | "install") && args.len() >= 2 {
            out.extend(last.clone());
        }
        if cmd == "sed" && words.iter().any(|w| w.starts_with("-i")) {
            out.extend(last);
        }
    }
    out.iter()
        .map(|s| unquote(s).to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Relative to the tree for the ship list; outside it stays absolute.
fn rel_to(cwd: &str, p: &str) -> String {
    let raw = unquote(p);
    let raw = raw.strip_prefix("./").unwrap_or(raw);
    if !raw.starts_with('/') {
        return raw.to_string();
    }
    let (from, to) = (normal(cwd), normal(raw));
    to.strip_prefix(&format!("{}/", from.trim_end_matches('/')))
        .filter(|rest| !rest.is_empty() && !rest.starts_with(".."))
        .map_or_else(|| raw.to_string(), str::to_string)
}

/// An absolute path without `.`, `..` and doubled slashes.
fn normal(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `foreign`: the server of an MCP tool is not MARVIN's, whatever it is called.
pub fn classify_human_only_act(
    tool: &str,
    input: &Value,
    cwd: &str,
    tree_mode: Option<&str>,
    foreign: bool,
) -> Option<HumanOnlyAct> {
    if tool.starts_with("mcp__") {
        return match tool {
            _ if foreign => act("external-mcp", mcp_tool_words(tool, input, true)),
            "mcp__marvin-control__worktree_merge" => act("integration", "merge a worktree branch"),
            "mcp__marvin-control__worktree_remove" => act("discard", "remove a worktree"),
            _ if is_trusted_mcp_name(tool)
                || tool.starts_with(&format!("mcp__{PLAYWRIGHT_SERVER_KEY}__")) =>
            {
                None
            }
            _ => act("external-mcp", mcp_tool_words(tool, input, true)),
        };
    }
    if matches!(tool, "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
        let raw = ["file_path", "notebook_path", "path"]
            .iter()
            .find_map(|k| input.get(k).filter(|v| !v.is_null()))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())?;
        let rel = rel_to(cwd, raw);
        let label = matching_boundary(&rel)?;
        return act("boundary-path", format!("{tool} {rel} ({label})"));
    }
    if tool != "Bash" {
        return None;
    }
    let raw = js::trim(input.get("command").and_then(Value::as_str)?);
    if raw.is_empty() {
        return None;
    }
    let command = without_git_global_options(raw);
    // A command that cannot be read is the user's call.
    let Ok(invocations) = vcs_invocations(raw) else {
        return act("integration", "a command that cannot be read");
    };
    let mut probes = vec![command.clone()];
    probes.extend(invocations.into_iter().map(|i| i.line));
    let p = &*PATTERNS;
    let hit = |re: &Regex| probes.iter().any(|c| re.is_match(c));
    if let Some((_, label)) = p.integration.iter().find(|(re, _)| hit(re)) {
        return act("integration", *label);
    }
    match classify_metered_ci_risk(raw) {
        Ok(Some(ci)) => return act("integration", ci.verb),
        Ok(None) => {}
        Err(_) => return act("integration", "a command that cannot be read"),
    }
    let restores = p
        .restore
        .as_ref()
        .zip(p.staged.as_ref())
        .is_some_and(|(restore, staged)| {
            probes.iter().any(|c| {
                restore
                    .find_iter(c)
                    .any(|m| !staged.is_match(&c[m.end()..]))
            })
        });
    for (i, (re, label)) in p.discard.iter().enumerate() {
        // `git restore` sits third in the original's list.
        if i == 2 && restores {
            return act("discard", "git restore (discards changes)");
        }
        if hit(re) {
            return act("discard", *label);
        }
    }
    if tree_mode != Some("worktree")
        && let Some(head) = classify_shared_tree_risk(&command)
    {
        return act("containment", format!("{} in a shared checkout", head.verb));
    }
    shell_write_targets(&command).iter().find_map(|target| {
        let rel = rel_to(cwd, target);
        let label = matching_boundary(&rel)?;
        act("boundary-path", format!("shell write to {rel} ({label})"))
    })
}
