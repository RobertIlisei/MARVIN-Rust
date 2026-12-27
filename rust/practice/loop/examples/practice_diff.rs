//! The Rust side of the differential in `difftest/`: `practice_diff ops.json root`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use marvin_base::json;
use marvin_base::paths::DataDir;
use marvin_practice_loop::actions::{Approve, NewSkillRule, Refused, RulePatch};
use marvin_practice_loop::run::RunOptions;
use marvin_practice_loop::{Store, audit, audit_supervisor, draft};
use serde_json::{Value, json};

fn read(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or(Value::Null)
}

fn lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().filter_map(json::parse).collect()
}

fn answered(r: Result<Value, Refused>) -> Value {
    match r {
        Ok(rule) => json!({ "ok": true, "rule": rule }),
        Err(Refused::No(why)) => json!({ "ok": false, "error": why }),
        Err(Refused::Io(e)) => json!({ "io": e.to_string() }),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let ops = read(Path::new(&args.next().ok_or("ops file")?));
    let root = args.next().ok_or("root")?;
    let data = DataDir(Path::new(&root).join("data"));
    let store = Store::new(data.clone());
    let files = marvin_files::ctx::Ctx {
        data_dir: data.clone(),
        server_dir: root.clone(),
        home: format!("{root}/home"),
        env: std::env::vars()
            .collect::<HashMap<_, _>>()
            .into_iter()
            .collect(),
        trash: "/usr/bin/false".into(),
    };

    for op in ops.as_array().ok_or("ops")? {
        let text = |k: &str| op[k].as_str().unwrap_or_default().to_string();
        let project = text("project");
        let nth = |list: Vec<String>| {
            let k = op["k"].as_u64().unwrap_or(0) as usize;
            list.get(k % list.len().max(1)).cloned()
        };
        let view = || store.view(&project).unwrap_or_default();
        let ids = |v: &Value, key: &str, keep: &dyn Fn(&Value) -> bool| -> Vec<String> {
            v[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| keep(x))
                .filter_map(|x| x["id"].as_str().or(x["ruleId"].as_str()))
                .map(str::to_string)
                .collect()
        };
        let finding = || nth(ids(&view(), "findings", &|_| true)).unwrap_or("none".into());
        let cwd = format!("{root}/work/{project}");
        let out = match op["op"].as_str().unwrap_or_default() {
            "write" => {
                let path = data
                    .session_file(&project, &text("sid"))
                    .ok_or("session id")?;
                fs::create_dir_all(path.parent().ok_or("parent")?)?;
                fs::write(&path, text("raw"))?;
                let at = Duration::from_secs_f64(op["mtime"].as_f64().unwrap_or(0.0) / 1000.0);
                fs::File::options()
                    .write(true)
                    .open(&path)?
                    .set_modified(UNIX_EPOCH + at)?;
                Value::Null
            }
            "run" => {
                let options = RunOptions {
                    now_ms: op["now"].as_i64().ok_or("now")?,
                    force: op["force"] == true,
                    ..RunOptions::default()
                };
                let report = store.run(&project, &options)?;
                json!({
                    "record": report.record,
                    "ledger": read(&store.ledger_path(&project).ok_or("ledger")?),
                    "rules": read(&store.dir().join("rules.json")),
                })
            }
            "view" => view(),
            "approve" => {
                let options = Approve {
                    tier: op["tier"].as_str(),
                    message: op["message"].as_str(),
                    global: op["global"] == true,
                };
                answered(store.approve(&project, &finding(), &options))
            }
            "dismiss" => store
                .dismiss(&project, &finding(), &text("reason"))
                .is_ok()
                .into(),
            "undismiss" => {
                let dismissed = ids(&view(), "findings", &|f| f["state"] == "dismissed");
                let id = nth(dismissed).unwrap_or_else(finding);
                match store.undismiss(&project, &id) {
                    Ok(false) => json!({ "ok": true }),
                    Ok(true) => json!({ "ok": true, "ruleStillRetired": true }),
                    Err(Refused::No(why)) => json!({ "ok": false, "reason": why }),
                    Err(Refused::Io(e)) => json!({ "io": e.to_string() }),
                }
            }
            "fixed" => store
                .mark_fixed(&project, &finding(), &text("note"))
                .is_ok()
                .into(),
            "escalate" => {
                let ruled = ids(&view(), "findings", &|f| f["ruleId"].is_string());
                answered(store.escalate(&project, &nth(ruled).unwrap_or_else(finding)))
            }
            "skillrule" => {
                let spec = &op["spec"];
                let spec = NewSkillRule {
                    skills: spec["skills"].as_array().cloned().unwrap_or_default(),
                    paths: spec.get("paths").cloned(),
                    tier: spec["tier"].as_str().map(str::to_string),
                    ..NewSkillRule::default()
                };
                answered(store.create_skill_rule(&project, &spec))
            }
            "rule" => {
                let rules = ids(&view(), "rules", &|r| r["builtin"] != true);
                let patch = &op["patch"];
                let patch = RulePatch {
                    tier: patch["tier"].as_str(),
                    status: patch["status"].as_str(),
                    message: patch["message"].as_str(),
                    global: patch["global"].as_bool(),
                };
                store
                    .update_rule(&nth(rules).unwrap_or("none".into()), &patch)
                    .unwrap_or(Value::Null)
            }
            "adopt" => {
                let starters = ids(&view(), "starters", &|_| true);
                answered(store.adopt(&project, &nth(starters).unwrap_or("none".into())))
            }
            "draft" => {
                let packet = draft::packet(&store, &project, &finding());
                let parsed = draft::parse(&text("answer")).map(
                    |(message, rationale)| json!({ "message": message, "rationale": rationale }),
                );
                json!({
                    "packet": packet,
                    "prompt": packet.as_ref().map(draft::render),
                    "parsed": parsed,
                })
            }
            "audit" => {
                let ci = marvin_files::ci_status::render_ci_status(
                    &marvin_files::ci_status::collect_ci_status(&files, &cwd),
                );
                let request = audit::Request {
                    project_id: &project,
                    session_id: &text("sid"),
                    cwd: &cwd,
                    changed: Vec::new(),
                    model: None,
                };
                audit::render(&audit::build_packet(&store, &ci, &request)).into()
            }
            "supervisor" => {
                let dir = data.0.join("supervisor").join(&project);
                let request = audit_supervisor::Request {
                    project_id: &project,
                    cwd: &cwd,
                    since: op["since"].as_str(),
                    until: None,
                    model: None,
                    ledger: lines(&dir.join("ledger.jsonl")),
                    inbox: lines(&dir.join("inbox.jsonl"))
                        .into_iter()
                        .map(|l| l["item"].clone())
                        .collect(),
                    supervisor_dir: dir.clone(),
                };
                let packet = audit_supervisor::build_packet(&store, &request);
                let candidates: Vec<Value> = audit_supervisor::candidates(&packet)
                    .iter()
                    .map(|c| json!({ "class": c.class, "seqs": c.seqs, "why": c.why }))
                    .collect();
                json!({ "prompt": audit_supervisor::render(&packet), "candidates": candidates })
            }
            "report" => {
                let report = text("report");
                json!({
                    "count": audit::count_findings(&report),
                    "findings": audit::parse_findings(&report),
                })
            }
            "fit" => {
                let projects: Vec<String> = op["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str().map(str::to_string))
                    .collect();
                let result = store.fit(&projects);
                let config = if op["apply"] == true {
                    store.apply_fit(&result)?
                } else {
                    Value::Null
                };
                json!({ "result": result, "config": config })
            }
            "config" => store.write_config(&op["patch"])?,
            "reset" => {
                store.reset_ledger(&project)?;
                store.ledger(&project)
            }
            other => return Err(other.into()),
        };
        println!("{}", json::stringify(&out));
    }
    Ok(())
}
