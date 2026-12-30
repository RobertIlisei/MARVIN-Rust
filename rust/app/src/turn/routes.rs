//! Resume, announce, cancel and the answers to cards.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Response, StatusCode, request};
use bytes::Bytes;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_claude::PermissionResult;
use marvin_notes::backlog::live;
use marvin_turns::answer::{AnsweredBy, Decision, answer_values, normalize_sheet_answer};
use marvin_turns::confirms::Rule;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use super::{TurnService, answer, sse};
use crate::csrf;
use crate::user_key::hand;

const MAX_ANSWER_BYTES: usize = 32 * 1024;

fn error(status: u16, message: &str) -> Response<Body> {
    answer(status, json!({"error": message}))
}

fn object(body: &Bytes) -> Option<Map<String, Value>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    Some(value.as_object().cloned().unwrap_or_default())
}

fn trimmed<'a>(body: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    let text = js::trim(body.get(key)?.as_str()?);
    (!text.is_empty()).then_some(text)
}

fn query(parts: &request::Parts, key: &str) -> Option<String> {
    let query = parts.uri.query().unwrap_or_default();
    let value = form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == key)?;
    let text = js::trim(&value.1);
    (!text.is_empty()).then(|| text.to_string())
}

pub async fn resume(service: Arc<TurnService>, parts: request::Parts, _: Bytes) -> Response<Body> {
    let Some(session) = query(&parts, "marvinSessionId") else {
        return error(400, "marvinSessionId is required");
    };
    let Some(turn) = service.engine.turns.get(&session) else {
        let mut none = Response::new(Body::empty());
        *none.status_mut() = StatusCode::NO_CONTENT;
        return none;
    };
    let ended = turn.ended();
    let attached = sse::frame(
        "resume.attached",
        &json!({"marvinSessionId": turn.session, "turnId": turn.turn,
                "startedAt": js::iso(turn.started_at), "ended": ended}),
    );
    if ended {
        let over = json!({"marvinSessionId": turn.session, "turnId": turn.turn,
                          "note": "turn ended before resume attached; load transcript"});
        return sse::replayed(vec![attached, sse::frame("turn.completed", &over)], None);
    }
    // Subscribed and read under one lock: a card is seen once.
    let (events, cards) = turn.subscribe_with(|| service.engine.confirms.payloads(&turn.turn));
    let mut first = vec![attached];
    first.extend(cards.iter().map(|c| sse::frame("confirm.request", c)));
    sse::replayed(first, Some(events))
}

/// Releases the backlog listener with its reader.
struct Listening {
    work_dir: String,
    id: u64,
    _watch: live::Watch,
}

impl Drop for Listening {
    fn drop(&mut self) {
        live::hub().unsubscribe(&self.work_dir, self.id);
    }
}

pub async fn announce(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let Some(project) = query(&parts, "projectId") else {
        return error(400, "projectId is required");
    };
    let (out, chunks) = mpsc::unbounded_channel();
    let attached = json!({"projectId": project});
    let _ = out.send(sse::frame("announce.attached", &attached));
    sse::pump(service.engine.turns.feed(&project), out.clone());

    let data = DataDir(service.config.data_dir.clone());
    let listening = tokio::task::spawn_blocking(move || {
        let found = marvin_files::projects::get_project(&data, &Value::from(project.as_str()));
        let work_dir = found.ok().flatten()?["workDir"].as_str()?.to_string();
        let hub = live::hub();
        let watch = hub.watch(&work_dir);
        let id = hub.attach(&work_dir, move |change| {
            let payload = json!({"projectId": project, "revision": change.revision,
                                 "reason": change.reason, "counts": change.counts.to_json()});
            let _ = out.send(sse::frame("backlog.changed", &payload));
        });
        Some(Listening {
            work_dir,
            id,
            _watch: watch,
        })
    })
    .await
    .ok()
    .flatten();
    sse::open(chunks, listening)
}

pub async fn cancel(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let Some(body) = object(&body) else {
        return error(400, "invalid json");
    };
    let Some(session) = trimmed(&body, "marvinSessionId") else {
        return error(400, "marvinSessionId is required");
    };
    let source = trimmed(&body, "source").unwrap_or("api/chat/cancel");
    let _one = service.engine.hold_session(session).await;
    let cancelled = service.engine.turns.cancel(session, source);
    answer(200, json!({"cancelled": cancelled}))
}

pub async fn confirm(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let Some(body) = object(&body) else {
        return error(400, "invalid json");
    };
    let decision = body.get("decision").and_then(Value::as_str);
    let (Some(turn), Some(tool_use), Some(decision @ ("allow" | "deny"))) = (
        trimmed(&body, "turnId"),
        trimmed(&body, "toolUseId"),
        decision,
    ) else {
        return error(
            400,
            "turnId, toolUseId, and decision ('allow'|'deny') are required",
        );
    };
    let confirms = &service.engine.confirms;
    let message = body
        .get("message")
        .and_then(Value::as_str)
        .filter(|m| !js::trim(m).is_empty());
    let mut values = None;
    let hand = hand(&parts);
    let by = AnsweredBy::Request(hand);
    let result = if decision == "allow" {
        let original = confirms
            .original_input(turn, tool_use)
            .unwrap_or_else(|| json!({}));
        let posted = body.get("updatedInput").filter(|v| v.is_object());
        let mut updated = posted.cloned().unwrap_or_else(|| original.clone());
        let question = confirms
            .raised(turn, tool_use)
            .is_some_and(|(_, rule)| rule == Some(Rule::AskUserQuestion));
        if question {
            match normalize_sheet_answer(&original, body.get("updatedInput")) {
                Ok(built) => {
                    values = Some(answer_values(&original, &built));
                    updated = built;
                    by.mark_answers(&mut updated);
                }
                Err(why) => return error(400, &why),
            }
        } else if let Err(why) = hand.own_if_keyed() {
            // Another input would be another act than the one on the card.
            if updated != original {
                return answer(403, json!({"error": why, "code": "user-only"}));
            }
            let reserved = service.supervisor.only_the_user_allows(turn, tool_use);
            match service.supervisor.allow_for_program(turn, tool_use) {
                Ok(true) => return answer(200, json!({"ok": true, "decision": decision})),
                Err(no) if reserved => {
                    let error = format!("{why} ({})", no.text);
                    return answer(403, json!({"error": error, "code": "user-only"}));
                }
                // Gone meanwhile, or one that needs no switch.
                Ok(false) | Err(_) => {}
            }
        }
        PermissionResult::Allow {
            updated_input: Some(updated),
            updated_permissions: None,
        }
    } else {
        PermissionResult::Deny {
            message: by.denial(message),
            interrupt: false,
        }
    };
    let record = Decision {
        turn,
        tool_use,
        allow: decision == "allow",
        answer_values: values,
        message: message.filter(|_| decision == "deny").map(js::trim),
        by,
        ..Decision::default()
    };
    if !service.engine.decide(record, result) {
        return error(404, "no pending confirm for that (turnId, toolUseId)");
    }
    answer(200, json!({"ok": true, "decision": decision}))
}

pub async fn confirm_answer(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    if js::len(&String::from_utf8_lossy(&body)) > MAX_ANSWER_BYTES {
        return error(413, "body too large");
    }
    let Some(body) = object(&body) else {
        return error(400, "invalid JSON body");
    };
    let (Some(session), Some(tool_use)) = (
        trimmed(&body, "marvinSessionId"),
        trimmed(&body, "toolUseId"),
    ) else {
        return error(400, "marvinSessionId and toolUseId are required");
    };
    let mut maps = [Map::new(), Map::new()];
    for (slot, key) in maps.iter_mut().zip(["answers", "other"]) {
        match body.get(key) {
            None => {}
            Some(Value::Object(map)) => slot.clone_from(map),
            Some(_) => return error(400, &format!("{key} must be an object")),
        }
    }
    let [answers, other] = maps;
    let Some(turn) = service.engine.turns.get(session).filter(|t| !t.ended()) else {
        return error(
            409,
            "that session has no live turn — nothing is waiting for an answer",
        );
    };
    if trimmed(&body, "turnId").is_some_and(|id| id != turn.turn) {
        return error(409, "turnId does not match the session's live turn");
    }
    let by = AnsweredBy::Request(hand(&parts));
    let built = service
        .engine
        .answer_question(&turn.turn, tool_use, &answers, &other, by, None, None, None);
    match built {
        Ok(updated) => answer(200, json!({"ok": true, "updatedInput": updated})),
        Err(refused) => error(refused.status, &refused.error),
    }
}
