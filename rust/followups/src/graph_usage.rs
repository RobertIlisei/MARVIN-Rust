//! `graph-usage.ts` (ADR-0124 C): graph calls against source reads, per tab.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use marvin_base::paths::{DataDir, is_safe_id, is_safe_project_dir};
use marvin_base::{fsx, js, json};
use serde_json::{Value, json};

use crate::lock;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub graph_calls: u64,
    pub file_reads: u64,
    pub bash_reads: u64,
}

impl Counts {
    fn is_zero(self) -> bool {
        self == Self::default()
    }

    fn plus(self, other: Self) -> Self {
        Self {
            graph_calls: self.graph_calls.saturating_add(other.graph_calls),
            file_reads: self.file_reads.saturating_add(other.file_reads),
            bash_reads: self.bash_reads.saturating_add(other.bash_reads),
        }
    }
}

/// A running turn's counters.
pub type Reader = Arc<dyn Fn() -> Counts + Send + Sync>;

pub struct GraphUsage {
    data: DataDir,
    live: Mutex<HashMap<String, Reader>>,
    files: Mutex<()>,
}

fn key(project: &str, session: &str) -> String {
    format!("{project}/{session}")
}

impl GraphUsage {
    pub fn new(data: DataDir) -> Self {
        Self {
            data,
            live: Mutex::default(),
            files: Mutex::default(),
        }
    }

    fn path(&self, project: &str, session: &str) -> Option<std::path::PathBuf> {
        if !is_safe_project_dir(project) || !is_safe_id(session) {
            return None;
        }
        Some(
            self.data
                .sessions_dir(project)?
                .join(format!("{session}.graph-usage.json")),
        )
    }

    fn stored(&self, project: &str, session: &str) -> Counts {
        let held = self
            .path(project, session)
            .and_then(|p| fsx::read_text(&p).ok())
            .and_then(|t| json::parse(&t));
        Self::counts(held)
    }

    fn counts(held: Option<Value>) -> Counts {
        let Some(raw) = held else {
            return Counts::default();
        };
        let n = |k: &str| {
            let v = raw.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            if v.is_finite() && v >= 0.0 {
                v.floor() as u64
            } else {
                0
            }
        };
        Counts {
            graph_calls: n("graphCalls"),
            file_reads: n("fileReads"),
            bash_reads: n("bashReads"),
        }
    }

    pub fn register_live(&self, project: &str, session: &str, read: Reader) {
        lock(&self.live).insert(key(project, session), read);
    }

    /// Adds a finished turn's counts to the tab's total.
    pub fn fold_turn(&self, project: &str, session: &str, turn: Counts) {
        lock(&self.live).remove(&key(project, session));
        if turn.is_zero() {
            return;
        }
        let Some(path) = self.path(project, session) else {
            return;
        };
        let _held = lock(&self.files);
        let held = match fsx::read_to_change(&path, Value::is_object) {
            Ok(held) => held,
            Err(why) => {
                crate::warn(&format!("[graph-usage] not counted: {why}"));
                return;
            }
        };
        let next = Self::counts(held).plus(turn);
        let text = json::stringify(&json!({
            "graphCalls": next.graph_calls,
            "fileReads": next.file_reads,
            "bashReads": next.bash_reads,
            "updatedAt": js::now_iso(),
        }));
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = fsx::write_atomic(&path, text);
    }

    /// The row's `graphUsage`; none for a tab that never read or asked.
    pub fn session(&self, project: &str, session: &str) -> Option<Value> {
        let running = lock(&self.live).get(&key(project, session)).cloned();
        let c = self
            .stored(project, session)
            .plus(running.map(|r| r()).unwrap_or_default());
        if c.is_zero() {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        let ratio = (c.graph_calls > 0).then(|| {
            let per = (c.file_reads + c.bash_reads) as f64 / c.graph_calls as f64;
            (per * 10.0 + 0.5).floor() / 10.0
        });
        let ratio = match ratio {
            #[allow(clippy::cast_possible_truncation)]
            Some(r) if r.fract() == 0.0 => Value::from(r as i64),
            Some(r) => Value::from(r),
            None => Value::Null,
        };
        Some(json!({
            "graphCalls": c.graph_calls,
            "fileReads": c.file_reads,
            "bashReads": c.bash_reads,
            "ratio": ratio,
        }))
    }
}
