//! Asks the graph tools without a session: `ask ROOT [CWD]` reads one JSON
//! request per line (`{"tool": …, "args": {…}}` or `{"message": …}`, the first
//! message of a turn, or a list of requests) and prints one JSON answer per line.

use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    let mut graph = Graph::new(env, home, root.clone());
    // `ASK_STEPS=1`: where the time of every call went, on standard error.
    if std::env::var("ASK_STEPS").is_ok_and(|v| v == "1") {
        graph.slow_after = Duration::ZERO;
        graph.slow_log = Arc::new(|line| eprintln!("{line}"));
    }
    let graph = Arc::new(graph);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(q) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // A list is asked at one moment, as several tabs do.
        let asked = match &q {
            Value::Array(all) => all.clone(),
            one => vec![one.clone()],
        };
        let running: Vec<_> = asked
            .into_iter()
            .map(|q| tokio::spawn(answer(graph.clone(), root.clone(), cwd.clone(), q)))
            .collect();
        let mut answers = Vec::new();
        for one in running {
            answers.push(one.await.unwrap_or_default());
        }
        let out = match q {
            Value::Array(_) => Value::Array(answers),
            _ => answers.pop().unwrap_or_default(),
        };
        let _ = writeln!(std::io::stdout(), "{out}");
    }
}

/// One request; its `cwd` is the tab that asks, when it has one.
async fn answer(graph: Arc<Graph>, root: String, cwd: String, q: Value) -> Value {
    let cwd = q["cwd"].as_str().map_or(cwd, str::to_string);
    let session = Arc::new(Session {
        graph: graph.clone(),
        work_dir: root.clone(),
        cwd: cwd.clone(),
    });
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
    json!({"text": text, "error": failed, "ms": started.elapsed().as_millis() as u64})
}
