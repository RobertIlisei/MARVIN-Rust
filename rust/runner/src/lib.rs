//! The runner: one turn of the `claude` program behind MARVIN's gate, as
//! `sdk-runner.ts` runs it.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod acts;
pub mod audit;
pub mod baseline;
pub mod brief;
pub mod design;
mod friendly;
pub mod gate;
pub mod hooks;
pub mod options;
pub mod orient;
pub mod parts;
pub mod prompt;
pub mod proxy;
mod run;
pub mod sandbox;
pub mod tabs;

pub use acts::{Act, human_only_act};
pub use friendly::{NO_PROGRAM, error as friendly_error};
pub use run::{AgentRunner, Parts, Surroundings, program_env};
