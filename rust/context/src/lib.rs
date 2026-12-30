//! What a session starts with: MARVIN's prompt, the project's context, the
//! skills and servers MARVIN brings, and what the engine says about its memory.
//!
//! A project's files are untrusted input: nothing is read through a link that
//! leaves the project, and nothing is written through one.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod code_nav;
mod core_skills;
mod fingerprint;
mod health;
pub mod instructions;
pub mod memory;
mod obsidian;
mod personality;
mod plugin_dir;
mod project;
mod project_skills;
mod prompt;
mod route;
mod rules_off;
#[rustfmt::skip]
mod texts;
mod util;

pub use code_nav::{NavInput, code_nav_plugin};
pub use core_skills::{
    CoreSkills, adopted_skills_dir, core_skills_of, core_skills_plugin, core_skills_plugin_with,
};
pub use obsidian::{
    VaultStatus, init_vault, obsidian_server, obsidian_server_with, render_index_note, vault_status,
};
pub use personality::{Personality, system_prompt, system_prompt_without};
pub use project::{ContextBlocks, ContextOptions, ContextSection, approx_tokens, project_context};
pub use project_skills::project_skills_plugin;
pub use prompt::{PromptInput, append_system_prompt};
pub use route::context;

/// A folder the program loads as a local plugin.
pub type PluginRef = std::path::PathBuf;
