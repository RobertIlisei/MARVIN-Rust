//! The port's side of `difftest/drive.py`: one request per input line, one
//! answer per output line.

#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::reply::Reply;
use marvin_trees::checkpoints::Key;
use marvin_trees::rewind::{Scope, Stop, Tab};
use marvin_trees::rewind_git::Limits;
use marvin_trees::worktrees::{OwnChanges, Record};
use marvin_trees::{BoxFuture, Refused, Trees, Wakeup, World, routes};
use serde_json::{Value, json};

#[derive(Default)]
struct Fake {
    live: Mutex<HashSet<String>>,
    conversations: Mutex<HashMap<String, Vec<String>>>,
    forks: Mutex<u32>,
}

impl World for Fake {
    fn session_busy(&self, session: &str) -> bool {
        self.live.lock().unwrap().contains(session)
    }
    fn job_running(&self, _session: &str) -> Option<String> {
        None
    }
    fn foreign_job_dirs(&self, _session: &str) -> Vec<String> {
        Vec::new()
    }
    fn is_supervisor_session(&self, _project: &str, _session: &str) -> bool {
        false
    }
    fn verify_token(&self, _token: Option<&str>) -> bool {
        true
    }
    fn wakeups(&self, _project: &str, _session: &str) -> Vec<Wakeup> {
        Vec::new()
    }
    fn cancel_wakeup(&self, _project: &str, _id: &str) -> bool {
        false
    }
    fn forget_skill_runs(&self, _project: &str, _session: &str, _since: &str) {}
    fn resume_session<'a>(
        &'a self,
        _p: &'a str,
        _s: &'a str,
        _m: &'a str,
    ) -> BoxFuture<'a, Result<(), Refused>> {
        Box::pin(async { Ok(()) })
    }
    fn session_message_ids<'a>(
        &'a self,
        sdk: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Option<Vec<String>>> {
        let found = self
            .conversations
            .lock()
            .unwrap()
            .get(sdk)
            .cloned()
            .unwrap_or_default();
        Box::pin(async { Some(found) })
    }
    fn fork_session<'a>(
        &'a self,
        _s: &'a str,
        _u: &'a str,
        _cwd: &'a str,
    ) -> BoxFuture<'a, Result<String, String>> {
        let mut forks = self.forks.lock().unwrap();
        *forks += 1;
        let id = format!("fork-{forks}");
        Box::pin(async { Ok(id) })
    }
    fn telemetry(&self, _fields: Value) {}
}

fn record(found: Option<Record>) -> Value {
    found.map_or(Value::Null, Value::Object)
}

fn reply(reply: Reply) -> Value {
    json!({"status": reply.status, "body": serde_json::from_slice::<Value>(&reply.body).unwrap_or(Value::Null)})
}

fn rewound(result: Result<Value, Stop>) -> Result<Value, String> {
    match result {
        Ok(value) => Ok(value),
        Err(Stop::Refused(r)) => Ok(json!({"ok": false, "code": r.code, "error": r.error})),
        Err(Stop::Failed(why)) => Err(why),
    }
}

fn encoded(query: &Value) -> String {
    let pairs = query.as_object().into_iter().flatten();
    let escape = |s: &str| {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() {
                    char::from(b).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect::<String>()
    };
    pairs
        .map(|(k, v)| format!("{k}={}", escape(v.as_str().unwrap_or(""))))
        .collect::<Vec<_>>()
        .join("&")
}

struct Side {
    trees: Trees,
    ctx: Ctx,
    world: Arc<Fake>,
    captures: HashMap<String, u64>,
}

async fn answer(side: &mut Side, q: &Value) -> Result<Value, String> {
    let trees = &side.trees;
    let s = |key: &str| q[key].as_str().unwrap_or("");
    let dir = s("dir");
    let now = q["now"].as_i64().unwrap_or(0);
    let key = Key {
        project_id: s("project").into(),
        session_id: s("session").into(),
    };
    let tab = Tab {
        project_id: s("project").into(),
        session_id: s("session").into(),
    };
    if let Some(found) = q.get("conversations") {
        *side.world.conversations.lock().unwrap() =
            serde_json::from_value(found.clone()).unwrap_or_default();
    }
    Ok(match s("op") {
        "register" => {
            marvin_files::projects::add_project(&side.ctx.data_dir, None, dir)
                .map_err(|e| format!("{e:?}"))?;
            Value::Null
        }
        "tab" => {
            let replace = q["replace"].as_bool().unwrap_or(false);
            let made = trees
                .create_prepared_session_worktree(dir, s("session"), q["title"].as_str(), replace)
                .await?;
            json!({"record": made.record, "setup": made.setup.value(), "detected": made.detected, "sparseExclude": made.sparse_exclude})
        }
        "task" => Value::Object(trees.create_worktree(dir, s("task")).await?),
        "bind" => {
            trees.bind_task(dir, s("path"), s("task"))?;
            Value::Null
        }
        "finished" => record(
            trees
                .mark_finished(dir, s("task"), marvin_base::js::now_ms())
                .await?,
        ),
        "close" => {
            record(trees.mark_session_closed(dir, s("session"), marvin_base::js::now_ms())?)
        }
        "reopen" => record(trees.reopen_session_record(dir, s("session"))?),
        "find" => record(trees.find_session_worktree(dir, s("session"))),
        "reconcile" => json!(trees.reconcile(dir, now).await?),
        "sweep" => trees
            .sweep(dir, now)
            .await?
            .iter()
            .map(|o| o.value())
            .collect(),
        "merge" => trees.merge_worktree(dir, s("slug")).await.value(),
        "mergeAll" => trees.merge_all(dir).await?.value(),
        "remove" => {
            let out = trees
                .remove_worktree(dir, s("slug"), q["force"].as_bool().unwrap_or(false))
                .await?;
            let mut value = json!({"removed": record(out.removed)});
            if let Some(refused) = out.refused {
                value["refused"] = refused.into();
            }
            value
        }
        "discard" => {
            let (ok, message) = trees.discard_worktree(dir, s("slug")).await?;
            json!({"ok": ok, "message": message})
        }
        "name" => trees
            .name_session_branch(dir, s("session"))
            .await
            .map_or(Value::Null, |(from, to)| json!({"from": from, "to": to})),
        "own" => {
            let OwnChanges { files, branch } = trees
                .session_own_changes(s("path"), s("base"), s("baseRef"))
                .await;
            json!({"files": files, "branch": branch})
        }
        "port" => json!(trees.ensure_port_block(dir, s("path"))),
        "wip" => {
            let (ok, message) = trees
                .commit_work_in_progress(s("path"), s("slug"), None)
                .await;
            json!({"ok": ok, "message": message})
        }
        "preview" => {
            let slugs: Option<Vec<String>> =
                serde_json::from_value(q["slugs"].clone()).unwrap_or_default();
            trees
                .preview_integration(
                    dir,
                    slugs.as_deref(),
                    q["includeOpen"].as_bool().unwrap_or(false),
                )
                .await?
        }
        "list" => reply(
            routes::get_worktrees(trees, &side.ctx, Some(&encoded(&json!({"cwd": dir})))).await,
        ),
        "post" => {
            reply(routes::post_worktrees(trees, &side.ctx, q["body"].to_string().as_bytes()).await)
        }
        "changes" => {
            reply(routes::get_changes(trees, &side.ctx, Some(&encoded(&q["query"]))).await)
        }
        "diff" => reply(routes::get_diff(
            trees,
            &side.ctx,
            Some(&encoded(&q["query"])),
        )),
        "resolve" => reply(routes::post_resolve(
            trees,
            &side.ctx,
            q["body"].to_string().as_bytes(),
        )),
        "live" => {
            let mut live = side.world.live.lock().unwrap();
            if q["on"].as_bool().unwrap_or(false) {
                live.insert(s("session").into());
            } else {
                live.remove(s("session"));
            }
            Value::Null
        }
        "turnover" => {
            trees.forget_unchanged(&key);
            Value::Null
        }
        "record" => {
            trees.record_pre_image(&key, s("cwd"), s("turn"), s("path"))?;
            Value::Null
        }
        "begin" => {
            if let Some(id) = trees
                .begin_turn_capture(&tab, s("turn"), s("cwd"), Limits::default())
                .await
            {
                trees.capture_ready(id).await;
                side.captures.insert(s("turn").into(), id);
            }
            Value::Null
        }
        "end" => {
            if let Some(closing) = side
                .captures
                .get(s("turn"))
                .and_then(|id| trees.end_turn_capture(*id))
            {
                closing.await.map_err(|e| e.to_string())?;
            }
            Value::Null
        }
        "look" => rewound(trees.preview_rewind(&tab, s("turn")).await)?,
        "apply" => {
            let scope = Scope::parse(s("scope")).ok_or("scope")?;
            rewound(
                trees
                    .apply_rewind(&tab, s("turn"), scope, q["expect"].as_str())
                    .await,
            )?
        }
        "undo" => rewound(trees.undo_rewind(&tab).await)?,
        "drop" => {
            trees.drop_session_rewind(&tab).await;
            Value::Null
        }
        other => return Err(format!("no op {other}")),
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let world = Arc::new(Fake::default());
    let data = DataDir(var("MARVIN_DATA_DIR").into());
    let mut side = Side {
        trees: Trees::new(data.clone(), env.clone(), world.clone(), Default::default()),
        ctx: Ctx {
            data_dir: data,
            server_dir: var("HOME"),
            home: var("HOME"),
            env,
            trash: "/usr/bin/false".into(),
        },
        world,
        captures: HashMap::new(),
    };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(q) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let out = match answer(&mut side, &q).await {
            Ok(value) => json!({"ok": value}),
            Err(error) => json!({"error": error}),
        };
        let mut stdout = std::io::stdout().lock();
        // Telemetry lines of the crates share this stream; the mark tells them apart.
        let _ = writeln!(stdout, "\u{1}{out}");
        let _ = stdout.flush();
    }
}
