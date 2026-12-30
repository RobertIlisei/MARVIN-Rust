//! MARVIN tool-use policy. Every tool call is classified before execution:
//! `auto` runs without prompting, `confirm` shows a card and waits, `deny`
//! never runs.
//!
//! Where the original throws on an input (so the call never runs), the answer
//! here is `deny`.

use crate::work;
use serde_json::Value;

use crate::destructive_forms::canonical_forms;
use crate::env::PolicyEnv;
use crate::js::{self, Unreadable, js_re};
use crate::protected_paths::protected_path_denial;
use crate::read_only_shell::{ReadScope, unproven_part};
use crate::supervisor_boundary::supervisor_boundary_denial;
use crate::vcs_command::vcs_invocations;

/// The tools the gate inspects, in the original's order.
pub const KNOWN_TOOL_NAMES: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "Read",
    "Grep",
    "Glob",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "NotebookEdit",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolPolicyClass {
    Auto,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ToolPolicyDecision {
    pub class: ToolPolicyClass,
    /// Why the decision was made (for display in the confirm card).
    pub reason: String,
}

fn decision(class: ToolPolicyClass, reason: impl Into<String>) -> ToolPolicyDecision {
    ToolPolicyDecision {
        class,
        reason: reason.into(),
    }
}

fn base_class(name: &str) -> Option<ToolPolicyClass> {
    match name {
        "Read" | "Grep" | "Glob" => Some(ToolPolicyClass::Auto),
        // The public internet is a confirm: injected text must not egress quietly.
        "WebFetch" | "WebSearch" | "Edit" | "Write" | "Bash" | "Task" | "Agent"
        | "NotebookEdit" => Some(ToolPolicyClass::Confirm),
        _ => None,
    }
}

/// The names that dispatch a subagent (`Task` was renamed `Agent`).
pub fn is_subagent_dispatch(name: &str) -> bool {
    name == "Task" || name == "Agent"
}

/// An unknown tool shaped like a dispatch is almost certainly the next rename.
pub fn looks_like_subagent_dispatch(name: &str, input: &Value) -> bool {
    !is_subagent_dispatch(name)
        && input
            .get("subagent_type")
            .and_then(Value::as_str)
            .is_some_and(|t| !t.is_empty())
}

/// Dispatched without a confirm. Adding one requires an ADR.
const SANCTIONED_SUBAGENT_TYPES: &[&str] = &[
    "scout",
    "advisor",
    "general-purpose",
    "graph-extractor",
    "Explore",
    "Plan",
    "implementer",
];

/// A trailing single `&` (not `&&`, not `&>`), or `nohup` / `setsid` /
/// `disown` anywhere (ADR-0038).
fn shell_background(cmd: &str) -> bool {
    js_re!(r"(?:\A|[^&>])&[ \t]*(?:\z|[\n\r\x{2028}\x{2029}#])|\bnohup\b|\bsetsid\b|\bdisown\b")
        .is_match(cmd)
}

/// Outward-facing publish / release commands (ADR-0077): not recoverable.
fn publish_hard_deny() -> [&'static regex::Regex; 9] {
    [
        js_re!(r#"\b(gh|glab)\s+release\s+(create|edit|upload|delete)\b"#),
        js_re!(r#"\b(npm|pnpm|yarn|bun)\s+publish\b"#),
        js_re!(r#"\bcargo\s+publish\b"#),
        js_re!(r#"\b(twine\s+upload|python\s+-m\s+twine\s+upload)\b"#),
        js_re!(r#"\bdocker\s+push\b"#),
        js_re!(r#"\bgit\s+push\s+.*--tags\b"#),
        js_re!(r#"\bgit\s+push\s+\S+\s+(refs\/tags\/|v?\d+\.\d+)"#),
        js_re!(r#"\bgit\s+push\b[^\n;|&]*(?:[\s:]refs\/tags\/|\s--follow-tags\b|\stag\s+\S)"#),
        js_re!(r#"\bgh\s+workflow\s+run\s+.*release\b"#),
    ]
}

/// Killing processes by name or pattern (ADR-0110): other tabs run here too.
fn process_kill_by_pattern() -> [&'static regex::Regex; 4] {
    [
        js_re!(r#"\bpkill\b"#),
        js_re!(r#"\bkillall\b"#),
        js_re!(r#"\bkill\b[^|;&\n]*[$`(]\s*\(?\s*(pgrep|pidof|lsof)\b"#),
        js_re!(r#"\b(pgrep|pidof|lsof)\b[^\n]*\|\s*xargs\s+(-\S+\s+)*kill\b"#),
    ]
}

/// The destructive table; the flag says the original matches it ignoring case.
fn bash_hard_deny() -> [(&'static regex::Regex, bool); 16] {
    [
        (js_re!(r#"\brm\s+-[rR]f?\s+\/"#), false),
        (js_re!(r#"\brm\s+-[rR]f?\s+\$HOME(\b|\/)"#), false),
        (js_re!(r#"\brm\s+-[rR]f?\s+~(\/|\s|$)"#), false),
        (js_re!(r#"\brm\s+-[rR]f?\s+\.\.(\/|\s|$)"#), false),
        (js_re!(r#"\brm\s+-[rR]f?\s+(\*|\.\*)"#), false),
        (js_re!(r#"\bgit\s+push\s+.*--force\b"#), false),
        (js_re!(r#"\bgit\s+push\s+.*-f\b"#), false),
        (js_re!(r#"\bgit\s+push\b[^\n;|&]*\s\+\S"#), false),
        (js_re!(r#"\bgit\s+push\b[^\n;|&]*\s--mirror\b"#), false),
        (js_re!(r#"\bgit\s+reset\s+--hard\b"#), false),
        (js_re!(r#"\bgit\s+checkout\s+--\s"#), false),
        (js_re!(r#"\bgit\s+clean\s+-[fdx]"#), false),
        (js_re!(r#"\bdrop\s+(database|table|schema)\b"#), true),
        (js_re!(r#"\bchown\s+-R\s+\/"#), false),
        (js_re!(r#"\bchmod\s+-R\s+777\b"#), false),
        (js_re!(r#"\b(curl|wget)\s+.+\|\s*(sh|bash|zsh)\b"#), false),
    ]
}

/// Where the first rule of the table that matches `probe` starts.
fn hard_deny_at(probe: &str) -> Option<usize> {
    let mut lower = None;
    bash_hard_deny().iter().find_map(|(re, fold)| {
        let text = if *fold {
            lower
                .get_or_insert_with(|| probe.to_ascii_lowercase())
                .as_str()
        } else {
            probe
        };
        re.find(text).map(|m| m.start())
    })
}

const HARD_RESET_INSTEAD: &str = " Instead: `git merge --abort` (or `rebase` / `cherry-pick --abort`) for a stuck merge, `git stash push -m <name>` to set all changes aside (every tab sees one stash list), `git restore --staged --worktree <path>` to drop the ones you name, `git switch <branch>` or `git reset --keep <commit>` to move.";

fn is_test_file(path: &str) -> bool {
    js_re!(r#"(^|[/\\])(tests?|__tests__|spec|specs)[/\\]|\.(test|spec)\.[cm]?[jt]sx?$|(^|[/\\])test_[^/\\]+\.py$|[^/\\]+_test\.(py|go|rb)$|Tests?\.swift$"#).is_match(path)
}

/// Markers that disable a test outright.
fn disables_a_test(src: &str) -> bool {
    js_re!(r#"\b(?:it|test|describe|context|suite|bench)\s*\.\s*(?:skip|only|todo|failing|skipIf|concurrent\s*\.\s*skip)\b|\bx(?:it|test|describe)\s*\(|@(?:Ignore|Disabled)\b|\bt\.Skip\(|\bpytest\.mark\.(?:skip|xfail)\b|\bunittest\.skip\b"#).is_match(src)
}

fn count_assertions(src: &str) -> usize {
    js_re!(r#"\bexpect\s*\(|\bassert(?:\b|_)|\bXCTAssert\w*\s*\(|\bshould\s*\.|\.to\s*\.\s*(?:equal|be)\b"#).find_iter(src).count()
}

/// A line that asserts, commented out rather than deleted.
fn comments_out_an_assertion(src: &str) -> bool {
    js_re!(r"(?:\A|[\n\r\x{2028}\x{2029}])[ \t]*(?://|#|\*|--)[ \t]*(?:expect\s*\(|assert\b|XCTAssert\w*\s*\()").is_match(src)
}

/// Test-weakening guard (ADR-0077): only shapes that are unambiguously weakening.
fn test_weakening_denial(name: &str, input: &Value) -> Option<ToolPolicyDecision> {
    let text = |key: &str| input.get(key).and_then(Value::as_str);
    let file_path = text("file_path").unwrap_or("");
    if file_path.is_empty() || !is_test_file(file_path) {
        return None;
    }
    let before = text("old_string").unwrap_or("");
    let after = text("new_string").or_else(|| text("content")).unwrap_or("");
    if after.is_empty() && before.is_empty() {
        return None;
    }
    let steer = " Fix the code under test, or explain to the user why the test itself is wrong and let them make the call. If the test is genuinely obsolete, say so and ask — do not disable it silently.";

    if disables_a_test(after) && !disables_a_test(before) {
        return Some(decision(
            ToolPolicyClass::Deny,
            format!(
                "Refused (ADR-0077): this {name} introduces a test-disable marker \
                 (.skip / .only / .todo / xit / @Disabled) into {file_path}. \
                 Disabling a test makes the suite green without making the code correct.{steer}"
            ),
        ));
    }
    if comments_out_an_assertion(after) && !comments_out_an_assertion(before) {
        return Some(decision(
            ToolPolicyClass::Deny,
            format!(
                "Refused (ADR-0077): this {name} comments out an assertion in \
                 {file_path}. A commented assertion is a deleted assertion that still \
                 looks like coverage.{steer}"
            ),
        ));
    }
    // Only meaningful for Edit, where `old_string` gives the before-state.
    if name == "Edit" && !before.is_empty() {
        let had = count_assertions(before);
        if had > 0 && count_assertions(after) == 0 {
            return Some(decision(
                ToolPolicyClass::Deny,
                format!(
                    "Refused (ADR-0077): this Edit removes all {had} assertion(s) from \
                     the region it touches in {file_path}, leaving a test that cannot \
                     fail.{steer}"
                ),
            ));
        }
    }
    None
}

/// Classify one call of a tool the gate inspects. With `reads`, a command
/// proven to only read inside them is `auto` (ADR-0030).
pub fn tool_policy(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    reads: Option<ReadScope>,
) -> ToolPolicyDecision {
    try_tool_policy(env, name, input, reads)
        .unwrap_or_else(|e| decision(ToolPolicyClass::Deny, e.to_string()))
}

/// [`tool_policy`], keeping apart the calls on which the original throws.
pub(crate) fn try_tool_policy(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    reads: Option<ReadScope>,
) -> Result<ToolPolicyDecision, Unreadable> {
    work::classifying(|| {
        let judged = decide_tool(env, name, input, reads)?;
        Ok(
            if work::out_of_work() && judged.class != ToolPolicyClass::Deny {
                decision(ToolPolicyClass::Deny, work::TOO_MUCH_TO_READ)
            } else {
                judged
            },
        )
    })
}

fn decide_tool(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    reads: Option<ReadScope>,
) -> Result<ToolPolicyDecision, Unreadable> {
    // ADR-0127 — first, so nothing below can auto-allow a side door.
    let here = reads.map(|r| PolicyEnv {
        cwd: r.cwd.into(),
        ..env.clone()
    });
    if let Some(side_door) = supervisor_boundary_denial(here.as_ref().unwrap_or(env), name, input) {
        return Ok(side_door);
    }
    // The original reads a property of the input here, which throws without one.
    let reads_input = matches!(
        name,
        "Bash" | "Task" | "Agent" | "Edit" | "Write" | "NotebookEdit"
    );
    if input.is_null() && reads_input {
        return Err(Unreadable);
    }
    if name == "Bash" {
        return bash_policy(env, input, reads);
    }
    if is_subagent_dispatch(name) || looks_like_subagent_dispatch(name, input) {
        let sub = input
            .get("subagent_type")
            .and_then(Value::as_str)
            .unwrap_or("");
        // An advisor consult gates the work, so it must opt in to the
        // foreground: an omitted `run_in_background` means background.
        if sub == "advisor" && input.get("run_in_background") != Some(&Value::Bool(false)) {
            return Ok(decision(
                ToolPolicyClass::Deny,
                "An advisor consult must run in the FOREGROUND: it gates the work that follows, and a backgrounded dispatch returns a launch receipt rather than a verdict. Since Claude Code v2.1.198 an omitted run_in_background means BACKGROUND, so pass run_in_background: false explicitly and wait for the critique.",
            ));
        }
        if !sub.is_empty() && SANCTIONED_SUBAGENT_TYPES.contains(&sub) {
            return Ok(decision(
                ToolPolicyClass::Auto,
                format!("Sanctioned subagent ({sub})."),
            ));
        }
        let reason = if sub.is_empty() {
            format!("Bare {name} call without subagent_type — confirm before dispatch.")
        } else {
            format!("Unknown subagent_type \"{sub}\" — confirm before dispatch.")
        };
        return Ok(decision(ToolPolicyClass::Confirm, reason));
    }
    if matches!(name, "Edit" | "Write" | "NotebookEdit")
        && let Some(weakening) = test_weakening_denial(name, input)
    {
        return Ok(weakening);
    }
    Ok(match base_class(name) {
        Some(ToolPolicyClass::Auto) => decision(
            ToolPolicyClass::Auto,
            format!("{name} is a read-only tool."),
        ),
        Some(ToolPolicyClass::Confirm) => decision(
            ToolPolicyClass::Confirm,
            format!("{name} mutates files — confirm required."),
        ),
        // A name the gate does not inspect has no class in the original.
        _ => decision(ToolPolicyClass::Deny, format!("{name} is not permitted.")),
    })
}

fn bash_policy(
    env: &PolicyEnv,
    input: &Value,
    reads: Option<ReadScope>,
) -> Result<ToolPolicyDecision, Unreadable> {
    let deny = |reason: String| Ok(decision(ToolPolicyClass::Deny, reason));
    // Background Bash is hard-denied (ADR-0032): nothing re-invokes the turn.
    if input.get("run_in_background") == Some(&Value::Bool(true)) {
        return deny("Background Bash is disabled (ADR-0032): the SDK's run_in_background expects you to poll within the same turn. For a job that outlives the turn, use the `run_background_job` tool — it spawns a tracked process and starts a REAL follow-up turn when the job exits (ADR-0038).".into());
    }
    let cmd = js::trim(input.get("command").and_then(Value::as_str).unwrap_or(""));
    if shell_background(cmd) {
        return deny("Shell backgrounding (`&` / nohup / setsid / disown) is disabled (ADR-0038): a detached process is orphaned — nothing fires a turn when it finishes, so you'd never hear back. Use the `run_background_job` tool instead — it tracks the process and starts a real follow-up turn on exit. For a short command, run it foreground.".into());
    }
    // A command proven to only read this session's files. Ahead of the text
    // patterns below, which would refuse a search for what they look for.
    let scope = reads.unwrap_or_else(|| ReadScope::no_session(&env.home, &env.data_dir));
    let Some(unproven) = unproven_part(cmd, scope)? else {
        return Ok(decision(
            ToolPolicyClass::Auto,
            "Reads files of this project only.",
        ));
    };
    // Each git / gh / glab invocation is also matched in its canonical form.
    let invocations = vcs_invocations(cmd)?;
    let probes: Vec<&str> = std::iter::once(cmd)
        .chain(invocations.iter().map(|i| i.line.as_str()))
        .collect();
    let mut destructive: Option<String> = probes.iter().find_map(|probe| {
        hard_deny_at(probe)
            .map(|at| js::trim(probe[at..].split('\n').next().unwrap_or("")).to_string())
    });
    // The table matches one spelling each; read every other one the same way.
    if destructive.is_none() {
        destructive = canonical_forms(cmd, &env.home)?
            .into_iter()
            .find(|f| hard_deny_at(&f.line).is_some())
            .map(|f| f.stage.to_string());
    }
    if let Some(destructive) = destructive {
        // Name the fragment: a compound command shows truncated in the chat row.
        let instead = if js_re!(r"\breset\b.*--h").is_match(&destructive) {
            HARD_RESET_INSTEAD
        } else {
            ""
        };
        let fragment = js::head16(js::trim(&destructive), 80);
        return deny(format!(
            "Matches a hard-deny pattern (destructive): `{fragment}`.{instead}"
        ));
    }
    // The other ways to lose what `rm -rf ~` would.
    if let Some(protected) = protected_path_denial(cmd, &env.home)? {
        return deny(protected);
    }
    if process_kill_by_pattern().iter().any(|r| r.is_match(cmd)) {
        return deny("Refused (ADR-0110): killing processes by name or pattern (`pkill`, `killall`, `kill $(pgrep …)`, `lsof … | xargs kill`) also hits other sessions' processes and the user's own dev servers on this machine. Stop only what you started, by its exact PID (the `run_background_job` result gives it): `kill <pid>`. If something else holds a port you need, use another port or tell the user.".into());
    }
    // ADR-0077 — `auto` strategy bypasses `confirm`, so publish is a deny.
    if probes
        .iter()
        .any(|p| publish_hard_deny().iter().any(|r| r.is_match(p)))
    {
        return deny("Refused (ADR-0077): this publishes an artefact outside the machine (release, package registry, container registry, or a tag push that triggers the release workflow). That cannot be undone once caches and mirrors have it, and the default `auto` strategy would run it with no human in the loop. Tell the user the exact command and let them run it.".into());
    }
    Ok(decision(
        ToolPolicyClass::Confirm,
        format!(
            "Not proven to be read-only, at `{}`: {}. Put options before file names and name files inside the project; the Read, Grep and Glob tools need no card.",
            unproven.at, unproven.why
        ),
    ))
}

// ── External MCP server classification (ADR-0045, ADR-0053) ─────────────────

/// MARVIN's trusted in-process MCP servers. Keep in lockstep with the servers
/// the executor registers.
const TRUSTED_INPROCESS_MCP_PREFIXES: &[&str] = &[
    "mcp__marvin-graph__",
    "mcp__marvin-memory__",
    "mcp__marvin-backlog__",
    "mcp__marvin-control__",
    "mcp__marvin-obsidian__",
];
/// Trusted-server tools that still need consent (ADR-0089): `obsidian_init`
/// writes into the user's repository.
const TRUSTED_MCP_CONFIRM_EXCEPTIONS: &[&str] = &["mcp__marvin-obsidian__obsidian_init"];

/// Where the SDK says an `mcp__*` tool's server came from. Only `"sdk"` means
/// an in-process server this host registered.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpProvenance {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: String,
}

const CONTROL_PREFIX: &str = "mcp__marvin-control__";

/// Does this `worktree_remove` throw away a checkout's work? Anything but an
/// absent, null or `false` `force` counts: a string or a number must not read
/// as harmless.
pub fn discards_work(name: &str, input: &Value) -> bool {
    name.strip_prefix(CONTROL_PREFIX) == Some("worktree_remove")
        && input
            .get("force")
            .is_some_and(|f| !f.is_null() && *f != Value::Bool(false))
}

/// What a `marvin-control` tool changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Changes {
    Nothing,
    /// Starts or stops something that outlives the call: the main loop's alone.
    /// A read-only turn's job is still judged by the command it runs.
    Session,
    /// The main tree or a checkout.
    Tree,
}

/// A closed table: a tool that is not in it is refused to a helper and to a
/// read-only turn.
const CONTROL_TOOLS: &[(&str, Changes)] = &[
    ("list_wakeups", Changes::Nothing),
    ("list_background_jobs", Changes::Nothing),
    ("worktree_list", Changes::Nothing),
    ("schedule_wakeup", Changes::Session),
    ("run_background_job", Changes::Session),
    ("cancel_wakeup", Changes::Session),
    ("cancel_background_job", Changes::Session),
    ("worktree_create", Changes::Tree),
    ("worktree_merge", Changes::Tree),
    ("worktree_sweep", Changes::Tree),
    ("worktree_remove", Changes::Tree),
];

/// Does this `marvin-control` tool change a checkout? One that is not in the
/// table does.
pub fn changes_a_tree(name: &str) -> bool {
    name.strip_prefix(CONTROL_PREFIX).is_some_and(|tool| {
        let known = CONTROL_TOOLS.iter().find(|(t, _)| *t == tool);
        known.is_none_or(|&(_, changes)| changes == Changes::Tree)
    })
}

/// The other servers' tools that write the project's `.marvin/` records. The
/// graph's own writes stay under `graphify-out/`, which ADR-0058 gives helpers.
const RECORD_WRITES: &[&str] = &[
    "mcp__marvin-memory__remember",
    "mcp__marvin-backlog__backlog_add",
    "mcp__marvin-backlog__backlog_resolve",
    "mcp__marvin-backlog__backlog_update",
    "mcp__marvin-backlog__backlog_claim",
];

/// Why a helper (any call with an `agent_id`, an implementer included) or a
/// read-only turn may not use this MARVIN tool. They run without a card, so
/// Golden Rule 1 / ADR-0030 has to be said here.
pub fn marvin_tool_refusal(name: &str, agent_id: Option<&str>, read_only: bool) -> Option<String> {
    let helper = agent_id.filter(|a| !a.is_empty());
    let who = match helper {
        Some(id) => format!("Sub-agent ({id})"),
        None if read_only => "A read-only turn (Ask / Plan)".to_string(),
        None => return None,
    };
    if let Some(tool) = name.strip_prefix(CONTROL_PREFIX) {
        let changes = CONTROL_TOOLS
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|&(_, c)| c);
        if changes == Some(Changes::Nothing)
            || (changes == Some(Changes::Session) && helper.is_none())
        {
            return None;
        }
        let why = if changes == Some(Changes::Session) {
            "sub-agents are read-only and start or stop nothing that outlives them"
        } else {
            "it changes the workspace"
        };
        return Some(format!(
            "{who} may not call {name}: {why}. That belongs to the main loop (ADR-0030)."
        ));
    }
    (helper.is_some() && RECORD_WRITES.contains(&name)).then(|| {
        format!(
            "{who} may not call {name}: it writes the project's records, and sub-agents are read-only (ADR-0030). Put it in your report; the main loop writes it."
        )
    })
}

/// The card for a forced worktree removal: which tree, and what goes (`loses`,
/// from git, is the engine's to ask).
pub fn forced_removal_reason(input: &Value, loses: &str) -> String {
    let slug = js::to_string(input.get("slug"));
    format!("Remove the worktree `{slug}` with force? {loses}")
}

/// True when `name` sits under one of MARVIN's server prefixes. Says nothing
/// about trust on its own.
pub fn is_trusted_mcp_name(name: &str) -> bool {
    TRUSTED_INPROCESS_MCP_PREFIXES
        .iter()
        .any(|p| name.starts_with(p))
}

pub const PLAYWRIGHT_SERVER_KEY: &str = "playwright";

/// Would a server of this name read as one of MARVIN's, whatever its letter
/// case? `marvin-` is reserved as a whole. The program puts `__` after a
/// server's name, so a name may not bring one along behind an own name.
pub fn is_own_server_name(name: &str) -> bool {
    let name = name.to_lowercase();
    let first = name.split("__").next().unwrap_or_default();
    first == PLAYWRIGHT_SERVER_KEY || first.starts_with("marvin-")
}

const SUPERVISE_PREFIX: &str = "mcp__marvin-supervise__";
const PLAYWRIGHT_PREFIX: &str = "mcp__playwright__";
/// Observational — the only browser tools a read-only subagent gets.
const PLAYWRIGHT_AUTO: &[&str] = &[
    "browser_snapshot",
    "browser_take_screenshot",
    "browser_console_messages",
    "browser_network_requests",
    "browser_wait_for",
    "browser_tabs",
];
/// Arbitrary host-code execution.
const PLAYWRIGHT_DENY: &[&str] = &["browser_run_code_unsafe"];

/// `None` for MARVIN's own servers and for a non-MCP name; the ladder for
/// every other `mcp__*` tool.
pub fn mcp_tool_policy(name: &str, provenance: Option<&McpProvenance>) -> Option<ToolPolicyClass> {
    if !name.starts_with("mcp__") {
        return None;
    }
    // The supervisor's verbs are refused in any turn this gate classifies.
    if name.starts_with(SUPERVISE_PREFIX) {
        return Some(ToolPolicyClass::Deny);
    }
    // Absent provenance keeps the name-based allow (ADR-0117).
    if is_trusted_mcp_name(name) {
        if provenance.is_some_and(|p| p.source != "sdk") {
            return Some(ToolPolicyClass::Confirm);
        }
        return TRUSTED_MCP_CONFIRM_EXCEPTIONS
            .contains(&name)
            .then_some(ToolPolicyClass::Confirm);
    }
    if let Some(tool) = name.strip_prefix(PLAYWRIGHT_PREFIX) {
        // MARVIN names its browser server on the command line. One of that name
        // in the user's own settings is a server like any other.
        let own = |p: &McpProvenance| matches!(p.source.as_str(), "dynamic" | "sdk");
        if provenance.is_some_and(|p| !own(p)) {
            return Some(if PLAYWRIGHT_DENY.contains(&tool) {
                ToolPolicyClass::Deny
            } else {
                ToolPolicyClass::Confirm
            });
        }
        if PLAYWRIGHT_DENY.contains(&tool) {
            return Some(ToolPolicyClass::Deny);
        }
        if PLAYWRIGHT_AUTO.contains(&tool) {
            return Some(ToolPolicyClass::Auto);
        }
        return Some(ToolPolicyClass::Confirm);
    }
    Some(ToolPolicyClass::Confirm)
}
