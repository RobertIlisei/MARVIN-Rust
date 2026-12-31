//! `sessions`, `read`, `answer` and `set_posture`.

use std::sync::LazyLock;

use marvin_base::{js, json};
use marvin_followups::supervisor::ledger::{cap_answer, digest_args};
use marvin_sessions::posture::{self, Direction};
use marvin_sessions::secrets::contains_secret_shape;
use marvin_turns::confirms::Rule;
use marvin_turns::pending::EXTERNAL;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::mandated::Wanted;
use super::{Answered, UNWRITTEN, Verbs, head, new_id, put, text_arg, told, trimmed_arg};
use crate::inbox::{Draft, build_raw_act};
use crate::mandate::{Category, MAX_PLAN_CHARS, Raw};
use crate::perform::Act;
use crate::policy::{self, GroundRef, Outcome, evaluate_answer, evaluate_set_posture};
use crate::util::{str_of, to_you};

static CLOSE_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i-u:</?untrusted-[a-z]+)[^>]*>").ok());

/// Tab content as data; a tag that could close the wrapper is made harmless.
pub fn wrap_untrusted(kind: &str, tab: &str, text: &str) -> String {
    let safe: String = tab
        .encode_utf16()
        .map(|u| match char::from_u32(u32::from(u)) {
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') => c,
            _ => '_',
        })
        .collect();
    let body = CLOSE_TAG.as_ref().map_or_else(
        || text.replace('<', "‹"),
        |r| {
            r.replace_all(text, |m: &regex::Captures| {
                m[0].replace('<', "‹").replace('>', "›")
            })
            .into_owned()
        },
    );
    format!("<untrusted-{kind} tab=\"{safe}\">\n{body}\n</untrusted-{kind}>")
}

fn label_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => crate::util::show(v),
    }
}

/// The questions of an `AskUserQuestion` input, as the verbs read them.
pub(crate) fn parse_questions(input: &Value) -> Vec<Value> {
    let objects = |v: &Value| -> Vec<Value> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter(|q| q.is_object() || q.is_array())
            .cloned()
            .collect()
    };
    objects(&input["questions"])
        .iter()
        .map(|q| {
            let mut out = json!({"question": label_of(q.get("question"))});
            if let Some(header) = q["header"].as_str() {
                out["header"] = header.into();
            }
            out["multiSelect"] = (q["multiSelect"] == true).into();
            out["options"] = objects(&q["options"])
                .iter()
                .map(|o| {
                    let mut option = json!({"label": label_of(o.get("label"))});
                    if let Some(d) = o["description"].as_str() {
                        option["description"] = d.into();
                    }
                    option
                })
                .collect();
            out
        })
        .collect()
}

fn picked(answers: &Map<String, Value>, key: &str) -> Vec<String> {
    match answers.get(key) {
        None => Vec::new(),
        Some(Value::Array(all)) => all.iter().map(crate::util::show).collect(),
        Some(one) => vec![crate::util::show(one)],
    }
}

fn options(q: &Value) -> Vec<&str> {
    q["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| str_of(o, "label"))
        .collect()
}

fn invalid_answers(
    questions: &[Value],
    answers: &Map<String, Value>,
    other: &Map<String, Value>,
) -> Option<String> {
    let mut keys: Vec<&String> = answers.keys().collect();
    keys.extend(other.keys().filter(|k| !answers.contains_key(*k)));
    if keys.is_empty() {
        return Some("no answer given".into());
    }
    for key in keys {
        let short = head(key, 80);
        let Some(q) = questions
            .iter()
            .rev()
            .find(|q| q["question"] == key.as_str())
        else {
            return Some(format!("\"{short}\" is not one of the pending questions"));
        };
        let chosen = picked(answers, key);
        let free = other.get(key);
        if free.is_some_and(|f| {
            !f.as_str()
                .is_some_and(|f| !js::trim(f).is_empty() && js::len(f) <= 2_000)
        }) {
            return Some(format!(
                "the \"Other\" answer to \"{short}\" must be 1–2000 characters"
            ));
        }
        if q["multiSelect"] != true && chosen.len() + usize::from(free.is_some()) > 1 {
            return Some(format!("\"{short}\" takes one answer"));
        }
        let valid = options(q);
        if let Some(label) = chosen.iter().find(|l| !valid.contains(&l.as_str())) {
            return Some(format!(
                "\"{label}\" is not an option of \"{short}\" (options: {})",
                valid.join(", ")
            ));
        }
    }
    None
}

fn answer_values(
    questions: &[Value],
    answers: &Map<String, Value>,
    other: &Map<String, Value>,
) -> Vec<String> {
    questions
        .iter()
        .map(|q| {
            let key = str_of(q, "question");
            let chosen = picked(answers, key);
            let mut parts: Vec<&str> = options(q)
                .into_iter()
                .filter(|l| chosen.iter().any(|c| c == l))
                .collect();
            let free = other.get(key).and_then(Value::as_str).map_or("", js::trim);
            if !free.is_empty() {
                parts.push(free);
            }
            parts.join(",")
        })
        .collect()
}

fn object(args: &Value, key: &str) -> Map<String, Value> {
    args[key].as_object().cloned().unwrap_or_default()
}

/// The words the heuristic reads.
pub(crate) fn question_texts<'a>(
    questions: &'a [Value],
    other: &'a Map<String, Value>,
) -> Vec<&'a str> {
    let mut out = Vec::new();
    for q in questions {
        out.push(str_of(q, "question"));
        out.push(str_of(q, "header"));
        for o in q["options"].as_array().into_iter().flatten() {
            out.push(str_of(o, "label"));
            out.push(str_of(o, "description"));
        }
    }
    out.extend(other.values().filter_map(Value::as_str));
    out
}

impl Verbs {
    pub(super) async fn sessions(&self) -> String {
        let state = self.state();
        let rows = self.cx.deps.list_rows().await;
        let mut out: Vec<Value> = rows
            .iter()
            .filter(|r| self.visible(str_of(r, "marvinSessionId")))
            .map(|r| {
                let pending: Vec<Value> = r["pending"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| {
                        let mut out = json!({});
                        for key in ["turnId", "toolUseId", "toolName"] {
                            put(&mut out, key, p.get(key).cloned());
                        }
                        out["raisedBy"] = p["raisedBy"].clone();
                        out["excerpt"] = p["excerpt"].clone();
                        put(&mut out, "since", p.get("since").cloned());
                        out
                    })
                    .collect();
                let mut row = json!({});
                put(
                    &mut row,
                    "marvinSessionId",
                    r.get("marvinSessionId").cloned(),
                );
                put(&mut row, "title", r.get("title").cloned());
                put(
                    &mut row,
                    "delegation",
                    state["delegation"]
                        .get(str_of(r, "marvinSessionId"))
                        .cloned(),
                );
                put(&mut row, "state", r.get("state").cloned());
                row["pending"] = pending.into();
                put(&mut row, "plan", r.get("plan").cloned());
                if r["lastTurn"].is_object() {
                    put(&mut row, "lastTurn", r["lastTurn"].get("outcome").cloned());
                } else {
                    row["lastTurn"] = Value::Null;
                }
                row
            })
            .collect();
        out.extend(
            self.cx
                .deps
                .tabs()
                .into_iter()
                .filter(|(id, _)| !self.supervisor.is_supervisor_session(id) && !self.visible(id))
                .map(|(id, title)| json!({"marvinSessionId": id, "title": title, "delegation": "off"})),
        );
        json::stringify_pretty(&Value::from(out))
    }

    pub(super) async fn read(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        if !self.visible(&tab) {
            return format!(
                "Refused: tab {tab} is not delegated to you (or is a supervisor session)."
            );
        }
        match str_of(args, "what") {
            "question" => {
                let row = self.row(&tab).await;
                let tool_use = args["toolUseId"].as_str().filter(|t| !t.is_empty());
                let turn = row.as_ref().and_then(|r| r["turn"]["turnId"].as_str());
                let pending = turn
                    .zip(tool_use)
                    .and_then(|(t, u)| self.cx.deps.pending(t, u))
                    .filter(|p| p.rule == Some(Rule::AskUserQuestion));
                match pending {
                    Some(p) => {
                        let text = json::stringify_pretty(&Value::from(parse_questions(&p.input)));
                        wrap_untrusted("question", &tab, &text)
                    }
                    None => format!(
                        "No pending question {} on tab {tab}.",
                        args["toolUseId"].as_str().unwrap_or("(none given)")
                    ),
                }
            }
            "transcript" => wrap_untrusted("transcript", &tab, &self.cx.deps.transcript_tail(&tab)),
            "plan" => {
                let row = self.row(&tab).await;
                let plan = row.as_ref().map(|r| &r["plan"]).filter(|p| p.is_object());
                let summary = plan.map_or_else(
                    || "no plan".into(),
                    |p| {
                        format!(
                            "{} step(s), {} done, {}",
                            crate::util::show(&p["total"]),
                            crate::util::show(&p["done"]),
                            if p["seededBy"] == "supervisor" {
                                "seeded from the supervisor's message"
                            } else if p["seededBy"] == EXTERNAL {
                                "seeded from another program's message"
                            } else if p["seeded"] == true {
                                "seeded from the user's brief"
                            } else {
                                "presented by the tab"
                            }
                        )
                    },
                );
                format!(
                    "{summary}\n{}",
                    wrap_untrusted(
                        "plan",
                        &tab,
                        &crate::util::ellipsis(&self.cx.deps.plan_text(&tab), MAX_PLAN_CHARS)
                    )
                )
            }
            "ledger" => {
                let lines: Vec<String> = self
                    .supervisor
                    .followups
                    .ledger
                    .read(&self.cx.project, Some(20), Some(&tab))
                    .iter()
                    .map(|e| {
                        let decision = e["decision"]
                            .as_str()
                            .filter(|d| !d.is_empty())
                            .map_or_else(String::new, |d| format!(" → {d}"));
                        format!(
                            "- {} {}/{}{decision}: {}",
                            str_of(e, "at"),
                            str_of(e, "kind"),
                            str_of(e, "verb"),
                            str_of(e, "reason")
                        )
                    })
                    .collect();
                if lines.is_empty() {
                    "(no ledger entries for this tab)".into()
                } else {
                    lines.join("\n")
                }
            }
            _ => "Refused: `what` must be question, transcript, plan or ledger.".into(),
        }
    }

    pub(super) async fn answer(&self, args: &Value) -> String {
        let state = self.state();
        let tab = trimmed_arg(args, "marvinSessionId");
        let tool_use = trimmed_arg(args, "toolUseId");
        let answers = object(args, "answers");
        let other = object(args, "other");
        let escalate = args.get("escalate").filter(|e| json::truthy(Some(e)));
        let digest = digest_args(
            &json!({"toolUseId": tool_use, "answers": answers, "other": other,
            "escalate": escalate}),
        );
        let mode = self.mode_of(&state, "questions");
        // What the answer is for, once the question is known.
        let mut target = json!({});
        let log = |target: &Value, outcome: &Outcome, id: Option<&str>, item: Option<&str>| {
            let mut line = json!({});
            put(&mut line, "id", id);
            put(&mut line, "inboxItemId", item);
            line["kind"] = "verb".into();
            line["verb"] = "answer".into();
            put(&mut line, "reasonCode", outcome.reason_code.clone());
            line["tab"] = Some(tab.as_str()).filter(|t| !t.is_empty()).into();
            line["wakeId"] = self.cx.wake_id.clone().into();
            line["mode"] = mode.clone();
            line["decision"] = outcome.decision.into();
            line["reason"] = outcome.reason.clone().into();
            line["argsDigest"] = digest.clone().into();
            line["grounds"] = outcome.grounds.clone().into();
            put(&mut line, "heuristic", outcome.heuristic);
            if let Some(target) = target.as_object() {
                for (k, v) in target {
                    line[k.as_str()] = v.clone();
                }
            }
            self.append(&line);
            told(outcome.decision, &outcome.reason)
        };
        let plain = |decision, reason: String, code: Option<&str>| {
            let outcome = Outcome::new(decision, reason, Vec::new());
            match code {
                Some(code) => outcome.code(code),
                None => outcome,
            }
        };
        let refuse = |target: &Value, reason: String| {
            log(target, &plain("refuse", reason, None), None, None)
        };
        if self.supervisor.is_supervisor_session(&tab) {
            return refuse(
                &target,
                "a supervisor session is never a target (no recursion)".into(),
            );
        }
        let Some(row) = self.row(&tab).await else {
            return refuse(&target, format!("no open tab {tab}"));
        };
        let turn = row["turn"]["turnId"].as_str().map(str::to_string);
        let pending = turn
            .as_deref()
            .filter(|_| !tool_use.is_empty())
            .and_then(|t| self.cx.deps.pending(t, &tool_use));
        let Some(pending) = pending
            .as_ref()
            .filter(|p| p.rule == Some(Rule::AskUserQuestion))
        else {
            let why = pending.as_ref().map_or_else(
                || " — already answered, or never asked".to_string(),
                |p| {
                    let rule = p.rule.map_or("unknown", Rule::as_str);
                    format!(" — that confirm was raised by the {rule} rule, not a question")
                },
            );
            return refuse(
                &target,
                format!("no pending question {tool_use} on tab {tab}{why}"),
            );
        };
        let questions = parse_questions(&pending.input);
        put(&mut target, "turnId", turn.clone());
        target["toolUseId"] = tool_use.clone().into();
        if escalate.is_none() {
            if let Some(bad) = invalid_answers(&questions, &answers, &other) {
                return refuse(&target, bad);
            }
            if other
                .values()
                .any(|t| t.as_str().is_some_and(contains_secret_shape))
            {
                let outcome = plain(
                    "refuse",
                    "the answer carries a secret-shaped string (ADR-0127 §6)".into(),
                    Some("secret"),
                );
                return log(&target, &outcome, None, None);
            }
            target["answer"] = cap_answer(&answer_values(&questions, &answers, &other)).into();
            if !other.is_empty() {
                target["other"] = other.clone().into();
            }
        }
        if let Err(why) = self.limit(&tab, &format!("answer:{tool_use}")) {
            return log(&target, &plain("drop", why, None), None, None);
        }
        let texts = question_texts(&questions, &other);
        let refs = GroundRef::list(args.get("grounds"));
        let escalate_reason = escalate.map(|e| head(&text_arg(e, "reason"), 500));
        let delegation = state["delegation"][&tab].as_str().map(str::to_string);
        let category = crate::control::category_mode(&state, "questions");
        let mut outcome = self.with_ground(Some(&row), |ctx| {
            evaluate_answer(&policy::Answer {
                mode: category,
                delegation: delegation.as_deref(),
                target_is_supervisor: false,
                question_texts: &texts,
                grounds: &refs,
                ctx,
                escalate: escalate_reason.as_deref(),
                message_wake: self.message_wake(),
            })
        });
        let recommendation = escalate
            .and_then(|e| e["recommendation"].as_str())
            .filter(|r| !r.is_empty());
        let note = recommendation.map_or_else(String::new, |r| {
            format!(" — recommendation: {}", head(r, 500))
        });
        let with_note = |o: &Outcome| Outcome {
            reason: format!("{}{note}", o.reason),
            decision: o.decision,
            grounds: o.grounds.clone(),
            heuristic: o.heuristic,
            reason_code: o.reason_code.clone(),
        };
        let hold = (outcome.decision == "act" && turn.is_some())
            .then(|| self.act_hold())
            .flatten();
        if let Some(h) = hold.as_ref().filter(|h| h.escalate) {
            outcome.decision = "escalate";
            outcome.reason = h.reason.into();
            outcome.reason_code = Some(h.code.into());
        }
        let Some(turn) = turn else {
            return log(&target, &with_note(&outcome), None, None);
        };
        if escalate.is_none() && matches!(outcome.decision, "propose" | "escalate") {
            let mut extra = target.clone();
            extra["argsDigest"] = digest.clone().into();
            let shown = build_raw_act(
                "answer",
                &json!({"questions": pending.input["questions"], "answers": answers, "other": other}),
            );
            let done = self
                .under_mandate(Wanted {
                    verb: "answer",
                    tab: Some(&tab),
                    raw: Raw::Question(&texts),
                    grounds: &outcome.grounds,
                    shown,
                    act: Act::Answer {
                        turn: turn.clone(),
                        tool_use: tool_use.clone(),
                        answers: answers.clone(),
                        other: other.clone(),
                    },
                    extra,
                })
                .await;
            if let Some(reply) = done {
                return reply;
            }
            outcome = self.or_a_card(outcome, &tab, Some(Category::Questions));
        }
        if outcome.decision == "act" {
            let refused = |reason: String, code: &str| Outcome {
                decision: "refuse",
                reason,
                grounds: outcome.grounds.clone(),
                heuristic: None,
                reason_code: Some(code.into()),
            };
            if let Some(h) = hold {
                return log(&target, &refused(h.reason.into(), h.code), None, None);
            }
            let id = new_id();
            if !self.intent(&id, "answer", Some(&tab), &target) {
                return log(&target, &refused(UNWRITTEN.into(), "ledger"), None, None);
            }
            let done = self.cx.deps.answer(Answered {
                turn,
                tool_use: tool_use.clone(),
                answers,
                other,
                grounds: outcome.grounds.clone(),
                ledger_id: id.clone(),
            });
            return match done {
                Err(why) => {
                    let outcome = refused(format!("could not answer: {why}"), "perform-failed");
                    log(&target, &outcome, Some(&id), None)
                }
                Ok(()) => {
                    outcome.heuristic = None;
                    outcome.reason_code = None;
                    log(&target, &outcome, Some(&id), None)
                }
            };
        }
        if outcome.decision == "escalate" {
            let id = new_id();
            let held = hold.as_ref().is_some_and(|h| h.escalate);
            let code = if held {
                "message-hold"
            } else if outcome.heuristic.is_some() {
                "heuristic"
            } else {
                match outcome.reason_code.as_deref() {
                    Some("delegation-observe") => "delegation-observe",
                    Some("shadow") => "shadow",
                    _ if escalate.is_some() => "ungrounded",
                    _ => "weak-grounds-only",
                }
            };
            let mut draft = Draft::new(
                Some(&tab),
                "question",
                json!({"code": code, "label": head(&outcome.reason, 200)}),
                "shadow",
            );
            draft.tab_title = row["title"].clone();
            draft.heuristic = outcome
                .heuristic
                .map_or(Value::Null, |h| json!({"matched": h}));
            let asked = pending.input["questions"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            draft.question = json!({"questions": asked});
            draft.linked_confirm = json!({"sessionId": tab, "turnId": turn, "toolUseId": tool_use,
                "raisingRule": "ask-user-question"});
            let text = escalate
                .and_then(|e| {
                    ["recommendation", "reason"]
                        .iter()
                        .find_map(|k| e.get(k).filter(|v| !v.is_null()))
                })
                .map_or_else(|| to_you(&outcome.reason), crate::util::show);
            let mut recommended = json!({"actionId": "answer"});
            if escalate.is_none() && !answers.is_empty() {
                recommended["answer"] = answers.clone().into();
            }
            if escalate.is_none() && !other.is_empty() {
                recommended["other"] = other.clone().into();
            }
            recommended["text"] = text.into();
            draft.recommendation = recommended;
            draft.grounds = outcome.grounds.clone();
            draft.act = json!({"type": "answer", "turnId": turn, "toolUseId": tool_use,
                "answers": answers, "other": other});
            let category = mode.as_str().unwrap_or("shadow");
            let item = self.raise(draft, category, &id, "answer");
            return log(&target, &with_note(&outcome), Some(&id), item.as_deref());
        }
        outcome.reason_code = None;
        log(&target, &with_note(&outcome), None, None)
    }

    pub(super) async fn set_posture(&self, args: &Value) -> String {
        let state = self.state();
        let tab = trimmed_arg(args, "marvinSessionId");
        let wanted = args
            .get("posture")
            .filter(|p| !p.is_null())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let digest = digest_args(&json!({"posture": wanted}));
        let mode = self.mode_of(&state, "posture");
        let log = |decision: &str,
                   reason: &str,
                   grounds: &[Value],
                   code: Option<&str>,
                   id: Option<&str>,
                   item: Option<&str>| {
            let mut line = json!({});
            put(&mut line, "id", id);
            put(&mut line, "inboxItemId", item);
            line["kind"] = "verb".into();
            line["verb"] = "set_posture".into();
            line["tab"] = Some(tab.as_str()).filter(|t| !t.is_empty()).into();
            line["wakeId"] = self.cx.wake_id.clone().into();
            line["mode"] = mode.clone();
            line["decision"] = decision.into();
            line["reason"] = reason.into();
            put(&mut line, "reasonCode", code);
            line["argsDigest"] = digest.clone().into();
            line["grounds"] = grounds.to_vec().into();
            self.append(&line);
            match decision {
                "propose" => "Recorded as a proposal (shadow mode). The tab's posture is unchanged; your proposal is compared with what the user does later.".to_string(),
                "act" => "Narrowed (the posture category is autonomous). It applies from the tab's next tool call.".to_string(),
                other => told(other, reason),
            }
        };
        let refuse = |reason: &str| log("refuse", reason, &[], None, None, None);
        if self.supervisor.is_supervisor_session(&tab) {
            return refuse("a supervisor session is never a target (no recursion)");
        }
        let row = self.row(&tab).await;
        let Some(row) = row.filter(|r| json::truthy(r.get("posture"))) else {
            return refuse(&format!("no open tab {tab} with a recorded posture"));
        };
        let patch =
            match posture::validate_posture_patch(args.get("posture").unwrap_or(&Value::Null)) {
                Ok(patch) => patch,
                Err(why) => return refuse(&why),
            };
        if let Err(why) = self.limit(&tab, &format!("set_posture:{digest}")) {
            return log("drop", &why, &[], None, None, None);
        }
        let lookup = posture::lookup_in(self.cx.deps.model_costs().await);
        let refs = GroundRef::list(args.get("grounds"));
        let delegation = state["delegation"][&tab].as_str().map(str::to_string);
        let category = crate::control::category_mode(&state, "posture");
        let from = row["posture"].clone();
        let mut outcome = self.with_ground(Some(&row), |ctx| {
            evaluate_set_posture(&policy::SetPosture {
                mode: category,
                delegation: delegation.as_deref(),
                target_is_supervisor: false,
                from: &from,
                patch: &patch,
                lookup: &lookup,
                grounds: &refs,
                ctx,
                message_wake: self.message_wake(),
            })
        });
        let hold = (outcome.decision == "act")
            .then(|| self.act_hold())
            .flatten();
        if let Some(h) = hold.as_ref().filter(|h| h.escalate) {
            outcome.decision = "escalate";
            outcome.reason = h.reason.into();
            outcome.reason_code = Some(h.code.into());
        }
        let grounds = outcome.grounds.clone();
        let code = outcome.reason_code.clone();
        if outcome.decision == "act" {
            if let Some(h) = hold {
                return log("refuse", h.reason, &grounds, Some(h.code), None, None);
            }
            let id = new_id();
            if !self.intent(
                &id,
                "set_posture",
                Some(&tab),
                &json!({"argsDigest": digest}),
            ) {
                return log("refuse", UNWRITTEN, &grounds, Some("ledger"), None, None);
            }
            if let Err((code, why)) = self.cx.deps.set_posture(&tab, patch).await {
                let why = format!("could not change posture: {why}");
                return log("refuse", &why, &grounds, Some(&code), Some(&id), None);
            }
            return log(
                "act",
                &outcome.reason,
                &grounds,
                code.as_deref(),
                Some(&id),
                None,
            );
        }
        let changes = posture::classify_posture_change(&from, &patch, &lookup);
        let shown = build_raw_act(
            "set_posture",
            &json!({"marvinSessionId": tab, "posture": wanted}),
        );
        let previous: Map<_, _> = changes
            .iter()
            .map(|c| (c.field.to_string(), c.from.clone().into()))
            .collect();
        if matches!(outcome.decision, "propose" | "escalate") {
            let done = self
                .under_mandate(Wanted {
                    verb: "set_posture",
                    tab: Some(&tab),
                    raw: Raw::Posture(&changes),
                    grounds: &grounds,
                    shown: shown.clone(),
                    act: Act::Posture {
                        session: tab.clone(),
                        patch: wanted.clone(),
                    },
                    extra: json!({"argsDigest": digest, "previous": previous}),
                })
                .await;
            if let Some(reply) = done {
                return reply;
            }
        }
        if outcome.decision == "escalate" {
            let widened: Vec<&str> = changes
                .iter()
                .filter(|c| c.direction == Direction::Widen)
                .map(|c| c.field)
                .collect();
            let side = |to: bool| -> Value {
                changes
                    .iter()
                    .map(|c| {
                        let v = if to {
                            Value::from(c.to.clone())
                        } else {
                            Value::from(c.from.clone())
                        };
                        (c.field.to_string(), v)
                    })
                    .collect::<Map<_, _>>()
                    .into()
            };
            let id = new_id();
            let held = hold.as_ref().is_some_and(|h| h.escalate);
            let because = if widened.is_empty() {
                let code = if held {
                    "message-hold"
                } else if code.as_deref() == Some("shadow") {
                    "shadow"
                } else {
                    "weak-grounds-only"
                };
                json!({"code": code, "label": head(&outcome.reason, 200)})
            } else {
                json!({"code": "human-only", "label": "Widening a tab's posture is the user's act", "rule": "§4.5 posture"})
            };
            let kind = if widened.is_empty() {
                "scope"
            } else {
                "posture-widen"
            };
            let mut draft = Draft::new(Some(&tab), kind, because, "shadow");
            draft.tab_title = row["title"].clone();
            draft.raw_act = shown;
            draft.posture_change =
                json!({"from": side(false), "to": side(true), "widenedDimensions": widened});
            draft.recommendation = json!({"actionId": "perform", "text": to_you(&outcome.reason)});
            draft.grounds = grounds.clone();
            draft.act = json!({"type": "posture", "sessionId": tab, "patch": wanted});
            let item = self.raise(draft, mode.as_str().unwrap_or("shadow"), &id, "set_posture");
            let code = code.as_deref();
            return log(
                "escalate",
                &outcome.reason,
                &grounds,
                code,
                Some(&id),
                item.as_deref(),
            );
        }
        log(
            outcome.decision,
            &outcome.reason,
            &grounds,
            code.as_deref(),
            None,
            None,
        )
    }
}
