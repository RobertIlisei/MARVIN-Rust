//! Projects, the file tree, file reads and writes, and git, ported from the
//! TypeScript engine and answered as its routes answer them.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod canonicalize_op;
pub mod changes_helpers;
pub mod ci_status;
pub mod collate;
pub mod ctx;
pub mod file_tree;
pub mod fs_sandbox;
pub mod fs_write_confirm_registry;
pub mod git_confirm_gate;
pub mod git_remote_errors;
pub mod git_watch;
pub mod links;
pub mod multipart;
pub mod nodefs;
pub mod notices;
pub mod proc;
pub mod projects;
pub mod reply;
pub mod routes;
pub mod session_cwd;
pub mod shared_run;
