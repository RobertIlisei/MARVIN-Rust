//! `subagent-registry.ts`, and which call comes from which subagent.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;

pub const IMPLEMENTER_TYPE: &str = "implementer";

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub turn: String,
    pub subagent_type: String,
    pub worktree: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct TaskStarted<'a> {
    pub task_id: &'a str,
    pub subagent_type: Option<&'a str>,
    pub prompt: Option<&'a str>,
}

/// A `system/task_started` event.
pub fn task_started(event: &Value) -> Option<TaskStarted<'_>> {
    let text = |key| event.get(key).and_then(Value::as_str);
    if text("type") != Some("system") || text("subtype") != Some("task_started") {
        return None;
    }
    Some(TaskStarted {
        task_id: text("task_id")?,
        subagent_type: text("subagent_type"),
        prompt: text("prompt"),
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
pub struct Subagents {
    bindings: Mutex<HashMap<String, Binding>>,
}

impl Subagents {
    /// An implementer is bound to a worktree only when its brief names exactly
    /// one of the registered ones.
    pub fn bind(
        &self,
        turn: &str,
        task_id: &str,
        subagent_type: &str,
        prompt: Option<&str>,
        worktrees: &[String],
    ) -> Binding {
        let prompt = prompt.filter(|_| subagent_type == IMPLEMENTER_TYPE);
        let mut named = prompt
            .into_iter()
            .flat_map(|p| worktrees.iter().filter(move |w| p.contains(w.as_str())));
        let binding = Binding {
            turn: turn.into(),
            subagent_type: subagent_type.into(),
            worktree: named.next().cloned().filter(|_| named.next().is_none()),
        };
        lock(&self.bindings).insert(task_id.into(), binding.clone());
        binding
    }

    pub fn lookup(&self, agent_id: &str) -> Option<Binding> {
        lock(&self.bindings).get(agent_id).cloned()
    }

    pub fn clear(&self, turn: &str) {
        lock(&self.bindings).retain(|_, b| b.turn != turn);
    }
}

/// `tool_use_id` to the subagent that made the call, filled by the hook before
/// the permission request arrives.
#[derive(Default)]
pub struct Callers {
    calls: Mutex<HashMap<String, Option<String>>>,
}

impl Callers {
    pub fn note(&self, tool_use_id: &str, agent_id: Option<&str>) {
        lock(&self.calls).insert(tool_use_id.into(), agent_id.map(Into::into));
    }

    /// The outer nothing: the hook never saw this call, so who made it is not
    /// known. A caller treats that as not to be run.
    pub fn take(&self, tool_use_id: &str) -> Option<Option<String>> {
        lock(&self.calls).remove(tool_use_id)
    }
}
