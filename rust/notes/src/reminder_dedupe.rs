//! `reminder-dedupe.ts`: a per-turn reminder is sent only when the session
//! does not already hold that text.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

pub const RESEND_AFTER_MS: i64 = 30 * 60_000;

#[derive(Clone)]
struct Sent {
    text: String,
    at: i64,
}

#[derive(Default)]
struct Session {
    sdk_session_id: Option<String>,
    delivered: HashMap<String, Sent>,
    pending: HashMap<String, Sent>,
}

static STATES: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

fn states() -> MutexGuard<'static, HashMap<String, Session>> {
    STATES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text to send this turn, or nothing when the session already has it.
pub fn reminder_for_turn(
    key: &str,
    resume_id: Option<&str>,
    slot: &str,
    text: Option<&str>,
    now: i64,
) -> Option<String> {
    let mut states = states();
    let session = states.entry(key.to_string()).or_default();
    session.pending.remove(slot);
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        session.delivered.remove(slot);
        return None;
    };
    // The history that holds the earlier copy is the session being resumed.
    if let Some(resume) = resume_id
        && session.sdk_session_id.as_deref() != Some(resume)
    {
        session.delivered.clear();
        session.sdk_session_id = Some(resume.to_string());
    }
    if let Some(previous) = session.delivered.get(slot)
        && previous.text == text
        && now - previous.at < RESEND_AFTER_MS
    {
        return None;
    }
    session.pending.insert(
        slot.to_string(),
        Sent {
            text: text.to_string(),
            at: now,
        },
    );
    Some(text.to_string())
}

/// The turn started: what was pending is now in the session.
pub fn confirm_reminders(key: &str, resume_id: Option<&str>, init_id: &str) {
    let mut states = states();
    let session = states.entry(key.to_string()).or_default();
    // A resume that came back as another session holds none of the copies.
    if resume_id.is_some_and(|r| r != init_id) {
        session.delivered.clear();
    }
    session.sdk_session_id = Some(init_id.to_string());
    let pending = std::mem::take(&mut session.pending);
    session.delivered.extend(pending);
}

pub fn forget_reminders(key: &str) {
    states().remove(key);
}
