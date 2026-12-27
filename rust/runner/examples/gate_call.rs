//! Answers the cases of `difftest/gate.run.ts` with the port's gate.

#![allow(clippy::unwrap_used)] // A test tool: a failed unwrap is a failed run.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::paths::DataDir;
use marvin_claude::PermissionResult;
use marvin_graph::SearchHit;
use marvin_policy::PolicyEnv;
use marvin_policy::policy::McpProvenance;
use marvin_runner::brief;
use marvin_runner::gate::{Call, Facts, Gate, Tree};
use marvin_runner::parts::{Hooks, Snapshots, StandIn, TurnRules, TurnStart};
use marvin_runner::{baseline, orient, sandbox};
use marvin_sessions::posture::Narrowing;
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};
use marvin_turns::registry::{Kind, NewTurn, Terminal};
use marvin_turns::supervisor::TouchBy;
use serde_json::{Value, json};

struct Boundary(HashMap<String, Option<String>>);

impl Hooks for Boundary {
    fn boundary_path(&self, rel: &str) -> Option<String> {
        self.0.get(rel).cloned().unwrap_or_else(|| {
            eprintln!("no boundary recorded for {rel:?}");
            Some("unrecorded".into())
        })
    }
    fn turn(&self, turn: &TurnStart) -> Arc<dyn TurnRules> {
        StandIn::default().turn(turn)
    }
}

struct NoRunner;

impl Runner for NoRunner {
    fn run(&self, _: RunInput, _: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        Box::pin(std::future::ready(RunResult::failed("no runner")))
    }
}

struct NoSnapshots;

impl Snapshots for NoSnapshots {
    fn pre_image(&self, _: &str, _: &str, _: &str, _: &str, _: &str) {}
}

struct Answerer {
    engine: Arc<Engine>,
    turn: String,
    allow: bool,
    cards: Arc<Mutex<Vec<Value>>>,
}

impl TurnHost for Answerer {
    fn before_start(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }
    fn event(&self, _: Value) {}
    fn confirm_request(&self, payload: Value) {
        let id = payload["toolUseId"].as_str().unwrap().to_string();
        let answer = if self.allow {
            PermissionResult::Allow {
                updated_input: Some(payload["input"].clone()),
                updated_permissions: None,
            }
        } else {
            PermissionResult::Deny {
                message: "no".into(),
                interrupt: false,
            }
        };
        self.cards
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(payload);
        assert!(self.engine.confirms.resolve(&self.turn, &id, answer));
    }
    fn worktree_finished(&self, _: Value) {}
}

/// The modules that only compute, asked what the original was asked.
fn pure(ask: &Value, data: &str, home: &str) -> Value {
    let list = |k: &str| ask[k].as_array().unwrap().clone();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let errors: Vec<String> = list("errors")
        .iter()
        .map(|e| marvin_runner::friendly_error(e.as_str().unwrap(), false))
        .collect();
    let queries: Vec<Option<String>> = list("messages")
        .iter()
        .map(|m| orient::query(m.as_str().unwrap()))
        .collect();
    let formats: Vec<Option<String>> = list("hits")
        .iter()
        .map(|hits| {
            let hits: Vec<SearchHit> = hits.as_array().unwrap().iter().map(hit).collect();
            orient::format("login token", &hits)
        })
        .collect();
    let usages: Vec<Option<Value>> = list("usages").iter().map(baseline::of).collect();
    let file = std::path::Path::new(data).join("sandbox.json");
    let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let sandboxes: Vec<Value> = list("sandboxes")
        .iter()
        .map(|item| {
            let _ = std::fs::remove_file(&file);
            if let Some(config) = item["config"].as_str() {
                std::fs::write(&file, config).unwrap();
            }
            let scope = sandbox::Scope {
                cwd: text(&item["cwd"]),
                work_dir: text(&item["workDir"]),
                data_dir: data.into(),
                home: home.into(),
                tmp_dir: tmp.trim_end_matches('/').into(),
                session: Some("sess".into()),
                linked: item["linked"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(&text)
                    .collect(),
            };
            let turn = sandbox::turn(&scope).map(|t| {
                let mut env = serde_json::Map::new();
                env.insert(t.env.0.into(), t.env.1.into());
                json!({"sdk": t.sdk, "denyRules": t.deny_rules, "env": env})
            });
            json!({"turn": turn, "job": sandbox::job_argv("echo \"a b\" > x", &scope)})
        })
        .collect();
    let briefs: Vec<Option<Value>> = list("briefs")
        .iter()
        .map(|m| {
            brief::parse(m.as_str().unwrap())
                .map(|b| json!({"required": b.required, "first": b.first}))
        })
        .collect();
    let boundaries: Vec<Option<&str>> = list("paths")
        .iter()
        .map(|p| marvin_hooks::matching_boundary(p.as_str().unwrap()))
        .collect();
    json!({"briefs": briefs, "boundaries": boundaries, "errors": errors, "queries": queries, "formats": formats, "usages": usages, "sandboxes": sandboxes})
}

fn hit(v: &Value) -> SearchHit {
    SearchHit {
        id: v["id"].as_str().map(Into::into),
        label: v["label"].as_str().unwrap().into(),
        source_file: v["sourceFile"].as_str().map(Into::into),
        degree: v["degree"].as_u64().unwrap(),
        community: v["community"].as_f64(),
    }
}

#[tokio::main]
async fn main() {
    let path = std::env::args().nth(1).unwrap();
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let project = text(&file["project"]);
    let implementer_tree = text(&file["impl"]);
    let policy = PolicyEnv::from_process();
    let data = DataDir(policy.data_dir.clone().into());
    let (policy_data, home) = (policy.data_dir.clone(), policy.home.clone());
    let engine = Arc::new(Engine::new(
        data,
        policy,
        Parts::with_runner(Arc::new(NoRunner)),
        None,
    ));
    let boundary = Arc::new(Boundary(
        serde_json::from_value(file["boundary"].clone()).unwrap(),
    ));
    let mut answers = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let n = case["n"].as_u64().unwrap();
        let turn_id = format!("turn-{n}");
        let project_id = format!("p{n}");
        let session = format!("session-own-0000{n}");
        let register = |turn: &str, session: &str| {
            engine.turns.register(NewTurn {
                turn: turn.into(),
                session: session.into(),
                project: project_id.clone(),
                kind: Kind::Human,
                by_supervisor: false,
            })
        };
        let live = register(&turn_id, &session);
        let other = case["second"]
            .as_bool()
            .unwrap()
            .then(|| register(&format!("{turn_id}-b"), &format!("other-se-{n}")));
        engine
            .subagents
            .clear(&format!("turn-{}", n.wrapping_sub(1)));
        let agent = case["agent"].as_str();
        if let Some(agent) = agent.filter(|a| *a != "unknown-agent") {
            let prompt = if agent == "implementer" {
                format!("work in {implementer_tree}")
            } else {
                "work".into()
            };
            let kind = if agent == "scout" {
                "scout"
            } else {
                "implementer"
            };
            engine.subagents.bind(
                &turn_id,
                agent,
                kind,
                Some(&prompt),
                std::slice::from_ref(&implementer_tree),
            );
        }
        if case["touched"].as_bool().unwrap() {
            engine.mark_turn_touched(&project_id, &session, &turn_id, TouchBy::Message);
        }
        if let Some(narrowing) = case["narrowing"].as_object() {
            let field = |k: &str| narrowing.get(k).and_then(Value::as_str).map(str::to_string);
            engine
                .narrowings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set(
                    &turn_id,
                    &Narrowing {
                        permission_strategy: field("permissionStrategy"),
                        mode: field("mode"),
                    },
                );
        }
        let cards: Arc<Mutex<Vec<Value>>> = Arc::default();
        let host = Arc::new(Answerer {
            engine: engine.clone(),
            turn: turn_id.clone(),
            allow: case["answer"] == "allow",
            cards: cards.clone(),
        });
        let tree = Some(&case["tree"]).filter(|t| !t.is_null());
        let gate = Gate::new(
            engine.clone(),
            live.clone(),
            Some(host),
            Facts {
                cwd: text(&case["cwd"]),
                work_dir: Some(project.clone()),
                tree: Tree::read(tree),
                strategy: text(&case["strategy"]),
                mode: text(&case["mode"]),
            },
            boundary.clone(),
            Arc::new(NoSnapshots),
        );
        let audit = std::path::Path::new(&project).join(".marvin/auto-audit.jsonl");
        let _ = std::fs::remove_file(&audit);
        let id = format!("toolu_{n}");
        // What the PreToolUse hook notes for an in-process tool.
        engine.callers.note(&id, agent);
        let result = gate
            .decide(Call {
                tool_name: text(&case["tool"]),
                input: case["input"].clone(),
                tool_use_id: id.clone(),
                agent_id: agent.map(Into::into),
                mcp_server: case["opts"]
                    .get("mcpServer")
                    .map(|v| serde_json::from_value::<McpProvenance>(v.clone()).unwrap()),
                ..Call::default()
            })
            .await;
        let _ = engine.callers.take(&id);
        let result = match result {
            PermissionResult::Allow { updated_input, .. } => {
                json!({"behavior": "allow", "updatedInput": updated_input})
            }
            PermissionResult::Deny { message, interrupt } => {
                json!({"behavior": "deny", "message": message, "interrupt": interrupt})
            }
        };
        let lines: Vec<Value> = std::fs::read_to_string(&audit)
            .unwrap_or_default()
            .lines()
            .map(|l| {
                let mut line: Value = serde_json::from_str(l).unwrap();
                line.as_object_mut().unwrap().shift_remove("at");
                line
            })
            .collect();
        let marks = json!({"mutated": live.mutated(), "filesEdited": live.files_edited()});
        for turn in std::iter::once(live.clone()).chain(other) {
            let done = Terminal {
                name: "turn.completed",
                data: json!({}),
            };
            engine.turns.end(&turn, done);
        }
        let cards = std::mem::take(&mut *cards.lock().unwrap_or_else(PoisonError::into_inner));
        answers.push(json!({"result": result, "cards": cards, "audit": lines, "marks": marks}));
    }
    let out = std::env::args().nth(2).unwrap();
    let acts: Vec<Value> = file["acts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            let tree = a["treeMode"].as_str();
            let act = marvin_runner::human_only_act(
                a["toolName"].as_str().unwrap(),
                &a["input"],
                &text(&a["cwd"]),
                tree == Some("worktree"),
                |rel| boundary.boundary_path(rel),
            );
            act.map_or(Value::Null, |act| act.label.into())
        })
        .collect();
    let computed = pure(&file["pure"], &policy_data, &home);
    let answered = json!({"answers": answers, "acts": acts, "pure": computed});
    std::fs::write(out, answered.to_string()).unwrap();
}
