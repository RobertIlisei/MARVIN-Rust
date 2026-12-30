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
use crate::mandate::Raw;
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

impl Verbs {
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
        let category = if verb == "confirm" {
            "confirms"
        } else {
            "nudges"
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
        let outcome = self.with_ground(Some(&row), |ctx| {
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
        let cold = matches!(outcome.decision, "act" | "propose")
            .then(|| self.cx.deps.cold_tab(&tab))
            .and_then(|(idle, bytes)| cold_tab_note(idle, bytes));
        let with_cold = |reply: String| match &cold {
            Some(cold) => format!("{reply}\n{cold}"),
            None => reply,
        };
        let item = |o: &Outcome| {
            let mut draft = card(Some(&tab), "scope", o);
            draft.tab_title = row["title"].clone();
            draft.raw_act = build_raw_act(
                "send",
                &json!({"marvinSessionId": tab, "message": message, "kind": kind}),
            );
            draft.recommendation = json!({"actionId": "perform", "text": to_you(&o.reason)});
            draft.act = json!({"type": "send", "sessionId": tab, "text": message, "kind": kind,
                "grounds": o.grounds});
            draft
        };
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
            let why = format!("no pending confirm {tool_use} on tab {tab}");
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
        let item = |o: &Outcome| {
            let kind = confirm_kind(pending.rule, act.as_ref());
            let mut draft = card(Some(&tab), &kind, o);
            draft.tab_title = row["title"].clone();
            draft.heuristic = Value::Null;
            match (act.as_ref(), pending.rule) {
                (Some(act), _) => {
                    let rule = format!("§4 {}: {}", act.item, act.label);
                    draft.because["rule"] = head(&rule, 120).into();
                }
                (None, Some(rule)) if kind != "confirm" => {
                    draft.because["rule"] = format!("§4 {}", rule.as_str()).into();
                }
                _ => {}
            }
            draft.raw_act = raw_act(&pending.tool, &pending.input, pending.foreign);
            draft.linked_confirm = json!({"sessionId": tab, "turnId": turn, "toolUseId": tool_use,
                "raisingRule": pending.rule.map(Rule::as_str)});
            let text = message.map_or_else(|| to_you(&o.reason), str::to_string);
            draft.recommendation =
                json!({"actionId": decision, "text": head(&redact_secrets(&text), 500)});
            draft.act = json!({"type": "confirm", "turnId": turn, "toolUseId": tool_use});
            draft
        };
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
