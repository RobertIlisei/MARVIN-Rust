//! Confirm tokens for the user-initiated write channel
//! (`fs-write-confirm-registry.ts`): one-shot, 60 s, bound to the exact op and
//! folder they were minted for.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde_json::Value;

const TOKEN_TTL_MS: u64 = 60_000;

/// The op a token stands for. The confirm route stores what the client sent,
/// so `bytes` and `overwrite` are any value at all; only one that equals what
/// the mutating route computes can ever match.
#[derive(Debug, Clone, PartialEq)]
pub enum StoredOp {
    CreateFile {
        path: String,
        bytes: Value,
    },
    CreateDir {
        path: String,
    },
    WriteFile {
        path: String,
        bytes: Value,
        overwrite: Value,
    },
    Rename {
        from: String,
        to: String,
    },
    Move {
        from: Vec<String>,
        to: String,
    },
    DeleteTrash {
        paths: Vec<String>,
    },
    DeletePermanent {
        paths: Vec<String>,
    },
}

/// `===` on a number; anything else the client sent never equals a number.
fn same_number(a: &Value, b: &Value) -> bool {
    matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if x == y)
}

fn ops_equal(minted: &StoredOp, run: &StoredOp) -> bool {
    use StoredOp::{CreateFile, WriteFile};
    match (minted, run) {
        (CreateFile { path, bytes }, CreateFile { path: p, bytes: b }) => {
            path == p && same_number(bytes, b)
        }
        (
            WriteFile {
                path,
                bytes,
                overwrite,
            },
            WriteFile {
                path: p,
                bytes: b,
                overwrite: o,
            },
        ) => path == p && same_number(bytes, b) && overwrite == o && overwrite.is_boolean(),
        (CreateFile { .. } | WriteFile { .. }, _) => false,
        (a, b) => a == b,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Minted {
    pub token: String,
    /// Seconds.
    pub expires_in: u64,
}

struct Entry {
    op: StoredOp,
    cwd: String,
    expires_at: u64,
}

#[derive(Clone)]
pub struct FsConfirms {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    now: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// 24 random bytes as base64url.
fn new_token() -> Option<String> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).ok()?;
    let mut out = String::with_capacity(32);
    for chunk in bytes.as_chunks::<3>().0 {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b));
        for shift in [18, 12, 6, 0] {
            out.push(char::from(ALPHABET[(n >> shift) as usize & 63]));
        }
    }
    Some(out)
}

impl Default for FsConfirms {
    fn default() -> Self {
        let start = Instant::now();
        Self::with_clock(move || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}

impl FsConfirms {
    /// With its clock in milliseconds.
    pub fn with_clock(now: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        FsConfirms {
            entries: Arc::default(),
            now: Arc::new(now),
        }
    }

    fn swept(&self, now: u64) -> MutexGuard<'_, HashMap<String, Entry>> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|_, e| e.expires_at > now);
        entries
    }

    /// `None` only if the system has no randomness to give.
    pub fn mint(&self, op: StoredOp, cwd: &str) -> Option<Minted> {
        let token = new_token()?;
        let now = (self.now)();
        self.swept(now).insert(
            token.clone(),
            Entry {
                op,
                cwd: cwd.to_string(),
                expires_at: now.saturating_add(TOKEN_TTL_MS),
            },
        );
        Some(Minted {
            token,
            expires_in: TOKEN_TTL_MS / 1000,
        })
    }

    /// Accept a token only if it is live and was minted for exactly this op and
    /// folder; the error says why not.
    pub fn consume(
        &self,
        token: Option<&str>,
        op: &StoredOp,
        cwd: &str,
    ) -> Result<(), &'static str> {
        let now = (self.now)();
        let mut entries = self.swept(now);
        let token = token.filter(|t| !t.is_empty()).ok_or("no token provided")?;
        // One-shot regardless of the outcome.
        let entry = entries.remove(token).ok_or("unknown or consumed token")?;
        if entry.cwd != cwd {
            return Err("token/cwd mismatch");
        }
        if !ops_equal(&entry.op, op) {
            return Err("token/op mismatch");
        }
        Ok(())
    }
}
