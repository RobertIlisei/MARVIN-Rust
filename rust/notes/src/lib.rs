//! The notes slice of MARVIN's engine: the backlog, durable memory and the
//! plan spine.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod backlog;
pub mod plans;
pub mod reminder_dedupe;
pub mod tools;
