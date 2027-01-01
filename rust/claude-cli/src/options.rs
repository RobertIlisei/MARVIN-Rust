//! Options to argv, environment and the `initialize` request, in the order the
//! TypeScript SDK produces them (`tests/parity.rs` compares both).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::SDK_VERSION;
use crate::callbacks::{CanUseTool, HookMatcher};
use crate::mcp::McpServer;

#[derive(Debug, Clone, Default)]
pub enum SystemPrompt {
    /// The SDK sends an empty system prompt when none is given.
    #[default]
    Empty,
    Text(String),
    /// Claude Code's own prompt, plus `append`.
    ClaudeCode {
        append: Option<String>,
        snapshot: Option<bool>,
        exclude_dynamic_sections: Option<bool>,
    },
}

/// Gets the program's stderr as it arrives.
pub type StderrSink = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone, Default)]
pub struct Options {
    /// The `claude` program, with its full path.
    pub executable: PathBuf,
    pub cwd: Option<PathBuf>,
    /// The child's whole environment. `None` inherits this process's.
    pub env: Option<BTreeMap<String, String>>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub max_turns: Option<u32>,
    pub system_prompt: SystemPrompt,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    /// Built-in tools offered to the model; `Some(vec![])` offers none.
    pub tools: Option<Vec<String>>,
    pub permission_mode: Option<String>,
    pub allow_dangerously_skip_permissions: bool,
    pub include_partial_messages: bool,
    /// `None` loads every source; `Some(vec![])` loads none.
    pub setting_sources: Option<Vec<String>>,
    /// No MCP server but the ones given here.
    pub strict_mcp_config: bool,
    /// Inline flag-layer settings, sent on the command line (`settingsDelivery: "argv"`).
    pub settings: Option<Map<String, Value>>,
    pub sandbox: Option<Map<String, Value>>,
    pub resume: Option<String>,
    /// The SDK's `readsInitializeAtBoot`: the program waits for `initialize`
    /// before it loads anything.
    pub reads_initialize_at_boot: bool,
    pub resume_session_at: Option<String>,
    /// Lets the current sign-in go on with a session another account or key
    /// started. Its history is then sent on the current one.
    pub allow_account_switch: bool,
    pub fork_session: bool,
    pub session_id: Option<String>,
    pub persist_session: Option<bool>,
    pub enable_file_checkpointing: bool,
    /// Local plugin directories.
    pub plugins: Vec<PathBuf>,
    /// Agent definitions, in the SDK's `AgentDefinition` shape.
    pub agents: Option<Map<String, Value>>,
    /// Servers the program starts itself (stdio, http), in the SDK's shape.
    pub mcp_servers: Map<String, Value>,
    pub sdk_mcp_servers: Vec<McpServer>,
    pub mcp_gate: Option<crate::callbacks::McpGate>,
    /// The longest line taken from the program. Nothing: 64 MB.
    pub max_line_bytes: Option<usize>,
    /// How much output may wait for the caller before the program is made to
    /// wait. Nothing: 64 MB.
    pub max_queued_bytes: Option<usize>,
    /// `(event, matchers)` in registration order.
    pub hooks: Vec<(String, Vec<HookMatcher>)>,
    pub can_use_tool: Option<CanUseTool>,
    pub stderr: Option<StderrSink>,
    /// The SDK's `verbatimPrompts`: the program sends the prompt as written, with
    /// no `@path` expansion and no slash command.
    pub verbatim_prompts: bool,
}

/// The process to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

fn truthy(v: Option<&String>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// `--flag value`, or `--flag=value` when the value looks like a flag.
fn pair(args: &mut Vec<String>, flag: &str, value: &str) {
    if value.len() > 1 && value.starts_with('-') {
        args.push(format!("{flag}={value}"));
    } else {
        args.extend([flag.to_owned(), value.to_owned()]);
    }
}

impl Options {
    pub(crate) fn command(&self) -> Result<Command, String> {
        Ok(Command {
            args: self.args()?,
            env: self.environment(),
        })
    }

    fn args(&self) -> Result<Vec<String>, String> {
        let mut a: Vec<String> = [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
        ]
        .map(String::from)
        .into();
        let mut eq = |flag: &str, value: &str| a.push(format!("{flag}={value}"));
        if let Some(v) = &self.effort {
            eq("--effort", v);
        }
        if let Some(v) = self.max_turns.filter(|n| *n > 0) {
            eq("--max-turns", &v.to_string());
        }
        if let Some(v) = &self.model {
            eq("--model", v);
        }
        if self.can_use_tool.is_some() {
            eq("--permission-prompt-tool", "stdio");
        }
        if let Some(v) = &self.resume {
            eq("--resume", v);
        }
        if !self.allowed_tools.is_empty() {
            eq("--allowedTools", &self.allowed_tools.join(","));
        }
        if !self.disallowed_tools.is_empty() {
            eq("--disallowedTools", &self.disallowed_tools.join(","));
        }
        if let Some(v) = &self.tools {
            eq("--tools", &v.join(","));
        }
        if let Some(v) = &self.setting_sources {
            eq("--setting-sources", &v.join(","));
        }
        if let Some(v) = &self.permission_mode {
            eq("--permission-mode", v);
        }
        if self.strict_mcp_config {
            a.push("--strict-mcp-config".into());
        }
        if self.allow_dangerously_skip_permissions {
            a.push("--allow-dangerously-skip-permissions".into());
        }
        if self.include_partial_messages {
            a.push("--include-partial-messages".into());
        }
        if !self.mcp_servers.is_empty() || self.reads_initialize_at_boot {
            a.push("--await-initialize".into());
        }
        for p in &self.plugins {
            a.push(format!("--plugin-dir={}", p.display()));
        }
        if self.allow_account_switch && self.resume.is_some() {
            a.push("--allow-account-switch".into());
        }
        if self.fork_session {
            a.push("--fork-session".into());
        }
        if let Some(v) = &self.resume_session_at {
            a.push(format!("--resume-session-at={v}"));
        }
        if let Some(v) = &self.session_id {
            a.push(format!("--session-id={v}"));
        }
        if self.persist_session == Some(false) {
            a.push("--no-session-persistence".into());
        }
        let mut settings = self.settings.clone();
        if let Some(sandbox) = &self.sandbox {
            let settings = settings.get_or_insert_with(Map::new);
            if settings.contains_key("sandbox") {
                return Err(
                    "`sandbox` inside settings and the sandbox option together are not supported"
                        .into(),
                );
            }
            let mut merged = sandbox.clone();
            if merged.get("enabled") == Some(&Value::Bool(true))
                && !merged.contains_key("failIfUnavailable")
            {
                merged.insert("failIfUnavailable".into(), true.into());
            }
            settings.insert("sandbox".into(), Value::Object(merged));
        }
        if let Some(s) = settings {
            pair(&mut a, "--settings", &Value::Object(s).to_string());
        }
        Ok(a)
    }

    fn environment(&self) -> BTreeMap<String, String> {
        let given = self.env.is_some();
        let mut env = self.env.clone().unwrap_or_else(|| {
            std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect()
        });
        let default = |env: &mut BTreeMap<String, String>, k: &str, v: &str| {
            if env.get(k).is_none_or(String::is_empty) {
                env.insert(k.into(), v.into());
            }
        };
        default(&mut env, "CLAUDE_CODE_ENTRYPOINT", "sdk-ts");
        default(&mut env, "CLAUDE_AGENT_SDK_VERSION", SDK_VERSION);
        if self.enable_file_checkpointing {
            env.insert(
                "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING".into(),
                "true".into(),
            );
        }
        if !env
            .keys()
            .any(|k| k.eq_ignore_ascii_case("CLAUDE_CODE_SDK_READS_SESSION_STATE"))
        {
            env.insert("CLAUDE_CODE_SDK_READS_SESSION_STATE".into(), "1".into());
        }
        if !given {
            env.remove("CLAUDE_CODE_AGENT_PROGRESS_SUMMARIES");
        }
        env.remove("NODE_OPTIONS");
        if truthy(env.get("DEBUG_CLAUDE_AGENT_SDK")) {
            env.insert("DEBUG".into(), "1".into());
        } else {
            env.remove("DEBUG");
        }
        let crash = ["BUN_ENABLE_CRASH_REPORTING", "BUN_CRASH_REPORT_URL"];
        if !crash
            .iter()
            .any(|k| env.get(*k).is_some_and(|v| !v.is_empty()))
        {
            env.insert("BUN_ENABLE_CRASH_REPORTING".into(), "0".into());
        }
        env
    }

    /// The `initialize` control request. `hook_ids` come from the caller, which
    /// keeps the callbacks under the same ids.
    pub(crate) fn initialize_request(&self, hooks: Option<Map<String, Value>>) -> Value {
        let mut r = Map::new();
        r.insert("subtype".into(), "initialize".into());
        if let Some(h) = hooks {
            r.insert("hooks".into(), Value::Object(h));
        }
        if !self.sdk_mcp_servers.is_empty() {
            let names: Vec<Value> = self
                .sdk_mcp_servers
                .iter()
                .map(|s| s.name.clone().into())
                .collect();
            r.insert("sdkMcpServers".into(), names.into());
            let manifests: Map<String, Value> = self
                .sdk_mcp_servers
                .iter()
                .filter_map(|s| Some((s.name.clone(), s.manifest()?)))
                .collect();
            if !manifests.is_empty() {
                r.insert("sdkMcpServerManifests".into(), Value::Object(manifests));
            }
        }
        match &self.system_prompt {
            SystemPrompt::Empty => {
                r.insert("systemPrompt".into(), vec![Value::from("")].into());
            }
            SystemPrompt::Text(t) => {
                r.insert("systemPrompt".into(), vec![Value::from(t.clone())].into());
            }
            SystemPrompt::ClaudeCode {
                append,
                snapshot,
                exclude_dynamic_sections,
            } => {
                if let Some(v) = append {
                    r.insert("appendSystemPrompt".into(), v.clone().into());
                }
                if let Some(v) = snapshot {
                    r.insert("systemPromptSnapshot".into(), (*v).into());
                }
                if let Some(v) = exclude_dynamic_sections {
                    r.insert("excludeDynamicSections".into(), (*v).into());
                }
            }
        }
        if let Some(a) = &self.agents {
            r.insert("agents".into(), Value::Object(a.clone()));
        }
        if !self.mcp_servers.is_empty() {
            r.insert("mcpServers".into(), Value::Object(self.mcp_servers.clone()));
        }
        Value::Object(r)
    }
}
