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
    /// The dispatch that started it.
    pub tool_use_id: Option<&'a str>,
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
        tool_use_id: text("tool_use_id"),
        subagent_type: text("subagent_type"),
        prompt: text("prompt"),
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A dispatch that gave its subagent a name.
struct Named {
    turn: String,
    name: String,
    call: String,
    /// Nothing until the subagent started.
    agent: Option<String>,
}

#[derive(Default)]
pub struct Subagents {
    bindings: Mutex<HashMap<String, Binding>>,
    names: Mutex<Vec<Named>>,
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

    /// The dispatch `call` was let through, and names its subagent.
    pub fn named(&self, turn: &str, name: &str, call: &str) {
        lock(&self.names).push(Named {
            turn: turn.into(),
            name: name.into(),
            call: call.into(),
            agent: None,
        });
    }

    /// The dispatch `call` started `agent`.
    pub fn started(&self, call: &str, agent: &str) {
        for named in lock(&self.names).iter_mut().filter(|n| n.call == call) {
            named.agent = Some(agent.into());
        }
    }

    /// The subagent of this turn that `to` means, by its id or its name; the
    /// last one of a name.
    pub fn recipient(&self, turn: &str, to: &str) -> Option<String> {
        // A background command is a task too, with no subagent type.
        let own = |id: &str| {
            self.lookup(id)
                .is_some_and(|b| b.turn == turn && !b.subagent_type.is_empty())
        };
        if own(to) {
            return Some(to.into());
        }
        let last = lock(&self.names)
            .iter()
            .rfind(|n| n.turn == turn && n.name == to)
            .and_then(|n| n.agent.clone());
        last.filter(|id| own(id))
    }

    pub fn clear(&self, turn: &str) {
        lock(&self.bindings).retain(|_, b| b.turn != turn);
        lock(&self.names).retain(|n| n.turn != turn);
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
