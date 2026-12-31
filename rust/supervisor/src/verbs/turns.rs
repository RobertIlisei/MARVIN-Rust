//! `send`, `post_notice`, `cancel` and `confirm`.

use std::path::Path;

use marvin_base::js;
use marvin_files::notices::{
    DEFAULT_NOTICE_TTL_HOURS, MAX_NOTICE_CHARS, MAX_NOTICE_TTL_HOURS, Refusal, clean_notice_text,
};
use marvin_followups::supervisor::acts::{HumanOnlyAct, classify_human_only_act};
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::secrets::{contains_secret_shape, redact_secrets};
use marvin_turns::confirms::Rule;
use serde_json::{Value, json};

use super::mandated::Wanted;
use super::{
    Confirmed, Outgoing, UNWRITTEN, Verbs, escalation_code, head, new_id, outcome_reply, put,
    text_arg, trimmed_arg,
};
use crate::facts::cold_tab_note;
use crate::inbox::{Draft, build_raw_act, raw_act};
use crate::mandate::{Category, Raw, closing_question};
use crate::messages::MAX_REPLY_REFS;
use crate::ordinary::Tree;
use crate::perform::Act;
use crate::policy::{
    self, GroundRef, Outcome, evaluate_cancel, evaluate_confirm, evaluate_notice, evaluate_send,
    question_heuristic, rank,
};
use crate::util::{str_of, to_you};

/// What a settled line carries besides the outcome.
#[derive(Default)]
struct Extra {
    id: Option<String>,
    signature: Option<String>,
    target: Value,
}

fn decided(decision: &'static str, outcome: &Outcome, code: &str, reason: String) -> Outcome {
    Outcome {
        decision,
        reason,
        grounds: outcome.grounds.clone(),
        heuristic: outcome.heuristic,
        reason_code: Some(code.into()),
    }
}

fn refused(code: &str, reason: impl Into<String>) -> Outcome {
    Outcome::new("refuse", reason, Vec::new()).code(code)
}

/// A card of an escalated outcome, without what differs per verb.
fn card(session: Option<&str>, kind: &str, outcome: &Outcome) -> Draft {
    let mut draft = Draft::new(
        session,
        kind,
        json!({"code": escalation_code(outcome.reason_code.as_deref()), "label": head(&outcome.reason, 200)}),
        "shadow",
    );
    draft.heuristic = outcome
        .heuristic
        .map_or(Value::Null, |h| json!({"matched": h}));
    draft.grounds = outcome.grounds.clone();
    draft
}

/// The card on which the user sends a message of the supervisor.
pub(crate) fn send_card(tab: &str, title: Value, text: &str, kind: &str, o: &Outcome) -> Draft {
    let mut draft = card(Some(tab), "scope", o);
    draft.tab_title = title;
    draft.raw_act = build_raw_act(
        "send",
        &json!({"marvinSessionId": tab, "message": text, "kind": kind}),
    );
    draft.recommendation = json!({"actionId": "perform", "text": to_you(&o.reason)});
    draft.act = json!({"type": "send", "sessionId": tab, "text": text, "kind": kind,
        "grounds": o.grounds});
    draft
}

fn confirm_kind(rule: Option<Rule>, act: Option<&HumanOnlyAct>) -> String {
    if let Some(act) = act {
        return if act.item == "external-mcp" {
            "confirm".into()
        } else {
            act.item.to_string()
        };
    }
    match rule.map(Rule::as_str) {
        Some("metered-ci") => "integration",
        Some("shared-tree" | "lane" | "session-worktree") => "containment",
        _ => "confirm",
    }
    .into()
}

/// A card that waits in a tab, with what is known of it.
struct Waiting<'a> {
    tab: &'a str,
    row: &'a Value,
    turn: &'a str,
    tool_use: &'a str,
    pending: &'a super::Pending,
    act: Option<HumanOnlyAct>,
}

impl Waiting<'_> {
    fn linked(&self) -> Value {
        json!({"sessionId": self.tab, "turnId": self.turn, "toolUseId": self.tool_use,
            "raisingRule": self.pending.rule.map(Rule::as_str)})
    }

    /// The user's card for it. `decision` is what the supervisor would do.
    fn draft(&self, o: &Outcome, message: Option<&str>, decision: Option<&str>) -> Draft {
        let rule = self.pending.rule;
        let kind = confirm_kind(rule, self.act.as_ref());
        let mut draft = card(Some(self.tab), &kind, o);
        draft.tab_title = self.row["title"].clone();
        draft.heuristic = Value::Null;
        match (self.act.as_ref(), rule) {
            (Some(act), _) => {
                let rule = format!("§4 {}: {}", act.item, act.label);
                draft.because["rule"] = head(&rule, 120).into();
            }
            (None, Some(rule)) if kind != "confirm" => {
                draft.because["rule"] = format!("§4 {}", rule.as_str()).into();
            }
            _ => {}
        }
        let (tool, input) = (&self.pending.tool, &self.pending.input);
        draft.raw_act = raw_act(tool, input, self.pending.foreign);
        draft.linked_confirm = self.linked();
        let text = message.map_or_else(|| to_you(&o.reason), str::to_string);
        draft.recommendation = json!({"text": head(&redact_secrets(&text), 500)});
        put(&mut draft.recommendation, "actionId", decision);
        draft.act = json!({"type": "confirm", "turnId": self.turn, "toolUseId": self.tool_use});
        draft
    }

    /// The same for a question.
    fn question(&self, o: &Outcome) -> Draft {
        let mut draft = card(Some(self.tab), "question", o);
        draft.tab_title = self.row["title"].clone();
        let asked = self.pending.input["questions"].as_array().cloned();
        draft.question = json!({"questions": asked.unwrap_or_default()});
        draft.linked_confirm = self.linked();
        draft.recommendation = json!({"text": to_you(&o.reason)});
        draft.act = json!({"type": "answer", "turnId": self.turn, "toolUseId": self.tool_use,
            "answers": {}, "other": {}});
        draft
    }
}

impl Verbs {
    /// A question or a card the wake was started for and came to no decision
    /// about: the user's, so that it does not wait unseen.
    pub(crate) async fn leave_to_user(&self, tab: &str, tool_use: &str) {
        let keys = ["answer", "confirm"].map(|verb| format!("{verb}:{tool_use}"));
        let decided = {
            let wake = crate::util::lock(&self.cx.wake);
            keys.iter().any(|key| wake.decided.contains(key))
        };
        let project = &self.cx.project;
        if decided || self.state()["mode"] == "off" {
            return;
        }
        let Some(row) = self.row(tab).await else {
            return;
        };
        let turn = str_of(&row["turn"], "turnId").to_string();
        let s = &self.supervisor;
        let lines = s.followups.ledger.read(project, Some(500), None);
        if s.dealt_with(project, tab, &turn, tool_use, &lines) {
            return;
        }
        let Some(pending) = self.cx.deps.pending(&turn, tool_use) else {
            return;
        };
        let waiting = Waiting {
            tab,
            row: &row,
            turn: &turn,
            tool_use,
            act: classify_human_only_act(
                &pending.tool,
                &pending.input,
                str_of(&row["tree"], "cwd"),
                row["tree"]["mode"].as_str(),
                pending.foreign,
            ),
            pending: &pending,
        };
        let why = "the supervisor came to no decision about it";
        let outcome = Outcome::new("escalate", why, Vec::new()).code("ungrounded");
        let (verb, draft) = if pending.rule == Some(Rule::AskUserQuestion) {
            ("answer", waiting.question(&outcome))
        } else {
            ("confirm", waiting.draft(&outcome, None, None))
        };
        let extra = Extra {
            target: json!({"turnId": turn, "toolUseId": tool_use}),
            ..Extra::default()
        };
        self.settle(verb, tab, "", &outcome, extra, Some(draft));
    }

    /// What this wake left to the user from a tab whose cards are handed over
    /// goes into the conversation, once: such a tab does not ask them itself.
    /// `stopped` are the tabs whose stop started the wake.
    pub(crate) fn bring_to_user(&self, stopped: &[&str]) {
        let (s, project) = (&self.supervisor, &self.cx.project);
        // What was answered while the wake ran is not left to anybody.
        s.expire_stale(project);
        let Some(wake) = self.cx.wake_id.as_deref() else {
            return;
        };
        let handed = s.answers_for(project);
        let opens = s
            .standing(project, Category::Open, None)
            .is_ok_and(|m| m.on);
        let ours = |i: &Value| match str_of(i, "sessionId") {
            "" => opens && (i["kind"] == "new-tab" || i["queue"]["kind"] == "entries"),
            tab => handed.contains_key(tab),
        };
        let said = s.list_messages(project, Some(50));
        let told = |id: &Value| {
            let mut items = said.iter().filter_map(|m| m["items"].as_array()).flatten();
            items.any(|told| told == id)
        };
        let items: Vec<Value> = s
            .open_inbox(project)
            .into_iter()
            .filter(|i| i["wakeId"] == wake && ours(i))
            .filter(|i| !told(&i["id"]))
            .take(MAX_REPLY_REFS)
            .collect();
        let questions = self.unanswered(stopped);
        if items.is_empty() && questions.is_empty() {
            return;
        }
        let mut text = String::from("I leave this to you. It waits; the rest goes on.");
        for i in &items {
            let because = to_you(str_of(&i["escalatedBecause"], "label"));
            let asked = str_of(&i["question"]["questions"][0], "question");
            let act = str_of(&i["rawAct"], "summary");
            let act = if asked.is_empty() { act } else { asked };
            let title = str_of(i, "tabTitle");
            let title = if title.is_empty() { "A new tab" } else { title };
            let line = format!("{}: {} ({because})", head(title, 80), head(act, 300));
            text.push_str(&format!("\n\n- {}", redact_secrets(&line)));
        }
        for line in &questions {
            text.push_str(&format!("\n\n- {}", redact_secrets(line)));
        }
        let ids: Vec<String> = items.iter().map(|i| str_of(i, "id").into()).collect();
        let origin = json!({"kind": "event", "trigger": "left-to-you"});
        let sent = s.add_supervisor_reply(project, &text, Some((wake, &origin)), &ids, &[]);
        match sent {
            // The engine wrote it, not the supervisor.
            Ok(message) => {
                let reason = format!(
                    "told the user in the conversation what is left to them: {} card(s), {} question(s)",
                    items.len(),
                    questions.len()
                );
                self.supervisor.followups.ledger.append(
                    project,
                    &json!({"kind": "control", "verb": "left-to-you", "by": "marvin", "tab": null,
                        "wakeId": wake, "messageId": message["id"], "reason": reason,
                        "reasonCode": "left-to-you"}),
                );
            }
            Err(why) => {
                crate::util::warn(&format!("[supervisor] not told in the conversation: {why}"));
            }
        }
    }

    /// The questions these tabs still wait with, which this wake did nothing
    /// about.
    fn unanswered(&self, stopped: &[&str]) -> Vec<String> {
        let (s, project) = (&self.supervisor, &self.cx.project);
        let lines = s.followups.ledger.read(project, Some(500), None);
        let dealt_with = |tab: &str| {
            lines.iter().any(|l| {
                l["wakeId"] == self.cx.wake_id.as_deref().unwrap_or_default()
                    && l["tab"] == tab
                    && l["verb"] == "send"
                    && ["act", "escalate"].contains(&str_of(l, "decision"))
            })
        };
        let left = stopped
            .iter()
            .filter(|tab| s.settles_closing(project, tab) && !dealt_with(tab));
        left.filter_map(|tab| {
            let meta = s.meta(project, tab)?;
            let attention = meta.get("attention")?;
            (attention["kind"] == "prose-question").then(|| {
                let title = meta.get("title").and_then(Value::as_str);
                let asked = str_of(attention, "excerpt");
                format!(
                    "{}: {} (I came to no decision; answer it in the tab)",
                    head(title.unwrap_or("A tab"), 80),
                    head(asked, 300)
                )
            })
        })
        .collect()
    }

    /// Writes the line of a `send`, `cancel`, `confirm` or notice, raising the
    /// card first when the outcome is an escalation.
    fn settle(
        &self,
        verb: &str,
        tab: &str,
        digest: &str,
        outcome: &Outcome,
        extra: Extra,
        item: Option<Draft>,
    ) -> String {
        let state = self.state();
        let category = match verb {
            "confirm" => "confirms",
            "answer" => "questions",
            _ => "nudges",
        };
        let mode = self.mode_of(&state, category);
        let mut link = extra.id.clone();
        let mut card = None;
        if outcome.decision == "escalate"
            && let Some(draft) = item
        {
            let id = extra.id.clone().unwrap_or_else(new_id);
            card = self.raise(draft, mode.as_str().unwrap_or("shadow"), &id, verb);
            link = Some(id);
        }
        let denied = extra.target["answer"][0] == "deny";
        let mut line = json!({});
        if let Some(target) = extra.target.as_object() {
            for (k, v) in target {
                line[k.as_str()] = v.clone();
            }
        }
        put(&mut line, "id", link);
        put(&mut line, "inboxItemId", card);
        line["kind"] = "verb".into();
        line["verb"] = verb.into();
        line["tab"] = Some(tab).filter(|t| !t.is_empty()).into();
        line["wakeId"] = self.cx.wake_id.clone().into();
        line["mode"] = mode;
        line["decision"] = outcome.decision.into();
        line["reason"] = outcome.reason.clone().into();
        put(&mut line, "reasonCode", outcome.reason_code.clone());
        line["argsDigest"] = digest.into();
        line["grounds"] = outcome.grounds.clone().into();
        put(&mut line, "heuristic", outcome.heuristic);
        put(&mut line, "planSignature", extra.signature);
        self.append(&line);
        outcome_reply(verb, outcome, denied)
    }

    fn plain(&self, verb: &str, tab: &str, digest: &str, outcome: &Outcome) -> String {
        self.settle(verb, tab, digest, outcome, Extra::default(), None)
    }

    fn limited(&self, tab: &str, key: &str) -> Option<Outcome> {
        self.limit(tab, key)
            .err()
            .map(|why| Outcome::new("drop", why, Vec::new()).code("rate-limit"))
    }

    fn delegation(&self, state: &Value, tab: &str) -> Option<String> {
        state["delegation"][tab].as_str().map(str::to_string)
    }

    /// What only stays a proposal is a card, once a mandate that is on hands
    /// such things over in this tab: it does not ask the user itself, and the
    /// mandate does not cover this one.
    pub(super) fn or_a_card(
        &self,
        outcome: Outcome,
        tab: &str,
        category: Option<Category>,
    ) -> Outcome {
        let Some(category) = category
            .filter(|_| outcome.decision == "propose")
            .filter(|c| self.supervisor.settles(&self.cx.project, tab, *c).is_some())
        else {
            return outcome;
        };
        let why = format!(
            "the mandate for \"{}\" does not cover this one",
            category.label()
        );
        decided("escalate", &outcome, "shadow", why)
    }

    /// The hold of an act the policy allowed, as an outcome.
    fn held(&self, outcome: &Outcome) -> Option<Outcome> {
        self.act_hold().map(|h| {
            let decision = if h.escalate { "escalate" } else { "refuse" };
            decided(decision, outcome, h.code, h.reason.into())
        })
    }

    /// Times this exact nudge, or this chain-cap restart, was proposed or sent.
    fn sent_before(&self, tab: &str, pick: impl Fn(&str, &Value) -> bool) -> usize {
        self.supervisor
            .followups
            .ledger
            .read(&self.cx.project, Some(200), Some(tab))
            .iter()
            .filter(|e| {
                e["verb"] == "send"
                    && (e["decision"] == "propose" || e["decision"] == "act")
                    && pick(str_of(e, "planSignature"), e)
            })
            .count()
    }

    pub(super) async fn send(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let kind = if args["kind"] == "nudge" {
            "nudge"
        } else {
            "instruction"
        };
        let message = text_arg(args, "message");
        let digest = digest_args(&json!({"kind": kind, "message": message}));
        if self.supervisor.is_supervisor_session(&tab) {
            let why = "a supervisor session is never a target (no recursion)";
            return self.plain("send", &tab, &digest, &refused("supervisor-session", why));
        }
        let Some(row) = self.row(&tab).await else {
            let why = format!("no open tab {tab}");
            return self.plain("send", &tab, &digest, &refused("no-tab", why));
        };
        let attention = &row["attention"];
        let kind_of_attention = attention["kind"].as_str();
        let chain_cap = kind_of_attention == Some("chain-cap");
        let plan = &row["plan"];
        let signature = if chain_cap {
            Some(format!(
                "chain-cap@{}",
                crate::util::show(&attention["since"])
            ))
        } else if kind == "nudge" {
            Some(if plan.is_object() {
                format!(
                    "{}/{}@{}",
                    crate::util::show(&plan["done"]),
                    crate::util::show(&plan["total"]),
                    plan["lastTodoAt"].as_str().unwrap_or("-")
                )
            } else {
                "no-plan".into()
            })
        } else {
            None
        };
        let with_signature = |id: Option<String>| Extra {
            id,
            signature: signature.clone(),
            target: Value::Null,
        };
        if let Some(drop) = self.limited(&tab, &format!("send:{digest}")) {
            return self.settle("send", &tab, &digest, &drop, with_signature(None), None);
        }
        let nudges = match signature.as_deref() {
            Some(sig) if !chain_cap => self.sent_before(&tab, |s, _| s == sig),
            _ => 0,
        };
        let user_at = self
            .cx
            .deps
            .last_user_turn_at(&tab)
            .filter(|a| !a.is_empty());
        let restarts = if chain_cap {
            self.sent_before(&tab, |s, e| {
                s.starts_with("chain-cap@")
                    && user_at.as_deref().is_none_or(|at| str_of(e, "at") > at)
            })
        } else {
            0
        };
        let state = self.state();
        let delegation = self.delegation(&state, &tab);
        let texts: Vec<&str> = if attention.is_object() {
            vec![&message, str_of(attention, "excerpt")]
        } else {
            vec![&message]
        };
        let refs = GroundRef::list(args.get("grounds"));
        let mut outcome = self.with_ground(Some(&row), |ctx| {
            evaluate_send(&policy::SendInput {
                mode: crate::control::category_mode(&state, "nudges"),
                delegation: delegation.as_deref(),
                target_is_supervisor: false,
                kind,
                tab_refusal: self.cx.deps.send_refusal(&tab),
                scope_met: self.cx.deps.scope_met_at(&tab).is_some(),
                secret: contains_secret_shape(&message),
                heuristic: question_heuristic(&texts),
                prior_nudges_at_step: nudges,
                failed_turns_in_a_row: self.cx.deps.failed_turns_in_a_row(&tab),
                duplicate_queued: self.cx.deps.queued_duplicate(&tab, &message),
                attention_kind: kind_of_attention,
                chain_cap_restarts: restarts,
                grounds: &refs,
                ctx,
                message_wake: self.message_wake(),
            })
        });
        // The switch for messages is not on; the mandate for a tab's questions
        // covers the answer to the one it stopped at.
        let shadow =
            outcome.decision == "propose" || outcome.reason_code.as_deref() == Some("shadow");
        if shadow && kind_of_attention == Some("prose-question") {
            if let Some(asked) = closing_question(attention) {
                let shown = json!({"marvinSessionId": tab, "message": message, "kind": kind});
                let done = self
                    .under_mandate(Wanted {
                        verb: "send",
                        tab: Some(&tab),
                        raw: Raw::Reply(&[&message, asked]),
                        grounds: &outcome.grounds,
                        shown: build_raw_act("send", &shown),
                        act: Act::Send {
                            session: tab.clone(),
                            text: message.clone(),
                            kind: kind.into(),
                            grounds: Value::Null,
                            ledger_id: None,
                            edited_by_user: false,
                            reopens_scope: false,
                        },
                        extra: json!({"argsDigest": digest}),
                    })
                    .await;
                if let Some(reply) = done {
                    return reply;
                }
            }
            if self.supervisor.settles_closing(&self.cx.project, &tab) {
                outcome = self.or_a_card(outcome, &tab, Some(Category::Questions));
            }
        }
        let cold = matches!(outcome.decision, "act" | "propose")
            .then(|| self.cx.deps.cold_tab(&tab))
            .and_then(|(idle, bytes)| cold_tab_note(idle, bytes));
        let with_cold = |reply: String| match &cold {
            Some(cold) => format!("{reply}\n{cold}"),
            None => reply,
        };
        let item = |o: &Outcome| send_card(&tab, row["title"].clone(), &message, kind, o);
        if outcome.decision != "act" {
            let draft = item(&outcome);
            let extra = with_signature(None);
            return with_cold(self.settle("send", &tab, &digest, &outcome, extra, Some(draft)));
        }
        if let Some(held) = self.held(&outcome) {
            let draft = item(&held);
            return self.settle(
                "send",
                &tab,
                &digest,
                &held,
                with_signature(None),
                Some(draft),
            );
        }
        let id = new_id();
        let extra = || with_signature(Some(id.clone()));
        if !self.intent(&id, "send", Some(&tab), &json!({"argsDigest": digest})) {
            let failed = decided("refuse", &outcome, "ledger", UNWRITTEN.into());
            return self.settle("send", &tab, &digest, &failed, extra(), None);
        }
        let sent = self
            .cx
            .deps
            .send(Outgoing {
                session: tab.clone(),
                text: message.clone(),
                kind,
                grounds: outcome.grounds.clone(),
                ledger_id: id.clone(),
            })
            .await;
        if let Err((code, why)) = sent {
            let failed = decided("refuse", &outcome, &code, format!("could not send: {why}"));
            return self.settle("send", &tab, &digest, &failed, extra(), None);
        }
        with_cold(self.settle("send", &tab, &digest, &outcome, extra(), None))
    }

    pub(super) async fn post_notice(&self, args: &Value) -> String {
        let cleaned =
            clean_notice_text(args["text"].as_str().unwrap_or_default()).unwrap_or_default();
        let ttl = args
            .get("ttlHours")
            .cloned()
            .unwrap_or_else(|| crate::util::number(DEFAULT_NOTICE_TTL_HOURS));
        let digest = digest_args(&json!({"text": text_arg(args, "text"), "ttl": ttl}));
        let refuse =
            |code: &str, why: String| self.plain("post_notice", "", &digest, &refused(code, why));
        if cleaned.is_empty() || js::len(&cleaned) > MAX_NOTICE_CHARS {
            return refuse(
                "text",
                format!("a notice is 1–{MAX_NOTICE_CHARS} characters of plain text"),
            );
        }
        let Some(hours) = ttl
            .as_f64()
            .filter(|t| t.is_finite() && *t > 0.0 && *t <= f64::from(MAX_NOTICE_TTL_HOURS))
        else {
            return refuse(
                "ttl",
                format!(
                    "a notice lives between a moment and {} hours",
                    MAX_NOTICE_TTL_HOURS
                ),
            );
        };
        if let Some(drop) = self.limited("", &format!("post_notice:{digest}")) {
            return self.plain("post_notice", "", &digest, &drop);
        }
        let state = self.state();
        let any_delegated = self.cx.deps.list_rows().await.iter().any(|r| {
            let id = str_of(r, "marvinSessionId");
            self.visible(id)
                && rank(state["delegation"][id].as_str()) >= rank(Some("answer-questions"))
        });
        let outcome = evaluate_notice(
            crate::control::category_mode(&state, "nudges"),
            any_delegated,
            contains_secret_shape(&cleaned),
            question_heuristic(&[&cleaned]),
            self.message_wake(),
        );
        let item = |o: &Outcome| {
            let mut draft = card(None, "scope", o);
            draft.raw_act =
                build_raw_act("post_notice", &json!({"text": cleaned, "ttlHours": hours}));
            draft.recommendation = json!({"actionId": "perform", "text": to_you(&o.reason)});
            draft.act = json!({"type": "notice", "text": cleaned, "ttlHours": ttl});
            draft
        };
        if outcome.decision != "act" {
            let draft = item(&outcome);
            return self.settle(
                "post_notice",
                "",
                &digest,
                &outcome,
                Extra::default(),
                Some(draft),
            );
        }
        if let Some(held) = self.held(&outcome) {
            let draft = item(&held);
            return self.settle(
                "post_notice",
                "",
                &digest,
                &held,
                Extra::default(),
                Some(draft),
            );
        }
        let id = new_id();
        let extra = Extra {
            id: Some(id.clone()),
            ..Extra::default()
        };
        if !self.intent(&id, "post_notice", None, &json!({"argsDigest": digest})) {
            let failed = decided("refuse", &outcome, "ledger", UNWRITTEN.into());
            return self.settle("post_notice", "", &digest, &failed, extra, None);
        }
        let posted = marvin_files::notices::add_notice(
            &self.cx.work_dir,
            Some(&cleaned),
            "supervisor",
            Some(&ttl),
            self.supervisor.now_ms(),
        );
        let failed = match posted {
            Ok(Ok(_)) => None,
            Ok(Err(why)) => {
                let code = match why {
                    Refusal::Text => "text",
                    Refusal::Ttl => "ttl",
                    Refusal::Full => "full",
                };
                Some((code, why.error()))
            }
            Err(why) => Some(("io", why.to_string())),
        };
        let outcome = match failed {
            Some((code, why)) => {
                decided("refuse", &outcome, code, format!("could not post: {why}"))
            }
            None => outcome,
        };
        self.settle("post_notice", "", &digest, &outcome, extra, None)
    }

    pub(super) async fn cancel(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let why = head(&text_arg(args, "reason"), 500);
        let digest = digest_args(&json!({"reason": why}));
        if self.supervisor.is_supervisor_session(&tab) {
            let why = "a supervisor session is never a target (no recursion)";
            return self.plain("cancel", &tab, &digest, &refused("supervisor-session", why));
        }
        let Some(row) = self.row(&tab).await else {
            let why = format!("no open tab {tab}");
            return self.plain("cancel", &tab, &digest, &refused("no-tab", why));
        };
        let turn = Some(&row["turn"]).filter(|t| t.is_object());
        let key = turn.and_then(|t| t["turnId"].as_str()).unwrap_or("none");
        if let Some(drop) = self.limited(&tab, &format!("cancel:{key}")) {
            return self.plain("cancel", &tab, &digest, &drop);
        }
        let state = self.state();
        let delegation = self.delegation(&state, &tab);
        let refs = GroundRef::list(args.get("grounds"));
        let outcome = self.with_ground(Some(&row), |ctx| {
            evaluate_cancel(&policy::Cancel {
                mode: crate::control::category_mode(&state, "nudges"),
                delegation: delegation.as_deref(),
                target_is_supervisor: false,
                turn: turn.map(|t| policy::Running {
                    machine: t["kind"] == "machine",
                    by_supervisor: t["author"] == "supervisor",
                    mutated: t["mutated"] == true,
                }),
                grounds: &refs,
                ctx,
                message_wake: self.message_wake(),
            })
        });
        let mut settled = outcome;
        if settled.decision == "act"
            && let Some(held) = self.held(&settled)
        {
            if held.decision == "refuse" {
                return self.plain("cancel", &tab, &digest, &held);
            }
            settled = held;
        }
        let mut extra = Extra::default();
        if settled.decision == "act" {
            let id = new_id();
            let failed = if !self.intent(&id, "cancel", Some(&tab), &json!({"argsDigest": digest}))
            {
                Some(("ledger", UNWRITTEN))
            } else if self.cx.deps.cancel(&tab) {
                None
            } else {
                Some((
                    "no-live-turn",
                    "the turn ended before it could be cancelled",
                ))
            };
            extra.id = Some(id);
            if let Some((code, why)) = failed {
                let failed = decided("refuse", &settled, code, why.into());
                return self.settle("cancel", &tab, &digest, &failed, extra, None);
            }
        }
        let mut draft = card(Some(&tab), "scope", &settled);
        draft.tab_title = row["title"].clone();
        draft.heuristic = Value::Null;
        draft.raw_act = build_raw_act("cancel", &json!({"marvinSessionId": tab}));
        draft.recommendation = json!({"actionId": "perform", "text": why});
        draft.act = json!({"type": "cancel", "sessionId": tab});
        self.settle("cancel", &tab, &digest, &settled, extra, Some(draft))
    }

    pub(super) async fn confirm(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let tool_use = trimmed_arg(args, "toolUseId");
        let message = args["message"].as_str();
        let digest = digest_args(
            &json!({"toolUseId": tool_use, "decision": args.get("decision"),
            "message": message}),
        );
        if self.supervisor.is_supervisor_session(&tab) {
            let why = "a supervisor session is never a target (no recursion)";
            return self.plain(
                "confirm",
                &tab,
                &digest,
                &refused("supervisor-session", why),
            );
        }
        let Some(row) = self.row(&tab).await else {
            let why = format!("no open tab {tab}");
            return self.plain("confirm", &tab, &digest, &refused("no-tab", why));
        };
        let turn = row["turn"]["turnId"].as_str().map(str::to_string);
        let pending = turn
            .as_deref()
            .filter(|_| !tool_use.is_empty())
            .and_then(|t| self.cx.deps.pending(t, &tool_use));
        let (Some(turn), Some(pending)) = (turn, pending) else {
            let why = format!(
                "no pending confirm {tool_use} on tab {tab} — already answered, or never raised"
            );
            return self.plain("confirm", &tab, &digest, &refused("no-pending", why));
        };
        if let Some(drop) = self.limited(&tab, &format!("confirm:{tool_use}")) {
            return self.plain("confirm", &tab, &digest, &drop);
        }
        let state = self.state();
        let delegation = self.delegation(&state, &tab);
        let cwd = str_of(&row["tree"], "cwd");
        let act = classify_human_only_act(
            &pending.tool,
            &pending.input,
            cwd,
            row["tree"]["mode"].as_str(),
            pending.foreign,
        );
        // A foreign server's tool is a card for the user, not a refusal; only
        // the card of a touched turn is refused.
        let touched = pending.rule == Some(Rule::SupervisorTouched);
        let user_only = pending.user_only && (touched || !pending.foreign);
        // A path in a tree that is gone classifies as nothing: the user's.
        let gone = cwd.is_empty() || !Path::new(cwd).is_dir();
        let refs = GroundRef::list(args.get("grounds"));
        let outcome = self.with_ground(Some(&row), |ctx| {
            evaluate_confirm(&policy::Confirm {
                mode: crate::control::category_mode(&state, "confirms"),
                delegation: delegation.as_deref(),
                target_is_supervisor: false,
                raised_by: pending.rule,
                user_only: user_only || gone,
                act: act.as_ref(),
                grounds: &refs,
                ctx,
                message_wake: self.message_wake(),
            })
        });
        let allow = args["decision"] != "deny";
        let decision = if allow { "allow" } else { "deny" };
        let target = json!({"turnId": turn, "toolUseId": tool_use, "answer": [decision]});
        let extra = |id: Option<String>| Extra {
            id,
            signature: None,
            target: target.clone(),
        };
        let waiting = Waiting {
            tab: &tab,
            row: &row,
            turn: &turn,
            tool_use: &tool_use,
            pending: &pending,
            act,
        };
        let item = |o: &Outcome| waiting.draft(o, message, Some(decision));
        if outcome.decision != "act" {
            let mut lines = target.clone();
            lines["argsDigest"] = digest.clone().into();
            let done = self
                .under_mandate(Wanted {
                    verb: "confirm",
                    tab: Some(&tab),
                    raw: Raw::Card {
                        rule: pending.rule,
                        tool: &pending.tool,
                        input: &pending.input,
                        tree: Tree {
                            cwd,
                            mode: row["tree"]["mode"].as_str(),
                        },
                    },
                    grounds: &outcome.grounds,
                    shown: raw_act(&pending.tool, &pending.input, pending.foreign),
                    act: Act::Confirm {
                        turn: turn.clone(),
                        tool_use: tool_use.clone(),
                        allow,
                        message: message.map(str::to_string),
                    },
                    extra: lines,
                })
                .await;
            if let Some(reply) = done {
                return reply;
            }
            let category = self.supervisor.card_category(&turn, &tool_use);
            let outcome = self.or_a_card(outcome, &tab, category);
            let draft = item(&outcome);
            return self.settle("confirm", &tab, &digest, &outcome, extra(None), Some(draft));
        }
        if let Some(held) = self.held(&outcome) {
            let draft = item(&held);
            return self.settle("confirm", &tab, &digest, &held, extra(None), Some(draft));
        }
        let id = new_id();
        if !self.intent(&id, "confirm", Some(&tab), &target) {
            let failed = decided("refuse", &outcome, "ledger", UNWRITTEN.into());
            return self.settle("confirm", &tab, &digest, &failed, extra(Some(id)), None);
        }
        let done = self.cx.deps.confirm(Confirmed {
            turn: turn.clone(),
            tool_use: tool_use.clone(),
            allow,
            message: message.map(str::to_string),
            grounds: outcome.grounds.clone(),
            ledger_id: id.clone(),
        });
        let outcome = match done {
            Err(why) => decided(
                "refuse",
                &outcome,
                "perform-failed",
                format!("could not answer: {why}"),
            ),
            Ok(()) => outcome,
        };
        self.settle("confirm", &tab, &digest, &outcome, extra(Some(id)), None)
    }
}
