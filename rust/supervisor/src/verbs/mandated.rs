//! An act the supervisor carries out under a mandate of the user (ADR-0151),
//! after the rules of ADR-0127 made it a card: this is the first lock. The
//! second reads the act again where it takes effect ([`crate::perform`]).

use marvin_base::json::stringify;
use marvin_followups::supervisor::ledger::digest_args;
use serde_json::{Value, json};

use super::{Verbs, head, new_id, text_arg, trimmed_arg};
use crate::inbox::{Draft, build_raw_act};
use crate::mandate::{Category, Raw, plan_digest};
use crate::opener::NOTHING_OPENED;
use crate::ordinary::{Why, why};
use crate::own_words::COPIED;
use crate::perform::{Act, Under};
use crate::util::str_of;

const MAX_RAW_CHARS: usize = 16_000;

pub(super) struct Wanted<'a> {
    pub verb: &'a str,
    pub tab: Option<&'a str>,
    pub raw: Raw<'a>,
    /// Resolved.
    pub grounds: &'a [Value],
    /// The act as its card would show it.
    pub shown: Value,
    pub act: Act,
    /// What the act's lines say besides.
    pub extra: Value,
}

/// Every ground stands, and one of them is not the tab's own writing.
pub(super) fn grounded(grounds: &[Value]) -> bool {
    grounds.iter().all(|g| g["provenance"] != "unresolved")
        && grounds.iter().any(|g| g["provenance"] == "strong")
}

/// The raw act as a line keeps it.
fn kept(shown: Value) -> Value {
    let mut shown = shown;
    let input = stringify(&shown["input"]);
    if marvin_base::js::len(&input) > MAX_RAW_CHARS {
        shown["input"] = json!({"cut": head(&input, MAX_RAW_CHARS)});
    }
    shown
}

impl Verbs {
    /// The reply when a mandate covered the act and it was tried. Nothing: the
    /// act is the user's, as without a mandate.
    pub(super) async fn under_mandate(&self, w: Wanted<'_>) -> Option<String> {
        let project = &self.cx.project;
        let s = &self.supervisor;
        let mut line = json!({"verb": w.verb, "tab": w.tab, "wakeId": self.cx.wake_id,
            "mode": self.state()["mode"], "grounds": w.grounds, "argSummary": w.shown["summary"],
            "rawAct": kept(w.shown)});
        if let Value::Object(extra) = w.extra {
            for (k, v) in extra {
                line[k] = v;
            }
        }
        let miss = |line: Value, why: &Why| {
            if let Some(m) = s.beside(project, &w.raw) {
                s.note_miss(project, &m, why, line);
            }
        };
        let mandate = match s.covering(project, w.tab, &w.raw, None) {
            Ok(mandate) => mandate,
            Err(why) => {
                if matches!(w.raw, Raw::Open { .. }) && s.briefs_in_own_words(project) {
                    if let Some(again) = self.copied_first(&line, &why) {
                        return Some(again);
                    }
                    crate::util::lock(&self.cx.wake).asks_because =
                        Some((w.verb.into(), why.text.clone()));
                }
                miss(line, &why);
                return None;
            }
        };
        let label = mandate.category.label();
        // Its own words need a reason of the user's, which was looked for.
        let own = mandate.own_words && w.grounds.iter().all(|g| g["provenance"] != "unresolved");
        if !own && !grounded(w.grounds) {
            let text = "every ground must stand, and one must be other than the tab's own words";
            miss(line, &why("grounds", "no strong ground", text));
            return None;
        }
        if !mandate.on {
            line["reason"] = format!("shadow: the mandate for \"{label}\" would cover this").into();
            s.note_shadow(project, &mandate, line);
            return None;
        }
        if self.act_hold().is_some() {
            return None;
        }
        let id = new_id();
        line["id"] = id.clone().into();
        line["reason"] = format!("about to: {} under the mandate for \"{label}\"", w.verb).into();
        if let Err(why) = s.begin(project, &mandate, &line) {
            if let Some(line) = line.as_object_mut() {
                line.shift_remove("id");
            }
            miss(line, &why);
            return None;
        }
        let under = Under {
            mandate: mandate.id.clone(),
            ledger_id: id,
            grounds: w.grounds.to_vec(),
        };
        let done = self.cx.deps.perform(w.act, under).await;
        line["kind"] = "verb".into();
        line["mandateId"] = mandate.id.into();
        line["category"] = mandate.category.as_str().into();
        match done {
            Ok(done) => {
                line["decision"] = "act".into();
                line["reason"] = format!("done under your mandate for \"{label}\"").into();
                line["reasonCode"] = "mandate".into();
                if let Some(session) = &done.session {
                    line["openedSessionId"] = session.as_str().into();
                }
                self.append(&line);
                let more = done.message.map_or_else(String::new, |m| format!(" ({m})"));
                Some(format!(
                    "Done under the user's mandate for \"{label}\"{more}. It is recorded as yours, not the user's."
                ))
            }
            Err(failed) => {
                let code = failed.code.unwrap_or_else(|| "perform-failed".into());
                line["decision"] = "refuse".into();
                line["reason"] = format!("could not: {}", failed.error).into();
                line["reasonCode"] = code.as_str().into();
                self.append(&line);
                // A card for what is gone, or half there, would mislead.
                let (turn, tool_use) = (str_of(&line, "turnId"), str_of(&line, "toolUseId"));
                let gone = !tool_use.is_empty() && self.cx.deps.pending(turn, tool_use).is_none();
                let half = matches!(w.verb, "new_session" | "investigate")
                    && !NOTHING_OPENED.contains(&code.as_str());
                (gone || half).then(|| format!("Refused: {}.", failed.error))
            }
        }
    }

    /// The first time a brief copies such a passage the supervisor is told
    /// which one, and may ask the tab, leave it out or cite the user. The same
    /// passage once more is the user's to decide.
    fn copied_first(&self, line: &Value, why: &Why) -> Option<String> {
        const CODE: &str = "copied-passage";
        let (s, project) = (&self.supervisor, &self.cx.project);
        let on = s
            .standing(project, Category::Open, None)
            .is_ok_and(|m| m.on);
        if why.code != COPIED || !on {
            return None;
        }
        let digest = digest_args(&json!({"passage": why.text}));
        let told = s.followups.ledger.read(project, None, None);
        if told
            .iter()
            .any(|l| l["reasonCode"] == CODE && l["passageDigest"] == digest.as_str())
        {
            return None;
        }
        let mut line = line.clone();
        line["kind"] = "verb".into();
        line["decision"] = "refuse".into();
        line["reason"] = why.text.clone().into();
        line["reasonCode"] = CODE.into();
        line["passageDigest"] = digest.into();
        self.append(&line);
        Some(format!(
            "Refused: {}. Ask the tab what it means, leave the passage out, or cite the user's own words for it. The same passage again goes to the user.",
            why.text
        ))
    }

    /// Approves the plan a tab in plan mode waits with. Without a mandate the
    /// user reads it on a card.
    pub(super) async fn approve_plan(&self, args: &Value) -> String {
        let verb = "approve_plan";
        let tab = trimmed_arg(args, "marvinSessionId");
        let plan = self.cx.deps.plan_text(&tab);
        let digest = digest_args(&json!({"plan": plan}));
        let refuse = |code: &str, why: &str| {
            let extra = json!({"argsDigest": digest});
            let tab = Some(tab.as_str()).filter(|t| !t.is_empty());
            self.note(verb, tab, "refuse", code, why, extra)
        };
        if !self.visible(&tab) {
            let why = format!("tab {tab} is not delegated to you (or is a supervisor session)");
            return refuse("delegation", &why);
        }
        let Some(row) = self.row(&tab).await else {
            return refuse("no-tab", &format!("no open tab {tab}"));
        };
        if marvin_base::json::truthy(row.get("turn")) {
            return refuse("turn-live", "a turn is running in this tab");
        }
        let mode = str_of(&row["posture"], "mode");
        if mode != "plan" || plan.is_empty() || row["plan"]["total"].as_u64().unwrap_or(0) == 0 {
            return refuse("no-plan", "the tab has no plan waiting for a yes");
        }
        if let Err(why) = self.limit(&tab, &format!("{verb}:{digest}")) {
            let extra = json!({"argsDigest": digest});
            return self.note(verb, Some(&tab), "drop", "rate-limit", &why, extra);
        }
        let grounds = self.grounds(args, Some(&row));
        let shown = build_raw_act(verb, &json!({"marvinSessionId": tab, "plan": plan}));
        let done = self
            .under_mandate(Wanted {
                verb,
                tab: Some(&tab),
                raw: Raw::Plan {
                    mode,
                    text: &plan,
                    said: &self.cx.deps.last_message(&tab),
                },
                grounds: &grounds,
                shown: shown.clone(),
                act: Act::ApprovePlan {
                    session: tab.clone(),
                    digest: plan_digest(&plan),
                },
                extra: json!({"argsDigest": digest}),
            })
            .await;
        if let Some(reply) = done {
            return reply;
        }
        let text = head(&text_arg(args, "recommendation"), 500);
        let text = if text.is_empty() {
            "Approve this plan; the tab starts on it".into()
        } else {
            text
        };
        let mut draft = plan_card(&tab, row["title"].clone(), &plan, &text);
        draft.grounds = grounds.clone();
        let reason = "approving a plan is the user's act (ADR-0127 §4) — it is in their inbox";
        let extra =
            json!({"argsDigest": digest, "grounds": grounds, "argSummary": "approve the plan"});
        self.carded(verb, Some(&tab), draft, reason, extra).0
    }
}

/// The card on which the user approves the plan a tab waits with.
pub(crate) fn plan_card(tab: &str, title: Value, plan: &str, text: &str) -> Draft {
    let because = json!({"code": "human-only", "label": "Approving a plan is the user's act", "rule": "§4.6 scope"});
    let mut draft = Draft::new(Some(tab), "scope", because, "shadow");
    draft.tab_title = title;
    let shown = json!({"marvinSessionId": tab, "plan": plan});
    draft.raw_act = build_raw_act("approve_plan", &shown);
    draft.recommendation = json!({"actionId": "approve", "text": text});
    draft.act = json!({"type": "plan", "sessionId": tab, "digest": plan_digest(plan)});
    let digest = digest_args(&json!({"plan": plan}));
    draft.dedupe_key = Some(format!("plan:{tab}:{digest}"));
    draft
}
