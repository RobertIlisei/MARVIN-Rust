//! `pending-input.ts`: the messages that came while a turn was running, kept on
//! disk until a turn has them.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::paths::{DataDir, is_safe_id, is_safe_project_dir};
use marvin_base::{fsx, js, json};
use serde_json::{Value, json};

/// The oldest is dropped beyond this.
pub const MAX_PENDING: usize = 20;
/// A message older than this is sent with a note to check it still applies.
pub const STALE_AFTER: Duration = Duration::from_secs(3 * 60);

/// The `author` of a message the app did not send.
pub const EXTERNAL: &str = "external";
/// The `author` of what MARVIN itself puts to a tab: its wakeup, the end of its
/// job, a resume.
pub const RUNTIME: &str = "runtime";

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub text: String,
    pub queued_at: f64,
    pub start_now: bool,
    /// From a program that is not the app (ADR-0151).
    pub external: bool,
}

impl Message {
    fn read(value: &Value) -> Self {
        let text = |key| value.get(key).and_then(Value::as_str).unwrap_or_default();
        Self {
            id: text("id").to_string(),
            text: text("text").to_string(),
            queued_at: value.get("queuedAt").and_then(Value::as_f64).unwrap_or(0.0),
            start_now: json::truthy(value.get("startNow")),
            external: text("author") == EXTERNAL,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Queued {
    pub message: Message,
    pub depth: usize,
}

/// One per engine: every read-change-write of a queue runs under its lock, and
/// it remembers which messages a turn in this process has taken on.
pub struct Pending {
    data: DataDir,
    claimed: Mutex<HashSet<String>>,
}

fn path(data: &DataDir, project: &str, session: &str) -> Option<PathBuf> {
    if !is_safe_project_dir(project) || !is_safe_id(session) {
        return None;
    }
    Some(
        data.sessions_dir(project)?
            .join(format!("{session}.pending.json")),
    )
}

/// The stored records, as they are; nothing for a missing or damaged file.
fn read(path: &Path) -> Vec<Value> {
    let parsed = fsx::read_text(path).ok().and_then(|t| json::parse(&t));
    // Not `v["messages"]`, which panics on a file that holds no object.
    match parsed.and_then(|mut v| v.get_mut("messages").map(Value::take)) {
        Some(Value::Array(messages)) => messages,
        _ => Vec::new(),
    }
}

/// The records a change starts from: a file that cannot be read may hold some.
fn to_change(path: &Path) -> Result<Vec<Value>, String> {
    let held = fsx::read_to_change(path, |v| v["messages"].is_array())?;
    Ok(held
        .and_then(|mut v| v["messages"].as_array_mut().map(std::mem::take))
        .unwrap_or_default())
}

fn write(path: &Path, messages: Vec<Value>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| fsx::node_error(&e, "mkdir", dir))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let text = json::stringify_pretty(&json!({ "messages": messages }));
    fs::write(&tmp, text).map_err(|e| fsx::node_error(&e, "open", &tmp))?;
    fs::rename(&tmp, path).map_err(|e| fsx::node_error(&e, "rename", &tmp))
}

/// With an empty row nothing is taken and nothing is written.
fn no_null(messages: &[Value]) -> Result<(), String> {
    if messages.iter().any(Value::is_null) {
        return Err("the tab's queue holds an empty record, so nothing was changed".into());
    }
    Ok(())
}

fn id_of(value: &Value) -> &str {
    value.get("id").and_then(Value::as_str).unwrap_or_default()
}

impl Pending {
    pub fn new(data: DataDir) -> Self {
        Self {
            data,
            claimed: Mutex::default(),
        }
    }

    /// Held over every change of a file.
    fn lock(&self) -> MutexGuard<'_, HashSet<String>> {
        self.claimed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn enqueue(
        &self,
        project: &str,
        session: &str,
        text: &str,
        now_ms: i64,
        start_now: bool,
    ) -> Result<Queued, String> {
        self.enqueue_from(project, session, text, now_ms, start_now, false)
    }

    /// The same, with whose words they are.
    pub fn enqueue_from(
        &self,
        project: &str,
        session: &str,
        text: &str,
        now_ms: i64,
        start_now: bool,
        external: bool,
    ) -> Result<Queued, String> {
        let Some(path) = path(&self.data, project, session) else {
            return Err("invalid session identity".into());
        };
        if js::trim(text).is_empty() {
            return Err("empty message".into());
        }
        let _held = self.lock();
        let mut messages = to_change(&path)?;
        let id = uuid::Uuid::new_v4().to_string();
        let mut record = json!({"id": id, "text": text, "queuedAt": now_ms});
        if start_now {
            record["startNow"] = true.into();
        }
        if external {
            record["author"] = EXTERNAL.into();
        }
        messages.push(record.clone());
        let over = messages.len().saturating_sub(MAX_PENDING);
        messages.drain(..over);
        let depth = messages.len();
        write(&path, messages)?;
        Ok(Queued {
            message: Message::read(&record),
            depth,
        })
    }

    pub fn list(&self, project: &str, session: &str) -> Vec<Message> {
        let Some(path) = path(&self.data, project, session) else {
            return Vec::new();
        };
        read(&path).iter().map(Message::read).collect()
    }

    /// A turn that is starting has this one; a drain leaves it.
    pub fn claim(&self, id: &str) {
        self.lock().insert(id.to_string());
    }

    pub fn remove(&self, project: &str, session: &str, id: &str) -> Result<(), String> {
        let Some(path) = path(&self.data, project, session) else {
            return Ok(());
        };
        let mut claimed = self.lock();
        let mut messages = to_change(&path)?;
        no_null(&messages)?;
        let held = messages.len();
        messages.retain(|m| id_of(m) != id);
        if messages.len() != held {
            write(&path, messages)?;
        }
        claimed.remove(id);
        Ok(())
    }

    /// Sessions with a message that was to start a turn of its own and that no
    /// turn here has: left by a restart. `(project, session)`.
    pub fn sessions_with_start_now(&self) -> Vec<(String, String)> {
        let root = self.data.0.join("sessions");
        let mut out = Vec::new();
        for project in fsx::read_dir_names(&root).unwrap_or_default() {
            for file in fsx::read_dir_names(&root.join(&project)).unwrap_or_default() {
                let Some(session) = file.strip_suffix(".pending.json") else {
                    continue;
                };
                let messages = self.list(&project, session);
                let claimed = self.lock();
                if messages
                    .iter()
                    .any(|m| m.start_now && !claimed.contains(&m.id))
                {
                    out.push((project.clone(), session.to_string()));
                }
            }
        }
        out
    }

    /// Takes what no turn has. What is handed out is gone from the file.
    pub fn drain(&self, project: &str, session: &str) -> Result<Vec<Message>, String> {
        let Some(path) = path(&self.data, project, session) else {
            return Ok(Vec::new());
        };
        let claimed = self.lock();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let messages = to_change(&path)?;
        no_null(&messages)?;
        let (kept, taken): (Vec<_>, Vec<_>) = messages
            .into_iter()
            .partition(|m| claimed.contains(id_of(m)));
        if taken.is_empty() {
            return Ok(Vec::new());
        }
        write(&path, kept)?;
        Ok(taken.iter().map(Message::read).collect())
    }

    pub fn clear(&self, project: &str, session: &str) -> Result<(), String> {
        let Some(path) = path(&self.data, project, session) else {
            return Ok(());
        };
        let _held = self.lock();
        to_change(&path)?;
        write(&path, Vec::new())
    }
}

fn age_label(ms: f64) -> String {
    let minutes = (ms / 60_000.0).floor();
    if minutes >= 1.0 {
        let s = if minutes == 1.0 { "" } else { "s" };
        return format!("{} minute{s} ago", js::number_to_string(minutes));
    }
    let seconds = (ms / 1000.0 + 0.5).floor().max(1.0);
    format!("{}s ago", js::number_to_string(seconds))
}

/// The message of the turn that takes these.
pub fn render_prompt(messages: &[Message], now_ms: i64) -> Option<String> {
    let now = now_ms as f64;
    match messages {
        [] => None,
        [m] => {
            let age = now - m.queued_at;
            if age < STALE_AFTER.as_millis() as f64 {
                return Some(m.text.clone());
            }
            Some(format!(
                "[queued {}, while another turn was running]\n\n{}\n\n(Check whether this is still what's needed before acting — the situation may have moved on since it was sent.)",
                age_label(age),
                m.text
            ))
        }
        _ => {
            let mut lines = vec![
                format!(
                    "[{} messages queued while another turn was running, oldest first]",
                    messages.len()
                ),
                String::new(),
            ];
            lines.extend(
                messages
                    .iter()
                    .map(|m| format!("— ({}) {}", age_label(now - m.queued_at), m.text)),
            );
            lines.push(String::new());
            lines.push("Treat these as one instruction set in order. Where a later message supersedes an earlier one, the later wins. Check whether the earlier ones are still relevant before acting on them.".into());
            Some(lines.join("\n"))
        }
    }
}
