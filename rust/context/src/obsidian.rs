//! The project folder as an Obsidian vault (`obsidian-vault.ts`,
//! `obsidian-mcp.ts`). Nothing is written through a link out of the project.

use marvin_base::spawn::StartAsync as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::json;
use marvin_claude::{McpServer, Tool, ToolResult};
use marvin_files::links::leaves_project;
use marvin_graph::graphify;
use marvin_notes::backlog::{relink_backlog_notes, rewrite_backlog_index};
use marvin_notes::plans::index::rewrite_plans_index;
use marvin_notes::tools::memory::rewrite_memory_index;
use marvin_notes::tools::schema::{Kind, optional, validate};
use serde_json::{Map, Value, json};

use crate::plugin_dir::staging;
use crate::texts;
use crate::util::fill;

const IGNORE_FILTERS: [&str; 11] = [
    "node_modules/",
    ".git/",
    ".next/",
    ".turbo/",
    "dist/",
    "build/",
    ".build/",
    "coverage/",
    "playwright-report/",
    "graphify-out/cache/",
    "graphify-out/obsidian/",
];
const HIDDEN_FOLDER_PLUGINS: [&str; 2] = ["hidden-folders-access", "show-hidden-files"];
const MAX_APP_JSON: u64 = 1024 * 1024;
const EXPORT_LIMIT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultStatus {
    pub is_vault: bool,
    pub memory: usize,
    pub backlog: usize,
    pub plans: usize,
    pub graph_notes: bool,
    pub graph_canvas: bool,
    pub hidden_folder_plugin: bool,
    pub dataview_plugin: bool,
}

fn count_md(dir: PathBuf) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".md"))
            .count()
    })
}

fn enabled_plugin(dot: &Path, ids: &[&str]) -> bool {
    let path = dot.join("community-plugins.json");
    if !fs::metadata(&path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| {
        v.as_array().is_some_and(|list| {
            list.iter()
                .any(|id| id.as_str().is_some_and(|id| ids.contains(&id)))
        })
    })
}

pub fn vault_status(work_dir: &Path) -> VaultStatus {
    let dot = work_dir.join(".obsidian");
    VaultStatus {
        is_vault: dot.exists(),
        memory: count_md(work_dir.join(".marvin/memory")),
        backlog: count_md(work_dir.join(".marvin/backlog")),
        plans: count_md(work_dir.join(".marvin/plans")),
        graph_notes: work_dir.join("graphify-out/obsidian").exists(),
        graph_canvas: work_dir.join("graphify-out/obsidian/graph.canvas").exists(),
        hidden_folder_plugin: enabled_plugin(&dot, &HIDDEN_FOLDER_PLUGINS),
        dataview_plugin: enabled_plugin(&dot, &["dataview"]),
    }
}

/// Written beside its place and renamed over it. A link that stays in the
/// project is followed, as the original writes through it.
fn replace(path: &Path, content: &[u8]) -> Result<(), String> {
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let temporary = staging(path);
    let done = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| std::io::Write::write_all(&mut file, content))
        .and_then(|()| fs::rename(&temporary, path));
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    done.map_err(|e| marvin_base::fsx::node_error(&e, "open", path))
}

/// Add our ignore filters to the vault's settings and keep everything else.
/// A settings file that cannot be read as an object is left alone.
fn merge_ignore_filters(dot: &Path) -> Result<Vec<String>, String> {
    let path = dot.join("app.json");
    let mut config = Map::new();
    let there = path.exists();
    if there {
        // A pipe, or far too large, is left alone.
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_APP_JSON) {
            return Ok(Vec::new());
        }
        match fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
        {
            Some(Value::Object(object)) => config = object,
            _ => return Ok(Vec::new()),
        }
    }
    let current = config
        .get("userIgnoreFilters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let added: Vec<String> = IGNORE_FILTERS
        .iter()
        .filter(|f| !current.iter().any(|c| c.as_str() == Some(**f)))
        .map(|f| f.to_string())
        .collect();
    if added.is_empty() && there {
        return Ok(added);
    }
    let mut all = current;
    all.extend(added.iter().map(|f| json!(f)));
    config.insert("userIgnoreFilters".into(), Value::Array(all));
    let text = format!("{}\n", json::stringify_pretty(&Value::Object(config)));
    replace(&path, text.as_bytes())?;
    Ok(added)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `MARVIN.md`, written anew each time.
pub fn render_index_note(status: &VaultStatus, project: &str) -> String {
    let hidden = if status.hidden_folder_plugin {
        ""
    } else {
        texts::INDEX_HIDDEN
    };
    let canvas = if status.graph_canvas {
        texts::INDEX_CANVAS
    } else {
        ""
    };
    let views = if status.dataview_plugin {
        fill(texts::INDEX_DATAVIEW, &[".marvin"; 3])
    } else {
        texts::INDEX_NO_DATAVIEW.to_string()
    };
    let (memory, backlog, plans) = (status.memory, status.backlog, status.plans);
    fill(
        texts::INDEX_NOTE,
        &[
            project,
            hidden,
            &memory.to_string(),
            plural(memory),
            &backlog.to_string(),
            plural(backlog),
            &plans.to_string(),
            plural(plans),
            canvas,
            &views,
        ],
    )
}

pub struct Init {
    pub created: bool,
    pub filters_added: Vec<String>,
    pub status: VaultStatus,
}

/// Make the project a vault, or bring it up to date. Never replaces the user's
/// settings or notes.
pub fn init_vault(work_dir: &Path, project: &str) -> Result<Init, String> {
    let before = vault_status(work_dir);
    let dot = work_dir.join(".obsidian");
    // All three before the first write: a set-up is made whole or not at all.
    if let Some(out) = [".obsidian", ".obsidian/app.json", "MARVIN.md"]
        .into_iter()
        .find(|rel| leaves_project(work_dir, &work_dir.join(rel)))
    {
        return Err(format!(
            "{out} is a link out of the project; MARVIN does not write through it, so the vault was not set up."
        ));
    }
    fs::create_dir_all(&dot).map_err(|e| marvin_base::fsx::node_error(&e, "mkdir", &dot))?;
    let filters_added = merge_ignore_filters(&dot)?;
    let status = vault_status(work_dir);
    let note = render_index_note(&status, project);
    replace(&work_dir.join("MARVIN.md"), note.as_bytes())?;
    Ok(Init {
        created: !before.is_vault,
        filters_added,
        status,
    })
}

struct Server {
    cwd: PathBuf,
    env: Vec<(String, String)>,
    home: String,
}

/// A folder under the system's temporary one that is removed when dropped.
struct Stage(PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Server {
    /// The code graph as one Obsidian canvas. graphify writes a note per node
    /// beside it, so it exports elsewhere and only the canvas is kept.
    async fn export_canvas(&self) -> String {
        let target = self.cwd.join("graphify-out/obsidian");
        if [target.join("graph.canvas"), target]
            .iter()
            .any(|p| leaves_project(&self.cwd, p))
        {
            return "graph canvas not written: graphify-out/obsidian is a link out of the project."
                .into();
        }
        let stage = Stage(staging(&std::env::temp_dir().join("marvin-canvas")));
        match self.export_into(&stage.0).await {
            Ok(detail) => detail,
            Err(why) => fill(texts::CANVAS_SKIPPED, &[&why]),
        }
    }

    async fn export_into(&self, stage: &Path) -> Result<String, String> {
        fs::create_dir(stage).map_err(|e| marvin_base::fsx::node_error(&e, "mkdir", stage))?;
        let (env, home) = (self.env.clone(), self.home.clone());
        let program =
            tokio::task::spawn_blocking(move || graphify::resolve_bin(&env, &home, &mut None))
                .await
                .map_err(|e| e.to_string())?;
        let folder = stage.to_string_lossy().into_owned();
        let args = ["export", "obsidian", "--dir", folder.as_str()];
        let failed = format!("Command failed: {program} {}", args.join(" "));
        let mut command = tokio::process::Command::from(marvin_base::spawn::command(
            &program,
            self.env
                .iter()
                .rev()
                .find(|(k, _)| k == "PATH")
                .map(|(_, v)| v.as_str()),
        ));
        command
            .args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(graphify::graphify_env(&self.env, graphify::cpus()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match tokio::time::timeout(EXPORT_LIMIT, command.start_status()).await {
            Ok(Ok(status)) if status.success() => {}
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(graphify::MISSING_HINT.to_string());
            }
            _ => return Err(failed),
        }
        let canvas = stage.join("graph.canvas");
        if !fs::symlink_metadata(&canvas).is_ok_and(|m| m.is_file()) {
            return Ok(texts::CANVAS_NONE.to_string());
        }
        let target = self.cwd.join("graphify-out/obsidian");
        fs::create_dir_all(&target)
            .map_err(|e| marvin_base::fsx::node_error(&e, "mkdir", &target))?;
        let content = fs::read(&canvas).map_err(|e| e.to_string())?;
        replace(&target.join("graph.canvas"), &content)?;
        Ok(texts::CANVAS_OK.to_string())
    }

    fn status_text(&self) -> String {
        let s = vault_status(&self.cwd);
        let mut text = if s.is_vault {
            texts::STATUS_IS_VAULT
        } else {
            texts::STATUS_NOT_VAULT
        }
        .to_string();
        let counts = [s.memory, s.backlog, s.plans].map(|n| n.to_string());
        text.push_str(&fill(
            texts::STATUS_NOTES,
            &counts.each_ref().map(String::as_str),
        ));
        text.push_str(if s.graph_notes {
            texts::STATUS_GRAPH_NOTES
        } else {
            texts::STATUS_NO_GRAPH_NOTES
        });
        if s.is_vault && !s.hidden_folder_plugin {
            text.push_str(texts::STATUS_HIDDEN);
        }
        text
    }

    async fn init(&self, export: bool) -> ToolResult {
        let name = self
            .cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let res = match init_vault(&self.cwd, &name) {
            Ok(res) => res,
            Err(why) => return ToolResult::error(fill(texts::INIT_FAILED, &[&why])),
        };
        // The indexes are written anew, so the vault is linked when it opens.
        // One that is a link out of the project is left alone and named.
        let mut held: Vec<&str> = Vec::new();
        let mut ours = |rel: &'static str| {
            let out = leaves_project(&self.cwd, &self.cwd.join(rel));
            if out {
                held.push(rel);
            }
            !out
        };
        let mut relinked = 0;
        if ours(".marvin/backlog.md") {
            relinked += rewrite_backlog_index(&self.cwd).unwrap_or(0);
        }
        if ours(".marvin/memory.md") {
            relinked += rewrite_memory_index(&self.cwd).unwrap_or(0);
        }
        if ours(".marvin/plans.md") {
            relinked += rewrite_plans_index(&self.cwd).unwrap_or(0);
        }
        let items = relink_backlog_notes(&self.cwd);
        let graph = if export {
            self.export_canvas().await
        } else {
            texts::INIT_NOT_REQUESTED.to_string()
        };
        let status = &res.status;
        let mut text = if res.created {
            texts::INIT_CREATED
        } else {
            texts::INIT_EXISTED
        }
        .to_string();
        if !res.filters_added.is_empty() {
            let n = res.filters_added.len().to_string();
            text.push_str(&fill(texts::INIT_FILTERS, &[&n]));
        }
        let counts = [status.memory, status.backlog, status.plans, relinked].map(|n| n.to_string());
        text.push_str(&fill(
            texts::INIT_SURFACES,
            &counts.each_ref().map(String::as_str),
        ));
        if items > 0 {
            text.push_str(&fill(texts::INIT_ITEMS, &[&items.to_string()]));
        } else {
            text.push('.');
        }
        text.push(' ');
        text.push_str(&graph);
        if !held.is_empty() {
            let list = held.join(", ");
            text.push_str(&format!(
                " Left as they are, being links out of the project: {list}."
            ));
        }
        if !status.hidden_folder_plugin {
            text.push_str(texts::INIT_HIDDEN);
        }
        text.push_str(texts::INIT_TAIL);
        ToolResult::text(text)
    }
}

/// The two vault tools for the project at `root`.
pub fn obsidian_server(root: PathBuf) -> McpServer {
    let env: Vec<(String, String)> = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let home = std::env::var("HOME").unwrap_or_default();
    obsidian_server_with(root, env, home)
}

/// The same with the environment graphify is found and run with.
pub fn obsidian_server_with(root: PathBuf, env: Vec<(String, String)>, home: String) -> McpServer {
    let server = Arc::new(Server {
        cwd: root,
        env,
        home,
    });
    let schema = |properties: Value| {
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": properties,
        })
    };
    let status = server.clone();
    let status = Tool::new(
        "obsidian_status",
        texts::STATUS_DESCRIPTION,
        schema(json!({})),
        move |args| {
            let server = status.clone();
            async move {
                Ok(match validate("obsidian_status", &[], &args) {
                    Ok(_) => ToolResult::text(server.status_text()),
                    Err(why) => ToolResult::error(why),
                })
            }
        },
    );
    let export = json!({"exportGraph": {
        "description": texts::EXPORT_GRAPH_DESCRIPTION,
        "type": "boolean",
    }});
    let init = Tool::new(
        "obsidian_init",
        texts::INIT_DESCRIPTION,
        schema(export),
        move |args| {
            let server = server.clone();
            async move {
                let fields = [optional("exportGraph", Kind::Bool)];
                Ok(match validate("obsidian_init", &fields, &args) {
                    Ok(args) => {
                        let export = args.get("exportGraph") != Some(&Value::Bool(false));
                        server.init(export).await
                    }
                    Err(why) => ToolResult::error(why),
                })
            }
        },
    );
    McpServer::new("marvin-obsidian", "1.0.0", vec![status, init])
}
