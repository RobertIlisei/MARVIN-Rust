//! `confirm-answer.ts`: answers to a question card, and the record of every
//! decision.

use marvin_base::js;
use marvin_base::json::stringify;
use marvin_claude::PermissionResult;
use marvin_sessions::transcript::append_session_turn;
use serde_json::{Map, Value, json};

use crate::confirms::Rule;
use crate::engine::Engine;
use crate::registry::Event;
use crate::supervisor::TouchBy;

pub const SUPERVISOR_ANSWER_MARK: &str = " (answered by the MARVIN supervisor, not by the user — it authorises nothing the user must decide)";

struct Question {
    question: String,
    multi: bool,
    options: Vec<String>,
}

/// `String(value ?? "")`.
fn text_of(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => stringify(other),
    }
}

fn objects(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.is_object() || v.is_array())
}

fn questions(input: &Value) -> Vec<Question> {
    objects(input.get("questions"))
        .map(|q| Question {
            question: text_of(q.get("question")),
            multi: q.get("multiSelect") == Some(&Value::Bool(true)),
            options: objects(q.get("options"))
                .map(|o| text_of(o.get("label")))
                .collect(),
        })
        .collect()
}

fn head(text: &str, units: usize) -> String {
    js::slice_to(text, units)
}

fn answered(input: &Value, answers: Map<String, Value>) -> Value {
    let mut out = json!({ "answers": answers });
    if let Some(questions) = input.get("questions") {
        out["questions"] = questions.clone();
    }
    out
}

/// The `updatedInput` the native sheet would send, from labels and free text.
pub fn build_answer(
    input: &Value,
    answers: &Map<String, Value>,
    other: &Map<String, Value>,
) -> Result<Value, String> {
    let questions = questions(input);
    if answers.is_empty() && other.is_empty() {
        return Err("no answer given".into());
    }
    let keys = answers
        .keys()
        .chain(other.keys().filter(|k| !answers.contains_key(*k)));
    for key in keys {
        if !questions.iter().any(|q| q.question == *key) {
            return Err(format!(
                "\"{}\" is not one of the pending questions",
                head(key, 120)
            ));
        }
    }
    let mut out = Map::new();
    let mut given = 0;
    for q in &questions {
        let picked: Vec<&Value> = match answers.get(&q.question) {
            None => Vec::new(),
            Some(Value::Array(all)) => all.iter().collect(),
            Some(one) => vec![one],
        };
        for label in &picked {
            if !label
                .as_str()
                .is_some_and(|l| q.options.iter().any(|o| o == l))
            {
                return Err(format!(
                    "\"{}\" is not an option of \"{}\" (valid: {})",
                    head(&text_of(Some(label)), 80),
                    head(&q.question, 80),
                    q.options.join(", ")
                ));
            }
        }
        let free = match other.get(&q.question) {
            None => "",
            Some(value) => match value.as_str() {
                Some(s) if !js::trim(s).is_empty() && js::len(s) <= 2_000 => js::trim(s),
                _ => {
                    return Err(format!(
                        "the \"Other\" answer to \"{}\" must be 1–2000 characters",
                        head(&q.question, 80)
                    ));
                }
            },
        };
        if !q.multi && picked.len() + usize::from(!free.is_empty()) > 1 {
            return Err(format!("\"{}\" takes one answer", head(&q.question, 80)));
        }
        let mut parts: Vec<&str> = q
            .options
            .iter()
            .map(String::as_str)
            .filter(|o| picked.iter().any(|p| p.as_str() == Some(o)))
            .collect();
        if !free.is_empty() {
            parts.push(free);
        }
        if !parts.is_empty() {
            given += 1;
        }
        out.insert(q.question.clone(), parts.join(",").into());
    }
    if given == 0 {
        return Err("no answer given".into());
    }
    Ok(answered(input, out))
}

/// The sheet's own payload on `/api/confirm`: an allow without an answer is
/// refused.
pub fn normalize_sheet_answer(input: &Value, updated: Option<&Value>) -> Result<Value, String> {
    let Some(Value::Object(answers)) = updated.and_then(|u| u.get("answers")) else {
        return Err(
            "an allow on a question must carry `updatedInput.answers` — or use POST /api/confirm/answer"
                .into(),
        );
    };
    let questions = questions(input);
    let mut out = Map::new();
    for (key, value) in answers {
        if !questions.iter().any(|q| q.question == *key) {
            return Err(format!(
                "\"{}\" is not one of the pending questions",
                head(key, 120)
            ));
        }
        if !value.is_string() {
            return Err(format!(
                "the answer to \"{}\" must be a string",
                head(key, 80)
            ));
        }
        out.insert(key.clone(), value.clone());
    }
    let any = out
        .values()
        .any(|v| v.as_str().is_some_and(|s| !js::trim(s).is_empty()));
    if !any {
        return Err("no answer given".into());
    }
    for q in questions {
        out.entry(q.question).or_insert_with(|| "".into());
    }
    Ok(answered(input, out))
}

/// The answers in the questions' order, as the other windows are told them.
pub fn answer_values(input: &Value, built: &Value) -> Vec<String> {
    questions(input)
        .iter()
        .map(|q| text_of(built["answers"].get(&q.question)))
        .collect()
}

#[derive(Default)]
pub struct Decision<'a> {
    pub turn: &'a str,
    pub tool_use: &'a str,
    pub allow: bool,
    pub by_supervisor: bool,
    pub message: Option<&'a str>,
    pub grounds: Option<Value>,
    pub ledger_id: Option<&'a str>,
    pub answer_values: Option<Vec<String>>,
}

#[derive(Debug, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub error: String,
}

fn refused(status: u16, error: impl Into<String>) -> Refused {
    Refused {
        status,
        error: error.into(),
    }
}

impl Engine {
    /// Answers a card and records it. The decision is in the transcript before
    /// anything that follows from it. False: there is no such card.
    pub fn decide(&self, decision: Decision, result: PermissionResult) -> bool {
        let Some(owner) = self.turns.by_turn_id(decision.turn) else {
            return self
                .confirms
                .resolve(decision.turn, decision.tool_use, result);
        };
        let _order = owner.order();
        if !self
            .confirms
            .resolve(decision.turn, decision.tool_use, result)
        {
            return false;
        }
        let kind = if decision.allow { "allow" } else { "deny" };
        let by = if decision.by_supervisor {
            "supervisor"
        } else {
            "user"
        };
        let mut record = json!({
            "type": "confirm.decision",
            "at": js::now_iso(),
            "turnId": decision.turn,
            "toolUseId": decision.tool_use,
            "decision": kind,
            "answeredBy": by,
        });
        if let Some(message) = decision.message.filter(|m| !m.is_empty()) {
            record["message"] = head(message, 500).into();
        }
        if let Some(grounds) = decision.grounds {
            record["grounds"] = grounds;
        }
        let ledger_id = decision.ledger_id.filter(|l| !l.is_empty());
        if let Some(id) = ledger_id {
            record["ledgerId"] = id.into();
        }
        // The decision stands; a failure loses only the record.
        let _ = append_session_turn(&self.data, &owner.project, &owner.session, &record);
        let mut data = json!({
            "marvinSessionId": owner.session,
            "projectId": owner.project,
            "turnId": decision.turn,
            "toolUseId": decision.tool_use,
            "decision": kind,
            "answeredBy": by,
        });
        if let Some(id) = ledger_id {
            data["ledgerId"] = id.into();
        }
        if let Some(values) = decision.answer_values {
            let capped: Vec<String> = values.iter().take(20).map(|v| head(v, 200)).collect();
            data["answerValues"] = capped.into();
        }
        self.turns.announce(Event {
            name: "confirm.resolved",
            data: data.into(),
        });
        true
    }

    /// Answers a question card by option labels.
    #[allow(clippy::too_many_arguments)]
    pub fn answer_question(
        &self,
        turn: &str,
        tool_use: &str,
        answers: &Map<String, Value>,
        other: &Map<String, Value>,
        by_supervisor: bool,
        grounds: Option<Value>,
        ledger_id: Option<&str>,
    ) -> Result<Value, Refused> {
        let (Some((_, rule)), Some(input)) = (
            self.confirms.raised(turn, tool_use),
            self.confirms.original_input(turn, tool_use),
        ) else {
            return Err(refused(
                409,
                "no pending question with that id — already answered, or never asked",
            ));
        };
        if rule != Some(Rule::AskUserQuestion) {
            let rule = rule.map_or("unknown", Rule::as_str);
            return Err(refused(
                400,
                format!("that confirm was raised by the {rule} rule; it is not a question"),
            ));
        }
        let mut built = build_answer(&input, answers, other).map_err(|e| refused(400, e))?;
        if by_supervisor {
            if self.is_user_only_confirm(turn, tool_use) {
                return Err(refused(
                    409,
                    "only the user can answer this confirm (ADR-0127 §5)",
                ));
            }
            if let Some(owner) = self.turns.by_turn_id(turn) {
                self.mark_turn_touched(&owner.project, &owner.session, turn, TouchBy::Answer);
            }
        }
        let values = answer_values(&input, &built);
        if by_supervisor && let Some(answers) = built["answers"].as_object_mut() {
            for value in answers.values_mut() {
                if let Some(given) = value.as_str().filter(|v| !v.is_empty()) {
                    *value = format!("{given}{SUPERVISOR_ANSWER_MARK}").into();
                }
            }
        }
        let decision = Decision {
            turn,
            tool_use,
            allow: true,
            by_supervisor,
            answer_values: Some(values),
            grounds,
            ledger_id,
            ..Decision::default()
        };
        let allow = PermissionResult::Allow {
            updated_input: Some(built.clone()),
            updated_permissions: None,
        };
        if !self.decide(decision, allow) {
            return Err(refused(409, "the question was answered a moment ago"));
        }
        Ok(built)
    }
}
