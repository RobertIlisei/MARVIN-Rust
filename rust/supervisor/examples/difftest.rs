//! The port side of `difftest/drive.py`: the same ops as `original.mjs`. The
//! world is what the ops say it is; nothing is run.

#![allow(clippy::unwrap_used)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use common::{EPOCH, Fake, Idle, Manual, PROJECT, Scene, owned};
use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_files::routes::Query;
use marvin_followups::Followups;
use marvin_followups::supervisor::ledger::Ledger;
use marvin_supervisor::actions::Acted;
use marvin_supervisor::gate::{ToolDecision, tool_decision};
use marvin_supervisor::verbs::{Context, Verbs, WakeCount, WakeFollow};
use marvin_supervisor::{NoLoop, Supervisor};
use marvin_trees::Trees;
use serde_json::{Map, Value, json};

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn lines(path: &std::path::Path) -> Value {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(marvin_base::json::parse)
        .collect()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let root = std::env::var("ROOT").unwrap();
    let data = DataDir(format!("{root}/data").into());
    let clock = Arc::new(Manual(AtomicI64::new(EPOCH)));
    let trees = Trees::new(data.clone(), Vec::new(), Arc::new(Idle), Locks::default());
    let followups = Followups::new(data.clone(), format!("{root}/home"), clock.clone(), trees);
    let ledger: Arc<Ledger> = followups.ledger.clone();
    followups.supervisor.boot(&ledger).unwrap();
    let token = std::fs::read_to_string(data.0.join("supervisor/token"))
        .unwrap()
        .trim()
        .to_string();
    let supervisor = Supervisor::new(followups, Arc::new(NoLoop), Box::new(|| json!({})));
    let scene = Arc::new(Scene::default());
    let fake = |wake_id: Option<String>, conversation: Option<Vec<String>>| {
        Arc::new(Fake {
            scene: scene.clone(),
            supervisor: supervisor.clone(),
            wake_id,
            conversation,
        })
    };
    let mut verbs: Option<Arc<Verbs>> = None;
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap().replace("<ROOT>", &root);
        let op = marvin_base::json::parse(&line).unwrap();
        clock
            .0
            .fetch_add(op["ms"].as_i64().unwrap_or(1000), Ordering::SeqCst);
        let result = match text(&op, "op") {
            "action" => match supervisor.apply_action(&op["body"], Some(&token)) {
                Ok(_) => json!({"ok": true}),
                Err((status, error)) => json!({"status": status, "error": error}),
            },
            "world" => {
                *scene.world.lock().unwrap() = op["world"].clone();
                Value::Null
            }
            "wake" => {
                let conversation: Option<Vec<String>> = op["conversation"]
                    .as_array()
                    .map(|a| a.iter().filter_map(owned).collect());
                let follows = op["follows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| WakeFollow {
                        id: owned(&f["id"]).unwrap(),
                        session: owned(&f["sessionId"]).unwrap(),
                        until: owned(&f["until"]).unwrap(),
                    })
                    .collect();
                let wake_id = owned(&op["id"]);
                let cx = Context {
                    project: PROJECT.into(),
                    work_dir: format!("{root}/repo"),
                    wake_id: wake_id.clone(),
                    wake: Mutex::new(WakeCount::default()),
                    conversation: conversation.clone(),
                    follows,
                    deps: fake(wake_id, conversation),
                };
                verbs = Some(Arc::new(Verbs {
                    supervisor: supervisor.clone(),
                    cx,
                }));
                Value::Null
            }
            "call" => {
                let v = verbs.as_ref().unwrap();
                match marvin_supervisor::mcp::arguments(text(&op, "name"), &op["args"]) {
                    Err(why) => why.into(),
                    Ok(args) => v.call(text(&op, "name"), &args).await.into(),
                }
            }
            "message" => supervisor
                .add_user_message(PROJECT, text(&op, "text"), &[])
                .map_or_else(Value::from, |m| m["id"].clone()),
            "click" => {
                let all = supervisor.list_inbox(PROJECT);
                let open: Vec<&Value> = all.iter().filter(|i| i["state"] == "open").collect();
                if open.is_empty() {
                    Value::Null
                } else {
                    let pick = usize::try_from(op["pick"].as_u64().unwrap()).unwrap();
                    let id = text(open[pick % open.len()], "id").to_string();
                    let empty = Value::Object(Map::new());
                    let edits = op.get("edits").unwrap_or(&empty);
                    let hands = fake(None, None);
                    match supervisor
                        .act_on_item(PROJECT, &id, text(&op, "action"), edits, hands.as_ref())
                        .await
                    {
                        Ok(Acted { item, session, .. }) => {
                            json!({"ok": true, "state": item["state"], "session": session})
                        }
                        Err(f) => json!({"status": f.status, "error": f.error, "code": f.code}),
                    }
                }
            }
            "render" => marvin_supervisor::wake::render(&op["args"]).into(),
            "gate" => {
                let server = op["server"]
                    .as_object()
                    .map(|s| (s["name"].as_str().unwrap(), s["source"].as_str().unwrap()));
                let dir = data.0.join("supervisor");
                match tool_decision(
                    text(&op, "tool"),
                    &op["input"],
                    &format!("{root}/repo"),
                    &dir,
                    server,
                ) {
                    ToolDecision::Allow => json!({"allow": true}),
                    ToolDecision::Deny { reason, provenance } => {
                        json!({"allow": false, "reason": reason, "provenance": provenance})
                    }
                }
            }
            "http" => {
                let mut query = form_urlencoded::Serializer::new(String::new());
                for (k, v) in op["query"].as_object().into_iter().flatten() {
                    query.append_pair(k, v.as_str().unwrap_or_default());
                }
                let q = Query::of(Some(&query.finish()));
                let body = text(&op, "body").as_bytes();
                let t = (op["token"] == true).then_some(token.as_str());
                let s = &supervisor;
                let reply = match (text(&op, "method"), text(&op, "route")) {
                    ("GET", "/inbox") => s.inbox_get(t, &q),
                    ("GET", "/ledger") => s.ledger_get(t, &q),
                    ("GET", "/follows") => s.follows_get(t, &q),
                    ("GET", "/stats") => s.stats_get(t, &q),
                    ("GET", "/message") => s.message_get(t, &q),
                    ("GET", "/queue") => s.queue_get(t, &q),
                    ("GET", "/merge") => s.merge_get(t, &q),
                    ("POST", "/follows") => s.follows_post(t, body),
                    ("POST", "/reveal") => s.reveal_post(t, body),
                    other => panic!("no route {other:?}"),
                };
                let body = marvin_base::json::parse(&String::from_utf8_lossy(&reply.body));
                json!({"status": reply.status, "body": body})
            }
            "dump" => {
                let dir = data.0.join("supervisor").join(PROJECT);
                json!({
                    "ledger": supervisor.followups.ledger.read(PROJECT, None, None),
                    "rawLedger": lines(&dir.join("ledger.jsonl")),
                    "inbox": supervisor.list_inbox(PROJECT),
                    "messages": supervisor.list_messages(PROJECT, None),
                    "follows": supervisor.list_follows(PROJECT, None, None),
                    "queue": supervisor.read_queue(PROJECT),
                    "merge": supervisor.read_merge(PROJECT),
                    "state": supervisor.state(PROJECT),
                })
            }
            other => panic!("unknown op {other}"),
        };
        let performed: Vec<Value> = std::mem::take(&mut *scene.performed.lock().unwrap());
        let out = json!({"result": result, "performed": performed});
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{}", marvin_base::json::stringify(&out)).unwrap();
        stdout.flush().unwrap();
    }
}
