//! The turn core: the running turns, their cards and queued messages, how a
//! turn ends, and what starts one.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod answer;
pub mod background;
pub mod confirms;
pub mod effort;
pub mod engine;
pub mod host;
pub mod orch;
pub mod pending;
pub mod reaper;
pub mod registry;
pub mod subagents;
pub mod supervisor;
pub mod telemetry;
pub mod transient;
pub mod trees;
pub mod turn_end;
pub mod turn_input;

pub use marvin_base::async_lock::{LockGuard, Locks};
