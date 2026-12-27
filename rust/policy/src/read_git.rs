//! Options for the git calls MARVIN makes for its own displays. Never for a
//! turn's or the user's own git.
//!
//! `core.preloadIndex` stats the index with many threads; on APFS that buys no
//! real time and costs ten times the system time.

pub const READ_GIT_ARGS: [&str; 2] = ["-c", "core.preloadIndex=false"];
