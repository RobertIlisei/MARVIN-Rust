//! `supervisorToolDecision` of `supervisor-dispatch.ts`: the only tools a
//! supervisor turn may call. It has no write tools and starts no agents.

use std::path::{Component, Path, PathBuf};

use marvin_policy::fs_constants::is_secret_read_name;
use serde_json::Value;

use crate::mcp::SERVER_NAME;

/// Not offered to a wake. The program may offer it others, such as
/// `ListAgents`: the gate below refuses every tool it does not allow by name.
pub const DISALLOWED_TOOLS: [&str; 9] = [
    "Edit",
    "Write",
    "NotebookEdit",
    "Bash",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "TodoWrite",
];

pub const GRAPH_READ_TOOLS: [&str; 12] = [
    "graph_summary",
    "graph_search",
    "graph_neighbors",
    "graph_path",
    "graph_query",
    "graph_lookup",
    "graph_explain",
    "graph_affected",
    "graph_change_impact",
    "graph_community",
    "graph_god_nodes",
    "graph_diagnose",
];

#[derive(Debug, PartialEq, Eq)]
pub enum ToolDecision {
    Allow,
    /// `provenance`: a server posing as one of MARVIN's own.
    Deny {
        reason: String,
        provenance: bool,
    },
}

fn deny(reason: impl Into<String>) -> ToolDecision {
    ToolDecision::Deny {
        reason: reason.into(),
        provenance: false,
    }
}

fn names_secret(value: &str) -> bool {
    value.split(['\\', '/']).any(|seg| {
        !seg.is_empty()
            && (is_secret_read_name(seg)
                || is_secret_read_name(&seg.replace(['*', '?', '[', ']', '{', '}'], "")))
    })
}

/// `path.resolve`: by spelling, without the file system.
fn resolve(base: &Path, path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in base.join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The path without its links. Of a file that does not exist, the folder that
/// does is followed.
fn real(path: PathBuf) -> PathBuf {
    if let Ok(found) = std::fs::canonicalize(&path) {
        return found;
    }
    let found = path.ancestors().skip(1).find_map(|up| {
        let rest = path.strip_prefix(up).ok()?;
        Some(std::fs::canonicalize(up).ok()?.join(rest))
    });
    found.unwrap_or(path)
}

/// The fixed folder in front of a glob.
fn glob_base(pattern: &str) -> String {
    let Some(at) = pattern.find(['*', '?', '[', '{']) else {
        return pattern.into();
    };
    let head = &pattern[..at];
    if head.ends_with('/') {
        return head.into();
    }
    match head.rfind('/') {
        Some(0) => "/".into(),
        Some(slash) => head[..slash].into(),
        None => ".".into(),
    }
}

/// The files and folders a call names, and its name patterns.
fn named<'a>(tool: &str, input: &'a Value) -> (Vec<String>, Vec<&'a str>) {
    let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
    let mut targets = Vec::new();
    let mut patterns = Vec::new();
    match tool {
        "Read" => targets.extend(text("file_path").map(str::to_string)),
        "Grep" => {
            targets.push(text("path").unwrap_or(".").to_string());
            patterns.extend(text("glob"));
        }
        _ => {
            let base = text("path").unwrap_or(".");
            match text("pattern") {
                Some(pattern) => {
                    patterns.push(pattern);
                    let fixed = glob_base(pattern);
                    targets.push(if Path::new(pattern).is_absolute() {
                        if fixed.is_empty() { "/".into() } else { fixed }
                    } else {
                        Path::new(base).join(fixed).to_string_lossy().into_owned()
                    });
                }
                None => targets.push(base.to_string()),
            }
        }
    }
    (targets, patterns)
}

/// Whether a call reads in one of `trees`, the worktrees of tabs the user set
/// to "off", or searches a folder of MARVIN's that holds one. A search of the
/// whole project leaves them out by the program's own rules (`hidden_deny`).
pub fn reads_hidden(tool: &str, input: &Value, work_dir: &str, trees: &[String]) -> bool {
    if trees.is_empty() || !matches!(tool, "Read" | "Grep" | "Glob") {
        return false;
    }
    let root = real(resolve(Path::new("/"), work_dir));
    let trees: Vec<PathBuf> = trees.iter().map(|t| real(PathBuf::from(t))).collect();
    let (targets, _) = named(tool, input);
    targets.iter().any(|target| {
        let abs = resolve(&root, target);
        let found = real(abs.clone());
        // A folder above the project is refused as outside of it.
        [abs, found].iter().any(|p| {
            let above = |t: &PathBuf| *p != root && t.starts_with(p);
            trees.iter().any(|t| p.starts_with(t) || above(t))
        })
    })
}

/// The program's rules that keep these worktrees out of what a search returns.
pub fn hidden_deny(trees: &[String]) -> Vec<String> {
    trees.iter().map(|t| format!("Read(/{t}/**)")).collect()
}

fn read_refusal(
    tool: &str,
    input: &Value,
    work_dir: &str,
    supervisor_dir: &Path,
) -> Option<&'static str> {
    const SECRET: &str = "the supervisor does not read secret files (.env, keys, certificates)";
    let root = real(resolve(Path::new("/"), work_dir));
    let (targets, patterns) = named(tool, input);
    if patterns.iter().any(|p| names_secret(p)) {
        return Some(SECRET);
    }
    let supervisor_dir = real(supervisor_dir.to_path_buf());
    for target in targets {
        let abs = resolve(&root, &target);
        let found = real(abs.clone());
        if names_secret(&abs.to_string_lossy()) || names_secret(&found.to_string_lossy()) {
            return Some(SECRET);
        }
        // By its text, as the original: a sibling folder of that name too.
        let under = |p: &Path| {
            p.as_os_str()
                .as_encoded_bytes()
                .starts_with(supervisor_dir.as_os_str().as_encoded_bytes())
        };
        if under(&abs) || under(&found) {
            return Some("the supervisor does not read its own data directory");
        }
        if !found.starts_with(&root) {
            return Some("the supervisor reads only inside the project");
        }
    }
    None
}

/// `server`: the MCP server's name and source, as the CLI reports them.
pub fn tool_decision(
    tool: &str,
    input: &Value,
    work_dir: &str,
    supervisor_dir: &Path,
    server: Option<(&str, &str)>,
) -> ToolDecision {
    if DISALLOWED_TOOLS.contains(&tool) {
        return deny(format!(
            "{tool} is not in the supervisor's tool set — it has no write tools (ADR-0127 §2)"
        ));
    }
    if matches!(tool, "Read" | "Grep" | "Glob") {
        return match read_refusal(tool, input, work_dir, supervisor_dir) {
            Some(why) => deny(why),
            None => ToolDecision::Allow,
        };
    }
    if let Some(name) = tool.strip_prefix("mcp__marvin-graph__") {
        if !GRAPH_READ_TOOLS.contains(&name) {
            return deny(format!(
                "{tool} writes under graphify-out/; the supervisor writes no file"
            ));
        }
        return match server {
            Some((_, source)) if source != "sdk" => ToolDecision::Deny {
                reason: format!(
                    "a non-in-process server named like marvin-graph (source \"{source}\")"
                ),
                provenance: true,
            },
            _ => ToolDecision::Allow,
        };
    }
    if tool.starts_with("mcp__marvin-supervise__") {
        return match server {
            Some((SERVER_NAME, "sdk")) => ToolDecision::Allow,
            _ => {
                let got = server.map_or_else(
                    || "no provenance".to_string(),
                    |(_, source)| format!("source \"{source}\""),
                );
                ToolDecision::Deny {
                    reason: format!(
                        "marvin-supervise is admitted only from the in-process server (got {got})"
                    ),
                    provenance: true,
                }
            }
        };
    }
    deny(format!("{tool} is not in the supervisor's tool set"))
}
