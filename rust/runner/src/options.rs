//! What the program is started with. `options` is the one builder, and the
//! hooks and the gate are arguments of it: there is no start without them.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use marvin_claude::{CanUseTool, HookMatcher, McpGate, McpServer, Options, SystemPrompt};
use marvin_turns::effort;
use marvin_turns::host::RunInput;
use serde_json::{Map, Value, json};

const AGENTS: &str = include_str!("agents.json");

pub const DEFAULT_AUTO_COMPACT_WINDOW: u64 = 400_000;

/// `MARVIN_AUTO_COMPACT_WINDOW`, else the default.
pub fn auto_compact_window(raw: Option<&str>) -> u64 {
    let raw = raw.map(marvin_base::js::trim).filter(|r| !r.is_empty());
    let Some(raw) = raw else {
        return DEFAULT_AUTO_COMPACT_WINDOW;
    };
    raw.parse()
        .ok()
        .filter(|n| raw.bytes().all(|b| b.is_ascii_digit()) && (200_000..=1_000_000).contains(n))
        .unwrap_or_else(|| {
            marvin_turns::telemetry::warn(&format!(
                "[marvin] MARVIN_AUTO_COMPACT_WINDOW={raw:?} ignored: want an integer from 200000 to 1000000; using {DEFAULT_AUTO_COMPACT_WINDOW}"
            ));
            DEFAULT_AUTO_COMPACT_WINDOW
        })
}

/// The PATH of a turn: the program's folder first, then where tools are
/// installed, then what was inherited.
pub fn tool_path(
    program_dir: Option<&str>,
    node_dir: Option<&str>,
    home: &str,
    base: &str,
) -> String {
    let local = format!("{home}/.local/bin");
    let prepend = [
        program_dir,
        node_dir,
        Some("/opt/homebrew/bin"),
        Some("/usr/local/bin"),
        Some(local.as_str()),
    ];
    let mut out: Vec<&str> = Vec::new();
    for p in prepend.into_iter().flatten().chain(base.split(':')) {
        if !p.is_empty() && !out.contains(&p) {
            out.push(p);
        }
    }
    out.join(":")
}

/// What goes into a turn's environment, in the order it is laid on the
/// inherited one.
#[derive(Default)]
pub struct EnvParts {
    /// What the engine itself runs with.
    pub inherited: HashMap<String, String>,
    /// The tab's project variables and ports.
    pub tree: Vec<(String, String)>,
    /// Sign-in: `None` removes a name.
    pub auth: Vec<(String, Option<String>)>,
    pub telemetry: Vec<(String, String)>,
    pub work_dir: String,
    pub session: String,
    pub path: String,
    pub roles: Map<String, Value>,
    pub sandbox: Option<(&'static str, &'static str)>,
}

pub fn turn_env(parts: EnvParts) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = parts.inherited.clone().into_iter().collect();
    // A tab without a block must not see the one the engine inherited.
    env.remove("MARVIN_PORT_BASE");
    env.remove("MARVIN_PORT_COUNT");
    env.extend(parts.tree);
    for (name, value) in parts.auth {
        match value {
            Some(value) => env.insert(name, value),
            None => env.remove(&name),
        };
    }
    env.extend(parts.telemetry);
    let mut set = |name: &str, value: String| {
        env.insert(name.into(), value);
    };
    set("MARVIN_PROJECT_DIR", parts.work_dir);
    set("MARVIN_SESSION_ID", parts.session);
    set("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1".into());
    set("CLAUDE_CODE_ENABLE_TASKS", "0".into());
    set("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1".into());
    set("CLAUDE_CODE_FORK_SUBAGENT", "0".into());
    set("PATH", parts.path);
    for (name, default) in [
        ("CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH", "2"),
        ("CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS", "8"),
    ] {
        let kept = parts.inherited.get(name);
        set(name, kept.map_or_else(|| default.into(), Clone::clone));
    }
    for (name, value) in parts.roles {
        if let Value::String(value) = value {
            env.insert(name, value);
        }
    }
    if let Some((name, value)) = parts.sandbox {
        env.insert(name.into(), value.into());
    }
    env
}

/// `mcp__<server>` as the program spells it, for the servers a turn adds.
fn server_tool(name: &str) -> String {
    let safe = |c: char| match c {
        c if c.is_ascii_alphanumeric() || c == '_' || c == '-' => c.to_string(),
        // One `_` for each UTF-16 unit, as the original's pattern counts them.
        c => "_".repeat(c.len_utf16()),
    };
    format!("mcp__{}", name.chars().map(safe).collect::<String>())
}

/// The agents a turn offers, with the models of their roles. The scout and the
/// advisor are handed the turn's own `servers` beside MARVIN's.
pub fn agents(
    scout_model: Option<&str>,
    advisor_model: &str,
    advisor_effort: &str,
    extractor_model: Option<&str>,
    servers: &Map<String, Value>,
) -> Option<Map<String, Value>> {
    let mut agents: Map<String, Value> = serde_json::from_str(AGENTS).ok()?;
    let named = |m: Option<&str>| m.filter(|m| !m.is_empty()).unwrap_or("inherit").to_string();
    agents.get_mut("scout")?["model"] = named(scout_model).into();
    let advisor = agents.get_mut("advisor")?;
    advisor["model"] = advisor_model.into();
    advisor["effort"] = advisor_effort.into();
    for name in ["scout", "advisor"] {
        let tools = agents.get_mut(name)?["tools"].as_array_mut()?;
        let added = servers.keys().filter(|s| *s != "marvin-control");
        tools.extend(added.map(|s| Value::from(server_tool(s))));
    }
    agents.get_mut("graph-extractor")?["model"] = named(extractor_model).into();
    Some(agents)
}

/// Everything of a turn's start that is not the gate or the hooks.
pub struct Start {
    pub program: PathBuf,
    /// Under the name that the provider has for it.
    pub model: String,
    pub env: BTreeMap<String, String>,
    pub settings: Map<String, Value>,
    pub sandbox: Option<Map<String, Value>>,
    pub agents: Map<String, Value>,
    pub mcp_servers: Map<String, Value>,
    pub own_servers: Vec<McpServer>,
    pub plugins: Vec<PathBuf>,
}

/// The flag layer. What switches a safety setting comes after everything that
/// could override it.
pub fn settings(
    plugins_off: Map<String, Value>,
    compact_window: u64,
    skill_overrides: Option<Value>,
    role_settings: Map<String, Value>,
    deny_rules: Option<Vec<String>>,
) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("enabledPlugins".into(), plugins_off.into());
    out.insert("autoCompactWindow".into(), compact_window.into());
    if let Some(overrides) = skill_overrides {
        out.insert("skillOverrides".into(), overrides);
    }
    out.extend(role_settings);
    out.insert("disableSkillShellExecution".into(), true.into());
    out.extend(marvin_claude::isolation());
    if let Some(rules) = deny_rules {
        out.insert("permissions".into(), json!({"deny": rules}));
    }
    out
}

pub fn disallowed_tools(mode: &str) -> Vec<String> {
    let mut out: Vec<&str> = marvin_policy::gate::MAIN_DISALLOWED_TOOLS.to_vec();
    if mode == "ask" || mode == "plan" {
        out.extend(["Edit", "Write", "NotebookEdit"]);
    }
    out.into_iter().map(Into::into).collect()
}

pub fn options(
    input: &RunInput,
    start: Start,
    hooks: Vec<(String, Vec<HookMatcher>)>,
    gate: CanUseTool,
    own_calls: McpGate,
) -> Options {
    let mode = input.mode.as_deref().unwrap_or("agent");
    Options {
        executable: start.program,
        cwd: Some(input.cwd.clone().into()),
        env: Some(start.env),
        effort: Some(effort::resolve(Some(&input.thinking_mode), &start.model).into()),
        model: Some(start.model),
        system_prompt: SystemPrompt::ClaudeCode {
            append: Some(input.append_system_prompt.clone()),
            snapshot: Some(true),
            exclude_dynamic_sections: None,
        },
        disallowed_tools: disallowed_tools(mode),
        permission_mode: Some("default".into()),
        setting_sources: Some(vec!["user".into()]),
        settings: Some(start.settings),
        sandbox: start.sandbox,
        resume: input.session_id.clone().filter(|s| !s.is_empty()),
        // The original names no program, so its SDK asks for this on a resume.
        reads_initialize_at_boot: input.session_id.as_ref().is_some_and(|s| !s.is_empty()),
        allow_account_switch: input.turn.account_switch_allowed(),
        plugins: start.plugins,
        agents: Some(start.agents),
        mcp_servers: start.mcp_servers,
        sdk_mcp_servers: start.own_servers,
        hooks,
        can_use_tool: Some(gate),
        mcp_gate: Some(own_calls),
        ..Options::default()
    }
}
