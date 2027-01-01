//! The user's installed Claude Code: which one runs (`installed`), and its
//! protocol, JSON lines on stdin and stdout.
//!
//! The host speaks as the SDK version below does. The protocol is not a public
//! contract: after a bump run the contract tests (`rust/claude-cli/PROTOCOL.md`).

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod callbacks;
mod guard;
pub mod installed;
mod line;
mod mcp;
mod message;
mod options;
mod query;
mod sessions;
mod test_net;

pub use callbacks::{
    BoxFuture, CanUseTool, HookCallback, HookMatcher, McpGate, PermissionRequest, PermissionResult,
    agent_of, can_use_tool, hook,
};
pub use guard::CancelGuard;
pub use installed::ClaudeCode;
pub use mcp::{McpServer, Tool, ToolResult};
pub use message::{Message, MessageKind};
pub use options::{Options, StderrSink, SystemPrompt};
pub use query::{Error, Handle, Prompt, Query};
pub use sessions::{
    ForkOptions, ListOptions, SessionError, SessionPlace, fork_session, get_session_messages,
};
pub use test_net::{allow_real_program_for_live_test, refuse_real_program_under_test};

/// The flag-layer settings of every program MARVIN starts, whatever its role.
pub fn isolation() -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    // No other session of the user, MARVIN's or not, writes into this one.
    out.insert("crossSessionInbound".into(), "refuse".into());
    // Skills, plugins and connectors of the claude.ai account are installed
    // elsewhere, and none of MARVIN's opt-ins names them (ADR-0053, ADR-0118).
    out.insert("syncClaudeAiSkills".into(), false.into());
    out.insert("syncClaudeAiPlugins".into(), false.into());
    out.insert("disableClaudeAiConnectors".into(), true.into());
    // MARVIN puts a project's AGENTS.md into the prompt itself (ADR-0119); the
    // program's built-in plugin would add it a second time.
    out.insert(
        "pluginConfigs".into(),
        serde_json::json!({
            "cc-plugin-agents-md@builtin": {"options": {"instructionFiles": "claude-md"}},
        }),
    );
    out
}

/// The `@anthropic-ai/claude-agent-sdk` version whose behaviour this crate follows.
pub const SDK_VERSION: &str = "0.3.354";

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_takes_no_message_from_another_session() {
        let settings = super::isolation();
        assert_eq!(settings["crossSessionInbound"], "refuse");
    }

    #[test]
    fn nothing_of_the_account_and_no_second_agents_md_is_loaded() {
        let settings = super::isolation();
        assert_eq!(settings["syncClaudeAiSkills"], false);
        assert_eq!(settings["syncClaudeAiPlugins"], false);
        assert_eq!(settings["disableClaudeAiConnectors"], true);
        assert_eq!(
            settings["pluginConfigs"]["cc-plugin-agents-md@builtin"]["options"]["instructionFiles"],
            "claude-md"
        );
    }
}
