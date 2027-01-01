//! The graph tools as the MCP server `marvin-graph`. The model reads the names,
//! descriptions, schemas and texts.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use marvin_base::js;
use marvin_claude::{McpServer, Tool, ToolResult};
use marvin_notes::tools::schema::{self, Field, Kind, optional, required};
use serde_json::{Map, Value, json};

use crate::Graph;
use crate::callers::{self, Question, Sources};
use crate::cross;
use crate::doc::{self, Link, Node};
use crate::exec::{self, Failure, Output, Run};
use crate::graphify::{self, MISSING_HINT, extras_hint, var};
use crate::impact;
use crate::names::FORMER;
use crate::read::{self, Scope};
use crate::refresh::{GraphRoot, resolve_graph_root};
use crate::search;
use crate::sections;
use crate::slice::SliceError;
use crate::stale;
use crate::steps;
use crate::terse::{AffectedRequest, TerseRun};
use crate::text;

/// What the model is told about each tool.
const LISTING: &str = include_str!("tools.json");

/// The server of one turn: `root` is the project, `cwd` the checkout the
/// session runs in.
pub fn graph_server(graph: Arc<Graph>, root: PathBuf, cwd: PathBuf) -> McpServer {
    let session = Arc::new(Session {
        graph,
        work_dir: root.display().to_string(),
        cwd: cwd.display().to_string(),
    });
    let listed: Vec<Value> = serde_json::from_str(LISTING).unwrap_or_default();
    let tool = |name: String, description: String, input: Value| {
        let (session, called) = (session.clone(), name.clone());
        Tool::new(name, description, input, move |args| {
            let (session, called) = (session.clone(), called.clone());
            async move { session.call(&called, &args).await }
        })
    };
    let mut tools: Vec<Tool> = listed
        .into_iter()
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?.to_string();
            let description = entry.get("description")?.as_str()?.to_string();
            let input = entry.get("inputSchema")?.clone();
            let loaded = entry.get("_meta")?.get("anthropic/alwaysLoad")?.as_bool()?;
            let tool = tool(name, description, input);
            // The server is `always_load`: only the deferred tools say otherwise.
            Some(if loaded {
                tool
            } else {
                tool.always_load(false)
            })
        })
        .collect();
    tools.extend(
        FORMER
            .iter()
            .map(|f| tool(f.name.to_string(), String::new(), json!({"type": "object"})).unlisted()),
    );
    let mut server = McpServer::new("marvin-graph", "0.0.4", tools);
    server.always_load = true;
    server
}

/// What became of a tool that is no longer listed: a resumed session or a
/// project's own rule may still name it.
enum Renamed {
    To(&'static str, Value),
    Gone(&'static str),
}

fn renamed(tool: &str, args: &Value) -> Option<Renamed> {
    let with = |set: &[(&str, Value)], from: &[(&str, &str)]| {
        let mut out = Map::new();
        for (key, value) in set {
            out.insert(key.to_string(), value.clone());
        }
        for (key, held) in from {
            if let Some(value) = args.get(held) {
                out.insert(key.to_string(), value.clone());
            }
        }
        Value::Object(out)
    };
    let scope = ("scope", "scope");
    Some(match tool {
        "graph_neighbors" | "graph_explain" => Renamed::To(
            "graph_lookup",
            with(
                &[("kind", "neighbors".into())],
                &[("target", "node"), ("limit", "limit"), scope],
            ),
        ),
        "graph_community" => Renamed::To(
            "graph_summary",
            with(
                &[],
                &[("community", "community"), ("limit", "limit"), scope],
            ),
        ),
        "graph_god_nodes" => Renamed::To(
            "graph_summary",
            with(&[("show", "hubs".into())], &[("limit", "top")]),
        ),
        "graph_cycles" => Renamed::To(
            "graph_summary",
            with(&[("show", "cycles".into())], &[("limit", "limit"), scope]),
        ),
        "graph_diagnose" => Renamed::To(
            "graph_summary",
            with(
                &[("show", "duplicates".into())],
                &[("limit", "maxExamples")],
            ),
        ),
        "graph_save_result" | "graph_reflect" => Renamed::Gone(
            "This tool is gone: no session read the saved answers back. Nothing to do. For a fact the next session needs use `remember`, for work left over `backlog_add`. Files under graphify-out/memory and graphify-out/reflections stay as they are.",
        ),
        "graph_benchmark" => Renamed::Gone(
            "This tool is gone. In a shell from the project root: `graphify benchmark graphify-out/graph.json`.",
        ),
        "graph_export_callflow" => Renamed::Gone(
            "This tool is gone. In a shell from the project root: `graphify export callflow-html` writes the page under graphify-out/.",
        ),
        _ => return None,
    })
}

/// What a slice says about the graph it was cut from.
struct Whole {
    gods: HashSet<String>,
    defined: HashMap<String, usize>,
}

pub struct Session {
    pub graph: Arc<Graph>,
    pub work_dir: String,
    pub cwd: String,
}

type Answer = Result<ToolResult, String>;
type Args = Map<String, Value>;

fn text(out: impl Into<String>) -> Answer {
    Ok(ToolResult::text(out))
}

fn error(out: impl Into<String>) -> Answer {
    Ok(ToolResult::error(out))
}

fn string<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn int(args: &Args, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_f64).map(|n| n as i64)
}

fn strings(args: &Args, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn scopes(args: &Args) -> &'static [Scope] {
    match string(args, "scope") {
        Some("all") => &[Scope::Code, Scope::Knowledge],
        Some("knowledge") => &[Scope::Knowledge],
        _ => &[Scope::Code],
    }
}

/// Cut long labels so one sample line cannot fill the context.
pub fn trunc_label(s: &str, max: usize) -> String {
    if js::len(s) <= max {
        s.to_string()
    } else {
        format!("{}…", js::slice_to(s, max - 1))
    }
}

fn label(s: &str) -> String {
    trunc_label(s, 100)
}

/// The last `n` units, whole characters only.
fn last_units(s: &str, n: usize) -> &str {
    let mut units = 0;
    let mut from = s.len();
    for (at, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        from = at;
    }
    &s[from..]
}

fn error_message(f: &Failure) -> String {
    let hint = if f.missing() {
        Some(MISSING_HINT)
    } else {
        extras_hint(&f.message, &f.out.stderr)
    };
    match hint {
        Some(hint) => format!("{}\n\n{hint}", f.message),
        None => f.message.clone(),
    }
}

/// With what the program said on stdout: an ambiguous name lists the ids there.
fn failure_text(what: &str, f: &Failure) -> String {
    let message = error_message(f);
    match js::trim(&f.out.stdout) {
        "" => format!("{what} failed: {message}"),
        said => format!("{what} failed: {message}\n\n{said}"),
    }
}

fn spawn_message((message, missing): &(String, bool)) -> String {
    let hint = if *missing {
        Some(MISSING_HINT)
    } else {
        extras_hint(message, "")
    };
    match hint {
        Some(hint) => format!("{message}\n\n{hint}"),
        None => message.clone(),
    }
}

const BUDGET: i64 = 2000;
const MB: usize = 1024 * 1024;

fn dsn_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

const SCOPES: Field = optional("scope", Kind::Enum(&["code", "knowledge", "all"]));
const TEXT: Kind = Kind::Str {
    min: Some(1),
    max: None,
};

const fn up_to(min: i64, max: i64) -> Kind {
    Kind::Int {
        above: (min, true),
        max: Some(max),
    }
}

const fn texts(max: Option<u32>) -> Kind {
    Kind::Strings { each: Some(1), max }
}

/// What each tool accepts, in the order zod reports it.
fn fields(tool: &str) -> Vec<Field> {
    match tool {
        "graph_summary" => vec![
            SCOPES,
            optional(
                "show",
                Kind::Enum(&["overview", "hubs", "cycles", "duplicates"]),
            ),
            optional("community", Kind::IntOrStr),
            optional("limit", up_to(1, 200)),
        ],
        "graph_search" => vec![
            required("query", TEXT),
            optional("limit", up_to(1, 50)),
            SCOPES,
        ],
        "graph_path" => vec![
            required("from", TEXT),
            required("to", TEXT),
            optional("relations", texts(Some(6))),
            SCOPES,
        ],
        "graph_query" => vec![
            required("question", TEXT),
            optional("budget", up_to(200, 8000)),
            optional("dfs", Kind::Bool),
            optional("context", texts(Some(6))),
            optional("seed", texts(Some(4))),
            SCOPES,
        ],
        "graph_lookup" => vec![
            required("kind", Kind::Enum(graphify::LOOKUP_KINDS)),
            required("target", TEXT),
            optional("target2", TEXT),
            optional("depth", up_to(1, 3)),
            optional("limit", up_to(1, 100)),
            SCOPES,
        ],
        "graph_affected" => vec![
            required("symbol", TEXT),
            optional("depth", up_to(1, 3)),
            optional("limit", up_to(1, 100)),
        ],
        "graph_change_impact" => vec![
            optional("files", texts(Some(500))),
            optional("base", TEXT),
            optional("limit", up_to(1, 200)),
        ],
        "graph_index_schema" => vec![optional(
            "dsnEnv",
            Kind::Pattern {
                source: "^[A-Z_][A-Z0-9_]*$",
                matches: dsn_name,
            },
        )],
        _ => Vec::new(),
    }
}

async fn document(read: impl FnOnce() -> Result<String, String> + Send + 'static) -> Answer {
    match steps::aside(read).await {
        Ok(Ok(said)) => text(said),
        Ok(Err(why)) => error(why),
        Err(e) => error(e.to_string()),
    }
}

impl Session {
    fn root(&self) -> GraphRoot {
        resolve_graph_root(&self.work_dir, Some(&self.cwd))
    }

    fn git_root(&self) -> &str {
        if self.cwd.is_empty() {
            &self.work_dir
        } else {
            &self.cwd
        }
    }

    /// Resolved per call: a worktree's own graph can appear mid-session.
    fn path_for(&self, scope: Scope) -> String {
        match scope {
            Scope::Code => read::graph_path(&self.root().root, scope),
            Scope::Knowledge => read::graph_path(&self.work_dir, scope),
        }
    }

    fn too_large(&self, path: &str) -> Option<u64> {
        read::too_large_mb(&self.graph.env, path)
    }

    fn too_large_message(&self, path: &str, mb: u64, hint: &str) -> String {
        read::too_large_message(&self.graph.env, path, mb, Some(hint))
    }

    async fn graphify(
        &self,
        args: &[String],
        cwd: &str,
        timeout: Duration,
        max_buffer: usize,
    ) -> Result<Output, Failure> {
        let bin = self.graph.graphify_bin().await;
        let env = self.graph.graphify_env();
        exec::run(Run {
            cwd: Some(cwd),
            timeout,
            max_buffer,
            ..Run::new(&bin, args, &env)
        })
        .await
    }

    /// One call: the arguments checked, the answer, and the notes that say
    /// which graph spoke and what it does not know yet. A name MARVIN offered
    /// before answers under the new one.
    pub async fn call(self: &Arc<Self>, tool: &str, args: &Value) -> Answer {
        let from = Instant::now();
        let (answer, steps) = steps::of(self.answer(tool, args)).await;
        let took = from.elapsed();
        if took >= self.graph.slow_after {
            // The name is the model's: only one that is offered is written down.
            let known = !fields(tool).is_empty() || renamed(tool, args).is_some();
            let tool = if known { tool } else { "unknown" };
            (self.graph.slow_log)(&format!("tool={tool} {}", steps.line(took)));
        }
        answer
    }

    async fn answer(self: &Arc<Self>, tool: &str, args: &Value) -> Answer {
        let (now, moved) = match renamed(tool, args) {
            None => (None, None),
            Some(Renamed::Gone(why)) => return error(why),
            Some(Renamed::To(name, args)) => {
                let kind = ["kind", "show"].iter().find_map(|k| args.get(k)?.as_str());
                let with = kind.map_or(String::new(), |k| format!(" ({k})"));
                (
                    Some((name, args)),
                    Some(format!("({tool} is now {name}{with}; call that.)")),
                )
            }
        };
        let (tool, args) = match &now {
            Some((name, args)) => (*name, args),
            None => (tool, args),
        };
        let fields = fields(tool);
        let args = schema::validate(tool, &fields, args)?;
        let knowledge =
            fields.iter().any(|f| f.name == "scope") && string(args, "scope") == Some("knowledge");
        let root = self.root();
        let (answer, edited) = tokio::join!(self.run(tool, args), async {
            if knowledge || tool == "graph_index_schema" {
                return None;
            }
            stale::edited_note(&self.graph.env, &root.root, &self.text_root()).await
        });
        let mut answer = answer?;
        let mut notes = vec![moved];
        if !knowledge {
            notes.push(root.note.map(str::to_string));
            notes.push(self.graph.stale_note(&root.root).map(str::to_string));
            notes.push(edited);
        }
        answer.content.extend(
            notes
                .into_iter()
                .flatten()
                .map(|note| json!({"type": "text", "text": note})),
        );
        Ok(answer)
    }

    async fn run(self: &Arc<Self>, tool: &str, args: &Args) -> Answer {
        match tool {
            "graph_query" => self.query(args).await,
            "graph_lookup" => self.lookup(args).await,
            "graph_search" => self.search(args).await,
            "graph_affected" => self.affected(args).await,
            "graph_change_impact" => self.change_impact(args).await,
            "graph_index_schema" => self.index_schema(args).await,
            "graph_summary" if args.get("community").is_some_and(|c| !c.is_null()) => {
                self.aside(args, Session::community).await
            }
            "graph_summary" => match string(args, "show") {
                Some("hubs") => self.god_nodes(args).await,
                Some("cycles") => self.cycles(args).await,
                Some("duplicates") => self.diagnose(args).await,
                _ => self.aside(args, Session::summary).await,
            },
            "graph_path" => self.aside(args, Session::path).await,
            _ => error(format!("There is no graph tool named {tool}.")),
        }
    }

    /// The graph is parsed here: off the async threads.
    async fn aside(self: &Arc<Self>, args: &Args, answer: fn(&Session, &Args) -> Answer) -> Answer {
        let (session, args) = (self.clone(), args.clone());
        steps::aside(move || answer(&session, &args))
            .await
            .map_err(|e| e.to_string())?
    }

    fn summary(&self, args: &Args) -> Answer {
        let graph = &self.graph;
        let mut sections = Vec::new();
        // The original looks for the word "absent" in the text, so a node of
        // that name turned a good answer into an error.
        let mut absent = 0;
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            if let Some(mb) = self.too_large(&path) {
                sections.push(format!(
                    "[{sc} graph] {}",
                    self.too_large_message(&path, mb, "use `show: \"hubs\"` (answers through the CLI) and graph_query for orientation.")
                ));
                continue;
            }
            let summary = read::summarize(&graph.memo, &graph.env, &path)?;
            if !summary.ok {
                let fix = if scope == Scope::Knowledge {
                    "\n  MARVIN builds it at the start of a turn when a document changed; if it stays missing, look for `[knowledge-watchdog]` in MARVIN's log (~/Library/Logs/MARVIN)"
                } else {
                    "\n  Build it with: /graphify ."
                };
                sections.push(format!(
                    "[{sc} graph] absent or unreadable — {}{fix}",
                    summary.error.as_deref().unwrap_or("unknown reason")
                ));
                absent += 1;
                continue;
            }
            let mut lines = vec![
                format!(
                    "[{sc} graph] {} nodes · {} edges · {} communities (updated {})",
                    summary.nodes,
                    summary.edges,
                    summary.communities_total,
                    summary.updated_at.as_deref().unwrap_or("unknown")
                ),
                "  God nodes (structural spine):".to_string(),
            ];
            for g in &summary.god_nodes {
                lines.push(format!(
                    "    - {}  [{} edges]  (id: {})",
                    label(&g.label),
                    g.degree,
                    g.id
                ));
            }
            lines.push("  Top communities:".into());
            let mut unnamed = 0;
            for c in summary.communities.iter().take(10) {
                let samples: Vec<String> = c
                    .sample_labels
                    .iter()
                    .take(5)
                    .map(|l| trunc_label(l, 60))
                    .collect();
                // The name is what orients; "[12] 44 nodes" does not.
                let named = match &c.name {
                    Some(name) => format!("{} ", trunc_label(name, 60)),
                    None => {
                        unnamed += 1;
                        String::new()
                    }
                };
                lines.push(format!(
                    "    - {named}[{}] {} nodes — {}",
                    js::number_to_string(c.id),
                    c.size,
                    samples.join(" · ")
                ));
            }
            if unnamed > 0 {
                lines.push(format!(
                    "  ({unnamed} of the top communities are unnamed — run `graphify label . --backend=claude-cli` to name them; no API key needed.)"
                ));
            }
            sections.push(lines.join("\n"));
        }
        let joined = sections.join("\n\n");
        if absent == sections.len() {
            error(joined)
        } else {
            text(joined)
        }
    }

    async fn search(self: &Arc<Self>, args: &Args) -> Answer {
        let query = string(args, "query").unwrap_or_default().to_string();
        let limit = int(args, "limit").unwrap_or(10).max(0) as usize;
        let mut sections = Vec::new();
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            if let Some(mb) = self.too_large(&path) {
                let found = self.large_query(&path, &query, mb).await;
                sections.push(format!("[{sc}] {found}"));
                continue;
            }
            let (graph, asked) = (self.graph.clone(), query.clone());
            let hits = steps::aside(move || {
                let Some(doc) = read::load(&graph.memo, &graph.env, &path) else {
                    return Ok(Vec::new());
                };
                let hits = search::search(&doc, &asked, limit)?;
                if hits.is_empty() {
                    // Perhaps a part of a word.
                    return read::rank(&doc, &asked, limit as f64);
                }
                Ok(hits)
            })
            .await
            .map_err(|e| e.to_string())??;
            if hits.is_empty() {
                sections.push(format!("[{sc}] no hits for \"{query}\""));
                continue;
            }
            let mut lines = vec![format!("[{sc}] hits for \"{query}\":")];
            for h in hits {
                let src = h.place().map_or(String::new(), |p| format!(" · {p}"));
                let community = h.community.map_or(String::new(), |c| {
                    format!(" · community {}", js::number_to_string(c))
                });
                lines.push(format!(
                    "  - {}  [degree {}{community}{src}]  (id: {})",
                    label(&h.label),
                    h.degree,
                    h.id.as_deref().unwrap_or("undefined")
                ));
            }
            sections.push(lines.join("\n"));
        }
        text(sections.join("\n\n"))
    }

    /// A graph too large to parse here is asked through `graphify query`.
    async fn large_query(&self, path: &str, question: &str, mb: u64) -> String {
        let args = [
            "query",
            question,
            "--budget",
            &BUDGET.to_string(),
            "--graph",
            path,
        ]
        .map(String::from);
        let run = self
            .graphify(&args, &self.work_dir, Duration::from_secs(30), MB)
            .await;
        match run.as_ref().map(|out| js::trim(&out.stdout)) {
            Ok(out) if !out.is_empty() => {
                format!("(via graphify CLI — graph is {mb} MB)\n{out}")
            }
            _ => read::too_large_message(&self.graph.env, path, mb, None),
        }
    }

    fn neighbors(&self, args: &Args) -> Answer {
        let node = string(args, "target").unwrap_or_default();
        let cap = int(args, "limit").unwrap_or(20).max(0) as usize;
        let mut sections = Vec::new();
        let mut found_any = false;
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            if let Some(mb) = self.too_large(&path) {
                let hint = format!(
                    "use graph_lookup with kind 'callers' or 'callees' (answers through the CLI), or in a shell from the project root: graphify explain \"{node}\" --graph {path}."
                );
                sections.push(format!(
                    "[{sc}] {}",
                    self.too_large_message(&path, mb, &hint)
                ));
                continue;
            }
            let doc = read::load(&self.graph.memo, &self.graph.env, &path);
            let result = match &doc {
                Some(doc) => read::neighbors(doc, node, cap)?,
                None => None,
            };
            let Some((found, neighbors)) = result else {
                sections.push(format!("[{sc}] no node matching '{node}'"));
                continue;
            };
            found_any = true;
            let src = found.file().map_or(String::new(), |f| format!(" · {f}"));
            let mut lines = vec![format!(
                "[{sc}] neighbours of '{}' (id: {}{src}):",
                label(found.name()),
                found.id_text()
            )];
            for n in &neighbors {
                let arrow = if n.out { "→" } else { "←" };
                let other = n
                    .source_file
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .map_or(String::new(), |f| format!(" · {f}"));
                lines.push(format!(
                    "  {arrow} {} [{}]  {}{other}  (id: {})",
                    n.relation,
                    n.confidence,
                    label(&n.label),
                    n.id
                ));
            }
            if neighbors.is_empty() {
                lines.push("  (no neighbours — this node is isolated)".into());
            }
            sections.push(lines.join("\n"));
        }
        if found_any {
            text(sections.join("\n\n"))
        } else {
            error(sections.join("\n"))
        }
    }

    fn path(&self, args: &Args) -> Answer {
        let from = string(args, "from").unwrap_or_default();
        let to = string(args, "to").unwrap_or_default();
        let relations = strings(args, "relations");
        let mut sections = Vec::new();
        let mut found_any = false;
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            if let Some(mb) = self.too_large(&path) {
                let hint = format!(
                    "in a shell from the project root: graphify chain \"{from}\" \"{to}\" --graph {path} (shortest call path), or graphify path \"{from}\" \"{to}\" --graph {path}."
                );
                sections.push(format!(
                    "[{sc}] {}",
                    self.too_large_message(&path, mb, &hint)
                ));
                continue;
            }
            let doc = read::load(&self.graph.memo, &self.graph.env, &path);
            let ends = match &doc {
                Some(doc) => (read::resolve(doc, from)?, read::resolve(doc, to)?),
                None => (None, None),
            };
            let (Some((start, _)), Some((end, _)), Some(doc)) = (ends.0, ends.1, &doc) else {
                let missing: Vec<String> = [(ends.0.is_none(), from), (ends.1.is_none(), to)]
                    .iter()
                    .filter(|(gone, _)| *gone)
                    .map(|(_, name)| format!("'{name}'"))
                    .collect();
                sections.push(format!(
                    "[{sc}] endpoint not found: {}",
                    missing.join(" and ")
                ));
                continue;
            };
            let (start, end) = (label(start.name()), label(end.name()));
            let Some(hops) = read::shortest_path(doc, from, to, &relations)? else {
                let why = if relations.is_empty() {
                    " — different components.".to_string()
                } else {
                    format!(
                        " over relations [{}] — drop the filter to allow weaker edges (references, cites).",
                        relations.join(", ")
                    )
                };
                sections.push(format!("[{sc}] no path between '{start}' and '{end}'{why}"));
                continue;
            };
            found_any = true;
            let mut lines = vec![format!(
                "[{sc}] shortest path ({} hops): {start} → {end}",
                hops.len() - 1
            )];
            for (i, hop) in hops.iter().enumerate() {
                let file = hop
                    .source_file
                    .as_deref()
                    .filter(|f| !f.is_empty())
                    .map_or(String::new(), |f| format!("  ({f})"));
                // A hop carries the relation of the edge it leaves by.
                match i.checked_sub(1).map(|p| &hops[p]) {
                    None => lines.push(format!("  {}{file}", label(&hop.label))),
                    Some(edge) => lines.push(format!(
                        "    --{} [{}]-->  {}{file}",
                        edge.relation.as_deref().unwrap_or("related"),
                        edge.confidence.as_deref().unwrap_or("EXTRACTED"),
                        label(&hop.label)
                    )),
                }
            }
            sections.push(lines.join("\n"));
        }
        if found_any {
            text(sections.join("\n\n"))
        } else {
            error(sections.join("\n\n"))
        }
    }

    async fn query(&self, args: &Args) -> Answer {
        let question = string(args, "question").unwrap_or_default();
        let budget = int(args, "budget").unwrap_or(BUDGET).to_string();
        let mut sections = Vec::new();
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            let mut call = ["query", question, "--budget", &budget, "--graph", &path]
                .map(String::from)
                .to_vec();
            if args.get("dfs") == Some(&Value::Bool(true)) {
                call.push("--dfs".into());
            }
            for (flag, key) in [("--context", "context"), ("--seed", "seed")] {
                for value in strings(args, key) {
                    call.extend([flag.to_string(), value]);
                }
            }
            let run = self
                .graphify(&call, &self.work_dir, Duration::from_secs(60), 4 * MB)
                .await;
            sections.push(match run {
                Ok(out) if js::trim(&out.stdout).is_empty() => {
                    let said = match js::trim(&out.stderr) {
                        "" => "is the graph present?",
                        said => said,
                    };
                    format!("[{sc}] graphify query returned no output — {said}")
                }
                Ok(out) => format!("[{sc}]\n{}", js::trim(&out.stdout)),
                // Exit 3 lists the candidate ids on stdout: they are the answer.
                Err(f) => format!("[{sc}] {}", failure_text("graphify query", &f)),
            });
        }
        text(sections.join("\n\n"))
    }

    /// The lookups and `cycles`: what an exit status other than 0 means.
    fn terse_failure(&self, what: &str, run: &TerseRun, too_old: String) -> Answer {
        let out = js::trim(&run.stdout);
        let stderr = js::trim(&run.stderr);
        if graphify::is_unknown_command(&format!("{}{}", run.stderr, run.stdout)) {
            return error(too_old);
        }
        if run.timed_out {
            return error(format!("graphify {what} timed out."));
        }
        if let Some(spawn) = &run.spawn_error {
            return error(format!("graphify {what} failed: {}", spawn_message(spawn)));
        }
        let said = if out.is_empty() { stderr } else { out };
        let code = run.code.map_or("null".to_string(), |code| code.to_string());
        error(format!(
            "graphify {what} exit {code}: {}",
            js::slice_to(said, 1500)
        ))
    }

    async fn lookup(self: &Arc<Self>, args: &Args) -> Answer {
        let kind = string(args, "kind").unwrap_or_default();
        let target = string(args, "target").unwrap_or_default();
        let limit = int(args, "limit");
        match kind {
            "callers" | "tests" => {
                let depth = int(args, "depth").unwrap_or(1);
                return self.callers(target, depth, limit, kind == "tests").await;
            }
            "neighbors" => {
                return self.aside(args, Session::neighbors).await;
            }
            "section" => {
                let Some(what) = string(args, "target2").filter(|w| !js::trim(w).is_empty()) else {
                    return error(
                        "graph_lookup section needs `target2`: a heading of the document, or a line.",
                    );
                };
                if !sections::is_document(js::trim(target)) {
                    return error("graph_lookup section reads Markdown files only.");
                }
                let (root, file) = (self.text_root(), js::trim(target).to_string());
                let what = what.to_string();
                return document(move || sections::section(&root, &file, &what)).await;
            }
            "outline" if sections::is_document(js::trim(target)) => {
                let (root, file) = (self.text_root(), js::trim(target).to_string());
                let limit = limit.unwrap_or(100).max(1) as usize;
                return document(move || sections::headings(&root, &file, limit)).await;
            }
            "implements" | "depends_on" => {
                let path = self.path_for(Scope::Code);
                if let Some(mb) = self.too_large(&path) {
                    let relation = if kind == "implements" {
                        "implements"
                    } else {
                        "depends_on"
                    };
                    return error(self.too_large_message(&path, mb, &format!(
                        "in a shell from the project root: graphify affected \"{target}\" --relation {relation} --graph {path}."
                    )));
                }
                let (target, implements) = (target.to_string(), kind == "implements");
                let limit = limit.unwrap_or(30).max(0) as usize;
                let files = text::files(&self.graph.env, &self.text_root()).await;
                return self
                    .with_sources(files, move |s| {
                        if implements {
                            callers::implementing(s, &target, limit)
                        } else {
                            callers::depending(s.doc, s.graph_root, &target, limit)
                        }
                    })
                    .await;
            }
            _ => {}
        }
        let bin = self.graph.graphify_bin().await;
        let found = self.graph.graphify_version(&bin).await;
        if found.is_some_and(|v| v < graphify::LOOKUP_MIN_VERSION) {
            return error(graphify::lookup_version_message(found));
        }
        let built = graphify::lookup_args(
            kind,
            target,
            string(args, "target2"),
            &self.path_for(Scope::Code),
        );
        let mut call = match built {
            Ok(call) => call,
            Err(why) => return error(why),
        };
        let mut run = self.graph.run_terse(&call, &self.work_dir).await;
        // One real definition and an import of its name: asked again by file.
        if run.code == Some(3)
            && let Some(place) = run.only_definition()
        {
            call[1] = place;
            run = self.graph.run_terse(&call, &self.work_dir).await;
        }
        if run.code != Some(0) {
            return self.terse_failure(kind, &run, graphify::lookup_version_message(None));
        }
        let out = js::trim(&run.stdout);
        if kind == "chain" && out.starts_with("no call path") {
            let end = js::trim(string(args, "target2").unwrap_or_default());
            return text(format!(
                "{out} in the graph. The graph misses calls, for example into another crate or package, in a macro or through a closure, so this is no proof that there is none. A path goes from the caller to what it calls. graph_affected on '{end}' searches the text as well."
            ));
        }
        if !out.is_empty() {
            return text(out);
        }
        if graphify::is_unknown_command(&run.stderr) {
            return error(graphify::lookup_version_message(None));
        }
        let said = match js::trim(&run.stderr) {
            "" => String::new(),
            said => format!(" — {said}"),
        };
        text(format!("graphify {kind} returned no output{said}"))
    }

    async fn cycles(&self, args: &Args) -> Answer {
        if string(args, "scope") == Some("knowledge") {
            return error(
                "Import cycles are read from import links, which only the code graph has; use scope 'code'.",
            );
        }
        let bin = self.graph.graphify_bin().await;
        let found = self.graph.graphify_version(&bin).await;
        if found.is_some_and(|v| v < graphify::CYCLES_MIN_VERSION) {
            return error(graphify::cycles_version_message(found));
        }
        let call = graphify::cycles_args(int(args, "limit"), &self.path_for(Scope::Code));
        let run = self.graph.run_terse(&call, &self.work_dir).await;
        if run.code != Some(0) {
            return self.terse_failure("cycles", &run, graphify::cycles_version_message(None));
        }
        let out = js::trim(&run.stdout);
        if !out.is_empty() {
            return text(graphify::format_cycles(out));
        }
        if graphify::is_unknown_command(&run.stderr) {
            return error(graphify::cycles_version_message(None));
        }
        text("graphify cycles returned no output.")
    }

    /// The checkout whose text is searched: a tab's own, also while the
    /// project's graph answers for it.
    fn text_root(&self) -> String {
        let root = self.root();
        root.worktree.unwrap_or(root.root)
    }

    async fn affected(self: &Arc<Self>, args: &Args) -> Answer {
        self.callers(
            string(args, "symbol").unwrap_or_default(),
            int(args, "depth").unwrap_or(1),
            int(args, "limit"),
            false,
        )
        .await
    }

    /// Who calls a symbol; with `tests`, only the calls that tests make.
    async fn callers(
        self: &Arc<Self>,
        symbol: &str,
        depth: i64,
        limit: Option<i64>,
        tests: bool,
    ) -> Answer {
        let limit = limit.unwrap_or(30).max(0) as usize;
        let path = self.path_for(Scope::Code);
        let root = self.root().root;
        let text_root = self.text_root();
        let files = text::files(&self.graph.env, &text_root).await;
        if let Some(mb) = self.too_large(&path) {
            // The same question, answered in another process.
            let (out, failed) = self
                .graph
                .affected_via_cli(AffectedRequest {
                    root: &root,
                    graph_path: &path,
                    mb,
                    symbol,
                    depth,
                    limit,
                    tests,
                    text_root: &text_root,
                    text_files: &files,
                })
                .await;
            return if failed { error(out) } else { text(out) };
        }
        let symbol = symbol.to_string();
        self.with_sources(files, move |sources| {
            callers::answer(
                sources,
                &Question {
                    symbol: &symbol,
                    depth,
                    limit,
                    tests,
                },
            )
        })
        .await
    }

    /// Runs `answer` over the graph, its calls and the project's text.
    async fn with_sources(
        self: &Arc<Self>,
        files: Vec<String>,
        answer: impl FnOnce(&Sources) -> String + Send + 'static,
    ) -> Answer {
        let (graph, path) = (self.graph.clone(), self.path_for(Scope::Code));
        let (root, text_root) = (self.root().root, self.text_root());
        steps::aside(move || {
            let index = graph
                .indexes
                .build(&graph.memo, &graph.env, &root, None)?;
            let doc = read::load(&graph.memo, &graph.env, &path);
            // The extraction cache alone has calls, too.
            let doc = doc.or_else(|| (index.files > 0).then(Arc::default));
            let Some(doc) = doc.filter(|d| index.files > 0 || !d.nodes.is_empty()) else {
                return error(
                    "No call data: graphify-out/graph.json is missing or empty. Build the code graph first: `graphify . --code-only` (no model, no cost).",
                );
            };
            // Outside git: the files the graph knows.
            let files = if files.is_empty() {
                let mut known: Vec<String> = doc
                    .nodes
                    .iter()
                    .filter_map(|n| n.file())
                    .map(|f| callers::rel(&root, f))
                    .collect();
                known.sort_unstable();
                known.dedup();
                known
            } else {
                files
            };
            let resolver = graph.resolvers.get(&graph.memo, &graph.env, &path);
            text(answer(&Sources {
                doc: &doc,
                index: &index,
                resolver: &resolver,
                graph_root: &root,
                text_root: &text_root,
                files: &files,
            }))
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn change_impact(self: &Arc<Self>, args: &Args) -> Answer {
        let path = self.path_for(Scope::Code);
        let big = self.too_large(&path);
        let root = self.root().root;
        let graph = &self.graph;
        let mut changed = strings(args, "files");
        let all_changes = args.get("files").is_none();
        let _only = if all_changes {
            let _step = steps::time("wait-for-check");
            let turn = graph.branch_checks.acquire();
            tokio::time::timeout(graph.branch_wait, turn).await.ok()
        } else {
            None
        };
        // The graph and git at the same time.
        let (built, branch) = tokio::join!(
            async {
                if big.is_some() {
                    return Ok(None);
                }
                let (graph, root, path) = (graph.clone(), root.clone(), path.clone());
                steps::aside(move || {
                    let memo = graph.memo.for_one_call(&graph.env, &path);
                    let index = graph.indexes.build(&memo, &graph.env, &root, None);
                    index.map(|index| Some((memo, index)))
                })
                .await
                .map_err(|e| e.to_string())?
            },
            async {
                if !all_changes {
                    return None;
                }
                let (dir, asked) = (self.git_root(), string(args, "base"));
                let found =
                    impact::changed_files_on_branch(&graph.env, dir, asked, impact::MAX_FILES);
                Some(found.await)
            }
        );
        let index = match built? {
            Some((memo, built)) => {
                if built.files == 0 {
                    return error(
                        "No call data — neither `calls` edges in graphify-out/graph.json nor an extraction cache. Change impact needs one. Build the code graph first: `graphify . --code-only`.",
                    );
                }
                Some((memo, built))
            }
            None => None,
        };
        let mut base = None;
        let mut out_of = None;
        let mut note = String::new();
        // What the text diff is taken against (ADR-0121).
        let mut diff_base = "HEAD".to_string();
        if let Some(branch) = branch {
            match branch {
                Ok(branch) => {
                    changed = branch.files;
                    out_of = Some(branch.total).filter(|n| *n > changed.len());
                    base = Some(branch.base);
                    diff_base = branch.merge_base;
                    if let Some(said) = branch.note {
                        note = format!("{said}\n\n");
                    }
                }
                Err(why) => return error(format!("git failed: {why}")),
            }
        }
        steps::count("files", changed.len());
        if changed.is_empty() {
            return text(match base {
                Some(base) => format!("{note}No changes on this branch relative to {base}."),
                None => "No files given.".to_string(),
            });
        }
        // The call graph sees callers; this sees what reaches the change
        // through text.
        let layers =
            cross::cross_layer_references(&graph.env, self.git_root(), &diff_base, &changed);
        let calls = async {
            match (big, index) {
                (None, Some((memo, index))) => self
                    .report(&root, &path, memo, index, &changed, None)
                    .await
                    .map(|report| (String::new(), report))
                    .map_err(Err),
                _ => {
                    self.large_report(&root, &path, big.unwrap_or_default(), &changed)
                        .await
                }
            }
        };
        let (calls, layers) = tokio::join!(calls, layers);
        let (how, mut report) = match calls {
            Ok(calls) => calls,
            Err(answer) => return answer,
        };
        report.out_of = out_of;
        note.push_str(&how);
        let limit = int(args, "limit").map(|n| n.max(0) as usize);
        text(format!(
            "{note}{}",
            impact::render(&report, &layers, base.as_deref(), limit)
        ))
    }

    /// The report on a graph over the limit, and how it came about; or the
    /// answer when there is none.
    async fn large_report(
        &self,
        root: &str,
        path: &str,
        mb: u64,
        changed: &[String],
    ) -> Result<(String, impact::Impact), Answer> {
        let graph = &self.graph;
        match graph.slice_large_graph(path, root, changed).await {
            Ok(slice) => {
                let (memo, file) = (graph.memo.clone(), &slice.file);
                let index = graph
                    .indexes
                    .build(&memo, &graph.env, root, Some(file))
                    .map_err(Err)?;
                let whole = Whole {
                    gods: slice.god_ids.iter().cloned().collect(),
                    defined: slice.defined.clone(),
                };
                let report = self
                    .report(root, file, memo, index, changed, Some(whole))
                    .await
                    .map_err(Err)?;
                let nodes = js::number_to_string(slice.total_nodes);
                Ok((
                    format!(
                        "Large graph ({mb} MB): analysed from a subprocess slice of its {nodes} nodes.\n\n"
                    ),
                    report,
                ))
            }
            Err(SliceError::Refused(why)) => Err(error(why)),
            Err(SliceError::Failed(why)) => {
                let report = graph.change_impact_via_cli(root, path, mb, changed).await;
                Ok((
                    format!(
                        "The subprocess slice was not available ({}); answered from the capped terse CLI.\n\n",
                        js::slice_to(&why, 200)
                    ),
                    report,
                ))
            }
        }
    }

    async fn report(
        &self,
        root: &str,
        graph_path: &str,
        memo: read::Memo,
        index: Arc<crate::calls::CallIndex>,
        files: &[String],
        whole: Option<Whole>,
    ) -> Result<impact::Impact, String> {
        let text_root = self.text_root();
        let text_files = text::files(&self.graph.env, &text_root).await;
        let (graph, root, path, files) = (
            self.graph.clone(),
            root.to_string(),
            graph_path.to_string(),
            files.to_vec(),
        );
        steps::aside(move || {
            let doc = read::load(&memo, &graph.env, &path);
            let (nodes, links): (&[Node], &[Link]) = match &doc {
                Some(doc) if doc.null_node => {
                    return Err(doc::null_property("source_file"));
                }
                Some(doc) => (&doc.nodes, &doc.links),
                None => (&[], &[]),
            };
            let step = steps::time("labels");
            let resolver = graph.resolvers.get(&memo, &graph.env, &path);
            drop(step);
            let step = steps::time("summary");
            let (god_ids, defined) = match whole {
                Some(whole) => (whole.gods, Some(whole.defined)),
                None => {
                    let gods = read::summarize(&memo, &graph.env, &path)?.god_nodes;
                    (gods.into_iter().map(|g| g.id).collect(), None)
                }
            };
            drop(step);
            let _step = steps::time("report");
            Ok(impact::change_impact(impact::Change {
                work_dir: &root,
                nodes,
                links,
                resolver: &resolver,
                index: &index,
                files: &files,
                god_ids: &god_ids,
                text_root: &text_root,
                text_files: &text_files,
                defined: defined.as_ref(),
            }))
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn community(&self, args: &Args) -> Answer {
        let asked = args.get("community").cloned().unwrap_or(Value::Null);
        let cap = int(args, "limit").unwrap_or(60).max(0) as usize;
        let mut sections = Vec::new();
        for &scope in scopes(args) {
            let path = self.path_for(scope);
            let sc = scope.name();
            if let Some(mb) = self.too_large(&path) {
                let hint = format!(
                    "list one file's symbols with graphify outline FILE --graph {path} (from the project root), or ask graph_query."
                );
                sections.push(format!(
                    "[{sc}] {}",
                    self.too_large_message(&path, mb, &hint)
                ));
                continue;
            }
            let doc = read::load(&self.graph.memo, &self.graph.env, &path);
            let nodes: &[Node] = doc.as_deref().map_or(&[], |d| &d.nodes);
            if let Some(doc) = &doc
                && doc.null_node
            {
                return Err(doc::null_property("community"));
            }
            if nodes.is_empty() {
                sections.push(format!("[{sc}] graph absent or empty"));
                continue;
            }
            let (id, shown) = match asked.as_str() {
                None => {
                    let id = asked.as_f64().unwrap_or_default();
                    (Some(id), js::number_to_string(id))
                }
                Some(needle) => {
                    let lower = needle.to_lowercase();
                    let hit = nodes.iter().find(|n| {
                        n.community.is_some()
                            && n.community_name
                                .as_deref()
                                .unwrap_or_default()
                                .to_lowercase()
                                .contains(&lower)
                    });
                    (hit.and_then(|n| n.community), needle.to_string())
                }
            };
            let Some(id) = id else {
                sections.push(format!(
                    "[{sc}] no community matching '{shown}' — use graph_summary to see the named ones"
                ));
                continue;
            };
            let members: Vec<&Node> = nodes.iter().filter(|n| n.community == Some(id)).collect();
            let name = members
                .iter()
                .filter_map(|n| n.community_name.as_deref())
                .find(|v| !v.is_empty() && !read::is_placeholder(v));
            let named = name.map_or(String::new(), |n| format!(" — {n}"));
            let mut lines = vec![format!(
                "[{sc}] community {}{named}: {} member(s)",
                js::number_to_string(id),
                members.len()
            )];
            let root = self.root().root;
            for n in members.iter().take(cap) {
                let file = n.file().map(|f| {
                    f.replacen(&format!("{root}/"), "", 1).replacen(
                        &format!("{}/", self.work_dir),
                        "",
                        1,
                    )
                });
                let file = file
                    .filter(|f| !f.is_empty())
                    .map_or(String::new(), |f| format!("  ({f})"));
                lines.push(format!("  - {}{file}", label(n.name())));
            }
            if members.len() > cap {
                lines.push(format!("  … {} more (raise `limit`)", members.len() - cap));
            }
            sections.push(lines.join("\n"));
        }
        text(sections.join("\n\n"))
    }

    /// The tools that hand through what graphify prints.
    async fn passed_through(
        &self,
        tool: &str,
        args: &[String],
        cwd: &str,
        timeout: u64,
        max_buffer: usize,
        nothing: &str,
    ) -> Answer {
        match self
            .graphify(args, cwd, Duration::from_secs(timeout), max_buffer)
            .await
        {
            Ok(out) => text(match js::trim(&out.stdout) {
                "" => nothing,
                out => out,
            }),
            Err(f) => error(format!("{tool} failed: {}", error_message(&f))),
        }
    }

    async fn god_nodes(&self, args: &Args) -> Answer {
        let top = int(args, "limit").unwrap_or(10).to_string();
        let path = self.path_for(Scope::Code);
        let call = ["god-nodes", "--top", &top, "--graph", &path, "--json"].map(String::from);
        let root = self.root().root;
        self.passed_through(
            "graphify god-nodes",
            &call,
            &root,
            20,
            4 * MB,
            "No god nodes reported.",
        )
        .await
    }

    async fn diagnose(&self, args: &Args) -> Answer {
        let max = int(args, "limit").unwrap_or(5).to_string();
        let path = self.path_for(Scope::Code);
        let call = [
            "diagnose",
            "multigraph",
            "--graph",
            &path,
            "--max-examples",
            &max,
        ]
        .map(String::from);
        let root = self.root().root;
        self.passed_through(
            "graphify diagnose",
            &call,
            &root,
            60,
            8 * MB,
            "No collapse risk reported.",
        )
        .await
    }

    async fn index_schema(&self, args: &Args) -> Answer {
        let name = string(args, "dsnEnv").unwrap_or("MARVIN_GRAPH_POSTGRES_DSN");
        let Some(dsn) = var(&self.graph.env, name).filter(|d| !d.is_empty()) else {
            return error(format!(
                "{name} is not set in MARVIN's environment, so there is no database to index. \
Ask the user to export it (e.g. {name}=postgresql://user:pass@host:5432/db) and restart MARVIN. \
Do not ask them to paste the DSN into the chat — it would be written to the transcript."
            ));
        };
        let call = ["extract", &self.work_dir, "--postgres", dsn, "--code-only"].map(String::from);
        let hidden = format!("${name}");
        match self
            .graphify(&call, &self.work_dir, Duration::from_secs(15 * 60), 16 * MB)
            .await
        {
            // The DSN is in the arguments; nothing handed back may hold it.
            Ok(out) => {
                let clean = |t: &str| js::trim(&t.replace(dsn, &hidden)).to_string();
                let said = clean(&out.stdout);
                let stderr = if js::trim(&out.stderr).is_empty() {
                    String::new()
                } else {
                    format!("\n[stderr] {}", last_units(&clean(&out.stderr), 1000))
                };
                text(format!(
                    "Schema indexed into the code graph.\n{}{stderr}",
                    last_units(&said, 4000)
                ))
            }
            Err(f) => error(format!(
                "graph_index_schema failed: {}",
                error_message(&f).replace(dsn, &hidden)
            )),
        }
    }
}
