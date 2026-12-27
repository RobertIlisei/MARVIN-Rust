//! The plan spine: what is stored per session, how a `TodoWrite` batch moves
//! it, how a brief's checklist seeds it, and the index of plan files.

pub mod index;
pub mod seed;
pub mod spine;
pub mod state;
