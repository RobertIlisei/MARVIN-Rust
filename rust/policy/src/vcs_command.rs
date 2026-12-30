//! Every git / gh / glab invocation in a shell command, read the way the binary
//! reads it.
//!
//! The command is parsed: split into stages (the shared shell tokenizer),
//! heredoc bodies, `$(…)`, backticks and quoted scripts (`bash -c '…'`) are
//! read as commands of their own, and each git / gh / glab invocation has the
//! options that only say WHERE it runs moved out of the way. An invocation that
//! cannot be read confidently is marked `unclear`; callers treat it as the
//! risky class — a deny or a confirm, never an allow.
//!
//! A guardrail against the ordinary forms, not a sandbox.

use crate::js::{self, SPREAD_LIMIT, Unreadable, js_re};
use crate::shell_words::{split_stages, stage_words};
use crate::work;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VcsTool {
    Git,
    Gh,
    Glab,
}

impl VcsTool {
    pub fn name(self) -> &'static str {
        match self {
            VcsTool::Git => "git",
            VcsTool::Gh => "gh",
            VcsTool::Glab => "glab",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VcsInvocation {
    pub tool: VcsTool,
    /// Options that select where the tool runs, removed from `args`.
    pub globals: Vec<String>,
    /// Everything else, subcommand first. Quotes removed.
    pub args: Vec<String>,
    /// `tool args…` — the canonical form the gate's patterns match.
    pub line: String,
    /// Why this invocation cannot be read confidently. Treat as risky.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unclear: Option<String>,
}

fn line_of(tool: VcsTool, args: &[String]) -> String {
    let mut line = tool.name().to_string();
    for a in args {
        line.push(' ');
        line.push_str(a);
    }
    line
}

/// Each invocation carries the rest of its stage, so their number is bounded.
const MAX_INVOCATIONS: usize = 1000;

/// Past these, outside heredoc bodies, no rule reads where a command writes.
/// Real commands stay a quarter below.
const MAX_FOLLOWED_COMMANDS: usize = 400;
const MAX_FOLLOWED_WORDS: usize = 2_000;

/// Too many commands or words for the gate to follow without holding the engine.
pub fn too_long_to_follow(command: &str) -> bool {
    if js::len16(command) <= MAX_FOLLOWED_COMMANDS {
        return false;
    }
    let (text, _) = take_heredocs(command);
    js_re!(r"[;\n&|<>()]+").find_iter(&text).count() > MAX_FOLLOWED_COMMANDS
        || js::split_spaces(&text).len() > MAX_FOLLOWED_WORDS
}

/// Words handed on as arguments, over one command: each tool word takes all
/// that follow it.
const MAX_COPIED: usize = 100_000;

pub fn vcs_invocations(command: &str) -> Result<Vec<VcsInvocation>, Unreadable> {
    // The gate's rules ask about one command one after another.
    let found = work::remembered("invocations", command.to_string(), || {
        let mut found = scan(command, 0, &mut 0)?;
        if found.len() > MAX_INVOCATIONS {
            found.truncate(MAX_INVOCATIONS);
            found.push(too_many());
        }
        Ok(found)
    })?;
    Ok(found.as_ref().clone())
}

fn too_many() -> VcsInvocation {
    VcsInvocation {
        tool: VcsTool::Git,
        globals: vec![],
        args: vec![],
        line: "git …".into(),
        unclear: Some("too many git / gh / glab words to read".into()),
    }
}

/// Deep enough for `bash -c "echo \"$(git …)\""`; past it, refuse to guess.
const MAX_DEPTH: usize = 6;
/// Stands in for a `$(…)` / backtick in the outer text: it is an expansion.
pub const SUBST: &str = "$__subst__";

fn spread(out: &mut Vec<VcsInvocation>, more: Vec<VcsInvocation>) -> Result<(), Unreadable> {
    if more.len() > SPREAD_LIMIT {
        return Err(Unreadable);
    }
    out.extend(more);
    Ok(())
}

fn scan(command: &str, depth: usize, copied: &mut usize) -> Result<Vec<VcsInvocation>, Unreadable> {
    if depth > MAX_DEPTH {
        return Ok(if js_re!(r"\b(git|gh|glab)\b").is_match(command) {
            vec![VcsInvocation {
                tool: VcsTool::Git,
                globals: vec![],
                args: vec![],
                line: "git …".into(),
                unclear: Some("nested too deeply to read".into()),
            }]
        } else {
            vec![]
        });
    }
    let mut out = Vec::new();
    if !work::charge(js::len16(command)) {
        return Ok(out);
    }
    // Heredoc bodies first, as scripts of their own.
    let (without_bodies, heredocs) = take_heredocs(command);
    for body in &heredocs {
        let found = scan(body, depth + 1, copied)?;
        spread(&mut out, found)?;
    }
    let (text, bodies) = take_substitutions(&without_bodies);
    let mut from_bodies = Vec::new();
    for body in &bodies {
        from_bodies.extend(scan(body, depth + 1, copied)?);
    }
    // `$(which git) push` — the substitution printed a binary's path.
    let chosen = from_bodies
        .iter()
        .find(|i| i.args.is_empty() && i.unclear.is_none())
        .map(|i| i.tool);
    spread(&mut out, from_bodies)?;

    for stage in split_stages(&text) {
        let words = stage_words(&stage.text);
        let CommandAt {
            at: command_at,
            config,
        } = command_index(&words)?;
        let runs = command_at.map_or("", |at| basename(&words[at]));
        let lenient = LENIENT.contains(&runs);
        if let (Some(tool), Some(at)) = (chosen, command_at)
            && runs.contains(SUBST)
        {
            let args: Vec<String> = words[at + 1..]
                .iter()
                .map(|w| clean_arg(w))
                .filter(|a| !a.is_empty())
                .collect();
            let line = line_of(tool, &args);
            let unclear = Some(format!(
                "the binary is chosen by a command substitution ({})",
                words[at]
            ));
            out.push(VcsInvocation {
                tool,
                globals: vec![],
                args,
                line,
                unclear,
            });
        }
        // A second tool name in one stage is an argument of the first
        // (`git diff gh -- x`): still read, never `unclear`.
        let mut parsed_one = false;
        // `words.slice(0, i)` holding `xargs` / `parallel`, kept as the walk goes.
        let mut feeder: Option<&str> = None;
        for (i, w) in words.iter().enumerate() {
            // Enough to know there are too many.
            if out.len() > MAX_INVOCATIONS {
                return Ok(out);
            }
            let fed_by = feeder;
            if fed_by.is_none() {
                let b = basename(w);
                if b == "xargs" || b == "parallel" {
                    feeder = Some(b);
                }
            }
            // A quoted word with shell structure in it may be a script.
            if w.chars()
                .any(|c| js::is_space(c) || ";&|<>(){}`".contains(c))
            {
                let found = scan(w, depth + 1, copied)?;
                spread(&mut out, found)?;
            }
            let strict = !lenient && !parsed_one;
            let Some((tool, dashed)) = tool_of(w, strict) else {
                continue;
            };
            parsed_one = true;
            *copied += words.len() - i;
            if *copied > MAX_COPIED {
                out.truncate(MAX_INVOCATIONS);
                out.push(too_many());
                return Ok(out);
            }
            let mut rest: Vec<String> = words[i + 1..]
                .iter()
                .map(|w| clean_arg(w))
                .filter(|a| !a.is_empty())
                .collect();
            let (globals, args, mut unclear) = if let Some(dashed) = dashed {
                rest.insert(0, dashed);
                (vec![], rest, None)
            } else if tool == VcsTool::Git {
                parse_git(&rest, strict)
            } else {
                parse_forge(&rest, strict)
            };
            // `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.p … git p` is an inline alias.
            if strict
                && tool == VcsTool::Git
                && Some(i) == command_at
                && unclear.is_none()
                && let Some(config) = &config
            {
                unclear = Some(format!(
                    "{config} in front of git can redefine what it runs"
                ));
            }
            // `echo push | xargs git -C .` — xargs appends the subcommand from stdin.
            if strict
                && unclear.is_none()
                && args.is_empty()
                && let Some(feeder) = fed_by
            {
                unclear = Some(format!("the subcommand comes from {feeder}' input"));
            }
            let plain = plain_form(tool, &args).filter(|_| unclear.is_none());
            let line = line_of(tool, &args);
            out.push(VcsInvocation {
                tool,
                globals,
                args,
                line,
                unclear,
            });
            out.extend(plain);
        }
        if matches!(runs, "curl" | "wget") {
            out.extend(plain_form_of_curl(&words));
        }
    }
    Ok(out)
}

// ── Locating the command ────────────────────────────────────────────────────

/// Words in front of a command that do not change which binary runs.
const GROUPING: &[&str] = &[
    "(", "{", "!", "do", "then", "else", "time", "command", "exec", "builtin", "nohup",
];

/// Wrappers that take a command as argv, with the options that take a value.
fn wrapper(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "env" => &["-u", "--unset", "-C", "--chdir"],
        "sudo" => &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U"],
        "doas" => &["-u", "-C"],
        "nice" => &["-n"],
        "xargs" => &["-I", "-n", "-L", "-P", "-s", "-d", "-E", "-a"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "stdbuf" => &["-i", "-o", "-e"],
        "caffeinate" => &["-t", "-w"],
        _ => return None,
    })
}

/// Commands whose arguments are patterns, text or package names: a git / gh /
/// glab among them is a mention, read leniently. Everything else is strict.
const LENIENT: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ag", "ack", "echo", "printf", "which", "type", "whereis",
    "man", "apropos", "pgrep", "brew", "port", "apt", "apt-get", "npm", "pnpm", "yarn", "pip",
    "pip3",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAt {
    /// Index of the word a stage actually runs.
    pub at: Option<usize>,
    /// A git config smuggled in through the environment on the way to it.
    pub config: Option<String>,
}

pub fn command_index<S: AsRef<str>>(words: &[S]) -> Result<CommandAt, Unreadable> {
    let assignment = js_re!(r"^[A-Za-z_][A-Za-z0-9_]*=");
    // Environment that hands git a config — and so an alias — or its own binaries.
    let git_config_env = js_re!(r"^(GIT_CONFIG\w*|GIT_EXEC_PATH)=");
    let option_like = js_re!(r"^-|^\d+[smhd]?$");
    let mut config: Option<String> = None;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_ref();
        if assignment.is_match(w) || GROUPING.contains(&w) {
            if git_config_env.is_match(w) && config.is_none() {
                config = w.split_once('=').map(|(name, _)| name.to_string());
            }
            i += 1;
            continue;
        }
        let name = basename(w);
        let valued = wrapper(name);
        let Some(valued) = valued else {
            return Ok(CommandAt {
                at: Some(i),
                config,
            });
        };
        i += 1;
        while i < words.len() && option_like.is_match(words[i].as_ref()) {
            if valued.contains(&words[i].as_ref()) {
                i += 1;
            }
            i += 1;
        }
    }
    Ok(CommandAt {
        at: None,
        config: None,
    })
}

pub fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// git / gh / glab by name or by a path to it. `\git` and `(git` are the same
/// binary; `src/git` is a directory. In a strict read, git-core's dashed
/// binaries count too.
fn tool_of(word: &str, dashed_too: bool) -> Option<(VcsTool, Option<String>)> {
    let unescaped = word.replace('\\', "");
    let bare = unescaped.trim_start_matches(['(', '{', '!']);
    if bare.contains('/') && !bare.starts_with(['/', '~', '.', '$']) {
        return None;
    }
    match basename(bare) {
        "git" => Some((VcsTool::Git, None)),
        "gh" => Some((VcsTool::Gh, None)),
        "glab" => Some((VcsTool::Glab, None)),
        base if dashed_too => js_re!(r"^git-([a-z][a-z0-9-]*)$")
            .captures(base)
            .and_then(|m| m.get(1))
            .map(|m| (VcsTool::Git, Some(m.as_str().to_string()))),
        _ => None,
    }
}

/// Quotes and escapes off one word, and a group's closing bracket.
pub fn clean_arg(word: &str) -> String {
    let mut w = js_re!(r"\\(.)").replace_all(word, "${1}").into_owned();
    if w.ends_with(')') && !w.contains('(') {
        w.truncate(w.trim_end_matches(')').len());
    }
    if w.ends_with('}') && !w.contains('{') {
        w.truncate(w.trim_end_matches('}').len());
    }
    w
}

// ── git ─────────────────────────────────────────────────────────────────────

/// `git <opt> <value> <sub>` — git(1) "OPTIONS", the ones that take a value.
const GIT_VALUE_OPTS: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];
const GIT_FLAGS: &[&str] = &[
    "-p",
    "--paginate",
    "-P",
    "--no-pager",
    "--bare",
    "--no-replace-objects",
    "--literal-pathspecs",
    "--glob-pathspecs",
    "--noglob-pathspecs",
    "--icase-pathspecs",
    "--no-optional-locks",
    "--no-lazy-fetch",
    "--no-advice",
    "--exec-path",
    "--html-path",
    "--man-path",
    "--info-path",
];
/// git reads these as the `version` / `help` command, not as options.
const GIT_AS_COMMAND: &[&str] = &["--version", "-v", "--help", "-h"];

type Parsed = (Vec<String>, Vec<String>, Option<String>);

/// git's arguments with its global options out of the way, subcommand first.
pub fn git_args(words: &[String]) -> Vec<String> {
    parse_git(words, false).1
}

fn parse_git(words: &[String], strict: bool) -> Parsed {
    let attached = js_re!(
        r"^--(git-dir|work-tree|namespace|super-prefix|config-env|exec-path|attr-source|list-cmds)="
    );
    let mut globals = Vec::new();
    let mut unclear: Option<String> = None;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        let mut config: Option<&str> = None;
        if GIT_VALUE_OPTS.contains(&w) {
            let value = words.get(i + 1).map_or("", String::as_str);
            globals.push(w.to_string());
            globals.push(value.to_string());
            i += 1;
            if w == "-c" || w == "--config-env" {
                config = Some(value);
            }
        } else if attached.is_match(w) {
            globals.push(w.to_string());
            config = w.strip_prefix("--config-env=");
        } else if GIT_FLAGS.contains(&w) {
            globals.push(w.to_string());
        } else {
            break;
        }
        // `alias.p=push` defines `git p`; `help.autocorrect` runs `git pus` as push.
        if strict
            && unclear.is_none()
            && let Some(config) = config
        {
            let lower = config.to_ascii_lowercase();
            if lower.starts_with("alias.") || lower.starts_with("help.autocorrect") {
                unclear = Some(format!(
                    "an inline alias ({w} {config}) decides what this runs"
                ));
            }
        }
        i += 1;
    }
    let args: Vec<String> = words.get(i..).unwrap_or_default().to_vec();
    if strict
        && unclear.is_none()
        && let Some(sub) = args.first()
    {
        if sub.starts_with('-') && !GIT_AS_COMMAND.contains(&sub.as_str()) {
            unclear = Some(format!("unrecognised git option {sub}"));
        } else if sub.contains('$') {
            unclear = Some(format!(
                "a shell expansion ({sub}) where the git subcommand should be"
            ));
        } else if sub.contains("{}") {
            unclear = Some(format!("the subcommand comes from input ({sub})"));
        }
    }
    (globals, args, unclear)
}

// ── gh / glab ───────────────────────────────────────────────────────────────

/// Help and version print and exit, wherever they sit.
const FORGE_HARMLESS: &[&str] = &["--help", "-h", "--version"];
/// Top-level commands with no subcommand under them.
const FORGE_LEAF: &[&str] = &["api", "browse", "status", "version", "completion"];

/// gh and glab are cobra CLIs: flags may sit anywhere. `-R` / `--repo` only
/// picks the repository and is dropped wherever it is; any OTHER option before
/// the command is resolved is unclear.
fn parse_forge(words: &[String], strict: bool) -> Parsed {
    let mut globals = Vec::new();
    let mut args = Vec::new();
    let mut unclear: Option<String> = None;
    let mut names = 0;
    let mut needed = 2;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if w == "-R" || w == "--repo" {
            globals.push(w.to_string());
            globals.push(words.get(i + 1).cloned().unwrap_or_default());
            i += 2;
            continue;
        }
        if js_re!(r"^-R.").is_match(w) || w.starts_with("--repo=") {
            globals.push(w.to_string());
            i += 1;
            continue;
        }
        let resolving = names < needed;
        if w.starts_with('-') && js::len16(w) > 1 {
            if strict && resolving && unclear.is_none() && !FORGE_HARMLESS.contains(&w) {
                unclear = Some(format!("unrecognised option {w} before the command"));
            }
            args.push(w.to_string());
            i += 1;
            continue;
        }
        if strict && resolving && unclear.is_none() && w.contains('$') {
            unclear = Some(format!(
                "a shell expansion ({w}) where the command should be"
            ));
        }
        names += 1;
        if names == 1 && FORGE_LEAF.contains(&w) {
            needed = 1;
        }
        args.push(w.to_string());
        i += 1;
    }
    (globals, args, unclear)
}

// ── The same act by another name ────────────────────────────────────────────

/// An invocation that says what `args` do.
fn plainly(tool: VcsTool, args: &[&str]) -> VcsInvocation {
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    VcsInvocation {
        tool,
        globals: vec![],
        line: line_of(tool, &args),
        args,
        unclear: None,
    }
}

/// The everyday command that does what this one does by a side way: a push
/// below `git push`, a request through the forge's API. It is read beside the
/// command itself, so every rule gives both the same answer.
fn plain_form(tool: VcsTool, args: &[String]) -> Option<VcsInvocation> {
    let rest = args.get(1..)?;
    match (tool, args[0].as_str()) {
        (VcsTool::Git, "send-pack" | "http-push" | "remote-http" | "remote-https") => {
            let push = std::iter::once("push").chain(rest.iter().map(String::as_str));
            Some(plainly(tool, &push.collect::<Vec<_>>()))
        }
        (VcsTool::Gh | VcsTool::Glab, "api") => ApiCall::of_forge(rest).plain(tool),
        _ => None,
    }
}

/// One call of a forge's API.
#[derive(Default)]
struct ApiCall {
    method: Option<String>,
    endpoint: String,
    /// `name=value`, or a whole body.
    fields: Vec<String>,
    /// The body is in a file or on stdin.
    unseen: bool,
}

impl ApiCall {
    /// `gh api` and `glab api`: the options are the same.
    fn of_forge(words: &[String]) -> ApiCall {
        let mut call = ApiCall::default();
        let mut words = words.iter().map(String::as_str);
        while let Some(w) = words.next() {
            let (name, glued) = if let Some(long) = w.strip_prefix("--") {
                match long.split_once('=') {
                    Some((name, value)) => (name, Some(value)),
                    None => (long, None),
                }
            } else if let Some(short) = w.strip_prefix('-').filter(|s| !s.is_empty()) {
                // `-iXPUT`: a flag, then an option with its value.
                let short = short.trim_start_matches('i');
                let (name, value) = short.split_at(short.chars().next().map_or(0, char::len_utf8));
                let value = value.strip_prefix('=').unwrap_or(value);
                (name, Some(value).filter(|v| !v.is_empty()))
            } else {
                if call.endpoint.is_empty() {
                    call.endpoint = w.to_string();
                }
                continue;
            };
            let takes_value = [
                "X",
                "method",
                "f",
                "raw-field",
                "F",
                "field",
                "form",
                "input",
                "H",
                "header",
                "q",
                "jq",
                "t",
                "template",
                "p",
                "preview",
                "cache",
                "hostname",
                "output",
            ];
            if !takes_value.contains(&name) {
                continue;
            }
            let value = glued.or_else(|| words.next()).unwrap_or("");
            match name {
                "X" | "method" => call.method = Some(value.to_ascii_uppercase()),
                "input" => call.unseen = true,
                "f" | "raw-field" | "F" | "field" | "form" => call.fields.push(value.into()),
                _ => {}
            }
        }
        call
    }

    /// The command that does the same, None for a read and for a small write
    /// (a comment, a label).
    fn plain(&self, tool: VcsTool) -> Option<VcsInvocation> {
        let sends = self.unseen || !self.fields.is_empty();
        let method = self
            .method
            .as_deref()
            .unwrap_or(if sends { "POST" } else { "GET" });
        if matches!(method, "GET" | "HEAD" | "OPTIONS") {
            return None;
        }
        let unclear = || {
            Some(VcsInvocation {
                unclear: Some("what this API call may change is not in the command; write the address and the query out".into()),
                ..plainly(tool, &["api"])
            })
        };
        let gh = tool == VcsTool::Gh;
        let merges = || Some(plainly(tool, &[if gh { "pr" } else { "mr" }, "merge"]));
        let opens = || Some(plainly(tool, &[if gh { "pr" } else { "mr" }, "create"]));
        let runs = || {
            Some(plainly(
                tool,
                if gh {
                    &["run", "rerun"]
                } else {
                    &["ci", "run"]
                },
            ))
        };
        let releases = || Some(plainly(tool, &["release", "create"]));

        let endpoint =
            js_re!(r"^(?:https?://[^/]*/+)?/*(?:api/v[34]/+)?|/+$").replace_all(&self.endpoint, "");
        let (path, query) = endpoint.split_once('?').unwrap_or((&endpoint, ""));
        if path == "graphql" || path == "api/graphql" {
            let Some(text) = self.fields.iter().find_map(|f| f.strip_prefix("query=")) else {
                return unclear();
            };
            if self.unseen || text.contains(SUBST) || text.trim_start().starts_with(['$', '@']) {
                return unclear();
            }
            if !js_re!(r"\bmutation\b").is_match(text) {
                return None;
            }
            let does = |re: &regex::Regex| re.is_match(text);
            return if does(js_re!(
                r"(?i)\b(?:mergePullRequest|mergeBranch|enablePullRequestAutoMerge|enqueuePullRequest|mergeRequestAccept)\b"
            )) {
                merges()
            } else if does(js_re!(r"(?i)\b(?:createPullRequest|mergeRequestCreate)\b")) {
                opens()
            } else if does(js_re!(
                r"(?i)\b(?:pipelineCreate|pipelineRetry|jobPlay|jobRetry|rerequestCheckSuite)\b"
            )) {
                runs()
            } else if does(js_re!(
                r"(?i)\b(?:createCommitOnBranch|createRef|updateRefs?|deleteRef|commitCreate|createBranch)\b"
            )) {
                Some(plainly(VcsTool::Git, &["push", "origin"]))
            } else if does(js_re!(r"(?i)\breleaseCreate\b")) {
                releases()
            } else {
                None
            };
        }
        let is = |re: &regex::Regex| re.is_match(path);
        if is(js_re!(
            r"(?:^|/)(?:pulls|merge_requests)/[^/]+/merge$|(?:^|/)merges$|(?:^|/)merge_trains/"
        )) {
            return merges();
        }
        if method == "POST" && is(js_re!(r"(?:^|/)(?:pulls|merge_requests)$")) {
            return opens();
        }
        if let Some(workflow) = js_re!(r"/workflows/([^/]+)/dispatches$").captures(path) {
            return Some(plainly(tool, &["workflow", "run", &workflow[1]]));
        }
        if is(js_re!(
            r"/(?:dispatches|rerun|rerun-failed-jobs|rerequest|pipeline|pipelines/[^/]+/retry|jobs/[^/]+/(?:play|retry)|trigger/pipeline|pipeline_schedules/[^/]+/play|merge_requests/[^/]+/pipelines)$"
        )) {
            return runs();
        }
        if is(js_re!(r"/releases(?:/|$)")) && !path.ends_with("/generate-notes") {
            return releases();
        }
        if is(js_re!(
            r"/git/refs(?:/|$)|/contents/|/merge-upstream$|/repository/(?:commits$|commits/[^/]+/(?:cherry_pick|revert)$|files/|branches|merged_branches$|tags|submodules/)"
        )) {
            return Some(self.push(path, query));
        }
        // `"$URL"`, `repos/o/r/$WHAT`, `pulls/12/$ACT`.
        if is(js_re!(
            r"^[^/]*\$[^/]*$|^(?:repos/[^/]+/[^/]+|projects/[^/]+)/\$|(?:pulls|merge_requests)/[^/]+/\$"
        )) {
            return unclear();
        }
        None
    }

    /// The `git push` that changes the same branch or tag.
    fn push(&self, path: &str, query: &str) -> VcsInvocation {
        let named = self
            .fields
            .iter()
            .map(String::as_str)
            .chain(query.split('&'))
            .find_map(|f| {
                ["ref=refs/", "branch=", "tag_name="]
                    .iter()
                    .find_map(|n| f.strip_prefix(n))
            })
            .or_else(|| path.split_once("/git/refs/").map(|(_, r)| r))
            .unwrap_or("");
        let forced = self.fields.iter().any(|f| f == "force=true");
        let tag = path.contains("/repository/tags") || named.starts_with("tags/");
        let target = if tag {
            format!("refs/tags/{}", named.trim_start_matches("tags/"))
        } else {
            named.trim_start_matches("heads/").to_string()
        };
        let mut args = vec!["push", "origin"];
        args.extend(forced.then_some("--force"));
        args.extend(Some(target.as_str()).filter(|t| !t.is_empty()));
        plainly(VcsTool::Git, &args)
    }
}

/// The same for `curl` and `wget` to the address of a forge's API.
fn plain_form_of_curl(words: &[String]) -> Option<VcsInvocation> {
    let endpoint = words.iter().find(|w| {
        js_re!(r"^(?:https?://)?(?:api\.github\.com/|[^/]+/api/(?:v[34]/|graphql))").is_match(w)
    })?;
    let after = |re: &regex::Regex| {
        words.iter().enumerate().find_map(|(i, w)| {
            let found = re.captures(w)?;
            let glued = found.get(1).map_or("", |m| m.as_str());
            Some(if glued.is_empty() {
                words.get(i + 1).map_or("", String::as_str)
            } else {
                glued
            })
        })
    };
    let method = after(js_re!(
        r"^(?:-[a-zA-Z]*X|--request=?|--method=?)([A-Za-z]*)$"
    ));
    let body = after(js_re!(
        r"^(?:-[a-zA-Z]*[dFT]|--(?:data(?:-[a-z]+)?|json|form|upload-file|post-data|post-file|body-data|body-file)(?:=|$))(.*)$"
    ));
    // `-G` puts the data into the address of a read.
    if method.is_none() && words.iter().any(|w| w == "-G" || w == "--get") {
        return None;
    }
    let tool = if endpoint.contains("github") {
        VcsTool::Gh
    } else {
        VcsTool::Glab
    };
    let url = endpoint
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let (_, path) = url.split_once('/')?;
    ApiCall {
        method: method.map(str::to_ascii_uppercase),
        endpoint: path.to_string(),
        // The text of a GraphQL call is inside its JSON body.
        fields: body.iter().map(|b| format!("query={b}")).collect(),
        unseen: false,
    }
    .plain(tool)
}

// ── Commands inside commands ────────────────────────────────────────────────

/// The word of a `<<WORD` starting at `line[at..]`, and where the match ends.
fn heredoc_at(line: &str, at: usize) -> Option<(&str, usize)> {
    if at > 0 && line.as_bytes()[at - 1] == b'<' {
        return None;
    }
    let mut rest = line[at..].strip_prefix("<<")?;
    rest = rest.strip_prefix('-').unwrap_or(rest);
    if rest.starts_with('<') {
        return None;
    }
    rest = rest.trim_start_matches(js::is_space);
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"');
    if quote.is_some() {
        rest = &rest[1..];
    }
    if !rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let len = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(rest.len());
    let (name, mut after) = rest.split_at(len);
    if let Some(q) = quote {
        after = after.strip_prefix(q)?;
    }
    Some((name, line.len() - after.len()))
}

/// Remove heredoc bodies from the text and return them. The introducing line
/// stays. `<<<` is a herestring, not a heredoc.
pub fn take_heredocs(command: &str) -> (String, Vec<String>) {
    let mut out: Vec<&str> = Vec::new();
    let mut bodies = Vec::new();
    let mut pending: std::collections::VecDeque<&str> = Default::default();
    let mut body: Vec<&str> = Vec::new();
    for line in command.split('\n') {
        if let Some(&word) = pending.front() {
            if js::trim(line.trim_start_matches('\t')) == word {
                pending.pop_front();
                bodies.push(body.join("\n"));
                body.clear();
            } else {
                body.push(line);
            }
            continue;
        }
        out.push(line);
        let mut from = 0;
        while let Some(found) = line[from..].find("<<") {
            let at = from + found;
            match heredoc_at(line, at) {
                Some((name, end)) => {
                    pending.push_back(name);
                    from = end;
                }
                None => from = at + 1,
            }
        }
    }
    // An unterminated heredoc runs to the end of the command; it is still read.
    if !body.is_empty() {
        bodies.push(body.join("\n"));
    }
    (out.join("\n"), bodies)
}

/// Replace each `$(…)`, `<(…)`, `>(…)` and backtick span with a placeholder
/// and return their bodies. Single-quoted text is literal.
pub fn take_substitutions(command: &str) -> (String, Vec<String>) {
    let cs: Vec<char> = command.chars().collect();
    let slice = |a: usize, b: usize| -> String {
        let b = b.min(cs.len());
        cs[a.min(b)..b].iter().collect()
    };
    let mut text = String::new();
    let mut bodies = Vec::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if single {
            text.push(c);
            if c == '\'' {
                single = false;
            }
        } else if c == '\\' {
            text.push(c);
            text.extend(cs.get(i + 1));
            i += 1;
        } else if c == '\'' && !double {
            single = true;
            text.push(c);
        } else if c == '"' {
            double = !double;
            text.push(c);
        } else if cs.get(i + 1) == Some(&'(') && (c == '$' || (!double && (c == '<' || c == '>'))) {
            let end = closing_paren(&cs, i + 2);
            bodies.push(slice(i + 2, end));
            text.push_str(SUBST);
            i = end;
        } else if c == '`' {
            let mut j = i + 1;
            while j < cs.len() && cs[j] != '`' {
                j += if cs[j] == '\\' { 2 } else { 1 };
            }
            bodies.push(slice(i + 1, j));
            text.push_str(SUBST);
            i = j;
        } else {
            text.push(c);
        }
        i += 1;
    }
    (text, bodies)
}

/// Index of the `)` closing a `(` opened just before `from`; the end of the
/// string when unbalanced (the rest is then read as the body).
fn closing_paren(s: &[char], from: usize) -> usize {
    let mut depth = 1;
    let (mut single, mut double) = (false, false);
    let mut j = from;
    while j < s.len() {
        let c = s[j];
        if single {
            if c == '\'' {
                single = false;
            }
        } else if c == '\\' {
            j += 1;
        } else if c == '\'' && !double {
            single = true;
        } else if c == '"' {
            double = !double;
        } else if !double && c == '(' {
            depth += 1;
        } else if !double && c == ')' {
            depth -= 1;
            if depth == 0 {
                return j;
            }
        }
        j += 1;
    }
    s.len()
}
