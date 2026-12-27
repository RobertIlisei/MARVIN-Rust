//! Differential driver: one JSON request per line on stdin, one answer per line.
//! Turns live across requests, as they do in the engine.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use marvin_hooks::*;
use marvin_practice::Rules;
use marvin_settings::brief::Sessions;
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth, profiles};
use serde_json::{Value, json};

struct NoKeychain;
impl Keychain for NoKeychain {
    fn read(&self) -> Option<auth::Secret> {
        None
    }
}

struct NoHttp;
impl Http for NoHttp {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, auth::Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        std::process::abort()
    }
}

/// Session metas as files, merged one level deep as the original writes them.
struct Metas(PathBuf);
impl Metas {
    fn file(&self, project: &str, session: &str) -> PathBuf {
        self.0
            .join("sessions")
            .join(project)
            .join(format!("{session}.meta.json"))
    }
}
impl Sessions for Metas {
    fn read_meta(&self, project: &str, session: &str) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.file(project, session)).ok()?).ok()
    }
    fn update_meta(&self, project: &str, session: &str, patch: Value) -> bool {
        let Some(mut meta) = self.read_meta(project, session) else {
            return false;
        };
        if let (Some(meta), Some(patch)) = (meta.as_object_mut(), patch.as_object()) {
            for (k, v) in patch {
                meta.insert(k.clone(), v.clone());
            }
        }
        std::fs::write(self.file(project, session), meta.to_string()).is_ok()
    }
}

fn turn_facts(f: &Value) -> TurnFacts {
    TurnFacts {
        mutations: f["mutations"].as_u64().unwrap_or(0) as u32,
        last_todos: f.get("lastTodos").cloned(),
        machine_turn: f["machineTurn"] == true,
        plan_open_steps: strings(&f["planOpenSteps"]),
        seeded_open: strings(&f["seededOpenSteps"]),
        mode: text(f, "mode"),
        asked_user_question: f["askedUserQuestion"] == true,
        seeded_step_count: f["seededStepCount"].as_f64().unwrap_or(0.0),
    }
}

fn decision(d: Option<Decision>) -> Value {
    d.map_or(
        Value::Null,
        |d| json!({"kind": d.kind.as_str(), "reason": d.reason}),
    )
}

fn briefs(v: &Value) -> Vec<Brief> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|b| Brief {
            id: text(b, "id"),
            title: text(b, "title"),
        })
        .collect()
}

fn skill_facts(f: &Value) -> marvin_settings::brief::CloseFacts {
    marvin_settings::brief::CloseFacts {
        required: strings(&f["required"]),
        used: strings(&f["used"]),
        unavailable: strings(&f["unavailable"]),
        blocks: f["blocks"].as_f64().unwrap_or(0.0),
        strict: f["strict"] == true,
        optional: strings(&f["optional"]),
        stale: f["stale"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| marvin_settings::brief::Stale {
                name: text(s, "name"),
                ran_at: text(s, "ranAt"),
                edit_at: text(s, "editAt"),
            })
            .collect(),
        locked: f.get("locked").map(strings),
        via: f.get("via").and_then(Value::as_object).map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        }),
    }
}

fn parked(v: &Value) -> Vec<ParkedItem> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|i| ParkedItem {
            id: text(i, "id"),
            title: text(i, "title"),
            body: text(i, "body"),
        })
        .collect()
}

fn own_json(o: &OwnConsequence) -> Value {
    json!({"id": o.id, "title": o.title, "because": o.because})
}

fn parsed_reply(p: &Parsed) -> Value {
    json!({"verdict": p.verdict.as_str(), "caveats": p.caveats,
        "verdictText": p.verdict_text, "structured": p.structured})
}

/// The functions that hold no state.
fn pure(name: &str, a: &Value) -> Value {
    let s = |i: usize| a[i].as_str().unwrap_or_default();
    match name {
        "parseAdvisorReply" => parsed_reply(&parse_advisor_reply(s(0))),
        "parseVerdictBlock" => parse_verdict_block(s(0)).map_or(Value::Null, |p| parsed_reply(&p)),
        "extractCaveats" => json!(extract_caveats(s(0))),
        "caveatTitle" => json!(caveat_title(s(0))),
        "openTodos" => json!(open_todos(&a[0])),
        "openPlanSteps" => json!(open_plan_steps(&a[0])),
        "scopeOfDoneEntirelyUnticked" => json!(scope_of_done_entirely_unticked(s(0))),
        "mergeOpenItems" => json!(merge_open_items(&strings(&a[0]), &strings(&a[1]))),
        "ownChangeTokens" => json!(own_change_tokens(&strings(&a[0]), a[1].as_str())),
        "ownChangeConsequences" => {
            own_change_consequences(&parked(&a[0]), &strings(&a[1]), a[2].as_str())
                .iter()
                .map(own_json)
                .collect()
        }
        "parseHandovers" => {
            let mut all: Vec<_> = parse_handovers(s(0)).into_iter().collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all.into_iter()
                .map(|(id, h)| json!([id, h.who, h.reason]))
                .collect()
        }
        "buildReconcilePrompt" => {
            let g = &a[0];
            let gap = WorkflowGap {
                open_todos: strings(&g["openTodos"]),
                unticked_adrs: strings(&g["untickedAdrs"]),
                open_conditions: strings(&g["openConditions"]),
                untagged_close: g["untaggedClose"] == true,
                own_consequences: g["ownConsequences"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| OwnConsequence {
                        id: text(o, "id"),
                        title: text(o, "title"),
                        because: text(o, "because"),
                    })
                    .collect(),
            };
            let (reason, prompt) = build_reconcile_prompt(&gap);
            json!({"reason": reason, "prompt": prompt})
        }
        "decideTurnClose" => decision(decide_turn_close(
            s(0),
            &turn_facts(&a[1]),
            a[1]["alreadyFired"] == true,
        )),
        "decideGoAheadClose" => decision(decide_go_ahead_close(s(0), &turn_facts(&a[1]))),
        "decideBacklogClose" => decision(decide_backlog_close(
            s(0),
            &BacklogFacts {
                claimed: briefs(&a[1]["claimed"]),
                related: briefs(&a[1]["related"]),
            },
        )),
        "decideSeededClose" => decision(decide_seeded_close(s(0), &strings(&a[1]))),
        "parseSkillWaivers" => json!(parse_skill_waivers(s(0))),
        "lockedWaiverRequests" => locked_waiver_requests(s(0), &skill_facts(&a[1]))
            .iter()
            .map(|(skill, reason)| json!({"skill": skill, "reason": reason}))
            .collect(),
        "decideSkillClose" => {
            let r = decide_skill_close(s(0), &skill_facts(&a[1]));
            json!({"block": decision(r.block), "waived": r.waived, "unavailable": r.unavailable})
        }
        "governText" => {
            let g = govern_text(s(0), a[1].as_str());
            json!({"text": g.text, "elided": g.elided, "elidedChars": g.elided_chars,
                "elidedLines": g.elided_lines})
        }
        "classifyBashSourceAccess" => classify_bash_source_access(s(0), s(1), s(2))
            .iter()
            .map(|x| {
                json!({"kind": if x.kind == Kind::Read { "read" } else { "search" }, "tool": x.tool,
                    "files": x.files, "dirs": x.dirs, "narrow": x.narrow,
                    "lines": x.lines, "segment": x.segment})
            })
            .collect(),
        "bashSearchTarget" => json!(bash_search_target(&a[0], s(1))),
        "searchesWithoutPath" => json!(searches_without_path(s(0))),
        "parseCommitCommand" => parse_commit_command(s(0)).map_or(Value::Null, |c| {
            let mut read = json!({"dir": c.dir, "addAll": c.add_all, "addPaths": c.add_paths,
                "commitAll": c.commit_all});
            // Present only when set, as in the original.
            if c.unread {
                read["unread"] = json!(true);
            }
            read
        }),
        // The reading with the work it was counted at, and how long it took.
        "parseCommitCommandWork" => {
            let started = std::time::Instant::now();
            let (read, work) = marvin_policy::work::classifying(|| {
                let read = parse_commit_command(s(0));
                (read, marvin_policy::work::work_done())
            });
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let read = read.map_or(Value::Null, |c| {
                let mut read = json!({"dir": c.dir, "addAll": c.add_all,
                    "addPaths": c.add_paths, "commitAll": c.commit_all});
                if c.unread {
                    read["unread"] = json!(true);
                }
                read
            });
            json!({"read": read, "ms": ms,
                "work": {"steps": work.steps, "held": work.held, "lookups": work.lookups}})
        }
        "classifyShipDiff" => {
            let d = ShipDiff {
                files: strings(&a[0]["files"]),
                changed_lines: a[0]["changedLines"].as_u64().unwrap_or(0),
                moved_from: strings(&a[0]["movedFrom"]),
            };
            classify_ship_diff(&d)
                .iter()
                .map(|n| {
                    let mut v = json!({"skill": n.skill.name(), "reason": n.reason});
                    if n.boundary {
                        v["boundary"] = true.into();
                    }
                    v
                })
                .collect()
        }
        "matchAdrTrigger" => json!(match_adr_trigger(s(0), s(1))),
        "matchShipBoundary" => json!(matching_boundary(s(0))),
        "sequenceToken" => json!(sequence_token(s(0))),
        "ruleMatches" => json!(rule_matches(&strings(&a[0]), s(1))),
        _ => json!("unknown function"),
    }
}

struct Engine {
    data: PathBuf,
    home: PathBuf,
    env: HashMap<String, String>,
    cache: Cache,
    rules: Arc<Rules>,
    marks: Marks,
    nested: Arc<Nested>,
    turns: HashMap<String, DesignCtx>,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}

fn effect(e: &Effect) -> Value {
    match e {
        Effect::Telemetry(t) => json!({"telemetry": t}),
        Effect::Audit {
            tool,
            reason,
            input,
            tool_use_id,
        } => {
            json!({"audit": {"tool": tool, "reason": reason, "input": input,
            "toolUseId": tool_use_id}})
        }
        other => json!({"other": format!("{other:?}")}),
    }
}

impl Engine {
    async fn answer(&mut self, request: &Value) -> Value {
        if request["op"] == "pure" {
            return json!({"output": pure(request["fn"].as_str().unwrap_or_default(), &request["args"])});
        }
        let key = text(request, "key");
        let data = self.data.clone();
        let metas = Metas(data.clone());
        let ctx = Ctx {
            data_dir: &self.data,
            home: &self.home,
            cwd: &self.home,
            env: &self.env,
            macos: true,
            keychain: &NoKeychain,
            http: &NoHttp,
            cache: &self.cache,
        };
        if request["op"] == "turn" {
            let spine = request["spine"]
                .as_array()
                .map(|a| (a[0].as_str(), a[1].as_str()))
                .and_then(|(p, s)| Some((p?.to_string(), s?.to_string())));
            let design = DesignCtx::new(TurnSetup {
                turn_id: text(request, "turnId"),
                cwd: text(request, "cwd"),
                session_cwd: text(request, "sessionCwd"),
                spine_session: spine,
                oriented_earlier: request["orientedEarlier"] == true,
                rules: self.rules.clone(),
                mode: Mode::parse(request["mode"].as_str()),
                data_dir: data,
                session_id: request["sessionId"].as_str().map(str::to_string),
                advisor_model: request["advisorModel"].as_str().map(str::to_string),
                governor: request["governor"] == true,
                nested: self.nested.clone(),
            });
            self.turns.insert(key, design);
            return json!({});
        }
        let Some(design) = self.turns.get_mut(&key) else {
            return json!({"error": "no such turn"});
        };
        let session = design.spine_session.clone();
        let session = session.as_ref().map(|(p, s)| (p.as_str(), s.as_str()));
        let work_dir = design.cwd.clone();
        let apply_all = |effects: &[Effect]| {
            apply(effects, &metas, session, Path::new(&work_dir), &self.rules);
        };
        let done = |a: PreAnswer| {
            apply_all(&a.effects);
            json!({"output": a.output, "effects": a.effects.iter().map(effect).collect::<Vec<_>>()})
        };
        match request["op"].as_str().unwrap_or_default() {
            "pre" => {
                let facts = SessionFacts {
                    meta: session.and_then(|(p, s)| metas.read_meta(p, s)),
                    seeded_open: strings(&request["seededOpen"]),
                    settings: &ctx,
                };
                done(pre_tool_use(design, &self.marks, &facts, &request["input"]).await)
            }
            "post" => done(post_tool_use(design, &request["input"]).await),
            "failed" => {
                tool_failed(design, &request["input"]);
                json!({})
            }
            "record" => {
                let effects = record_allowed_tool(
                    design,
                    &self.marks,
                    request["tool"].as_str().unwrap_or_default(),
                    &request["input"],
                )
                .await;
                done(PreAnswer {
                    output: json!({}),
                    effects,
                })
            }
            "close" => {
                let f = &request["facts"];
                let turn = turn_facts(f);
                let edited: Vec<String> = design.edited_files.iter().cloned().collect();
                let sid = request["sessionId"].as_str().unwrap_or_default();
                let backlog = || {
                    let items = marvin_notes::backlog::list_backlog(Path::new(&work_dir), None);
                    Some(backlog_close_candidates(&items, sid, &edited))
                };
                let skills = || {
                    let (p, s) = session?;
                    profiles::close_facts(&ctx, &metas, p, s, Path::new(&work_dir))
                };
                let message = text(request, "message");
                let close = CloseFacts {
                    last_message: &message,
                    stop_hook_active: request["stopHookActive"] == true,
                    turn,
                    backlog: Some(&backlog),
                    skills: Some(&skills),
                };
                done(turn_close(design, &close))
            }
            "summary" => json!({"output": turn_summary(design)}),
            other => json!({"error": format!("unknown op {other}")}),
        }
    }
}

fn main() -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let var = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_default());
    let data = var("MARVIN_DATA_DIR");
    let mut engine = Engine {
        rules: Arc::new(Rules::new(&data)),
        data,
        home: var("HOME"),
        env: std::env::vars().collect(),
        cache: Cache::default(),
        marks: Marks::default(),
        nested: Arc::default(),
        turns: HashMap::new(),
    };
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?).unwrap_or_default();
        let answer = runtime.block_on(engine.answer(&request));
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}
