//! Confirm-token ledger for the user-initiated git channel (ADR-0012): one-shot
//! tokens, 60 s, bound to the exact op and folder they were minted for.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;

use crate::git_write_policy::GitOp;

const TOKEN_TTL_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmToken {
    pub token: String,
    /// Seconds.
    pub expires_in: u64,
}

/// Why a token was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejected(pub &'static str);

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Rejected {}

struct Entry {
    op: GitOp,
    cwd: String,
    expires_at: u64,
}

/// The ledger, with its clock in milliseconds.
#[derive(Clone)]
pub struct ConfirmRegistry {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    now: Arc<dyn Fn() -> u64 + Send + Sync>,
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
        }
    }
    out
}

impl ConfirmRegistry {
    pub fn with_clock(now: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        ConfirmRegistry {
            entries: Arc::default(),
            now: Arc::new(now),
        }
    }

    pub fn new() -> Self {
        let start = Instant::now();
        Self::with_clock(move || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }

    fn swept(&self, now: u64) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|_, e| e.expires_at > now);
        entries
    }

    /// Mint a one-shot token committing the caller to `op` against `cwd`.
    /// Fails only if the system has no randomness to give.
    pub fn mint(&self, op: GitOp, cwd: &str) -> Result<ConfirmToken, getrandom::Error> {
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes)?;
        let token = base64url(&bytes);
        let now = (self.now)();
        self.swept(now).insert(
            token.clone(),
            Entry {
                op,
                cwd: cwd.to_string(),
                expires_at: now.saturating_add(TOKEN_TTL_MS),
            },
        );
        Ok(ConfirmToken {
            token,
            expires_in: TOKEN_TTL_MS / 1000,
        })
    }

    /// Accept a token only if it is live and was minted for exactly this op and folder.
    pub fn consume(&self, token: Option<&str>, op: &GitOp, cwd: &str) -> Result<(), Rejected> {
        let now = (self.now)();
        let mut entries = self.swept(now);
        let token = token
            .filter(|t| !t.is_empty())
            .ok_or(Rejected("no token provided"))?;
        // One-shot regardless of the outcome.
        let entry = entries
            .remove(token)
            .ok_or(Rejected("unknown or consumed token"))?;
        if entry.expires_at <= now {
            return Err(Rejected("token expired"));
        }
        if entry.cwd != cwd {
            return Err(Rejected("token/cwd mismatch"));
        }
        if entry.op != *op {
            return Err(Rejected("token/op mismatch"));
        }
        Ok(())
    }
}

impl Default for ConfirmRegistry {
    fn default() -> Self {
        Self::new()
    }
}

static REGISTRY: LazyLock<ConfirmRegistry> = LazyLock::new(ConfirmRegistry::new);

/// [`ConfirmRegistry::mint`] on the process's ledger.
pub fn mint_git_confirm_token(op: GitOp, cwd: &str) -> Result<ConfirmToken, getrandom::Error> {
    REGISTRY.mint(op, cwd)
}

/// [`ConfirmRegistry::consume`] on the process's ledger.
pub fn consume_git_confirm_token(
    token: Option<&str>,
    op: &GitOp,
    cwd: &str,
) -> Result<(), Rejected> {
    REGISTRY.consume(token, op, cwd)
}
