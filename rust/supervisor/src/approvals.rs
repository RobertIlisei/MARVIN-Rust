//! The standing merge and the queue's guard run commands of the user's choice,
//! so one file does not vouch for them (ADR-0134): the card the user approved
//! and the ledger's line of that click must say the same.

use marvin_base::js;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::util::{lock, str_of, warn};

pub(crate) const REVOKED: &str = "merge.revoked";

/// The cards and the ledger, read once.
pub(crate) struct Approvals {
    cards: Vec<Value>,
    ledger: Vec<Value>,
}

impl Approvals {
    /// The newest card of this kind that the user approved.
    fn card(&self, kind: &str, is: impl Fn(&Value) -> bool) -> Option<&Value> {
        self.cards
            .iter()
            .filter(|i| {
                i["state"] == "resolved"
                    && i["resolvedBy"] == "user"
                    && i["queue"]["kind"] == kind
                    && is(&i["queue"])
            })
            .max_by_key(|i| js::date_parse(str_of(i, "resolvedAt")))
    }

    /// What the ledger has after the click on `card`.
    fn since_click(&self, card: &Value) -> Option<&[Value]> {
        let at = self.ledger.iter().position(|l| {
            l["kind"] == "inbox"
                && l["verb"] == "inbox.consent"
                && l["by"].as_str().is_none_or(|by| by == "user")
                && l["inboxItemId"] == card["id"]
                && l["argsDigest"] == card["rawAct"]["digest"]
        })?;
        self.ledger.get(at + 1..)
    }

    /// Why an authorisation of the file counts for nothing.
    pub(crate) fn merge_refused(&self, a: &Value) -> Option<String> {
        let Some(card) = self.card("merge", |q| q["proposal"]["target"] == a["target"]) else {
            return Some("no card says that you approved it".into());
        };
        if !given_on(card, a) || !crate::merge::gives(&card["queue"]["proposal"], a) {
            return Some("the card you approved says something else".into());
        }
        let Some(since) = self.since_click(card) else {
            return Some("the ledger does not say that you approved it".into());
        };
        let revoked = since.iter().any(|l| {
            let mut targets = l["targets"].as_array().into_iter().flatten();
            l["verb"] == REVOKED && targets.any(|t| *t == a["target"])
        });
        revoked.then(|| "you took it back".into())
    }

    /// The same for the guard, `Null` when the file has none.
    fn guard_refused(&self, guard: &Value) -> Option<String> {
        let card = self.card("guard", |_| true);
        if guard.is_null() {
            let gone = card.is_some_and(|c| self.since_click(c).is_some());
            return gone.then(|| "the guard you approved is not in its file any more".into());
        }
        let Some(card) = card else {
            return Some("no card says that you approved it".into());
        };
        if !given_on(card, guard) || card["queue"]["command"] != guard["command"] {
            return Some("the card you approved says something else".into());
        }
        let clicked = self.since_click(card).is_some();
        (!clicked).then(|| "the ledger does not say that you approved it".into())
    }
}

/// Given while the card was open.
fn given_on(card: &Value, given: &Value) -> bool {
    let at = |v: &Value| v.as_str().and_then(js::date_parse);
    match (
        at(&card["createdAt"]),
        at(&given["approvedAt"]),
        at(&card["resolvedAt"]),
    ) {
        (Some(from), Some(given), Some(to)) => from <= given && given <= to,
        _ => false,
    }
}

impl Supervisor {
    pub(crate) fn approvals(&self, project: &str) -> Approvals {
        Approvals {
            cards: self.list_inbox(project),
            ledger: self.followups.ledger.read(project, None, None),
        }
    }

    /// Why the guard of the queue file, or the lack of one, is not the user's.
    pub(crate) fn guard_refused(&self, project: &str, guard: &Value) -> Option<String> {
        let approvals = self.approvals(project);
        let why = approvals.guard_refused(guard)?;
        let raw = build_raw_act("propose_guard", &json!({"command": guard["command"]}));
        let text = [
            format!("The guard command of your queue no longer counts: {why}."),
            "The queue and the standing merge wait. Approve a guard command again to go on.".into(),
        ];
        self.say_unapproved(
            project,
            &approvals,
            "guard",
            "the queue's guard",
            raw,
            &text,
            &why,
        );
        Some(format!(
            "the guard command is not one you approved: {why} — approve it again"
        ))
    }

    /// The approved command of the guard, which nobody has to approve again.
    pub(crate) fn guard_counts(&self, project: &str, guard: &Value) -> bool {
        !guard.is_null() && self.approvals(project).guard_refused(guard).is_none()
    }

    /// Those of `all` that count, and a word to the user on the others.
    pub(crate) fn approved_merges(&self, project: &str, mut all: Vec<Value>) -> Vec<Value> {
        if all.is_empty() {
            return all;
        }
        let approvals = self.approvals(project);
        all.retain(|a| {
            let Some(why) = approvals.merge_refused(a) else {
                return true;
            };
            let target = str_of(a, "target");
            let text = [
                format!("Your standing merge into {target} no longer counts: {why}."),
                format!("Nothing merges into {target} by itself. Give the authorisation again if you still want it."),
            ];
            let what = format!("the standing merge into {target}");
            let raw = build_raw_act("propose_merge", a);
            self.say_unapproved(project, &approvals, "merge", &what, raw, &text, &why);
            false
        });
        all
    }

    /// Once per run of the engine in the ledger, and once as a card.
    #[allow(clippy::too_many_arguments)]
    fn say_unapproved(
        &self,
        project: &str,
        approvals: &Approvals,
        kind: &str,
        what: &str,
        raw_act: Value,
        text: &[String],
        why: &str,
    ) {
        // A click that is being carried out has not reached every record yet.
        let clicking =
            |i: &Value| i["queue"]["kind"] == kind && self.inbox_in_flight(str_of(i, "id"));
        if approvals.cards.iter().any(clicking)
            || !lock(&self.refused_mandates).insert(format!("{project}\0{what}\0{why}"))
        {
            return;
        }
        let refused = format!("{kind}-refused");
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": format!("{kind}.unapproved"), "by": "marvin",
                "tab": null, "wakeId": null, "decision": "refuse",
                "reason": format!("{what} counts for nothing: {why}"), "reasonCode": refused}),
        );
        let because = json!({"code": "human-only", "label": "A command MARVIN runs is yours to approve", "rule": "ADR-0134"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.dedupe_key = Some(format!("{refused}:{}:{why}", str_of(&raw_act, "digest")));
        draft.raw_act = raw_act;
        draft.queue = json!({"kind": refused, "text": text});
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] card not saved: {why}"));
        }
    }
}
