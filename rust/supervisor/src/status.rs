//! `supervisor-status.ts`: the status the window shows, the shadow statistics,
//! and the pairing of a proposal with what the user then did.

use std::collections::HashMap;

use marvin_base::js;
use marvin_followups::supervisor::state::AUTONOMY_CATEGORIES;
use marvin_settings::Ctx;
use marvin_turns::confirms::Rule;
use marvin_turns::supervisor::human_only;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::mandate::Category;
use crate::util::{since_today, str_of};

pub const STALE_AFTER_MS: i64 = 5 * 60_000;

pub fn suggested_bar() -> Value {
    json!({"minProposals": 20, "minAgreement": 0.9})
}

fn category_of(verb: &str) -> Option<&'static str> {
    match verb {
        "answer" => Some("questions"),
        "send" | "cancel" => Some("nudges"),
        "set_posture" => Some("posture"),
        "confirm" => Some("confirms"),
        _ => None,
    }
}

fn paired_verb(e: &Value) -> bool {
    e["verb"] == "answer" || e["verb"] == "confirm"
}

#[derive(Default, Clone, Copy)]
struct Count {
    proposals: u64,
    agreed: u64,
    blind: u64,
    paired: u64,
    human_only: u64,
    misses: u64,
}

/// `computeSupervisorStats`.
pub fn stats(entries: &[Value]) -> Value {
    let mut out: HashMap<&str, Count> = HashMap::new();
    let by_id: HashMap<&str, &Value> = entries
        .iter()
        .filter(|e| !str_of(e, "id").is_empty())
        .map(|e| (str_of(e, "id"), e))
        .collect();
    let truthy = |v: &Value| marvin_base::json::truthy(Some(v));
    for e in entries {
        let Some(category) = category_of(str_of(e, "verb")) else {
            continue;
        };
        let s = out.entry(category).or_default();
        match str_of(e, "kind") {
            "verb" => {
                if e["decision"] == "propose" && !truthy(&e["origin"]) {
                    s.proposals += 1;
                }
                if (e["decision"] == "escalate"
                    && (truthy(&e["heuristic"]) || e["reasonCode"] == "human-only"))
                    || e["reasonCode"] == "widening"
                {
                    s.human_only += 1;
                }
            }
            "pairing" if e["pairing"]["answeredBy"] == "user" => {
                let proposal = by_id.get(str_of(e, "proposalId"));
                if !proposal.is_some_and(|p| p["decision"] == "propose" && !truthy(&p["origin"])) {
                    continue;
                }
                s.paired += 1;
                if e["pairing"]["agreement"] == "agree" {
                    s.agreed += 1;
                    if !truthy(&e["pairing"]["proposalSeenBeforeAnswer"]) {
                        s.blind += 1;
                    }
                }
            }
            "heuristic-miss" => s.misses += 1,
            _ => {}
        }
    }
    let mut all = Map::new();
    for category in AUTONOMY_CATEGORIES {
        let c = out.get(category).copied().unwrap_or_default();
        #[allow(clippy::cast_precision_loss)]
        let rate = (c.paired > 0).then(|| crate::util::number(c.agreed as f64 / c.paired as f64));
        all.insert(
            category.into(),
            json!({"proposals": c.proposals, "agreed": c.agreed, "agreedBlind": c.blind,
                "agreementRate": rate, "humanOnlyProposedAsAct": c.human_only,
                "heuristicMisses": c.misses}),
        );
    }
    Value::Object(all)
}

/// The most frequent reasons, for the user to see what to loosen.
fn reasons<'a>(misses: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    const SHOWN: usize = 5;
    let mut all: Vec<(&str, &str, u64)> = Vec::new();
    for miss in misses {
        let (code, what) = (str_of(&miss["why"], "code"), str_of(&miss["why"], "what"));
        match all.iter_mut().find(|r| r.0 == code && r.1 == what) {
            Some(r) => r.2 += 1,
            None => all.push((code, what, 1)),
        }
    }
    all.sort_by_key(|r| std::cmp::Reverse(r.2));
    all.truncate(SHOWN);
    all.iter()
        .map(|(code, what, count)| json!({"code": code, "what": what, "count": count}))
        .collect()
}

/// Of each category, what a mandate covered and what it did not, and how often
/// one in shadow would have done what the user then chose.
pub fn mandate_stats(entries: &[Value]) -> Value {
    let mut all = Map::new();
    for category in Category::ALL {
        let of = |kind: &'static str| {
            entries
                .iter()
                .filter(move |e| e["kind"] == kind && e["category"] == category.as_str())
        };
        let would = of(MANDATE_SHADOW).count();
        let did = of("verb").filter(|e| e["decision"] == "act").count();
        let paired = of(MANDATE_PAIRING).count();
        let agreed = of(MANDATE_PAIRING)
            .filter(|e| e["pairing"]["agreement"] == "agree")
            .count();
        #[allow(clippy::cast_precision_loss)]
        let rate = (paired > 0).then(|| crate::util::number(agreed as f64 / paired as f64));
        all.insert(
            category.as_str().into(),
            json!({"would": would, "paired": paired, "agreed": agreed, "agreementRate": rate,
                "covered": would + did, "notCovered": of(MANDATE_MISS).count(),
                "reasons": reasons(of(MANDATE_MISS))}),
        );
    }
    Value::Object(all)
}

/// An act a standing mandate left to the user, and why.
pub const MANDATE_MISS: &str = "mandate-miss";
/// What a mandate in shadow would have done, and what the user then did.
pub const MANDATE_SHADOW: &str = "mandate-shadow";
const MANDATE_PAIRING: &str = "mandate-pairing";

/// `supervisorModelInfo`: the model and effort the role runs on.
pub fn model_info(ctx: &Ctx) -> Value {
    let choice = marvin_settings::roles::read_models(ctx)
        .get("supervisor")
        .cloned()
        .unwrap_or(Value::Null);
    let stored = marvin_settings::roles::read_models(ctx);
    let mut catalogue = None;
    let resolved = marvin_settings::roles::resolve(ctx, "supervisor", &stored, &mut catalogue)
        .filter(|r| !r.is_empty() && r != "inherit");
    let label = resolved.as_ref().map(|id| {
        marvin_settings::models::list_models_cached(ctx)
            .models
            .iter()
            .find(|m| &m.id == id)
            .map_or_else(
                || id.clone(),
                |m| {
                    m.to_json()["displayName"]
                        .as_str()
                        .unwrap_or(id)
                        .to_string()
                },
            )
    });
    let effort = marvin_settings::roles::resolve_effort(ctx, "supervisor", resolved.as_deref());
    json!({"role": "supervisor", "resolved": resolved, "label": label, "choice": choice, "effort": effort})
}

impl Supervisor {
    /// `buildSupervisorStatus` of one project.
    pub fn status(&self, state: &Value) -> Value {
        let project = str_of(state, "projectId").to_string();
        let loop_ = self.loops.snapshot(&project);
        let entries = self.followups.ledger.read(&project, None, None);
        let now = self.now_ms();
        let today = js::iso(now)[..10].to_string();
        let spent_on = str_of(&state["spend"], "day");
        let current = since_today(spent_on, &today);
        let day = if current { spent_on } else { &today };
        let part = |key: &str| {
            if current {
                state["spend"][key].as_f64().unwrap_or(0.0)
            } else {
                0.0
            }
        };
        let spent = part("usd");
        let cap = state["caps"]["dailyBudgetUsd"].as_f64().unwrap_or(0.0);
        let level = if current && self.over_budget(state) {
            "reached"
        } else if spent >= cap * 0.8 {
            "near"
        } else {
            "ok"
        };
        let stop = self.stop_view(&project);
        let last = &state["lastWake"];
        let mut health = "ok";
        let mut since = if last["at"].is_null() {
            state["updatedAt"].clone()
        } else {
            last["at"].clone()
        };
        let queued = loop_["queuedEvents"].as_u64().unwrap_or(0);
        let paused = state["paused"] == true;
        if last["outcome"] == "failed" {
            health = "failed";
            since = last["at"].clone();
        } else if state["mode"] != "off"
            && !paused
            && stop.is_none()
            && loop_["currentWake"].is_null()
            && queued > 0
            && let Some(oldest) = loop_["oldestQueuedAt"].as_i64()
            && now - oldest > STALE_AFTER_MS
        {
            health = "stale";
            since = js::iso(oldest + STALE_AFTER_MS).into();
        }
        let delegations: Vec<&Value> = state["delegation"]
            .as_object()
            .map(|m| m.values().collect())
            .unwrap_or_default();
        let reset =
            js::date_parse(&format!("{day}T00:00:00.000Z")).map(|t| js::iso(t + 24 * 3600 * 1000));
        let run = if paused {
            "paused"
        } else if loop_["currentWake"].is_null() {
            "idle"
        } else {
            "waking"
        };
        let number = crate::util::number;
        let mut out = json!({
            "projectId": project,
            "revision": state["revision"],
            "mode": state["mode"],
            "autonomy": state["autonomy"],
            "run": run,
            "pause": state["pause"],
            "currentWake": loop_["currentWake"],
            "queuedEvents": loop_["queuedEvents"],
            "messageRetry": loop_.get("messageRetry").cloned().unwrap_or(Value::Null),
            "lastWake": last,
            "health": health,
            "healthSince": since,
            "watchedTabs": delegations.iter().filter(|d| **d != "off").count(),
            "newTabs": self.new_tabs_view(&project),
            "openEscalations": self.open_inbox(&project).len(),
            "budget": {
                "capUsd": state["caps"]["dailyBudgetUsd"],
                "spentUsd": number(spent),
                "spentOwnUsd": number(part("ownUsd")),
                "spentTabsUsd": number(part("tabsUsd")),
                "spentConversationUsd": number(part("conversationUsd")),
                "spentWatchingUsd": number(if current { (part("ownUsd") - part("conversationUsd")).max(0.0) } else { 0.0 }),
                "resetsAt": reset,
                "level": level,
            },
            "charter": {"text": state["charter"], "updatedAt": state["charterUpdatedAt"]},
            "model": (self.model_info)(),
            "personality": state["personality"],
            "stats": stats(&entries),
            "suggestedBar": suggested_bar(),
            "confirmsEligible": delegations.iter().any(|d| **d == "answer-confirms"),
            "caps": {
                "maxActionsPerWake": state["caps"]["maxActionsPerWake"],
                "maxTurnsPerWake": state["caps"]["maxTurnsPerWake"],
                "perTabRate": state["caps"]["perTabActsPer10Min"],
                "globalRate": state["caps"]["globalActsPer10Min"],
            },
        });
        if let Some(stop) = stop {
            out["stop"] = stop;
        }
        if let Some(counts) = self.mandate_counts(&project) {
            out["mandates"] = counts;
        }
        out
    }

    /// A card of the tab was answered: how the answer compares with the
    /// proposal, once. The user's answer only counts in the statistics.
    pub fn pair_on_resolved(
        &self,
        project: &str,
        session: &str,
        tool_use: &str,
        allowed: bool,
        answered_by: Option<&str>,
        answer_values: &[String],
    ) -> Option<Value> {
        let by = answered_by?;
        let entries = self.followups.ledger.read(project, None, Some(session));
        if by == "user" {
            self.pair_shadow(
                project,
                &entries,
                |e| e["toolUseId"] == tool_use,
                |e| {
                    let said = &e["answer"];
                    if e["verb"] == "confirm" {
                        *said == json!([if allowed { "allow" } else { "deny" }])
                    } else {
                        allowed && *said == json!(answer_values)
                    }
                },
            );
        }
        let proposal = entries.iter().rev().find(|e| {
            e["kind"] == "verb"
                && !str_of(e, "id").is_empty()
                && paired_verb(e)
                && (e["decision"] == "propose" || e["decision"] == "act")
                && e["toolUseId"] == tool_use
        })?;
        let id = str_of(proposal, "id");
        if entries
            .iter()
            .any(|e| e["kind"] == "pairing" && e["proposalId"] == id)
        {
            return None;
        }
        let decision = if allowed { "allow" } else { "deny" };
        let actual: Vec<String> = if proposal["verb"] == "confirm" {
            vec![decision.into()]
        } else if allowed {
            answer_values.to_vec()
        } else {
            Vec::new()
        };
        let same = proposal["answer"].as_array().is_some_and(|a| {
            a.len() == actual.len()
                && a.iter()
                    .zip(&actual)
                    .all(|(p, x)| js::trim(p.as_str().unwrap_or_default()) == js::trim(x))
        });
        let agreement = if !(!allowed && proposal["verb"] == "answer") && same {
            "agree"
        } else {
            "disagree"
        };
        let seen = entries
            .iter()
            .any(|e| e["kind"] == "reveal" && e["proposalId"] == id);
        let did = if agreement == "agree" {
            "agreed with"
        } else {
            "differed from"
        };
        let capped: Vec<String> = actual
            .iter()
            .take(20)
            .map(|v| js::slice_to(v, 200))
            .collect();
        self.followups.ledger.append(
            project,
            &json!({
                "kind": "pairing",
                "verb": proposal["verb"],
                "tab": session,
                "wakeId": proposal["wakeId"],
                "reason": format!("answered by the {by}: {did} the proposal"),
                "proposalId": id,
                "toolUseId": tool_use,
                "pairing": {"actualAnswer": capped, "answeredBy": by, "agreement": agreement,
                    "proposalSeenBeforeAnswer": seen},
            }),
        )
    }

    /// The user clicked on the card of an act that is not a question or a
    /// confirm of a tab.
    pub(crate) fn pair_click(&self, project: &str, item: &Value, same: bool) {
        let digest = &item["rawAct"]["digest"];
        if !digest.is_string() || item["linkedConfirm"].is_object() {
            return;
        }
        let entries = self.followups.ledger.read(project, None, None);
        self.pair_shadow(
            project,
            &entries,
            |e| e["toolUseId"].is_null() && e["rawAct"]["digest"] == *digest,
            |_| same,
        );
    }

    /// The newest act a shadow mandate would have done, compared once.
    fn pair_shadow(
        &self,
        project: &str,
        entries: &[Value],
        pick: impl Fn(&Value) -> bool,
        same: impl Fn(&Value) -> bool,
    ) {
        let Some(would) = entries
            .iter()
            .rev()
            .find(|e| e["kind"] == MANDATE_SHADOW && pick(e))
        else {
            return;
        };
        let paired = |e: &Value| e["kind"] == MANDATE_PAIRING && e["proposalId"] == would["id"];
        if entries.iter().any(paired) {
            return;
        }
        let (agreement, did) = if same(would) {
            ("agree", "agreed with")
        } else {
            ("disagree", "differed from")
        };
        self.followups.ledger.append(
            project,
            &json!({"kind": MANDATE_PAIRING, "verb": would["verb"], "tab": would["tab"],
                "wakeId": null, "category": would["category"], "mandateId": would["mandateId"],
                "proposalId": would["id"],
                "reason": format!("the user {did} what the mandate would have done"),
                "pairing": {"answeredBy": "user", "agreement": agreement}}),
        );
    }

    /// The user opened a shadow proposal before answering.
    pub fn reveal_proposal(&self, project: &str, ledger_id: &str) -> Result<(), (u16, String)> {
        let entries = self.followups.ledger.read(project, None, None);
        let proposal = entries
            .iter()
            .find(|e| e["id"] == ledger_id)
            .filter(|p| p["kind"] == "verb" && paired_verb(p) && p["decision"] == "propose");
        let Some(p) = proposal else {
            return Err((404, "no shadow proposal with that ledger id".into()));
        };
        let has = |kind: &str| {
            entries
                .iter()
                .any(|e| e["kind"] == kind && e["proposalId"] == ledger_id)
        };
        if has("pairing") {
            return Err((
                409,
                "already answered — a reveal now would not be a reveal before the answer".into(),
            ));
        }
        if has("reveal") {
            return Ok(());
        }
        let mut line = json!({"kind": "reveal", "verb": "reveal", "by": "user", "tab": p["tab"], "wakeId": null,
            "reason": "the user revealed the proposal before answering", "proposalId": ledger_id});
        if !str_of(p, "toolUseId").is_empty() {
            line["toolUseId"] = p["toolUseId"].clone();
        }
        self.followups
            .ledger
            .try_append(project, &line)
            .map_err(|why| (500, why))?;
        Ok(())
    }

    /// A human-only confirm in a turn whose question the heuristic had passed.
    pub fn note_heuristic_miss(
        &self,
        project: &str,
        session: &str,
        turn: &str,
        rule: Rule,
    ) -> bool {
        if !human_only(rule) {
            return false;
        }
        let entries = self.followups.ledger.read(project, None, Some(session));
        let fresh: Vec<&Value> = entries
            .iter()
            .filter(|e| {
                e["kind"] == "verb"
                    && e["verb"] == "answer"
                    && e["turnId"] == turn
                    && !marvin_base::json::truthy(e.get("heuristic"))
                    && (e["decision"] == "propose" || e["decision"] == "act")
                    && !str_of(e, "id").is_empty()
            })
            .filter(|a| {
                !entries
                    .iter()
                    .any(|e| e["kind"] == "heuristic-miss" && e["proposalId"] == a["id"])
            })
            .collect();
        for a in &fresh {
            self.followups.ledger.append(
                project,
                &json!({"kind": "heuristic-miss", "verb": "answer", "tab": session, "wakeId": a["wakeId"],
                    "reason": format!("the turn raised a {} confirm after a question the heuristic passed", rule.as_str()),
                    "proposalId": a["id"], "turnId": turn}),
            );
        }
        !fresh.is_empty()
    }
}
