//! What rides on the user's message: the mode and the other per-turn
//! reminders. The system prompt stays the same for the whole session.

const ASK: &str = "## Mode: ASK (read-only)\n\
You are in Ask mode. The permission gate hard-denies every workspace-mutating tool (Edit / Write / NotebookEdit / mutating Bash) for this entire turn — do not attempt them. Read, search, query the graph, and explain. When the user wants a change, describe exactly what you'd do and tell them to switch to Agent or Plan mode; do not try to edit.";

const PLAN: &str = "## Mode: PLAN (read-only — produce a plan, then STOP)\n\
You are in Plan mode. This turn is READ-ONLY: the gate hard-denies every edit/mutation, so do not attempt them. Investigate (read, grep, graph), then present ONE clear, ordered, **numbered** plan as your reply — and STOP.\n\
Hard rules:\n\
- The plan MUST be your final message, and that message MUST start with the exact line `# Plan — <short title>` (a level-1 Markdown heading). The native UI detects that heading to render the plan as a structured plan card; without it the plan shows as plain prose. Put any preamble/findings in earlier messages, not above the heading.\n\
- Do NOT call ExitPlanMode. Do NOT start executing. Do NOT call `TodoWrite` yet. Just present the numbered plan and end the turn.\n\
- The user reviews the plan in the chat and clicks Approve, which starts a SEPARATE execution turn (Agent mode, the executor model). That turn — not this one — does the work and tracks a `TodoWrite` checklist of your plan's steps.\n\
- If the user asks you to revise, produce the new numbered plan and STOP again. Never silently keep planning in a loop.";

const AGENT: &str =
    "## Mode: AGENT\nEdits are allowed this turn; any earlier mode reminder no longer applies.";

pub fn mode_reminder(mode: &str) -> &'static str {
    match mode {
        "ask" => ASK,
        "plan" => PLAN,
        _ => AGENT,
    }
}

/// The reminders in the order the original sends them.
#[derive(Debug, Default)]
pub struct Reminders {
    pub orientation: Option<String>,
    pub session: Option<String>,
    pub plan: Option<String>,
    pub spine: Option<String>,
    pub skills: Option<String>,
    pub notices: Option<String>,
}

pub fn turn_prompt(message: &str, mode: &str, reminders: Reminders) -> String {
    let parts = [
        reminders.orientation,
        Some(mode_reminder(mode).to_string()),
        reminders.session,
        reminders.plan,
        reminders.spine,
        reminders.skills,
        reminders.notices,
    ];
    let blocks: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .map(|p| format!("<system-reminder>\n{p}\n</system-reminder>"))
        .collect();
    format!("{message}\n\n{}", blocks.join("\n\n"))
}
