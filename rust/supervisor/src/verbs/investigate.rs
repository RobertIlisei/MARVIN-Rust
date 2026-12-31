//! `investigate`: one ordinary tab for one question nobody can answer from
//! the records (ADR-0155). The engine writes what the tab is told around the
//! question. Opening it is the user's, by their mandate or on a card.

use marvin_base::json;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use super::mandated::Wanted;
use super::{MAX_MESSAGE_CHARS, Verbs, head, trimmed_arg};
use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::mandate::Raw;
use crate::perform::{Act, NewTab};
use crate::queue::is_gated;
use crate::tab_card::tab_card;
use crate::util::{str_of, too_long};

/// What the request of such a tab begins with.
pub(crate) const REQUEST: &str = "investigate:";
const MAX_QUESTION: usize = 2_000;

pub(crate) fn tool() -> Value {
    json!({
        "name": "investigate",
        "description": "Ask for one ordinary tab that finds the answer to one question: the cause of a failure nobody knows, or a one-off script that shows it. The tab gets your question and the engine's rules, a worktree of its own and the usual gates. Without the user's mandate for opening tabs it is a card for them. One question is one tab, and one investigation is open at a time. Say in the question what was seen and where, without guessing the cause.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "question": {"type": "string", "minLength": 1, "maxLength": MAX_QUESTION,
                    "description": "The one question, with what was seen."},
                "grounds": {"type": "array", "minItems": 1, "items": {
                    "type": "object",
                    "properties": {
                        "kind": {"type": "string", "enum": ["charter", "adr", "memory", "file", "message"]},
                        "ref": {"type": "string"},
                    },
                    "required": ["kind", "ref"],
                }, "description": "What says that the answer is wanted."},
                "reason": {"type": "string", "description": "Why the records do not answer it, in one sentence."},
            },
            "required": ["question", "grounds", "reason"],
            "$schema": "http://json-schema.org/draft-07/schema#",
        },
    })
}

/// The question as the tab reads it, inside the envelope of a first message.
/// It names no act of the user's: a mandate would leave such a text to them.
fn first_message(question: &str) -> String {
    format!(
        "Answer one question, and do nothing else:\n\n{question}\n\n---\n\
         This is an investigation. Its result is an answer.\n\
         - Find the cause before you suggest a fix, and show what proves it.\n\
         - Work only in this worktree. You may write a small script here.\n\
         - Do not fix it. Write down what you would change, and whatever else you notice.\n\
         - End with a line that begins with `Answer:`. When you did not find it, say there what you tried and what is missing."
    )
}

impl Supervisor {
    /// The tab of an investigation that is still open.
    fn open_investigation(&self, project: &str) -> Option<String> {
        self.started_for(project, &format!("request:{REQUEST}"))
            .into_iter()
            .find(|session| {
                self.meta(project, session)
                    .is_some_and(|m| !json::truthy(m.get("closedAt")))
            })
    }
}

impl Verbs {
    pub(super) async fn investigate(&self, args: &Value) -> String {
        const VERB: &str = "investigate";
        let question = trimmed_arg(args, "question");
        let digest = digest_args(&json!({"question": question}));
        let refuse = |code: &str, why: &str| {
            self.note(
                VERB,
                None,
                "refuse",
                code,
                why,
                json!({"argsDigest": digest}),
            )
        };
        if self.state()["mode"] == "off" {
            return refuse("off", "the supervisor is off");
        }
        if question.is_empty() {
            return refuse("text", "the question is missing");
        }
        if let Some(why) = too_long("the question", &question, MAX_QUESTION) {
            return refuse("text", &why);
        }
        if contains_secret_shape(&question) {
            return refuse(
                "secret",
                "the question carries a secret-shaped string (ADR-0127 §6)",
            );
        }
        let project = &self.cx.project;
        let request = format!("{REQUEST}{digest}");
        let cards = self.supervisor.list_inbox(project);
        let asks = |i: &&Value| {
            i["act"]["type"] == "new-tab" && str_of(&i["act"], "requestId").starts_with(REQUEST)
        };
        let asked = cards.iter().filter(asks).any(|i| {
            i["act"]["requestId"] == request.as_str()
                && (i["state"] == "open" || i["state"] == "resolved")
        });
        let started = self
            .supervisor
            .start_of(project, &format!("request:{request}"))
            .is_some();
        if asked || started {
            return refuse(
                "request-used",
                "this question already has its tab or its card; ask what is new",
            );
        }
        if cards.iter().filter(asks).any(|i| i["state"] == "open") {
            return refuse("one-open", "an investigation waits for the user's click");
        }
        if let Some(tab) = self.supervisor.open_investigation(project) {
            return refuse(
                "one-open",
                &format!("an investigation is open already, in tab {tab}"),
            );
        }
        let first = match self.first_text(None, &first_message(&question)) {
            Ok(text) => text,
            Err(why) => return refuse("template", &why),
        };
        if let Some(why) = too_long("the first message", &first, MAX_MESSAGE_CHARS) {
            return refuse("text", &why);
        }
        if let Err(why) = self.limit("", &format!("{VERB}:{digest}")) {
            let extra = json!({"argsDigest": digest});
            return self.note(VERB, None, "drop", "rate-limit", &why, extra);
        }
        let Some(base) = self.cx.deps.new_tab_base().await else {
            return refuse("no-base", "the project has no posture to start a tab from");
        };
        let posture = base["posture"].clone();
        let title = format!("Investigate: {}", head(&question.replace('\n', " "), 80));
        let grounds = self.grounds(args, None);
        let tab = NewTab {
            key: format!("request:{request}"),
            first_message: first.clone(),
            title: Some(title.clone()),
            posture: posture.clone(),
            grounds: grounds.clone().into(),
            ledger_id: None,
            edited_by_user: false,
            delegation: "answer-questions".into(),
            kind: None,
            follow: None,
            pull: None,
        };
        let raw_act = build_raw_act(
            VERB,
            &json!({"title": title, "firstMessage": first, "tree": "worktree"}),
        );
        let extra = json!({"argsDigest": digest, "requestId": request, "grounds": grounds,
            "argSummary": raw_act["summary"]});
        let gated = is_gated(&tab.posture);
        let own = self
            .supervisor
            .own_words(&self.cx.project, &[&title, &first], gated, &grounds);
        let done = self
            .under_mandate(Wanted {
                verb: VERB,
                tab: None,
                raw: Raw::Open {
                    texts: &[&title, &first],
                    wider: &[],
                    gated,
                    own: &own,
                },
                grounds: &grounds,
                shown: raw_act.clone(),
                act: Act::OpenTab(Box::new(tab.clone())),
                extra: extra.clone(),
            })
            .await;
        if let Some(reply) = done {
            return reply;
        }
        let label = self.cx.deps.model_label(str_of(&posture, "model")).await;
        let by = json!({"kind": "supervisor", "ref": request});
        let because = json!({"code": "human-only", "label": "Opening a tab is the user's act", "rule": "ADR-0155"});
        let mut draft = Draft::new(None, "new-tab", because, "shadow");
        draft.raw_act = raw_act;
        draft.new_tab = tab_card(&tab, &base, &label, &[], &by);
        let why = head(&trimmed_arg(args, "reason"), 500);
        draft.recommendation = json!({"actionId": "open", "text": why});
        draft.grounds = grounds.clone();
        draft.act = json!({"type": "new-tab", "requestId": request, "title": title,
            "posture": posture, "grounds": grounds, "delegation": "answer-questions"});
        let reason = "opening a tab is the user's act — the proposal is in their inbox (ADR-0155)";
        self.carded(VERB, None, draft, reason, extra).0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ordinary::kept_in_brief;

    /// What the engine adds never makes a question the user's.
    #[test]
    fn the_envelope_alone_keeps_nothing_from_a_mandate() {
        let plain = first_message("Why does the nightly test fail since this morning?");
        assert_eq!(kept_in_brief(&[&plain], false).map(|why| why.text), None);
        let kept = first_message("Why does the push fail?");
        assert!(kept_in_brief(&[&kept], true).is_some());
    }
}
