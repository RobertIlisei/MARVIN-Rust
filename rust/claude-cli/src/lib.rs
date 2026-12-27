//! The bundled `claude` program's protocol: JSON lines on stdin and stdout.
//!
//! Pinned to the SDK version below. The protocol is not a public contract: after
//! a bump run the contract tests (`rust/research/claude-protocol.md`).

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod callbacks;
mod guard;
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
pub use mcp::{McpServer, Tool, ToolResult};
pub use message::{Message, MessageKind};
pub use options::{Options, StderrSink, SystemPrompt};
pub use query::{Error, Handle, Prompt, Query};
pub use sessions::{
    ForkOptions, ListOptions, SessionError, SessionPlace, fork_session, get_session_messages,
};
pub use test_net::{allow_real_program_for_live_test, refuse_real_program_under_test};

/// The `@anthropic-ai/claude-agent-sdk` version whose behaviour this crate follows.
pub const SDK_VERSION: &str = "0.3.354";
