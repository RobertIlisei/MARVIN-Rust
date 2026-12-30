//! Sessions, their metas, posture and cost: the storage and decision halves of
//! the runtime's session units. Nothing here holds a running turn: what only
//! the process that runs turns knows is handed in by the caller.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod activity;
pub mod attention;
pub mod close;
pub mod context_load;
pub mod cost;
pub mod ending;
pub mod jsonx;
pub mod keep_awake;
pub mod listing;
pub mod meta;
pub mod posture;
pub mod recovery;
pub mod secrets;
pub mod transcript;
pub mod wait_stretch;
pub mod watch;
