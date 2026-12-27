//! The supervisor's files (ADR-0127): the capability token, the state on disk,
//! the ledger and the acts only a person may consent to. The supervisor itself
//! is another package.

pub mod acts;
pub mod ledger;
pub mod state;
