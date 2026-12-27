//! `supervisor-ledger.ts`: one append-only line per proposal, act, refusal,
//! drop and user control, in the data folder, never in the project.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{fsx, js, json};
use marvin_sessions::meta::read_session_meta;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::clock::Clock;
use crate::{lock, warn};

/// The kind of a line written ahead of its act.
pub const INTENT: &str = "intent";
const LEDGER_FILE: &str = "ledger.jsonl";
/// Beside the ledger, not in it: the original reads every line of the ledger
/// whatever its kind, and would show an act twice under one id.
const INTENTS_FILE: &str = "intents.jsonl";

/// Told of each new line: the data of the project event `supervisor.ledger`.
pub type Announce = Box<dyn Fn(Value) + Send + Sync>;

pub struct Ledger {
    data: DataDir,
    clock: std::sync::Arc<dyn Clock>,
    writes: Mutex<()>,
    announce: OnceLock<Announce>,
    /// wakeId to the origin every line of that wake carries (`setWakeOrigin`).
    origins: Mutex<std::collections::HashMap<String, Value>>,
}

pub(crate) fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| fsx::node_error(&e, "mkdir", dir))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

/// The arguments of a verb, so that key order does not change the digest.
pub fn digest_args(args: &Value) -> String {
    fn stable(v: &Value, out: &mut String) {
        match v {
            Value::Array(all) => {
                out.push('[');
                for (i, one) in all.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    stable(one, out);
                }
                out.push(']');
            }
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                out.push('{');
                for (i, key) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json::stringify(&Value::String((*key).clone())));
                    out.push(':');
                    stable(&map[key.as_str()], out);
                }
                out.push('}');
            }
            other => out.push_str(&json::stringify(other)),
        }
    }
    let mut text = String::new();
    stable(args, &mut text);
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Labels, not the tab's content: at most twenty, each capped.
pub fn cap_answer(values: &[String]) -> Vec<String> {
    values
        .iter()
        .take(20)
        .map(|v| js::slice_to(v, 200))
        .collect()
}

impl Ledger {
    pub fn new(data: DataDir, clock: std::sync::Arc<dyn Clock>) -> Self {
        Self {
            data,
            clock,
            writes: Mutex::default(),
            announce: OnceLock::new(),
            origins: Mutex::default(),
        }
    }

    pub fn set_announce(&self, announce: Announce) {
        let _ = self.announce.set(announce);
    }

    /// Names a message wake's messages before it runs; `None` clears them.
    pub fn set_wake_origin(&self, wake: &str, message_ids: Option<&[String]>) {
        let mut origins = lock(&self.origins);
        match message_ids {
            Some(ids) => origins.insert(wake.into(), json!({"kind": "message", "messageIds": ids})),
            None => origins.remove(wake),
        };
    }

    pub fn wake_origin(&self, wake: Option<&str>) -> Option<Value> {
        lock(&self.origins).get(wake?).cloned()
    }

    /// The line written before an act takes effect, under the id its outcome
    /// line will carry. `read` hides it once the outcome is there, so a lone
    /// one says: this was about to happen and its end is not known. An error
    /// here means the act must not happen.
    pub fn intent(&self, project: &str, input: &Value) -> Result<(), String> {
        let mut line = Map::new();
        line.insert("kind".into(), INTENT.into());
        if let Value::Object(input) = input {
            line.extend(input.clone().into_iter().filter(|(k, _)| k != "kind"));
        }
        // An act whose outcome the ledger could not take does not happen.
        let ledger = self
            .path(project)
            .ok_or_else(|| format!("invalid projectId: {project:?}"))?;
        if ledger.exists() {
            OpenOptions::new()
                .append(true)
                .open(&ledger)
                .map_err(|e| fsx::node_error(&e, "open", &ledger))?;
        }
        self.write_line(project, &Value::Object(line), INTENTS_FILE)
            .map(|_| ())
    }

    pub fn path(&self, project: &str) -> Option<PathBuf> {
        self.file(project, LEDGER_FILE)
    }

    fn file(&self, project: &str, name: &str) -> Option<PathBuf> {
        is_safe_project_dir(project)
            .then(|| self.data.0.join("supervisor").join(project).join(name))
    }

    /// Appends one line. A line that cannot be written is said, never silent.
    pub fn append(&self, project: &str, input: &Value) -> Option<Value> {
        match self.try_append(project, input) {
            Ok(entry) => Some(entry),
            Err(why) => {
                warn(&format!(
                    "[supervisor-ledger] a line was not written: {why}"
                ));
                None
            }
        }
    }

    pub fn try_append(&self, project: &str, input: &Value) -> Result<Value, String> {
        let entry = self.write_line(project, input, LEDGER_FILE)?;
        if let Some(announce) = self.announce.get() {
            let seq = self.lines(project, LEDGER_FILE).len().saturating_sub(1);
            let field = |key: &str| entry.get(key).cloned().unwrap_or(Value::Null);
            announce(json!({
                "projectId": project,
                "seq": seq,
                "id": field("id"),
                "sessionId": field("tab"),
                "verb": field("verb"),
                "decision": field("decision"),
                "inboxItemId": field("inboxItemId"),
            }));
        }
        Ok(entry)
    }

    fn write_line(&self, project: &str, input: &Value, file: &str) -> Result<Value, String> {
        let path = self
            .file(project, file)
            .ok_or_else(|| format!("invalid projectId: {project:?}"))?;
        let mut entry = Map::new();
        entry.insert("at".into(), js::iso(self.clock.now_ms()).into());
        entry.insert("projectId".into(), project.into());
        if let Value::Object(input) = input {
            entry.extend(input.clone());
        }
        let wake = entry.get("wakeId").and_then(Value::as_str);
        if !entry.contains_key("origin")
            && let Some(origin) = self.wake_origin(wake)
        {
            entry.insert("origin".into(), origin);
        }
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string);
        entry.insert("id".into(), id.into());
        if !entry.contains_key("tabTitle") {
            let title = entry
                .get("tab")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .and_then(|tab| read_session_meta(&self.data, project, tab).ok().flatten())
                .and_then(|m| {
                    m.get("title")
                        .and_then(Value::as_str)
                        .map(|t| js::slice_to(t, 200))
                });
            entry.insert("tabTitle".into(), title.map_or(Value::Null, Value::String));
        }
        let entry = Value::Object(entry);

        let _held = lock(&self.writes);
        if let Some(root) = path.parent().and_then(|p| p.parent()) {
            private_dir(root)?;
        }
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| fsx::node_error(&e, "open", &path))?;
        file.write_all(format!("{}\n", json::stringify(&entry)).as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| fsx::node_error(&e, "write", &path))?;
        Ok(entry)
    }

    fn lines(&self, project: &str, file: &str) -> Vec<Value> {
        let Some(text) = self
            .file(project, file)
            .and_then(|p| fsx::read_text(&p).ok())
        else {
            return Vec::new();
        };
        text.split('\n')
            .filter(|l| !js::trim(l).is_empty())
            .filter_map(json::parse)
            .collect()
    }

    /// Oldest first; `limit` keeps the newest. A torn line is skipped. An
    /// intent whose act has no line yet stands at its own time.
    pub fn read(&self, project: &str, limit: Option<usize>, tab: Option<&str>) -> Vec<Value> {
        let mut all = self.lines(project, LEDGER_FILE);
        let settled: std::collections::HashSet<String> = all
            .iter()
            .filter_map(|e| e["id"].as_str().map(str::to_string))
            .collect();
        for lone in self.lines(project, INTENTS_FILE) {
            if lone["id"].as_str().is_some_and(|id| settled.contains(id)) {
                continue;
            }
            let at = lone["at"].as_str().unwrap_or_default();
            let after = all
                .iter()
                .rposition(|e| e["at"].as_str().is_some_and(|other| other <= at));
            all.insert(after.map_or(0, |i| i + 1), lone);
        }
        all.retain(|e| tab.is_none_or(|t| e.get("tab").and_then(Value::as_str) == Some(t)));
        if let Some(limit) = limit.filter(|l| *l > 0) {
            all.drain(..all.len().saturating_sub(limit));
        }
        all
    }
}
