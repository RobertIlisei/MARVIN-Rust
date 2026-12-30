//! The permission gate: `classify_tool_call` and the rules only it uses, from
//! the runtime's SDK runner. Pure: telemetry lines come back in the decision
//! for the caller to log.

use crate::work;
use std::cell::OnceCell;
use std::collections::HashSet;

use serde_json::{Value, json};

use crate::containment::{Decision, implementer_worktree_policy};
use crate::env::PolicyEnv;
use crate::js::{Unreadable, js_re};
use crate::paths::{PathAt, fold_name, lexical_path, namings, physical_path};
use crate::policy::{
    KNOWN_TOOL_NAMES, McpProvenance, ToolPolicyClass, changes_a_tree, discards_work,
    is_subagent_dispatch, is_trusted_mcp_name, looks_like_subagent_dispatch, marvin_tool_refusal,
    mcp_tool_policy, try_tool_policy,
};
use crate::read_only_shell::ReadScope;
use crate::shell_writes::shell_writes;

/// Built-ins that run a shell command: their `command` meets the Bash rules.
pub const SHELL_BUILTIN_TOOLS: &[&str] = &["Monitor", "PowerShell"];
/// Built-ins that reach beyond the turn: confirmed in the main loop.
pub const OUTWARD_BUILTIN_TOOLS: &[&str] = &[
    "Workflow",
    "RemoteTrigger",
    "CronCreate",
    "CronDelete",
    "PushNotification",
    "Artifact",
    "ClaudeDesign",
    "SendUserFile",
    "SendFeedback",
    "ShareOnboardingGuide",
    "SavePlugin",
    "PublishPlugin",
    "SendToProject",
    "CodeHost",
    "McpEvents",
];
/// Built-ins that read, plan, track or talk to the user or the turn's agents.
pub const HARMLESS_BUILTIN_TOOLS: &[&str] = &[
    "AskUserQuestion",
    "CronList",
    "EndConversation",
    "EnterPlanMode",
    "ExitPlanMode",
    "ListMcpResourcesTool",
    "LSP",
    "McpTaskCheck",
    "OfferChromeSetup",
    "Projects",
    "propose_skills",
    "ProposeGoal",
    "SetGoal",
    "ReadMcpResourceDirTool",
    "ReadMcpResourceTool",
    "ReadNotifications",
    "ReportFindings",
    "SendMessage",
    "SendToProjectContext",
    "SendUserMessage",
    "ShowOnboardingRolePicker",
    "Skill",
    "SubagentHandback",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "WaitForMcpServers",
];
/// Removed from every main session's tool surface.
pub const MAIN_DISALLOWED_TOOLS: &[&str] = &[
    "ScheduleWakeup",
    "EnterWorktree",
    "ExitWorktree",
    // It lists the user's other sessions, which a turn may not write to.
    "ListAgents",
    // Claude 2.1.354 offers it at times. It is called with empty input and is
    // not documented.
    "Yield",
];

/// The answer to a call of one that comes all the same: never a card, and with
/// the way to go on.
fn not_offered(name: &str, in_agent: bool, read_only: bool) -> String {
    let instead = match name {
        "ListAgents" => {
            "A turn cannot list or write to the user's other sessions. Go on without it."
        }
        "EnterWorktree" | "ExitWorktree" if in_agent || read_only => {
            "Stay in the checkout you have."
        }
        "EnterWorktree" | "ExitWorktree" => {
            "This tab stays in the checkout it has. For an implementer's own worktree, call mcp__marvin-control__worktree_create."
        }
        _ if in_agent => "Do not wait. Go on with your work, or finish with your report.",
        _ => {
            "Go on with your work, or end your turn with what you have. To be called back at a set time, call mcp__marvin-control__schedule_wakeup. For a command that takes long, call mcp__marvin-control__run_background_job: its end starts a new turn."
        }
    };
    format!("{name} is not offered in MARVIN, so it was not run. {instead}")
}

/// A built-in no list here names, so no rule says what it may do. The user
/// decides on each call, in every permission mode.
pub fn is_unknown_tool(name: &str) -> bool {
    !name.starts_with("mcp__")
        && ![
            KNOWN_TOOL_NAMES,
            SHELL_BUILTIN_TOOLS,
            OUTWARD_BUILTIN_TOOLS,
            HARMLESS_BUILTIN_TOOLS,
            MAIN_DISALLOWED_TOOLS,
        ]
        .iter()
        .any(|list| list.contains(&name))
}

/// The card of a call to one.
pub fn unknown_tool_reason(name: &str) -> String {
    format!("MARVIN does not know the tool {name}, so no rule says what it may do.")
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ClassifyOptions<'a> {
    /// The SDK's `agentID`: present iff the call comes from a sub-agent.
    pub agent_id: Option<&'a str>,
    /// Ask mode: the whole turn is read-only.
    pub read_only: bool,
    /// ADR-0081 — the worktree an implementer subagent is bound to.
    pub worktree: Option<&'a str>,
    /// The project root, for relative targets in the worktree check.
    pub work_dir: Option<&'a str>,
    /// ADR-0117 — the SDK's provenance for an `mcp__*` call.
    pub mcp_server: Option<&'a McpProvenance>,
    /// ADR-0030 addendum — a command proven to only read inside these runs
    /// without asking.
    pub reads: Option<SessionDirs<'a>>,
}

/// The session's directory and the project root.
#[derive(Debug, Clone, Copy)]
pub struct SessionDirs<'a> {
    pub cwd: &'a str,
    pub project: &'a str,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct GateDecision {
    pub decision: Decision,
    pub reason: String,
    #[serde(rename = "updatedInput", skip_serializing_if = "Option::is_none")]
    pub updated_input: Option<Value>,
    /// Telemetry records the original logs, without their `at` time.
    #[serde(skip)]
    pub telemetry: Vec<Value>,
}

fn decide(decision: Decision, reason: impl Into<String>) -> GateDecision {
    GateDecision {
        decision,
        reason: reason.into(),
        updated_input: None,
        telemetry: Vec::new(),
    }
}

/// Bash operators / commands that change a file mentioned in the command.
fn bash_mutating_ops(command: &str) -> bool {
    js_re!(r"(?:>>?|\btee\b|\bsed\s+-i\b|\brm\b|\bmv\b|\bcp\b|\btruncate\b)").is_match(command)
}

fn str_of<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

/// Output dropped: `2>/dev/null`, `2>&1` write nothing.
fn without_dropped_output(command: &str) -> String {
    let dropped = js_re!(r"(?:\d|&)?>>?\s*/dev/null|\d?>&[\d-]");
    let mut out = String::with_capacity(command.len());
    let mut kept = 0;
    let mut from = 0;
    while let Some(m) = dropped.find_at(command, from) {
        let goes_on = command[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || "_./-".contains(c));
        if goes_on {
            from = m.start() + 1;
            continue;
        }
        out.push_str(&command[kept..m.start()]);
        out.push(' ');
        kept = m.end();
        from = m.end();
    }
    out.push_str(&command[kept..]);
    out
}

/// Every name of every file a command writes, read once for the protected paths
/// one decision asks about one after another.
type Written = OnceCell<Result<Vec<String>, Unreadable>>;

fn names_written(env: &PolicyEnv, command: &str) -> Result<Vec<String>, Unreadable> {
    let writes = shell_writes(command, PathAt::new(&env.home, Some(".")))?;
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for path in writes.into_iter().filter_map(|w| w.path) {
        if seen.insert(path.clone()) {
            names.extend(namings(&path));
        }
    }
    Ok(names)
}

/// An edit whose target matches, or a Bash command that names such a path next
/// to a mutating op, or writes a file that does. `matches` sees lower case,
/// and every way the path can be read.
fn mutates_protected_path(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    written: &Written,
    matches: impl Fn(&str) -> bool,
) -> Result<bool, Unreadable> {
    if matches!(name, "Edit" | "Write" | "NotebookEdit") {
        let target = str_of(input, "file_path")
            .or_else(|| str_of(input, "notebook_path"))
            .unwrap_or("");
        return Ok(!target.is_empty() && namings(target).iter().any(|p| matches(p)));
    }
    let Some(command) = str_of(input, "command").filter(|_| name == "Bash") else {
        return Ok(false);
    };
    let tidy = js_re!(r"/{2,}").replace_all(command, "/");
    let tidy = fold_name(&js_re!(r"/(?:\./)+").replace_all(&tidy, "/"));
    if matches(&tidy) && bash_mutating_ops(&without_dropped_output(command)) {
        return Ok(true);
    }
    // …and each file the command writes, so `cd .marvin && echo x > memory.md`
    // is seen.
    let names = written.get_or_init(|| names_written(env, command));
    Ok(names.as_ref().map_err(|e| *e)?.iter().any(|p| matches(p)))
}

/// A file write under `graphify-out/` that is not a canonical artifact
/// (ADR-0058). `work_dir` resolves a relative target.
pub fn writes_under_graph_out(name: &str, input: &Value, work_dir: Option<&str>) -> bool {
    if !matches!(name, "Write" | "Edit" | "NotebookEdit") {
        return false;
    }
    let target = str_of(input, "file_path")
        .or_else(|| str_of(input, "notebook_path"))
        .unwrap_or("");
    if target.is_empty() {
        return false;
    }
    let full = match work_dir.filter(|w| !w.is_empty()) {
        Some(dir) if !target.starts_with('/') => format!("{dir}/{target}"),
        _ => target.to_string(),
    };
    // Under `graphify-out/` however it is read, and never a canonical file in
    // any case.
    let lexical = lexical_path(&full);
    let readings = [
        physical_path(&lexical, false),
        physical_path(&full, false),
        Some(lexical),
    ];
    readings.iter().all(|p| {
        p.as_deref().is_some_and(|p| {
            js_re!(r"(^|/)graphify-out/").is_match(p)
                && !js_re!(r"(^|/)graphify-out/(?:.*/)?(?:graph\.json$|memory/)")
                    .is_match(&fold_name(p))
        })
    })
}

/// Rewrite a `general-purpose` graph-extraction dispatch to `graph-extractor`.
/// `Ok(None)` leaves the dispatch untouched.
pub fn remap_graph_extraction_dispatch(
    tool_name: &str,
    input: &Value,
) -> Result<Option<Value>, Unreadable> {
    if !is_subagent_dispatch(tool_name) {
        return Ok(None);
    }
    // The original reads a property of the input here, which throws without one.
    if input.is_null() {
        return Err(Unreadable);
    }
    if str_of(input, "subagent_type") != Some("general-purpose") {
        return Ok(None);
    }
    let brief = ["prompt", "description"]
        .iter()
        .filter_map(|k| str_of(input, k))
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    if !js_re!(r"(^|/|`|\s)graphify-out/").is_match(&brief)
        || !js_re!(r"\b(extract\w*|chunk\w*|nodes|edges|hyperedges|semantic)\b").is_match(&brief)
    {
        return Ok(None);
    }
    Ok(input.as_object().map(|fields| {
        let mut out = fields.clone();
        out.insert(
            "subagent_type".into(),
            Value::String("graph-extractor".into()),
        );
        Value::Object(out)
    }))
}

/// Does this call change the workspace? A short read-only list for Bash.
pub fn is_mutating_tool_call(tool_name: &str, input: &Value) -> bool {
    if matches!(tool_name, "Edit" | "Write" | "NotebookEdit" | "MultiEdit") {
        return true;
    }
    if tool_name != "Bash" {
        return false;
    }
    let cmd = str_of(input, "command").unwrap_or("");
    cmd.is_empty()
        || !js_re!(r"^\s*(git\s+(status|log|diff|show|branch|rev-parse)|ls|cat|head|tail|grep|rg|find|wc|pwd|echo|which|stat|file|du|df)\b").is_match(cmd)
}

/// Of the tools that are neither edits nor `Bash`: can this one change something
/// that a call cut off in the middle would leave half done? One that nobody
/// knows can.
pub fn may_change_something(tool_name: &str, server: Option<&McpProvenance>) -> bool {
    if tool_name.starts_with("mcp__") {
        return match mcp_tool_policy(tool_name, server) {
            Some(class) => class != ToolPolicyClass::Auto,
            None => changes_a_tree(tool_name),
        };
    }
    is_unknown_tool(tool_name)
        || SHELL_BUILTIN_TOOLS.contains(&tool_name)
        || OUTWARD_BUILTIN_TOOLS.contains(&tool_name)
}

/// True for the posture that skips the containment confirms.
pub fn skips_containment_confirms(strategy: &str) -> bool {
    strategy == "full"
}

/// Maps a tool call to allow / confirm / deny.
pub fn classify_tool_call(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    opts: &ClassifyOptions,
) -> GateDecision {
    let mut telemetry = Vec::new();
    // One budget for every reader this call asks.
    let mut out = work::classifying(|| classify(env, name, input, opts, &mut telemetry));
    out.telemetry = telemetry;
    out
}

fn classify(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
    opts: &ClassifyOptions,
    telemetry: &mut Vec<Value>,
) -> GateDecision {
    let agent_id = opts.agent_id.filter(|a| !a.is_empty());
    // Ahead of everything: MARVIN's own tools are otherwise allowed by name.
    if let Some(refused) = marvin_tool_refusal(name, agent_id, opts.read_only) {
        return decide(Decision::Deny, refused);
    }
    if MAIN_DISALLOWED_TOOLS.contains(&name) {
        return decide(
            Decision::Deny,
            not_offered(name, agent_id.is_some(), opts.read_only),
        );
    }
    let dispatch_shaped = looks_like_subagent_dispatch(name, input);
    // RENAME CANARY (ADR-0088): an unknown tool taking `subagent_type`.
    if dispatch_shaped {
        telemetry.push(json!({
            "kind": "gate.unknown_dispatch_tool",
            "tool": name,
            "subagentType": str_of(input, "subagent_type"),
            "note": "tool takes subagent_type but is not in SUBAGENT_DISPATCH_TOOLS — likely a rename (ADR-0079/0088)",
        }));
    }

    // The original reads the input of these tools, and throws without one.
    let shell_builtin = SHELL_BUILTIN_TOOLS.contains(&name);
    if input.is_null()
        && (shell_builtin
            || matches!(
                name,
                "Bash" | "Task" | "Agent" | "Edit" | "Write" | "NotebookEdit"
            )
            || name == "mcp__marvin-control__worktree_remove")
    {
        return decide(Decision::Deny, Unreadable.to_string());
    }

    // A built-in that runs a shell command is a Bash call under another name.
    if shell_builtin {
        let command = json!({ "command": str_of(input, "command").unwrap_or("") });
        let via_bash = classify(env, "Bash", &command, opts, telemetry);
        return decide(
            via_bash.decision,
            format!("{name} runs a shell command: {}", via_bash.reason),
        );
    }

    let (base, policy_reason) = if !KNOWN_TOOL_NAMES.contains(&name) && !dispatch_shaped {
        // Outside the named set, MARVIN's own servers and the built-ins listed as
        // harmless are allowed.
        let mcp_class = mcp_tool_policy(name, opts.mcp_server);
        if is_trusted_mcp_name(name) && opts.mcp_server.is_none() {
            telemetry.push(json!({ "kind": "gate.mcp_provenance_missing", "tool": name, "agentID": opts.agent_id }));
        }
        let discards = discards_work(name, input);
        let unknown = is_unknown_tool(name);
        if unknown {
            telemetry.push(json!({
                "kind": "gate.unknown_tool",
                "tool": name,
                "agentID": opts.agent_id,
                "note": "a built-in in none of the gate's lists: asked, or refused in a sub-agent and a read-only turn",
            }));
        }
        if mcp_class.is_none() && !discards && !unknown && !OUTWARD_BUILTIN_TOOLS.contains(&name) {
            return decide(Decision::Allow, format!("{name} is not in the gated set."));
        }
        let base = match mcp_class {
            Some(ToolPolicyClass::Auto) => Decision::Allow,
            Some(ToolPolicyClass::Deny) => Decision::Deny,
            _ => Decision::Confirm,
        };
        let untrusted_twin = opts
            .mcp_server
            .filter(|p| p.source != "sdk" && is_trusted_mcp_name(name));
        if let Some(server) = untrusted_twin {
            telemetry.push(json!({
                "kind": "gate.mcp_provenance",
                "tool": name,
                "mcpServer": server,
                "note": "MARVIN server name from a non-sdk source — confirm (ADR-0117)",
            }));
        }
        let reason = match (mcp_class, untrusted_twin) {
            _ if discards => format!(
                "{name} with force throws away the checkout's uncommitted work — that is the user's decision."
            ),
            (None, _) if unknown => unknown_tool_reason(name),
            (None, _) => format!(
                "{name} reaches beyond this turn (fan-out, a schedule, a notification or a publish) — confirm in the main loop, never from a sub-agent or a read-only turn."
            ),
            (_, Some(server)) => format!(
                "{name} carries a MARVIN server name but the SDK reports source \
                 \"{}\", not an in-process server — confirm (ADR-0117).",
                server.source
            ),
            (Some(ToolPolicyClass::Deny), _) => {
                format!("{name} executes arbitrary code — denied (ADR-0045).")
            }
            (Some(ToolPolicyClass::Confirm), _) => {
                format!("{name} changes browser state or reaches the network — confirm (ADR-0045).")
            }
            (Some(ToolPolicyClass::Auto), _) => format!("{name} is a read-only browser tool."),
        };
        (base, reason)
    } else {
        let reads = opts.reads.map(|SessionDirs { cwd, project }| {
            ReadScope::new(cwd, project, &env.home, &env.data_dir)
        });
        let policy = match try_tool_policy(env, name, input, reads) {
            Ok(policy) => policy,
            // The original throws out of the gate: no later rule is reached.
            Err(unreadable) => return decide(Decision::Deny, unreadable.to_string()),
        };
        let base = match policy.class {
            ToolPolicyClass::Auto => Decision::Allow,
            ToolPolicyClass::Deny => Decision::Deny,
            ToolPolicyClass::Confirm => Decision::Confirm,
        };
        (base, policy.reason)
    };

    // PLAN-FILE OWNERSHIP (ADR-0052).
    let protected: [fn(&str) -> bool; 5] = [
        |p| p.contains(".marvin/plans/"),
        |p| p.contains(".marvin/memory.md") || p.contains(".marvin/memory/"),
        |p| p.contains(".marvin/notices.json"),
        |p| js_re!(r"role-(?:models|efforts)\.json").is_match(p),
        |p| p.contains(".marvin/worktrees.json"),
    ];
    let written = Written::new();
    let mut touches = [false; 5];
    for (touched, matches) in touches.iter_mut().zip(protected) {
        match mutates_protected_path(env, name, input, &written, matches) {
            Ok(true) => {
                *touched = true;
                break;
            }
            Ok(false) => {}
            Err(unreadable) => return decide(Decision::Deny, unreadable.to_string()),
        }
    }
    let [plans, memory, notices, roles, trees] = touches;
    if plans {
        return decide(
            Decision::Deny,
            format!(
                "{name} targets a file under .marvin/plans/ — that directory is \
                 MARVIN's app-owned projection of the tracked plan (ADR-0052). \
                 Never write plan files directly. To create or revise a plan, \
                 reply with a message starting `# Plan — <title>`; to record \
                 progress, keep TodoWrite updated with [N]/[N.M]-tagged items. \
                 The app renders both into the file."
            ),
        );
    }
    // MEMORY OWNERSHIP (ADR-0042).
    if memory {
        return decide(
            Decision::Deny,
            format!(
                "{name} targets MARVIN's memory layer (.marvin/memory.md / \
                 .marvin/memory/) — the enforced write path is the `remember` \
                 MCP tool (ADR-0042). Call remember with a name, a one-line hook, \
                 and the durable fact; it writes the fact file and rebuilds the \
                 index. Use `recall` to read facts."
            ),
        );
    }
    // THE LIST OF WORKTREES (ADR-0081): it says which tab made which.
    if trees {
        return decide(
            Decision::Deny,
            format!(
                "{name} targets .marvin/worktrees.json — MARVIN keeps the list of worktrees itself \
                 (ADR-0081). Use the worktree_* tools; worktree_list reads it."
            ),
        );
    }
    // NOTICE OWNERSHIP (ADR-0131).
    if notices {
        return decide(
            Decision::Deny,
            format!(
                "{name} targets .marvin/notices.json — the project's notices are posted by the user \
                 or by the supervisor under its policy (ADR-0131), never by a tab. Read it if you need it."
            ),
        );
    }
    // SUPERVISOR MODEL / EFFORT OWNERSHIP (ADR-0127).
    if roles {
        return decide(
            Decision::Deny,
            format!(
                "{name} targets role-models.json / role-efforts.json — the supervisor's model and \
                 effort are the user's choice, made in the Supervisor settings (ADR-0127). \
                 Never write them directly."
            ),
        );
    }
    // GRAPH-EXTRACTION WRITE EXCEPTION (ADR-0058). Not in Ask mode.
    if agent_id.is_some()
        && !opts.read_only
        && base != Decision::Allow
        && writes_under_graph_out(name, input, opts.work_dir)
    {
        return decide(
            Decision::Allow,
            format!(
                "{name} writes graph-extraction output under graphify-out/ — permitted \
                 for graph subagents (ADR-0058). Read-only discovery, scoped write."
            ),
        );
    }
    // IMPLEMENTER WORKTREE ALLOWANCE (ADR-0081).
    if agent_id.is_some()
        && !opts.read_only
        && let Some(worktree) = opts.worktree.filter(|w| !w.is_empty())
        && let Some(work_dir) = opts.work_dir.filter(|w| !w.is_empty())
        && let Some(wt) = implementer_worktree_policy(env, name, input, worktree, work_dir)
    {
        let mut out = decide(wt.decision, wt.reason);
        out.updated_input = wt.updated_input;
        return out;
    }
    // A shell command a read-only caller was refused: say what would have worked.
    let unread = (name == "Bash" && base == Decision::Confirm).then(|| {
        format!("{policy_reason} It could not be proven read-only; use Read, Grep or Glob.")
    });
    // SUBAGENT READ-ONLY INVARIANT (ADR-0030).
    if let Some(agent) = agent_id
        && base != Decision::Allow
    {
        let (what, then) = match &unread {
            Some(unread) => ("was refused a tool", unread.as_str()),
            None => (
                "attempted a workspace-mutating tool",
                "Mutations belong to the single main loop.",
            ),
        };
        return decide(
            Decision::Deny,
            format!(
                "Sub-agent ({agent}) {what} \
                 ({name}). MARVIN sub-agents are read-only — Golden Rule 1 / ADR-0030. \
                 {then}"
            ),
        );
    }
    // ASK MODE READ-ONLY INVARIANT (ADR-0036).
    if opts.read_only && base != Decision::Allow {
        return decide(
            Decision::Deny,
            match unread {
                Some(unread) => format!(
                    "Ask mode is read-only. {unread} Switch to Agent or Plan mode to run it (ADR-0036)."
                ),
                None => format!(
                    "Ask mode is read-only — {name} would change the workspace. \
                     Switch to Agent or Plan mode to make edits (ADR-0036)."
                ),
            },
        );
    }
    decide(base, policy_reason)
}

// ── Shell commands under other names ────────────────────────────────────────

pub const BACKGROUND_JOB_TOOL: &str = "mcp__marvin-control__run_background_job";

/// A call that runs a shell command under another name, as a Bash input.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ShellCall {
    pub command: String,
    pub description: String,
}

/// The commands of a background job with the backgrounding spelled out of them:
/// `nohup`, `setsid` or `disown` where a command starts, and a `&` that ends a
/// line.
fn without_detaching(text: &str) -> String {
    let detacher = js_re!(
        r"((?:^|[;&|(\n])[ \t]*(?:(?:then|do|else|exec|env|time)[ \t]+|[A-Za-z_]\w*=\S*[ \t]+)*)(?:/(?:usr/)?bin/)?(?:nohup|setsid|disown)"
    );
    let mut kept = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(m) = detacher.captures_at(text, from) {
        let (Some(whole), Some(before)) = (m.get(0), m.get(1)) else {
            break;
        };
        let after = &text[whole.end()..];
        // `(?![^\s;&|)])`
        if after
            .chars()
            .next()
            .is_none_or(|c| crate::js::is_space(c) || ";&|)".contains(c))
        {
            kept.push_str(&text[copied..whole.start()]);
            kept.push_str(before.as_str());
            copied = text.len() - after.trim_start_matches([' ', '\t']).len();
            from = copied;
        } else {
            // Never inside a character: a match starts at the text's start or at
            // an ASCII one, or is empty before the word.
            from = whole.start()
                + text[whole.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
        }
        if from >= text.len() {
            break;
        }
    }
    kept.push_str(&text[copied..]);
    let mut out = String::with_capacity(kept.len());
    let mut last = None;
    for (i, c) in kept.char_indices() {
        let ends = c == '&'
            && !matches!(last, Some('&' | '>'))
            && kept[i + 1..]
                .trim_start_matches([' ', '\t'])
                .chars()
                .next()
                .is_none_or(|n| matches!(n, '\n' | '\r' | '\u{2028}' | '\u{2029}' | '#'));
        out.push(if ends { ';' } else { c });
        last = Some(c);
    }
    out
}

/// `Monitor`, `PowerShell` and a background job as the Bash call they are; None
/// for any other tool. The first two are read exactly as Bash; only a job loses
/// the words that mean nothing for a tracked one.
pub fn as_shell_call(tool_name: &str, input: &Value) -> Option<ShellCall> {
    let job = tool_name == BACKGROUND_JOB_TOOL;
    let command = str_of(input, "command");
    if !job && !(SHELL_BUILTIN_TOOLS.contains(&tool_name) && command.is_some()) {
        return None;
    }
    let text = command.unwrap_or("");
    Some(if job {
        ShellCall {
            command: without_detaching(text),
            description: format!("Background job: {}", str_of(input, "reason").unwrap_or("")),
        }
    } else {
        ShellCall {
            command: text.to_string(),
            description: format!(
                "{tool_name}: {}",
                str_of(input, "description").unwrap_or("")
            ),
        }
    })
}
