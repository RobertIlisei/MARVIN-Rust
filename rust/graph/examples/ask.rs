//! Asks the graph tools without a session: `ask ROOT [CWD]` reads one JSON
//! request per line (`{"tool": …, "args": {…}}` or `{"message": …}`, the first
//! message of a turn) and prints one JSON answer per line.

use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::Instant;

use marvin_graph::Graph;
use marvin_graph::mcp::Session;
use serde_json::{Value, json};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("ask ROOT [CWD]");
        std::process::exit(2);
    };
    let cwd = args.next().unwrap_or_else(|| root.clone());
    let env: Vec<(String, String)> = std::env::vars().collect();
    let home = std::env::var("HOME").unwrap_or_default();
    let graph = Arc::new(Graph::new(env, home, root.clone()));
    let session = Arc::new(Session {
        graph: graph.clone(),
        work_dir: root.clone(),
        cwd: cwd.clone(),
    });
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let started = Instant::now();
        let (text, failed) = if let Some(message) = q.get("message").and_then(Value::as_str) {
            match graph.preorient(&root, &cwd, message).await {
                Ok(hits) => (
                    hits.iter()
                        .map(|h| format!("{} {}", h.label, h.place().unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    false,
                ),
                Err(e) => (e.to_string(), true),
            }
        } else {
            let tool = q.get("tool").and_then(Value::as_str).unwrap_or_default();
            match session.call(tool, &q["args"]).await {
                Ok(out) => {
                    let parts: Vec<&str> = out
                        .content
                        .iter()
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    (parts.join("\n"), out.is_error)
                }
                Err(message) => (message, true),
            }
        };
        let answer =
            json!({"text": text, "error": failed, "ms": started.elapsed().as_millis() as u64});
        let _ = writeln!(std::io::stdout(), "{answer}");
    }
}
