//! The port's side of `difftest/drive.py`: one request per input line, one
//! answer per output line, shaped as `difftest/original.mjs` shapes them.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::Arc;

use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::reply::Reply;
use marvin_graph::mcp::Session;
use marvin_graph::{Graph, areas, cross, graphify, routes, stale, terse};
use serde_json::{Value, json};

fn text<'a>(q: &'a Value, key: &str) -> &'a str {
    q.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list(q: &Value, key: &str) -> Vec<String> {
    q.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn reply(r: Reply) -> Value {
    json!({"status": r.status, "body": String::from_utf8_lossy(&r.body)})
}

async fn answer(graph: &Arc<Graph>, ctx: &Ctx, q: &Value) -> Result<Value, String> {
    Ok(match text(q, "op") {
        "tool" => {
            let session = Arc::new(Session {
                graph: graph.clone(),
                work_dir: text(q, "root").into(),
                cwd: text(q, "cwd").into(),
            });
            match session.call(text(q, "name"), &q["args"]).await {
                Ok(out) => json!({
                    "content": out.content.iter().map(|c| c["text"].clone()).collect::<Vec<_>>(),
                    "isError": out.is_error,
                }),
                // What the server turns a throw into.
                Err(message) => json!({"content": [message], "isError": true}),
            }
        }
        "route" => reply(match (text(q, "path"), text(q, "method")) {
            (path, _) if path.ends_with("html") => routes::html(ctx, text(q, "query")),
            (_, "GET") => routes::query_get(graph, text(q, "query")),
            _ => routes::query_post(graph, text(q, "body").as_bytes()),
        }),
        "areas" => {
            let found = areas::discover(&graph.areas, &graph.memo, &graph.env, text(q, "graph"));
            match found {
                None => json!({"areas": null}),
                Some(found) => json!({
                    "areas": {
                        "areas": found.areas.iter().map(|a| json!({"name": a.name, "files": a.files, "vocab": a.vocab, "structural": a.structural})).collect::<Vec<_>>(),
                        "fileCount": found.file_count,
                    },
                    "titles": list(q, "titles").iter().map(|t| json!([
                        areas::areas_of_title(&found, t, false),
                        areas::areas_of_title(&found, t, true),
                    ])).collect::<Vec<_>>(),
                }),
            }
        }
        "tokens" => json!(areas::tokens_of(text(q, "text"))),
        "cycles" => json!(graphify::format_cycles(text(q, "text"))),
        "callers" => {
            let (rows, check) = terse::parse_callers(text(q, "text"));
            json!({
                "rows": rows.iter().map(|r| json!({"file": r.file, "line": r.line, "label": r.label, "hop": r.hop})).collect::<Vec<_>>(),
                "cross": check,
            })
        }
        "ambiguity" => match terse::parse_ambiguity(text(q, "text")) {
            None => Value::Null,
            Some(a) => json!({"name": a.name, "count": a.count as i64, "candidates": a.candidates}),
        },
        "refusal" => json!(stale::detect_refusal(text(q, "text")).map(|k| match k {
            stale::Refusal::Shrink => "shrink",
            stale::Refusal::Other => "other",
        })),
        "segments" => json!(cross::route_segments(text(q, "text")).list),
        "cross" => {
            let hunks = cross::parse_diff(text(q, "diff"));
            let changed = list(q, "changed");
            let files: HashMap<String, String> =
                serde_json::from_value(q["files"].clone()).map_err(|e| e.to_string())?;
            let plan = cross::plan_tokens(&hunks, &changed, &|f| files.get(f).cloned());
            let hits: Vec<cross::Hit> = q["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|h| cross::Hit {
                    file: text(h, "file").into(),
                    line: text(h, "line").into(),
                    text: text(h, "text").into(),
                })
                .collect();
            let set: HashSet<&str> = changed.iter().map(String::as_str).collect();
            let report = cross::build_report(&plan, &hits, &set);
            json!({
                "tokens": plan.tokens.iter().map(|(t, k)| json!([t, k.name()])).collect::<Vec<_>>(),
                "siblings": plan.siblings.iter().map(|(t, s)| json!([t, s])).collect::<Vec<_>>(),
                "text": cross::render(&report),
            })
        }
        other => return Err(format!("unknown op {other}")),
    })
}

fn main() {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let var = |name: &str| {
        env.iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let ctx = Ctx {
        data_dir: DataDir(var("MARVIN_DATA_DIR").into()),
        server_dir: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default(),
        home: var("HOME"),
        env: env.clone(),
        trash: "/usr/bin/false".into(),
    };
    let graph = Arc::new(Graph::new(env.clone(), var("HOME"), ctx.server_dir.clone()));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(q) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let out = match runtime.block_on(answer(&graph, &ctx, &q)) {
            Ok(value) => json!({ "ok": value }),
            Err(message) => json!({ "thrown": message }),
        };
        let mut handle = stdout.lock();
        let _ = writeln!(handle, "\u{1}{out}");
        let _ = handle.flush();
    }
}
