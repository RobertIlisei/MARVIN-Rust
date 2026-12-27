//! The port's side of `difftest/drive.py`: one request per input line, one
//! answer per output line, shaped as `difftest/original.mjs` shapes them.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use marvin_policy::PolicyEnv;
use marvin_sessions::cost::{self, CostFile, Filter};
use marvin_sessions::meta::{self, ListOptions, Meta, MetaCache, Seed, TurnStart};
use marvin_sessions::posture::{self, Actor, Direction, FieldChange, ModelCost, Outcome};
use marvin_sessions::transcript::{self, Line, SdkSessionIds, Unreadable};
use marvin_sessions::wait_stretch::{self as stretch, Event, WaitStretch};
use marvin_sessions::{activity, attention, ending, listing, recovery, secrets, watch};
use serde_json::{Map, Value, json};

#[derive(Default)]
struct State {
    cost: CostFile,
    ids: SdkSessionIds,
    ids_made: u64,
}

fn text<'a>(q: &'a Value, key: &str) -> &'a str {
    q.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn opt<'a>(q: &'a Value, key: &str) -> Option<&'a str> {
    q.get(key).and_then(Value::as_str)
}

fn flag(q: &Value, key: &str) -> bool {
    q.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn float(q: &Value, key: &str) -> Option<f64> {
    q.get(key).and_then(Value::as_f64)
}

fn int(q: &Value, key: &str) -> i64 {
    q.get(key).and_then(Value::as_i64).unwrap_or_default()
}

fn at(q: &Value, key: &str) -> Value {
    q.get(key).cloned().unwrap_or_default()
}

fn lines(turns: &[Line]) -> Value {
    Value::Array(turns.iter().map(Line::value).collect())
}

fn meta_value(m: Option<Meta>) -> Value {
    m.map_or(Value::Null, Value::Object)
}

fn patch_of(q: &Value) -> Vec<(String, Option<Value>)> {
    q.get("patch")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pair| {
            let key = pair.get(0)?.as_str()?.to_string();
            let value = pair.get(1)?;
            let removed = value.get("__remove") == Some(&Value::Bool(true));
            Some((key, (!removed).then(|| value.clone())))
        })
        .collect()
}

fn borrowed(patch: &[(String, Option<Value>)]) -> Vec<(&str, Option<Value>)> {
    patch.iter().map(|(k, v)| (k.as_str(), v.clone())).collect()
}

fn lookup_of(models: Value) -> impl Fn(&str) -> Option<ModelCost> {
    move |id| {
        let m = models.get(id)?;
        Some(ModelCost {
            tier: m.get("tier").and_then(Value::as_str).map(str::to_string),
            prompt: m.pointer("/pricing/prompt").cloned(),
        })
    }
}

fn direction(d: Direction) -> &'static str {
    match d {
        Direction::Narrow => "narrow",
        Direction::Widen => "widen",
        Direction::Same => "same",
    }
}

fn changes(all: &[FieldChange]) -> Value {
    all.iter()
        .map(|c| {
            let mut row = Map::new();
            row.insert("field".into(), c.field.into());
            if let Some(from) = &c.from {
                row.insert("from".into(), from.clone());
            }
            row.insert("to".into(), c.to.clone().into());
            row.insert("direction".into(), direction(c.direction).into());
            Value::Object(row)
        })
        .collect()
}

fn start_of(event: &Value) -> TurnStart {
    TurnStart {
        human: text(event, "kind") == "human",
        by_supervisor: text(event, "author") == "supervisor",
    }
}

fn stretch_of(v: Option<&Value>) -> Option<WaitStretch> {
    let v = v.filter(|v| !v.is_null())?;
    Some(WaitStretch {
        since: text(v, "since").to_string(),
        restart: text(v, "cause") == "restart",
    })
}

fn stretch_json(s: Option<WaitStretch>) -> Value {
    s.map_or(Value::Null, |s| {
        let mut out = json!({"since": s.since});
        if s.restart {
            out["cause"] = "restart".into();
        }
        out
    })
}

fn event_of(e: &Value) -> Event<'_> {
    if text(e, "phase") == "start" {
        Event::Start {
            start: start_of(e),
            pending: flag(e, "pending"),
        }
    } else {
        Event::End {
            files_edited: flag(e, "filesEdited"),
            wait_start: opt(e, "waitStart"),
        }
    }
}

fn answer(state: &mut State, q: &Value) -> Result<Value, Unreadable> {
    let data = DataDir(text(q, "data").into());
    let (p, s) = (text(q, "p"), text(q, "s"));
    let now = js::now_ms();
    let policy = || PolicyEnv {
        home: std::env::var("HOME").unwrap_or_default(),
        cwd: std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sidecar_port: "3131".into(),
        data_dir: text(q, "data").into(),
    };
    Ok(match text(q, "op") {
        "list" => {
            let rows: Vec<String> = listing::list_session_summaries(&data, p)?
                .iter()
                .map(|r| r.to_json())
                .collect();
            format!("[{}]", rows.join(",")).into()
        }
        "listSessions" => listing::list_sessions(&data, p)?
            .into_iter()
            .map(|l| json!([l.session_id, l.updated_at, l.bytes]))
            .collect(),
        "load" => match transcript::load_session(&data, p, s)? {
            None => Value::Null,
            Some(turns) => {
                let turns = transcript::apply_rewinds(turns)?;
                let counts = transcript::session_tool_counts(&data, p, s)?;
                json!({"turns": lines(&turns), "total": turns.len(), "counts": counts})
            }
        },
        "tail" => match transcript::load_session_tail(&data, p, s, float(q, "n").unwrap_or(1.0))? {
            None => Value::Null,
            Some(t) => {
                json!({"turns": lines(&t.turns), "truncated": t.truncated, "total": t.total_turns, "counts": t.tool_counts})
            }
        },
        "preview" => match listing::session_preview(&data, p, s)? {
            None => Value::Null,
            Some((first, updated)) => {
                // A JSON literal, which may hold what a Rust string cannot.
                json!({"first": first, "updatedAt": updated})
            }
        },
        "last" => state.ids.last(&data, p, s)?,
        "append" => {
            transcript::append_session_turn(&data, p, s, &at(q, "turn"))
                .map_err(|e| Unreadable::Thrown(e.to_string()))?;
            Value::Null
        }
        "redact" => json!([
            secrets::redact_secrets(text(q, "text")),
            secrets::contains_secret_shape(text(q, "text"))
        ]),
        "interrupted" => {
            let find = recovery::Find {
                include_marked: flag(q, "marked"),
                max_age_ms: int(q, "maxAge"),
                now_ms: int(q, "now"),
            };
            recovery::find_interrupted_sessions(&data, p, find, &|_| false)?
                .iter()
                .map(recovery::Interrupted::to_json)
                .collect()
        }
        "mark" => {
            let file = marvin_base::fsx::read_text(&data.projects())
                .ok()
                .and_then(|t| json::parse(&t))
                .unwrap_or_default();
            let projects: Vec<(String, String)> = file["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| (text(x, "id").to_string(), text(x, "workDir").to_string()))
                .collect();
            let stopped: HashSet<String> = at(q, "stopped")
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            json!({"marked": recovery::mark_interrupted_at_boot(&data, &projects, now, &stopped)?})
        }
        "outcome" => json!(recovery::unknown_outcome_notice(
            &policy(),
            &data,
            p,
            s,
            opt(q, "before").filter(|b| !b.is_empty())
        )?),
        "resume" => match meta::read_session_meta(&data, p, s)? {
            None => Value::Null,
            Some(m) => recovery::build_resume_record(
                &policy(),
                &data,
                &m,
                opt(q, "prompt"),
                int(q, "now"),
            )?,
        },
        "failure" => {
            let f = recovery::classify_turn_failure(text(q, "error"), flag(q, "cancelled"));
            json!({"error": f.error, "interrupted": f.interrupted, "cancelled": f.cancelled})
        }
        "ending" => {
            let t = text(q, "text");
            json!([
                ending::classify_turn_ending(t).as_str(),
                ending::has_scope_met(t),
                ending::states_scope_not_met(t)
            ])
        }
        "attention" => {
            let i = at(q, "input");
            let chain =
                i.get("chainCap")
                    .filter(|c| !c.is_null())
                    .map(|c| attention::ChainCapRefusal {
                        job: text(c, "what") == "job",
                        label: text(c, "label").to_string(),
                    });
            let facts = attention::Facts {
                turn_id: text(&i, "turnId"),
                final_text: text(&i, "finalText"),
                asked_user_question: flag(&i, "askedUserQuestion"),
                scope_met: flag(&i, "scopeMet"),
                waiting_on_own: flag(&i, "waitingOnOwn"),
                chain_cap: chain,
                prose_question_off: flag(&i, "proseQuestionOff"),
            };
            attention::decide_attention(&facts).map_or(
                Value::Null,
                |r| json!({"kind": r.kind, "excerpt": r.excerpt, "turnId": r.turn_id}),
            )
        }
        "upsert" => {
            let seed = at(q, "seed");
            let seed = Seed {
                work_dir: text(&seed, "workDir").to_string(),
                tree: at(&seed, "tree"),
                posture: at(&seed, "posture"),
            };
            let patch = patch_of(q);
            let out = meta::upsert_session_meta(&data, p, s, seed, &borrowed(&patch), now)?;
            meta_value(out)
        }
        "update" => {
            let patch = patch_of(q);
            let out = meta::update_session_meta(&data, p, s, &borrowed(&patch), now)?;
            meta_value(out)
        }
        "write" => {
            let m = at(q, "meta").as_object().cloned().unwrap_or_default();
            let out = meta::write_session_meta(&data, &m);
            match out {
                Ok(()) => json!({"ok": true}),
                Err(error) => json!({"ok": false, "error": error}),
            }
        }
        "read" => meta_value(meta::read_session_meta(&data, p, s)?),
        "metas" => meta::list_session_metas(&data, p)?
            .into_iter()
            .map(Value::Object)
            .collect(),
        "cached" => {
            let options = ListOptions {
                skip_closed_older_than_ms: q.get("skip").and_then(Value::as_i64),
                include: at(q, "include")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect(),
            };
            MetaCache
                .list(&data, p, &options, int(q, "now"))?
                .into_iter()
                .map(Value::Object)
                .collect()
        }
        "lane" => json!(meta::normalise_lane(&at(q, "lane"))),
        "cwd" => match meta::read_session_meta(&data, p, s)? {
            None => Value::Null,
            Some(m) => {
                let (cwd, present) = meta::resolve_session_cwd(&m);
                json!({"cwd": cwd, "present": present})
            }
        },
        "failedRow" => json!(meta::next_failed_turns_in_a_row(
            q.get("prev").and_then(Value::as_u64),
            text(q, "outcome")
        )),
        "stretch" => {
            let prev = stretch_of(q.get("prev"));
            let e = at(q, "event");
            stretch_json(stretch::next_wait_stretch(prev.as_ref(), event_of(&e)))
        }
        "settle" => {
            stretch::settle(&data, p, s, event_of(&at(q, "event")), now);
            Value::Null
        }
        "rearm" => {
            stretch::mark_restart_rearmed(&data, p, s, text(q, "since"), now);
            Value::Null
        }
        "waiting" => {
            let i = at(q, "input");
            let job = i.get("job").filter(|v| !v.is_null()).map(|j| watch::Job {
                reason: text(j, "reason"),
                command: text(j, "command"),
                started_at: text(j, "startedAt"),
            });
            let wakeup = i
                .get("wakeup")
                .filter(|v| !v.is_null())
                .map(|w| watch::Wakeup {
                    reason: text(w, "reason"),
                    created_at: text(w, "createdAt"),
                    restart: text(w, "cause") == "restart",
                });
            let stretch = stretch_of(i.get("stretch"));
            json!(watch::watch_waiting_on(
                job.as_ref(),
                wakeup.as_ref(),
                int(&i, "count").max(0) as usize,
                stretch.as_ref()
            ))
        }
        "state" => {
            let i = at(q, "input");
            let facts = watch::StateFacts {
                live: flag(&i, "live"),
                pending: int(&i, "pending").max(0) as usize,
                last_outcome: opt(&i, "lastOutcome"),
                last_started_at: opt(&i, "lastStartedAt"),
                attention: flag(&i, "attention"),
                waiting: opt(&i, "waitingOn").is_some(),
                scope_met: flag(&i, "scopeMet"),
            };
            watch::derive_session_state(&facts, int(&i, "now")).into()
        }
        "plan" => json!(watch::plan_progress(&data, p, s)),
        "activity" => {
            activity::derive_activity(&at(q, "event")).map_or(Value::Null, |(state, tool)| {
                let mut out = json!({"state": state});
                if let Some(tool) = tool {
                    out["tool"] = tool.into();
                }
                out
            })
        }
        "validate" => match posture::validate_posture_patch(&at(q, "input")) {
            Ok(patch) => json!({"ok": true, "patch": patch}),
            Err(error) => json!({"ok": false, "error": error}),
        },
        "classify" => {
            let patch =
                posture::validate_posture_patch(&at(q, "patch")).map_err(Unreadable::Thrown)?;
            changes(&posture::classify_posture_change(
                &at(q, "from"),
                &patch,
                &lookup_of(at(q, "models")),
            ))
        }
        "apply" => {
            let patch =
                posture::validate_posture_patch(&at(q, "patch")).map_err(Unreadable::Thrown)?;
            let actor = if text(q, "actor") == "supervisor" {
                Actor::Supervisor
            } else {
                Actor::User
            };
            let out = posture::apply_posture_change(
                &data,
                p,
                s,
                &patch,
                actor,
                &lookup_of(at(q, "models")),
                now,
            )?;
            match out {
                Outcome::Applied {
                    meta,
                    changes: c,
                    live,
                    ..
                } => {
                    let fields: Vec<&str> = [
                        ("permissionStrategy", live.permission_strategy.is_some()),
                        ("mode", live.mode.is_some()),
                    ]
                    .iter()
                    .filter(|f| f.1)
                    .map(|f| f.0)
                    .collect();
                    json!({"ok": true, "meta": *meta, "changes": changes(&c), "live": fields})
                }
                Outcome::Refused {
                    status,
                    error,
                    changes: c,
                    ..
                } => json!({"ok": false, "status": status, "error": error, "changes": changes(&c)}),
            }
        }
        "hold" => {
            let m = meta::read_session_meta(&data, p, s)?;
            json!(posture::api_posture_hold(m.as_ref(), float(q, "client")))
        }
        "ack" => {
            let m = meta::read_session_meta(&data, p, s)?;
            json!(posture::ack_revision(m.as_ref(), float(q, "client")))
        }
        "scheduled" => {
            let r = at(q, "record");
            let tab = q.get("tab").filter(|v| !v.is_null());
            let over = q.get("override").filter(|v| !v.is_null());
            let lookup = lookup_of(at(q, "models"));
            json!(posture::scheduled_turn_posture(
                text(&r, "model"),
                text(&r, "permissionStrategy"),
                text(&r, "thinkingMode"),
                opt(&r, "mode"),
                tab,
                over,
                &lookup
            ))
        }
        "turnCost" => {
            state.ids_made += 1;
            let id = format!("00000000-0000-4000-8000-{:012}", state.ids_made);
            json!(
                state
                    .cost
                    .record_turn_cost(&data, &at(q, "input"), &id, now)?
            )
        }
        "balance" => {
            state.cost.record_open_router_balance(
                &data,
                &at(q, "credits"),
                &at(q, "usage"),
                now,
            )?;
            Value::Null
        }
        "account" => {
            state
                .cost
                .record_account_info(&data, p, &at(q, "info"), now)?;
            Value::Null
        }
        "keyUsage" => {
            let usage = at(q, "usage").as_object().cloned().unwrap_or_default();
            state
                .cost
                .record_open_router_key_usage(&data, &usage, now)?;
            Value::Null
        }
        "rate" => state
            .cost
            .record_claude_rate_limit(&data, &at(q, "info"), now)?,
        "summary" => {
            let f = at(q, "filter");
            let filter = Filter {
                project_id: opt(&f, "projectId"),
                session_id: opt(&f, "marvinSessionId"),
            };
            state.cost.summarize(&data, filter, int(q, "now"))?
        }
        "totals" => state
            .cost
            .session_totals(&data, p)?
            .into_iter()
            .map(|(id, turns, c)| json!([id, turns, c]))
            .collect(),
        "label" => cost::window_label(text(q, "type")).into(),
        "visible" => {
            let windows = at(q, "windows");
            let refs: Vec<&Value> = windows.as_array().into_iter().flatten().collect();
            let latest = q
                .get("latest")
                .and_then(|l| l.get("types"))
                .and_then(Value::as_array);
            Value::Array(cost::visible_windows(
                &refs,
                latest.map(Vec::as_slice),
                int(q, "now"),
            )?)
        }
        "authMode" => {
            let auth = q
                .get("auth")
                .filter(|v| !v.is_null())
                .map(|a| (text(a, "mode"), opt(a, "provider")));
            let signals = at(q, "signals").as_object().cloned().unwrap_or_default();
            cost::classify_auth_mode(auth, &signals).into()
        }
        "delta" => json!(cost::cumulative_delta(
            float(q, "current").unwrap_or(0.0),
            float(q, "baseline")
        )),
        other => return Err(Unreadable::Thrown(format!("no such op {other}"))),
    })
}

fn main() {
    let mut state = State::default();
    let out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let reply = match json::parse(&line) {
            None => json!({"unsupported": "request"}),
            Some(q) => match catch_unwind(AssertUnwindSafe(|| answer(&mut state, &q))) {
                Ok(Ok(value)) => json!({ "ok": value }),
                Ok(Err(Unreadable::Thrown(message))) => json!({ "threw": message }),
                Ok(Err(Unreadable::Unsupported)) => json!({"unsupported": true}),
                Err(_) => json!({"panicked": true}),
            },
        };
        let mut out = out.lock();
        if writeln!(out, "\u{1}{}", json::stringify(&reply)).is_err() {
            break;
        }
        let _ = out.flush();
    }
}
