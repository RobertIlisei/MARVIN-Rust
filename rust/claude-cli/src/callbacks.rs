//! What the program asks the host: permission questions and hook calls.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Map, Value, json};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// A `can_use_tool` question. `request` keeps every field the program sent.
#[derive(Debug, Clone)]
pub struct PermissionRequest {
    pub request: Map<String, Value>,
}

impl PermissionRequest {
    fn text(&self, key: &str) -> Option<&str> {
        self.request.get(key).and_then(Value::as_str)
    }
    pub fn tool_name(&self) -> &str {
        self.text("tool_name").unwrap_or_default()
    }
    pub fn input(&self) -> Value {
        self.request
            .get("input")
            .cloned()
            .unwrap_or_else(|| json!({}))
    }
    pub fn tool_use_id(&self) -> &str {
        self.text("tool_use_id").unwrap_or_default()
    }
    /// Set when the call comes from a subagent. MARVIN's read-only rule keys on it.
    pub fn agent_id(&self) -> Option<String> {
        agent_of(self.request.get("agent_id"))
    }
    pub fn blocked_path(&self) -> Option<&str> {
        self.text("blocked_path")
    }
    pub fn decision_reason(&self) -> Option<&str> {
        self.text("decision_reason")
    }
    pub fn suggestions(&self) -> Option<&Value> {
        self.request.get("permission_suggestions")
    }
}

/// Who an `agent_id` names. Anything that is there and not null is a
/// subagent's mark, whatever its type: it must never pass for the main loop.
pub fn agent_of(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(id) => Some(id.clone()),
        other => Some(other.to_string()),
    }
}

#[derive(Debug, Clone)]
pub enum PermissionResult {
    Allow {
        updated_input: Option<Value>,
        updated_permissions: Option<Value>,
    },
    Deny {
        message: String,
        interrupt: bool,
    },
}

impl PermissionResult {
    pub(crate) fn into_wire(self, tool_use_id: Option<&Value>) -> Value {
        let mut out = Map::new();
        match self {
            Self::Allow {
                updated_input,
                updated_permissions,
            } => {
                out.insert("behavior".into(), "allow".into());
                if let Some(v) = updated_input {
                    out.insert("updatedInput".into(), v);
                }
                if let Some(v) = updated_permissions {
                    out.insert("updatedPermissions".into(), v);
                }
            }
            Self::Deny { message, interrupt } => {
                out.insert("behavior".into(), "deny".into());
                out.insert("message".into(), message.into());
                out.insert("interrupt".into(), interrupt.into());
            }
        }
        if let Some(id) = tool_use_id {
            out.insert("toolUseID".into(), id.clone());
        }
        Value::Object(out)
    }
}

/// An `Err` goes back as a control error, never as an allow.
pub type CanUseTool =
    Arc<dyn Fn(PermissionRequest) -> BoxFuture<Result<PermissionResult, String>> + Send + Sync>;

/// `(input, tool_use_id)` to the hook's JSON output (`{}` means "no opinion").
///
/// The call itself is made as the request is read, in the order of the lines,
/// so it can take a place in a line there; it must not wait. What it returns
/// runs in a task of its own.
pub type HookCallback =
    Arc<dyn Fn(Value, Option<String>) -> BoxFuture<Result<Value, String>> + Send + Sync>;

/// Asked before an in-process tool runs, with the server, the tool, the call's
/// id and the arguments. `false`: the tool is not run.
pub type McpGate = Arc<dyn Fn(&str, &str, Option<&str>, &Value) -> bool + Send + Sync>;

#[derive(Clone, Default)]
pub struct HookMatcher {
    pub matcher: Option<String>,
    pub hooks: Vec<HookCallback>,
    /// Seconds, for all hooks of this matcher. The program enforces it.
    pub timeout: Option<u64>,
    /// A hook that fails, or gives no answer in time, stops the call instead of
    /// letting it go on.
    pub block_on_failure: bool,
}

pub fn can_use_tool<F, Fut>(f: F) -> CanUseTool
where
    F: Fn(PermissionRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<PermissionResult, String>> + Send + 'static,
{
    Arc::new(move |r| Box::pin(f(r)))
}

pub fn hook<F, Fut>(f: F) -> HookCallback
where
    F: Fn(Value, Option<String>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    Arc::new(move |i, t| Box::pin(f(i, t)))
}
