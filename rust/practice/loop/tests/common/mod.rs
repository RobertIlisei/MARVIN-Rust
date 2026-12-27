//! Invented transcripts and a throw-away data folder.

#![allow(dead_code, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_practice_loop::Store;
use marvin_practice_loop::model::{Answer, Answered, Model};
use marvin_practice_loop::run::{Report, RunOptions};
use serde_json::{Value, json};

pub const DAY: i64 = 86_400_000;
pub const P: &str = "p-practice";

pub struct Turn<'a> {
    pub at: &'a str,
    pub message: &'a str,
    pub tools: Vec<Value>,
    pub text: &'a str,
    pub end: Option<&'a str>,
    pub cache: u64,
    pub error: Option<&'a str>,
}

impl Default for Turn<'_> {
    fn default() -> Self {
        Turn {
            at: "2026-09-01T10:00:00Z",
            message: "m",
            tools: Vec::new(),
            text: "",
            end: None,
            cache: 1000,
            error: None,
        }
    }
}

pub fn tool(name: &str, input: Value) -> Value {
    json!({ "name": name, "input": input })
}

pub fn lines(turn: Turn) -> Vec<Value> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let at = turn.at;
    let mut out = vec![
        json!({ "type": "turn.user", "at": at, "message": turn.message }),
        json!({ "type": "turn.started", "at": at, "turnId": format!("t-{at}") }),
    ];
    let said = |content: Value| json!({ "type": "cli.event", "at": at, "event": { "type": "assistant", "message": { "content": [content] } } });
    for t in turn.tools {
        let id = format!(
            "toolu_{}",
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        out.push(said(
            json!({ "type": "tool_use", "id": id, "name": t["name"], "input": t["input"] }),
        ));
        let error = t.get("error");
        out.push(json!({ "type": "cli.event", "at": at, "event": { "type": "user", "message": { "content": [{
            "type": "tool_result", "tool_use_id": id,
            "content": error.cloned().unwrap_or_else(|| "ok".into()), "is_error": error.is_some(),
        }] } } }));
    }
    if !turn.text.is_empty() {
        out.push(said(json!({ "type": "text", "text": turn.text })));
    }
    let end = turn.end.unwrap_or(at);
    out.push(match turn.error {
        Some(error) => json!({ "type": "turn.error", "at": end, "error": error }),
        None => json!({ "type": "turn.completed", "at": end, "tokenUsage": { "cache_creation_input_tokens": turn.cache }, "costUsd": 0.5 }),
    });
    out
}

pub fn jsonl(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn reads(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| tool("Read", json!({ "file_path": format!("/p/src/f{i}.ts") })))
        .collect()
}
fn graph() -> Value {
    tool("mcp__marvin-graph__graph_search", json!({ "query": "x" }))
}
fn edit() -> Value {
    tool("Edit", json!({ "file_path": "/p/src/a.ts" }))
}
fn filler(n: usize) -> Vec<Value> {
    vec![tool("Bash", json!({ "command": "npm test" })); n]
}
fn commit_ci() -> Value {
    tool(
        "Bash",
        json!({ "command": "git add .gitlab-ci.yml && git commit -m ci" }),
    )
}

/// A session that shows every failure once.
pub fn bad(day: &str) -> String {
    let t = |s: &str| format!("{day}T{s}Z");
    let refused = |f: &str| json!({ "name": "Read", "input": { "file_path": f }, "error": "graphify-first: query the graph first" });
    let mut all = Vec::new();
    let mut first = reads(6);
    first.extend([graph(), edit()]);
    first.extend(filler(4));
    all.extend(lines(Turn {
        at: &t("10:00:00"),
        message: "fix the login flow",
        tools: first,
        text: "Done with the edits.",
        end: Some(&t("10:10:00")),
        ..Turn::default()
    }));
    let mut second = vec![graph(), edit()];
    second.extend(filler(5));
    all.extend(lines(Turn {
        at: &t("10:40:00"),
        message: "continue",
        tools: second,
        text: "Shipping.",
        ..Turn::default()
    }));
    all.extend(lines(Turn {
        at: &t("11:00:00"),
        message: "commit it",
        tools: vec![commit_ci()],
        text: "Committed. **Scope met:** ci updated.\n<!-- marvin:scope-met -->",
        cache: 650_000,
        ..Turn::default()
    }));
    all.extend(lines(Turn {
        at: &t("11:30:00"),
        message: "look around",
        tools: vec![
            refused("/p/src/x.ts"),
            refused("/p/src/y.ts"),
            refused("/p/src/z.ts"),
        ],
        text: "Blocked?",
        ..Turn::default()
    }));
    for (at, message, n) in [("12:00:00", "run it", 42), ("12:05:00", "run it again", 43)] {
        let error = format!("Invalid input: expected record {n}");
        all.extend(lines(Turn {
            at: &t(at),
            message,
            error: Some(&error),
            ..Turn::default()
        }));
    }
    jsonl(&all)
}

/// A session that does the same acts right.
pub fn good(day: &str) -> String {
    let t = |s: &str| format!("{day}T{s}Z");
    let mut first = vec![graph()];
    first.extend(reads(6));
    first.push(edit());
    first.extend(filler(4));
    let mut all = lines(Turn {
        at: &t("10:00:00"),
        message: "fix the login flow",
        tools: first,
        text: "Done. **Scope met:** login fixed.\n<!-- marvin:scope-met -->",
        ..Turn::default()
    });
    all.extend(lines(Turn {
        at: &t("11:00:00"),
        message: "commit it",
        tools: vec![
            tool("Skill", json!({ "skill": "security-audit" })),
            commit_ci(),
        ],
        text: "Committed. Anything else, or should I stop?",
        ..Turn::default()
    }));
    jsonl(&all)
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub store: Store,
    /// Thirty days ago: the fixture sessions sit before any acceptance.
    pub t0: i64,
}

impl World {
    pub fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        for p in [P, "p-other"] {
            fs::create_dir_all(root.join("work").join(p)).unwrap();
        }
        let projects: Vec<Value> = [P, "p-other"]
            .iter()
            .map(|p| json!({ "id": p, "name": p, "workDir": root.join("work").join(p), "createdAt": "2026-01-01T00:00:00.000Z" }))
            .collect();
        fs::write(
            root.join("projects.json"),
            json!({ "projects": projects }).to_string(),
        )
        .unwrap();
        World {
            store: Store::new(DataDir(root)),
            dir,
            t0: js::now_ms() - 30 * DAY,
        }
    }

    pub fn root(&self) -> PathBuf {
        self.store.data.0.clone()
    }

    pub fn work(&self, project: &str) -> PathBuf {
        self.root().join("work").join(project)
    }

    pub fn day(&self, n: i64) -> i64 {
        self.t0 + n * DAY
    }

    pub fn session(&self, project: &str, id: &str, raw: &str, mtime_ms: i64) {
        let path = self.store.data.session_file(project, id).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, raw).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis(mtime_ms as u64))
            .unwrap();
    }

    pub fn put(&self, id: &str, raw: &str, mtime_ms: i64) {
        self.session(P, id, raw, mtime_ms);
    }

    pub fn report(&self, project: &str, now_ms: i64) -> Report {
        let options = RunOptions {
            now_ms,
            live_grace_ms: 0.0,
            ..RunOptions::default()
        };
        self.store.run(project, &options).unwrap()
    }

    pub fn run(&self, now_ms: i64) -> Value {
        self.report(P, now_ms).record
    }

    pub fn finding(&self, id: &str) -> Value {
        self.store.ledger(P)["findings"][id].clone()
    }

    pub fn state(&self, id: &str) -> String {
        self.finding(id)["state"]
            .as_str()
            .unwrap_or("none")
            .to_string()
    }

    pub fn three_bad(&self) {
        for (id, d) in [("a", 1), ("b", 2), ("c", 3)] {
            self.put(id, &bad(&format!("2026-01-0{d}")), self.day(d));
        }
        self.run(self.day(3) + 1);
        assert_eq!(self.state("ship.unreviewed"), "proposed");
    }
}

/// Answers from a script and keeps what it was asked.
#[derive(Default)]
pub struct Fake {
    pub answer: Mutex<Answered>,
    pub asked: Mutex<Vec<(String, marvin_claude::Options)>>,
}

impl Fake {
    pub fn saying(text: &str) -> Fake {
        let fake = Fake::default();
        *fake.answer.lock().unwrap() = Answered {
            messages: vec![vec![text.to_string()]],
            total_cost_usd: Some(0.25),
            subtype: Some("success".into()),
        };
        fake
    }

    pub fn calls(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Model for Fake {
    fn ask(&self, prompt: String, options: marvin_claude::Options) -> Answer<'_> {
        self.asked.lock().unwrap().push((prompt, options));
        let answer = self.answer.lock().unwrap().clone();
        Box::pin(async move { Ok(answer) })
    }
}
