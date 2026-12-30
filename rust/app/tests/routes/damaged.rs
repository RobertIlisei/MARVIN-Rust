//! Every file a reader opens, damaged or of no shape any version wrote: no
//! route answers 500 for it.

use std::path::Path;

use serde_json::{Value, json};

use super::{start, world};

const KEYS: [&str; 22] = [
    "projects",
    "projectId",
    "entries",
    "jobs",
    "wakeups",
    "messages",
    "rules",
    "items",
    "worktrees",
    "version",
    "tree",
    "posture",
    "roles",
    "efforts",
    "queue",
    "holds",
    "mode",
    "autonomy",
    "intervals",
    "files",
    "enabled",
    "claudeRateLimits",
];

fn shapes() -> Vec<String> {
    let all = |value: Value| {
        let map: serde_json::Map<String, Value> = KEYS
            .iter()
            .map(|k| ((*k).to_string(), value.clone()))
            .collect();
        Value::Object(map).to_string()
    };
    let odd = json!([null, 7, "a", [], {}, {"id": 4, "workDir": 5, "at": 6, "v": 2, "type": 9}]);
    vec![
        "{cut".into(),
        "[1,null,\"a\",{}]".into(),
        "null".into(),
        all(json!(7)),
        all(json!({"a": null, "b": 1})),
        all(odd),
        all(json!("half \u{0}")).replace("\\u0000", "\\ud800"),
        format!("{}1{}", "[".repeat(300), "]".repeat(300)),
    ]
}

const DATA: [&str; 23] = [
    "active-project.json",
    "cost-tracker.json",
    "background-jobs.json",
    "role-models.json",
    "role-efforts.json",
    "plugin-sources.json",
    "honeycomb.json",
    "memory-state.json",
    "practice/rules.json",
    "practice/config.json",
    "practice/p/ledger.json",
    "supervisor/p/queue.json",
    "supervisor/p/merge.json",
    "supervisor/p/places.json",
    "supervisor/p/starts.json",
    "supervisor/p/pulls.json",
    "supervisor/p/pull-policy.json",
    "supervisor/p/templates.json",
    "sessions/p/.summaries.json",
    "sessions/p/s.meta.json",
    "sessions/p/s.plans.json",
    "sessions/p/s.pending.json",
    "wakeups/p.json",
];
const DATA_LINES: [&str; 4] = [
    "sessions/p/s.jsonl",
    "supervisor/p/inbox.jsonl",
    "supervisor/p/ledger.jsonl",
    "supervisor/p/follows.jsonl",
];
const PROJECT: [&str; 6] = [
    ".marvin/worktrees.json",
    ".marvin/notices.json",
    ".marvin/plugins.json",
    ".marvin/skills.json",
    ".marvin/backlog/x.md",
    ".marvin/memory.md",
];

fn put(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn routes(project: &str) -> Vec<String> {
    let of = |path: &str| format!("/api/{}", path.replace("CWD", project));
    [
        "audit",
        "audit?target=supervisor&projectId=p",
        "audit/auto?cwd=CWD",
        "auth/config",
        "background-jobs?sessionId=s",
        "backlog?workDir=CWD",
        "backlog/counts?workDir=CWD",
        "changes",
        "chat/announce?projectId=p",
        "chat/resume?marvinSessionId=s",
        "commands",
        "context",
        "cost?projectId=p",
        "cost",
        "git/status?cwd=CWD",
        "health",
        "models",
        "models/roles",
        "notices?projectId=p",
        "plugins?workDir=CWD",
        "practice",
        "projects",
        "projects/active",
        "session/stop-all?projectId=p",
        "sessions?projectId=p",
        "sessions/s?projectId=p",
        "sessions/s?projectId=p&tail=40",
        "sessions/interrupted?projectId=p",
        "sessions/meta?projectId=p&sessionId=s",
        "sessions/plans?projectId=p&sessionId=s",
        "sessions/watch",
        "skills?workDir=CWD",
        "supervisor?projectId=p",
        "supervisor/follows?projectId=p",
        "supervisor/inbox",
        "supervisor/ledger",
        "supervisor/merge?projectId=p",
        "supervisor/message?projectId=p",
        "supervisor/pull?projectId=p",
        "supervisor/queue?projectId=p",
        "supervisor/stats?projectId=p",
        "supervisor/templates?projectId=p&path=x.md",
        "wakeups?projectId=p",
        "worktrees?cwd=CWD",
    ]
    .map(of)
    .to_vec()
}

#[tokio::test]
async fn no_file_however_damaged_makes_a_route_fail() {
    let mut failed = Vec::new();
    for (number, shape) in shapes().iter().enumerate() {
        let world = world();
        let data = world.home.join(".marvin-rust");
        for name in DATA {
            put(&data, name, shape);
        }
        let lines = format!(
            "{shape}\n{{\"type\":\"turn.user\",\"message\":3}}\n{{\"type\":\"turn.completed\"}}\n{shape}"
        );
        for name in DATA_LINES {
            put(&data, name, &lines);
        }
        for name in PROJECT {
            put(&world.project, name, shape);
        }
        let project = world.project.to_str().unwrap().to_string();
        let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
        let token = std::fs::read_to_string(data.join("supervisor/token")).unwrap();
        for route in routes(&project) {
            // A feed stays open: its status is all there is to judge.
            let asked = door
                .client
                .get(door.at(&route))
                .header("x-marvin-supervisor-token", token.trim())
                .send();
            let Ok(answer) = tokio::time::timeout(std::time::Duration::from_secs(20), asked).await
            else {
                failed.push(format!("shape {number}: {route} did not answer"));
                continue;
            };
            let status = answer.map(|a| a.status().as_u16()).unwrap_or_default();
            // As the original: a worktree row without a branch is refused, and
            // the file stays as it was.
            if number == 5 && route.starts_with("/api/worktrees") {
                let held = std::fs::read_to_string(world.project.join(PROJECT[0])).unwrap();
                assert_eq!((status, &held), (500, shape));
                continue;
            }
            if status == 0 || status >= 500 {
                failed.push(format!("shape {number}: {route} answered {status}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Cards whose parts are of no kind this engine writes, asked for and answered.
#[tokio::test]
async fn a_damaged_card_costs_no_answer() {
    let world = world();
    let data = world.home.join(".marvin-rust");
    let mut lines = String::new();
    let odd = [json!(7), json!("a"), json!([1]), json!(null), json!({})];
    let kinds = [
        "mandate", "grant", "command", "merge", "entries", "guard", "hold",
    ];
    for (n, part) in odd.iter().enumerate() {
        for kind in kinds {
            for state in ["open", "resolved"] {
                let card = json!({"id": format!("{kind}-{n}-{state}"), "kind": "queue",
                    "state": state, "resolvedBy": "user", "resolvedAt": part, "createdAt": part,
                    "queue": {"kind": kind, "proposal": part, "text": part, "entries": part},
                    "rawAct": part, "act": part, "escalatedBecause": part});
                lines.push_str(&json!({"at": "2026-01-01T00:00:00Z", "item": card}).to_string());
                lines.push('\n');
            }
        }
    }
    put(&data, "supervisor/p/inbox.jsonl", &lines);
    let door = start(&world, &[("MARVIN_RUST_ALLOW_TURNS", "1")]).await;
    let token = std::fs::read_to_string(data.join("supervisor/token")).unwrap();
    let mut failed = Vec::new();
    for route in routes(world.project.to_str().unwrap()) {
        if !route.starts_with("/api/supervisor") {
            continue;
        }
        let asked = door.client.get(door.at(&route));
        let asked = asked.header("x-marvin-supervisor-token", token.trim());
        let status = asked.send().await.unwrap().status().as_u16();
        if status >= 500 {
            failed.push(format!("{route} answered {status}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// What MARVIN may not read is said in a sentence.
#[tokio::test]
async fn a_conversation_that_cannot_be_read_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let world = world();
    let data = world.home.join(".marvin-rust");
    let line = r#"{"type":"turn.user","at":"2026-01-01T00:00:00Z","message":"hello"}"#;
    put(&data, "sessions/p/s.jsonl", &format!("{line}\n"));
    let door = start(&world, &[]).await;
    let file = data.join("sessions/p/s.jsonl");
    let allow = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode));
    allow(0o000).unwrap();
    for route in [
        "/api/sessions/s?projectId=p",
        "/api/sessions/s?projectId=p&tail=40",
    ] {
        let answer = door.client.get(door.at(route)).send().await.unwrap();
        assert_eq!(answer.status().as_u16(), 500, "{route}");
        let said: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
        let why = said["error"].as_str().unwrap();
        assert!(
            why.ends_with("s.jsonl cannot be read (MARVIN has no permission)."),
            "{route}: {why}"
        );
    }
    allow(0o600).unwrap();
}
