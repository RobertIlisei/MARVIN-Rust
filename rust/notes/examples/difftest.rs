//! The port's side of `difftest/drive.py`: one request per input line, one
//! answer per output line, shaped as `difftest/original.mjs` shapes them.

use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use marvin_base::paths::DataDir;
use marvin_notes::backlog::groom::{Options, groom_backlog};
use marvin_notes::backlog::{self, BacklogItem, Claim, ClaimRefusal, Fail, Status, similarity};
use marvin_notes::plans::{index, seed, spine, state};
use marvin_notes::reminder_dedupe;
use marvin_notes::tools::{self, ToolSet};
use serde_json::{Map, Value, json};

fn text<'a>(q: &'a Value, key: &str) -> &'a str {
    q.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn owned(q: &Value, key: &str) -> Option<String> {
    q.get(key).and_then(Value::as_str).map(str::to_string)
}

fn flag(q: &Value, key: &str) -> Option<bool> {
    q.get(key).and_then(Value::as_bool)
}

fn number(q: &Value, key: &str) -> Option<f64> {
    q.get(key).and_then(Value::as_f64)
}

fn item(i: &BacklogItem) -> Value {
    i.to_json()
}

fn items(all: &[BacklogItem]) -> Vec<Value> {
    all.iter().map(item).collect()
}

/// `{ ok: false, error }` of the original, or the message it throws.
fn failed(fail: Fail) -> Result<Value, String> {
    match fail {
        Fail::Refused(error) => Ok(json!({"ok": false, "error": error})),
        Fail::Thrown(message) => Err(message),
    }
}

fn claim_of(q: &Value) -> Claim {
    Claim {
        session_id: text(q, "sessionId").to_string(),
        branch: owned(q, "branch"),
    }
}

fn put(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        map.insert(key.into(), value);
    }
}

fn answer(q: &Value, data: &DataDir) -> Result<Value, String> {
    let root = PathBuf::from(text(q, "root"));
    let root: &Path = &root;
    Ok(match text(q, "op") {
        "tool" => {
            let args = q.get("args").cloned().unwrap_or(Value::Null);
            let result = if text(q, "server") == "memory" {
                tools::memory::MemoryTools {
                    work_dir: root.to_path_buf(),
                }
                .call(text(q, "name"), &args)
            } else {
                tools::backlog::BacklogTools {
                    cwd: root.to_path_buf(),
                    data: data.clone(),
                    marvin_session_id: owned(q, "session"),
                    branch: owned(q, "branch"),
                    project_id: None,
                    tabs: None,
                }
                .call(text(q, "name"), &args)
            };
            json!({"content": result.content, "isError": result.is_error})
        }
        "add" => {
            let i = &q["input"];
            let input = backlog::AddInput {
                title: text(i, "title").to_string(),
                body: owned(i, "body"),
                severity: i.get("severity").cloned(),
                kind: owned(i, "kind"),
                r#type: owned(i, "type"),
                release: owned(i, "release"),
                origin: owned(i, "origin"),
                waits_on: owned(i, "waitsOn"),
                relates_to: owned(i, "relatesTo"),
                blocked: flag(i, "blocked"),
                blocked_on: owned(i, "blockedOn"),
                session_id: owned(i, "sessionId"),
                provisional: flag(i, "provisional").unwrap_or_default(),
                force: flag(i, "force").unwrap_or_default(),
            };
            match backlog::add_backlog_item(root, &input) {
                Ok(added) => {
                    let mut out = Map::new();
                    out.insert("ok".into(), true.into());
                    out.insert("item".into(), item(&added.item));
                    out.insert("created".into(), added.created.into());
                    out.insert("related".into(), items(&added.related).into());
                    put(&mut out, "duplicateOf", added.duplicate_of.map(Value::from));
                    put(
                        &mut out,
                        "duplicateHeldBy",
                        added.duplicate_held_by.map(Value::from),
                    );
                    Value::Object(out)
                }
                Err(fail) => failed(fail)?,
            }
        }
        "update" => {
            let f = &q["fields"];
            let fields = backlog::UpdateFields {
                severity: f.get("severity").cloned(),
                body: owned(f, "body"),
                kind: owned(f, "kind"),
                r#type: owned(f, "type"),
                release: owned(f, "release"),
                origin: owned(f, "origin"),
                blocked: flag(f, "blocked"),
                blocked_on: owned(f, "blockedOn"),
                waits_on: owned(f, "waitsOn"),
                note: owned(f, "note"),
            };
            let now = marvin_base::js::now_ms();
            match backlog::update_backlog_item(root, text(q, "id"), &fields, now) {
                Ok(i) => json!({"ok": true, "item": item(&i)}),
                Err(fail) => failed(fail)?,
            }
        }
        "claim" => {
            let claim = claim_of(&q["claim"]);
            match backlog::claim_backlog_item(root, text(q, "id"), &claim, text(q, "now")) {
                Ok((i, held)) => json!({"ok": true, "item": item(&i), "alreadyHeld": held}),
                Err(ClaimRefusal::Held {
                    error,
                    holder,
                    holder_session_id,
                }) => json!({
                    "ok": false, "error": error,
                    "holder": holder, "holderSessionId": holder_session_id,
                }),
                Err(ClaimRefusal::Other(fail)) => failed(fail)?,
            }
        }
        "status" => {
            let status = Status::parse(text(q, "status")).ok_or("bad status")?;
            let note = q.get("note").and_then(Value::as_str);
            match backlog::set_backlog_status(root, text(q, "id"), status, note, None) {
                Ok(i) => json!({"ok": true, "item": item(&i)}),
                Err(fail) => failed(fail)?,
            }
        }
        "overview" => {
            let o = backlog::backlog_overview(root);
            json!({
                "open": items(&o.open),
                "counts": o.counts.to_json(),
                "resolved": {"done": o.done, "dismissed": o.dismissed, "total": o.done + o.dismissed},
            })
        }
        "resolved" => {
            let opts = &q["opts"];
            let status = opts.get("status").and_then(Value::as_str);
            let page = backlog::list_resolved(
                root,
                status.and_then(Status::parse),
                number(opts, "limit"),
                number(opts, "offset"),
            );
            json!({
                "items": items(&page.items), "total": page.total,
                "offset": page.offset as i64, "hasMore": page.has_more,
            })
        }
        "list" => {
            let status = q.get("status").and_then(Value::as_str);
            items(&backlog::list_backlog(root, status)).into()
        }
        "get" => backlog::get_backlog_item(root, text(q, "id")).map_or(Value::Null, |i| item(&i)),
        "rewrite" => backlog::rewrite_backlog_index(root)?.into(),
        "relink" => backlog::relink_backlog_notes(root).into(),
        "groom" => {
            let all = backlog::list_backlog(root, None);
            let opts = &q["opts"];
            let report = groom_backlog(
                &all,
                &Options {
                    stale_days: number(opts, "staleDays"),
                    max_findings: number(opts, "maxFindings").map(|n| n as usize),
                    ..Options::at(number(q, "now").unwrap_or_default() as i64)
                },
            );
            let findings: Vec<Value> = report
                .findings
                .iter()
                .map(|f| {
                    let related: Vec<&str> = f.related.iter().map(|r| r.id.as_str()).collect();
                    json!([f.kind.as_str(), f.item.id, related, f.detail, f.suggestion])
                })
                .collect();
            json!({
                "scanned": report.scanned, "live": report.live,
                "truncated": report.truncated, "findings": findings,
            })
        }
        "derive" => {
            let r = backlog::derive::derive_backlog_from_git(data, text(q, "root"), true, None);
            let resolved: Vec<Value> = r
                .resolved
                .iter()
                .map(|x| json!({"id": x.id, "sha": x.sha, "subject": x.subject}))
                .collect();
            let ignored: Vec<Value> = r
                .ignored
                .iter()
                .map(|x| json!({"sha": x.sha, "value": x.value, "why": x.why}))
                .collect();
            json!({
                "branch": r.branch, "skipped": r.skipped, "resolved": resolved,
                "ignored": ignored, "held": r.held, "commits": r.trailer_commits,
            })
        }
        "rewrite-memory" => tools::memory::rewrite_memory_index(root)?.into(),
        "rewrite-plans" => index::rewrite_plans_index(root)?.into(),

        "checklist" => seed::parse_checklist(text(q, "text")).into(),
        "stepText" => seed::normalize_step_text(text(q, "text")).into(),
        "tag" => spine::parse_plan_tag(text(q, "text")).map_or(Value::Null, |t| {
            let whole = |n: f64| {
                if n.fract() == 0.0 && n.abs() < 9e15 {
                    json!(n as i64)
                } else {
                    json!(n)
                }
            };
            let mut out = Map::new();
            out.insert("lo".into(), whole(t.lo));
            out.insert("hi".into(), whole(t.hi));
            out.insert("sub".into(), t.sub.map_or(Value::Null, Value::from));
            out.insert("text".into(), t.text.into());
            Value::Object(out)
        }),
        "summarise" => {
            let p = index::summarise_plan(text(q, "slug"), text(q, "text"));
            json!({"slug": p.slug, "title": p.title, "done": p.done, "total": p.total})
        }
        "closedSteps" => spine::steps_closed_by_batch(&q["todos"])
            .into_iter()
            .map(|n| n as i64)
            .collect::<Vec<_>>()
            .into(),
        "apply" => {
            let a = spine::apply_todos_to_spine(&q["state"], &q["todos"], text(q, "at"));
            json!({
                "state": a.state, "joined": a.joined, "changed": a.changed,
                "taggedRows": a.tagged_rows, "totalRows": a.total_rows,
                "distrusted": a.distrusted,
            })
        }
        "merge" => seed::merge_client_plan_state(&q["existing"], &q["incoming"]),
        "tickKind" => seed::command_tick_kind(text(q, "text"))
            .map(|k| k.as_str())
            .into(),
        "pathRefs" => similarity::extract_path_refs(text(q, "text")).into(),
        "classify" => match backlog::classify_backlog_text(text(q, "title"), text(q, "body")) {
            Ok(()) => json!({"ok": true}),
            Err(why) => json!({"ok": false, "why": why}),
        },
        "remember" => {
            let i = &q["input"];
            tools::memory::validate_remember_payload(
                text(i, "hook"),
                i.get("body").and_then(Value::as_str),
                i.get("type").and_then(Value::as_str),
            )
            .into()
        }
        "reminder" => reminder_dedupe::reminder_for_turn(
            text(q, "key"),
            q.get("resume").and_then(Value::as_str),
            text(q, "slot"),
            q.get("text").and_then(Value::as_str),
            number(q, "now").unwrap_or_default() as i64,
        )
        .into(),
        "spineReminder" => {
            seed::seeded_spine_reminder(&q["state"], flag(q, "just").unwrap_or_default()).into()
        }

        "planWrite" => {
            match state::write_plan_state(data, text(q, "project"), text(q, "session"), &q["state"])
            {
                Ok(()) => json!({"ok": true}),
                Err(error) => json!({"ok": false, "error": error}),
            }
        }
        "planRead" => match state::read_plan_state(data, text(q, "project"), text(q, "session")) {
            Ok(found) => json!({"ok": true, "state": found}),
            Err(error) => json!({"ok": false, "error": error}),
        },
        "seed" => {
            let r = seed::seed_spine_from_message(
                data,
                text(q, "project"),
                text(q, "session"),
                text(q, "text"),
                text(q, "at"),
            );
            let mut out = Map::new();
            out.insert("seeded".into(), r.seeded.into());
            out.insert("reason".into(), r.reason.into());
            put(&mut out, "steps", r.steps.map(Value::from));
            put(&mut out, "planId", r.plan_id.map(Value::from));
            Value::Object(out)
        }
        "tick" => {
            let event = &q["event"];
            let event = if text(event, "kind") == "merge" {
                seed::TickEvent::Merge
            } else {
                seed::TickEvent::Job {
                    command: text(event, "command"),
                }
            };
            let t = seed::auto_tick_spine(
                data,
                text(q, "project"),
                text(q, "session"),
                event,
                text(q, "at"),
            );
            json!({"ticked": t.ticked, "reason": t.reason})
        }
        other => return Err(format!("unknown op {other}")),
    })
}

fn main() {
    let data = DataDir(PathBuf::from(
        std::env::var_os("MARVIN_DATA_DIR").unwrap_or_default(),
    ));
    std::panic::set_hook(Box::new(|_| {}));
    let out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let reply = match serde_json::from_str::<Value>(&line) {
            // A lone surrogate or too deep for this reader: not a case.
            Err(error) => json!({"unread": error.to_string()}),
            Ok(q) => match catch_unwind(AssertUnwindSafe(|| answer(&q, &data))) {
                Ok(Ok(value)) => json!({"ok": value}),
                Ok(Err(message)) => json!({"threw": message}),
                Err(panic) => json!({"panic": panic.downcast_ref::<String>().cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_string()))}),
            },
        };
        // Telemetry lines are printed by the port too; answers are marked.
        let mut out = out.lock();
        let _ = writeln!(out, "\u{1}{reply}");
        let _ = out.flush();
    }
}
