//! MARVIN's safety rules: the permission gate, the shell reading behind it,
//! worktree containment and the git write policy.
//!
//! Every entry point is total: no input panics. Where the original would throw
//! (so the call never runs) these functions deny, or return [`Unreadable`].
//!
//! Start at [`gate::classify_tool_call`].

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod env;
mod git_index;
mod js;
mod posix;

pub mod argv_guards;
pub mod base_line;
pub mod containment;
pub mod destructive_forms;
pub mod exec;
pub mod fs_constants;
pub mod fs_write_policy;
pub mod gate;
pub mod git_write_confirm_registry;
pub mod git_write_policy;
pub mod lanes;
pub mod mcp_words;
pub mod metered_ci;
pub mod parse_porcelain_v2;
pub mod paths;
pub mod policy;
pub mod protected_paths;
pub mod read_git;
pub mod read_only_commands;
pub mod read_only_shell;
pub mod reserved_env;
pub mod shared_tree;
pub mod shell_commands;
pub mod shell_words;
pub mod shell_writes;
pub mod supervisor_boundary;
pub mod taken_in;
pub mod vcs_command;
pub mod work;

pub use env::{
    PolicyEnv, data_dir_from, home_dir, note_sidecar_port, reset_noted_sidecar_port_for_tests,
    sidecar_port,
};
pub use js::Unreadable;
