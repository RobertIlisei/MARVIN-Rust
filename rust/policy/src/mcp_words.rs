//! Whose an MCP server is, and what a card says about a tool of it.

use marvin_base::js;
use serde_json::Value;

use crate::policy::{McpProvenance, PLAYWRIGHT_SERVER_KEY, discards_work, is_trusted_mcp_name};

fn is_browser(tool: &str) -> bool {
    tool.strip_prefix("mcp__")
        .and_then(|t| t.strip_prefix(PLAYWRIGHT_SERVER_KEY))
        .is_some_and(|t| t.starts_with("__"))
}

/// Whether MARVIN runs or starts the server of this tool. The name and what the
/// program says of the server's source decide; a server that nothing is said
/// about is not MARVIN's. Whether a call needs a card is `mcp_tool_policy`'s.
pub fn from_own_server(tool: &str, server: Option<&McpProvenance>) -> bool {
    let source = server.map_or("", |s| s.source.as_str());
    if is_trusted_mcp_name(tool) {
        return source == "sdk";
    }
    // MARVIN names its browser server on the command line.
    is_browser(tool) && matches!(source, "dynamic" | "sdk")
}

/// The most of a main argument that the words show.
pub const ARGUMENT_UNITS: usize = 120;

/// What each of MARVIN's own tools does, and the argument that completes the
/// sentence. The graph's tools and the ones that only list are not here: a
/// tool that is not in the table says its name.
const OWN: &[(&str, &str, &str)] = &[
    (
        "mcp__marvin-control__schedule_wakeup",
        "Wake this tab up later: ",
        "reason",
    ),
    (
        "mcp__marvin-control__cancel_wakeup",
        "Cancel the scheduled wake-up ",
        "id",
    ),
    (
        "mcp__marvin-control__run_background_job",
        "Run in the background: ",
        "command",
    ),
    (
        "mcp__marvin-control__cancel_background_job",
        "Stop the background job ",
        "id",
    ),
    (
        "mcp__marvin-control__worktree_create",
        "Create a worktree for the task: ",
        "task",
    ),
    (
        "mcp__marvin-control__worktree_merge",
        "Merge the worktree ",
        "slug",
    ),
    (
        "mcp__marvin-control__worktree_remove",
        "Remove the worktree ",
        "slug",
    ),
    (
        "mcp__marvin-control__worktree_sweep",
        "Remove every worktree that holds no work of its own",
        "",
    ),
    (
        "mcp__marvin-memory__remember",
        "Write down for later sessions: ",
        "hook",
    ),
    (
        "mcp__marvin-backlog__backlog_add",
        "Add to the backlog: ",
        "title",
    ),
    (
        "mcp__marvin-backlog__backlog_update",
        "Change the backlog item ",
        "id",
    ),
    (
        "mcp__marvin-backlog__backlog_resolve",
        "Close or keep the backlog item ",
        "id",
    ),
    (
        "mcp__marvin-backlog__backlog_claim",
        "Start on the backlog item ",
        "id",
    ),
    (
        "mcp__marvin-obsidian__obsidian_init",
        "Set this project up as an Obsidian vault",
        "",
    ),
];

/// The argument of an own tool that its words show, by name and trimmed.
pub fn main_argument<'a>(tool: &str, input: &'a Value) -> Option<(&'static str, &'a str)> {
    let (_, _, key) = OWN.iter().find(|(name, _, _)| *name == tool)?;
    let value = js::trim(input.get(key)?.as_str()?);
    (!value.is_empty()).then_some((*key, value))
}

/// `foreign`: the server is not MARVIN's, whatever it is called. A server from
/// elsewhere can borrow an own name (ADR-0117), and must not speak as MARVIN.
pub fn mcp_tool_words(tool: &str, input: &Value, foreign: bool) -> String {
    if !foreign && is_browser(tool) {
        return tool.to_string();
    }
    if foreign || !is_trusted_mcp_name(tool) {
        return format!("{tool} (a server MARVIN did not register)");
    }
    let Some((_, words, key)) = OWN.iter().find(|(name, _, _)| *name == tool) else {
        return tool.to_string();
    };
    if key.is_empty() {
        return (*words).to_string();
    }
    let Some((_, argument)) = main_argument(tool, input) else {
        return tool.to_string();
    };
    let line = argument.split('\n').next().unwrap_or_default();
    let cut = if js::len(line) > ARGUMENT_UNITS {
        format!("{}…", js::slice_to(line, ARGUMENT_UNITS - 1))
    } else {
        line.to_string()
    };
    let more = match argument.matches('\n').count() {
        0 => String::new(),
        1 => " (+1 more line)".into(),
        n => format!(" (+{n} more lines)"),
    };
    let discards = if discards_work(tool, input) {
        " and throw away its uncommitted work"
    } else {
        ""
    };
    format!("{words}{cut}{more}{discards}")
}
