//! `propose_queue`, `propose_guard`, the caps and the holds: the supervisor
//! may slow and stop what the user approved, never widen it.

use marvin_base::js;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::posture::{self, Direction};
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use super::mandated::Wanted;
use super::{UNWRITTEN, Verbs, head, new_id, text_arg, trimmed_arg};
use crate::inbox::{Draft, build_raw_act};
use crate::mandate::Raw;
use crate::merge::MAX_BRANCH_HOLD_REASON_CHARS;
use crate::perform::Act;
use crate::queue::{MAX_GUARD_CHARS, MAX_HOLD_REASON_CHARS, effective_cap, is_gated};
use crate::util::str_of;

fn said(decision: &str, reason: &str) -> String {
    match decision {
        "refuse" => format!("Refused: {reason}."),
        "drop" => format!("Dropped: {reason}."),
        "propose" => format!("Recorded as a proposal (shadow mode): {reason}. Nothing changed."),
        _ => {
            let mut chars = reason.chars();
            let first = chars
                .next()
                .map_or_else(String::new, |c| c.to_uppercase().collect());
            format!("{first}{}.", chars.as_str())
        }
    }
}

impl Verbs {
    fn qnote(&self, verb: &str, decision: &str, code: &str, reason: &str, extra: Value) -> String {
        self.note(verb, None, decision, code, reason, extra);
        said(decision, reason)
    }

    fn qrefuse(&self, verb: &str, code: &str, reason: &str, digest: &str) -> String {
        self.qnote(verb, "refuse", code, reason, json!({"argsDigest": digest}))
    }

    /// `task` in its template and with the user's standing text.
    pub(super) fn first_text(
        &self,
        template: Option<&Value>,
        task: &str,
    ) -> Result<String, String> {
        let name = template.filter(|t| !t.is_null());
        let name = name.map(|t| t.as_str().unwrap_or_default());
        self.supervisor
            .first_text(&self.cx.project, &self.cx.work_dir, name, task)
    }

    /// The card of a proposal the user alone can take.
    fn qcard(
        &self,
        verb: &str,
        draft: Draft,
        reason: &str,
        digest: &str,
        summary: &Value,
    ) -> String {
        let id = new_id();
        let mode = str_of(&self.state(), "mode").to_string();
        let Some(item) = self.raise(draft, &mode, &id, verb) else {
            return self.qrefuse(
                verb,
                "ledger",
                "the card could not be saved; nothing was proposed",
                digest,
            );
        };
        let extra =
            json!({"id": id, "inboxItemId": item, "argsDigest": digest, "argSummary": summary});
        self.qnote(verb, "escalate", "human-only", reason, extra)
    }

    pub(super) async fn propose_queue(&self, args: &Value) -> String {
        let verb = "propose_queue";
        let raw = args
            .get("entries")
            .filter(|e| !e.is_null())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let digest = digest_args(&json!({"entries": raw}));
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        if let Err(why) = self.limit("", &format!("{verb}:{digest}")) {
            return self.qnote(
                verb,
                "drop",
                "rate-limit",
                &why,
                json!({"argsDigest": digest}),
            );
        }
        let Some(base) = self.cx.deps.new_tab_base().await else {
            return self.qrefuse(
                verb,
                "no-base",
                "the project has no posture to start a tab from",
                &digest,
            );
        };
        let lookup = posture::lookup_in(self.cx.deps.model_costs().await);
        let mut entries = if args["entries"].is_array() {
            raw
        } else {
            json!([])
        };
        for e in entries.as_array_mut().into_iter().flatten() {
            let Some(brief) = e["brief"].as_str().map(js::trim).filter(|b| !b.is_empty()) else {
                continue;
            };
            match self.first_text(e.get("template"), brief) {
                Ok(text) => e["brief"] = text.into(),
                Err(why) => return self.qrefuse(verb, "template", &why, &digest),
            }
        }
        let built = self.supervisor.build_proposal(
            &self.cx.project,
            Some(&entries),
            &base["posture"],
            &|patch| {
                posture::classify_posture_change(&base["posture"], patch, &lookup)
                    .iter()
                    .filter(|c| c.direction == Direction::Widen)
                    .map(|c| c.field.to_string())
                    .collect()
            },
        );
        let built = match built {
            Ok(built) => built,
            Err(why) => return self.qrefuse(verb, "proposal", &why, &digest),
        };
        // The whole list under a mandate, or the whole list on a card: a brief
        // the user is asked about is read beside the others.
        let raw_act = build_raw_act(verb, &json!({"entries": built.entries}));
        let count = built.entries.len();
        let (texts, wider) = crate::queue::texts_and_wider(&built.entries);
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let grounds = self.grounds(args, None);
        let ids: Vec<&Value> = built.entries.iter().map(|e| &e["id"]).collect();
        let gated = built.entries.iter().all(|e| is_gated(&e["posture"]));
        let own = self
            .supervisor
            .own_words(&self.cx.project, &texts, gated, &grounds);
        let done = self
            .under_mandate(Wanted {
                verb,
                tab: None,
                raw: Raw::Open {
                    texts: &texts,
                    wider: &wider,
                    gated,
                    own: &own,
                },
                grounds: &grounds,
                shown: raw_act.clone(),
                act: Act::ApproveEntries(built.entries.clone()),
                extra: json!({"argsDigest": digest, "count": count, "entries": ids}),
            })
            .await;
        if let Some(reply) = done {
            return reply;
        }
        let because = json!({"code": "human-only", "label": "Opening tabs from a list is the user's act", "rule": "ADR-0133"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = raw_act.clone();
        draft.queue =
            json!({"kind": "entries", "entries": built.entries, "warnings": built.warnings});
        let text = head(&text_arg(args, "recommendation"), 500);
        let text = if text.is_empty() {
            "Approve the list; the runtime opens each brief as a slot frees".into()
        } else {
            text
        };
        draft.recommendation = json!({"actionId": "approve", "text": text});
        draft.act = json!({"type": "queue", "what": "entries"});
        draft.dedupe_key = Some(built.dedupe_key);
        let reason = format!(
            "{count} brief(s) proposed — only the user's click on the card approves them; nothing opens before that (ADR-0133)"
        );
        self.qcard(verb, draft, &reason, &digest, &raw_act["summary"])
    }

    pub(super) fn propose_guard(&self, args: &Value) -> String {
        let verb = "propose_guard";
        let command = args["command"].as_str().map_or("", js::trim).to_string();
        let digest = digest_args(&json!({"command": command}));
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        if command.is_empty() || js::len(&command) > MAX_GUARD_CHARS || command.contains('\0') {
            let why = format!("the guard command is 1–{MAX_GUARD_CHARS} characters");
            return self.qrefuse(verb, "text", &why, &digest);
        }
        if contains_secret_shape(&command) {
            let why = "the command carries a secret-shaped string (ADR-0127 §6)";
            return self.qrefuse(verb, "secret", why, &digest);
        }
        let guard = self.supervisor.read_queue(&self.cx.project)["guard"].clone();
        let previous = guard["command"].clone();
        let same = previous == command.as_str();
        if same && self.supervisor.guard_counts(&self.cx.project, &guard) {
            return self.qrefuse(
                verb,
                "unchanged",
                "that command is already the approved guard",
                &digest,
            );
        }
        let raw_act = build_raw_act(verb, &json!({"command": command}));
        let because = json!({"code": "human-only", "label": "A command the runtime executes is the user's to set", "rule": "ADR-0133 decision 1"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = raw_act.clone();
        draft.queue = json!({"kind": "guard", "command": command, "previous": previous});
        let text = head(&text_arg(args, "reason"), 500);
        let text = if text.is_empty() {
            "Approve the command; a non-zero exit holds the queue".into()
        } else {
            text
        };
        draft.recommendation = json!({"actionId": "approve", "text": text});
        draft.act = json!({"type": "queue", "what": "guard"});
        let mut key = json!({"command": command, "previous": previous});
        if same {
            // Its approval counts no longer, and the card of that one is settled.
            key["lapsed"] = guard["approvedAt"].clone();
        }
        draft.dedupe_key = Some(format!("queue-guard:{}", digest_args(&key)));
        let reason =
            "the guard command is the user's to set — the card shows it in full (ADR-0133)";
        self.qcard(verb, draft, reason, &digest, &raw_act["summary"])
    }

    /// Shadow proposes, a hold refuses, the ledger comes first, then `act`.
    fn slowing(
        &self,
        verb: &str,
        digest: Option<&str>,
        would: &str,
        act: impl FnOnce() -> Result<String, (&'static str, String)>,
    ) -> String {
        let extra = |id: Option<&str>| {
            let mut out = json!({});
            if let Some(digest) = digest {
                out["argsDigest"] = digest.into();
            }
            if let Some(id) = id {
                out["id"] = id.into();
            }
            out
        };
        let state = self.state();
        if crate::control::category_mode(&state, "posture") != "autonomous" {
            return self.qnote(verb, "propose", "shadow", would, extra(None));
        }
        if let Some(h) = self.act_hold() {
            return self.qnote(verb, "refuse", h.code, h.reason, extra(None));
        }
        let id = new_id();
        if !self.intent(&id, verb, None, &extra(None)) {
            return self.qnote(verb, "refuse", "ledger", UNWRITTEN, extra(None));
        }
        match act() {
            Ok(done) => self.qnote(verb, "act", "allowed", &done, extra(Some(&id))),
            Err((code, why)) => self.qnote(verb, "refuse", code, &why, extra(Some(&id))),
        }
    }

    pub(super) fn lower_cap(&self, args: &Value) -> String {
        let verb = "lower_cap";
        let reason = head(&trimmed_arg(args, "reason"), MAX_HOLD_REASON_CHARS);
        let mut digested = json!({});
        if let Some(to) = args.get("to") {
            digested["to"] = to.clone();
        }
        digested["reason"] = reason.clone().into();
        let digest = digest_args(&digested);
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        if reason.is_empty() {
            return self.qrefuse(
                verb,
                "reason",
                "say what the alarm is — the ledger and the workspace show it",
                &digest,
            );
        }
        let current = effective_cap(&self.supervisor.read_queue(&self.cx.project));
        let to = args["to"]
            .as_f64()
            .filter(|t| t.fract() == 0.0 && *t >= 0.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let Some(to) = to.map(|t| t as u64) else {
            return self.qrefuse(verb, "cap", "the cap is a whole number, 0 or more", &digest);
        };
        if to >= current {
            let why = format!("the cap is {current}; you may lower it, never raise it");
            return self.qrefuse(verb, "raise-refused", &why, &digest);
        }
        let would = format!("would lower the cap from {current} to {to}: {reason}");
        self.slowing(verb, Some(&digest), &would, || {
            self.supervisor
                .lower_cap(&self.cx.project, to, &reason)
                .map(|(from, to)| format!("lowered the cap from {from} to {to}: {reason} — restore it with restore_cap when the alarm ends"))
                .map_err(|e| ("cap", e))
        })
    }

    /// Restoring raises the cap back, so it is held to the rules lowering it
    /// is: not in shadow, when off or under a hold.
    pub(super) fn restore_cap(&self) -> String {
        let verb = "restore_cap";
        let q = self.supervisor.read_queue(&self.cx.project);
        if q["capLowered"].is_null() {
            let why = "the cap is not lowered — nothing to restore";
            return self.qnote(verb, "refuse", "not-lowered", why, json!({}));
        }
        if self.state()["mode"] == "off" {
            return self.qnote(verb, "refuse", "off", "the supervisor is off", json!({}));
        }
        let would = format!(
            "would restore the cap to the user's {}",
            crate::util::show(&q["cap"])
        );
        self.slowing(verb, None, &would, || {
            self.supervisor
                .restore_cap(&self.cx.project)
                .map(|cap| format!("restored the cap to the user's {cap}"))
                .map_err(|e| ("not-lowered", e))
        })
    }

    pub(super) fn hold_queue_entry(&self, args: &Value) -> String {
        let verb = "hold_queue_entry";
        let id = trimmed_arg(args, "id");
        let reason = head(&trimmed_arg(args, "reason"), MAX_HOLD_REASON_CHARS);
        let digest = digest_args(&json!({"id": id, "reason": reason}));
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        if reason.is_empty() {
            return self.qrefuse(
                verb,
                "reason",
                "a hold needs a reason — the user reads it in the workspace",
                &digest,
            );
        }
        let would = format!("would hold \"{id}\": {reason}");
        self.slowing(verb, Some(&digest), &would, || {
            self.supervisor
                .hold_entry(&self.cx.project, &id, &reason)
                .map(|()| format!("held \"{id}\": {reason} — the user releases it"))
                .map_err(|e| ("no-entry", e))
        })
    }

    pub(super) fn hold_merge(&self, args: &Value) -> String {
        let verb = "hold_merge";
        let branch = trimmed_arg(args, "branch");
        let reason = head(&trimmed_arg(args, "reason"), MAX_BRANCH_HOLD_REASON_CHARS);
        let digest = digest_args(&json!({"branch": branch, "reason": reason}));
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        if reason.is_empty() {
            return self.qrefuse(
                verb,
                "reason",
                "a hold needs a reason — the user reads it in the workspace",
                &digest,
            );
        }
        let would = format!("would hold \"{branch}\" out of the standing merge: {reason}");
        self.slowing(verb, Some(&digest), &would, || {
            self.supervisor
                .hold_branch(&self.cx.project, &branch, &reason)
                .map(|()| format!("held \"{branch}\" out of the standing merge: {reason} — release it with release_merge, or the user does"))
                .map_err(|e| ("no-hold", e))
        })
    }

    pub(super) fn release_merge(&self, args: &Value) -> String {
        let verb = "release_merge";
        let branch = trimmed_arg(args, "branch");
        let digest = digest_args(&json!({"branch": branch}));
        if self.state()["mode"] == "off" {
            return self.qrefuse(verb, "off", "the supervisor is off", &digest);
        }
        let would = format!("would release your hold on \"{branch}\"");
        self.slowing(verb, Some(&digest), &would, || {
            self.supervisor
                .release_own_hold(&self.cx.project, &branch)
                .map(|()| format!("released your hold on \"{branch}\" — a hold window, a failed gate or a skipped check still keeps it out"))
                .map_err(|e| ("not-yours", e))
        })
    }
}
