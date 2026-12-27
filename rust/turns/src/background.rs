//! `background-tasks.ts`: the program's background tasks, and a bound on
//! silence.

use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: String,
    pub task_type: String,
    pub description: String,
}

/// The live set: each report replaces it.
#[derive(Debug, Default)]
pub struct Ledger {
    tasks: Vec<Task>,
}

impl Ledger {
    pub fn replace(&mut self, tasks: Vec<Task>) {
        self.tasks.clear();
        for task in tasks {
            match self.tasks.iter_mut().find(|t| t.id == task.id) {
                Some(held) => *held = task,
                None => self.tasks.push(task),
            }
        }
    }

    pub fn live(&self) -> usize {
        self.tasks.len()
    }

    pub fn has_live(&self) -> bool {
        !self.tasks.is_empty()
    }

    pub fn has_live_agent(&self) -> bool {
        self.tasks.iter().any(|t| t.task_type == "local_agent")
    }

    pub fn describe(&self) -> String {
        self.tasks
            .iter()
            .map(|t| format!("{}:{}", t.task_type, t.description))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn system_event(event: &Value, subtype: &str) -> bool {
    event.get("type").and_then(Value::as_str) == Some("system")
        && event.get("subtype").and_then(Value::as_str) == Some(subtype)
}

/// The list of a `background_tasks_changed` event, or nothing for another one.
pub fn tasks_of(event: &Value) -> Option<Vec<Task>> {
    if !system_event(event, "background_tasks_changed") {
        return None;
    }
    let tasks = event.get("tasks").and_then(Value::as_array);
    Some(
        tasks
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let text = |key| t.get(key).and_then(Value::as_str);
                Some(Task {
                    id: text("task_id")?.into(),
                    task_type: text("task_type").unwrap_or("undefined").into(),
                    description: text("description").unwrap_or("undefined").into(),
                })
            })
            .collect(),
    )
}

pub fn notification_task_id(event: &Value) -> Option<&str> {
    if !system_event(event, "task_notification") {
        return None;
    }
    event.get("task_id").and_then(Value::as_str)
}

/// A deadline this far past was slept through, not waited out.
const LATE: Duration = Duration::from_secs(1);

#[derive(Debug)]
pub struct Bound {
    max_silence: Duration,
    due: Option<Instant>,
}

impl Bound {
    pub fn new(max_silence: Duration) -> Self {
        Self {
            max_silence,
            due: None,
        }
    }

    pub fn armed(&self) -> bool {
        self.due.is_some()
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Nothing when already armed: the first deadline stays.
    pub fn arm(&mut self, now: Instant) {
        if self.due.is_none() {
            self.due = Some(now + self.max_silence);
        }
    }

    pub fn touch(&mut self, now: Instant) {
        if self.due.is_some() {
            self.due = Some(now + self.max_silence);
        }
    }

    pub fn clear(&mut self) {
        self.due = None;
    }

    /// True once when the deadline passed. One slept through starts again.
    pub fn expired(&mut self, now: Instant) -> bool {
        match self.due {
            Some(due) if now >= due => {
                if now.duration_since(due) > LATE {
                    self.due = Some(now + self.max_silence);
                    return false;
                }
                self.due = None;
                true
            }
            _ => false,
        }
    }
}
