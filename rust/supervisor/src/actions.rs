//! `supervisor-inbox-actions.ts`: the user's click on a card.

use marvin_base::js;
use marvin_sessions::posture::{self, Direction};
use marvin_sessions::secrets::contains_secret_shape;
use marvin_trees::seen::Seen;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::inbox::actions_for;
use crate::perform::{Act, Done, Failed, NewTab, Perform, Performed, failed, failed_as};
use crate::send::MAX_SUPERVISOR_MESSAGE_CHARS;
use crate::util::{lock, str_of, too_long};

/// Highest first: an edit of a new tab may only move down.
pub const NEW_TAB_DELEGATIONS: [&str; 3] = ["answer-questions", "observe", "off"];

pub struct Acted {
    pub item: Value,
    pub message: Option<String>,
    pub session: Option<String>,
}

fn as_answers(v: Option<&Value>) -> Option<Map<String, Value>> {
    let map = v?.as_object()?;
    map.values()
        .all(|x| x.is_string() || x.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
        .then(|| map.clone())
}

fn as_other(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v.is_string())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The identity of the start a new-tab card asks for.
pub(crate) fn start_key(item: &Value) -> String {
    if item["act"]["pull"].is_string() {
        return str_of(&item["act"], "requestId").into();
    }
    match str_of(&item["act"], "requestId") {
        "" => format!("card:{}", str_of(item, "id")),
        request => format!("request:{request}"),
    }
}

fn object_of(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn owned(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// A message the user wrote, or why it is not one.
fn edited_text(v: &Value, what: &str) -> Result<String, Failed> {
    if let Some(why) = v
        .as_str()
        .and_then(|t| too_long(what, t, MAX_SUPERVISOR_MESSAGE_CHARS))
    {
        return Err(failed(400, why));
    }
    v.as_str()
        .filter(|t| !js::trim(t).is_empty())
        .map(|t| js::trim(t).to_string())
        .ok_or_else(|| {
            failed(
                400,
                format!("{what} needs 1–{MAX_SUPERVISOR_MESSAGE_CHARS} characters"),
            )
        })
}

/// Marks a card as being acted on, and unmarks it however the act ends.
struct InFlight<'a> {
    supervisor: &'a Supervisor,
    id: String,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        lock(&self.supervisor.in_flight).remove(&self.id);
    }
}

fn busy() -> Failed {
    failed_as(409, "in-flight", "this item is being acted on right now")
}

impl Supervisor {
    async fn perform_item(
        &self,
        project: &str,
        item: &Value,
        action: &str,
        edits: &Value,
        p: &dyn Perform,
    ) -> Performed {
        let act = &item["act"];
        if !act.is_object() {
            return Err(failed(409, "this item carries no act to perform"));
        }
        let text = |key: &str| str_of(act, key).to_string();
        match str_of(act, "type") {
            "answer" => {
                let (answers, other) = if action == "answer-edit" {
                    let answers = as_answers(edits.get("answers"));
                    let other = as_other(edits.get("other"));
                    if answers.is_none() && other.is_empty() {
                        return Err(failed(
                            400,
                            "edits.answers (question text → label) or edits.other is required",
                        ));
                    }
                    (answers.unwrap_or_default(), other)
                } else {
                    (object_of(&act["answers"]), object_of(&act["other"]))
                };
                p.perform(Act::Answer {
                    turn: text("turnId"),
                    tool_use: text("toolUseId"),
                    answers,
                    other,
                })
                .await
            }
            "confirm" => {
                p.perform(Act::Confirm {
                    turn: text("turnId"),
                    tool_use: text("toolUseId"),
                    allow: action != "deny",
                    message: None,
                })
                .await
            }
            "posture" => {
                p.perform(Act::Posture {
                    session: text("sessionId"),
                    patch: act["patch"].clone(),
                })
                .await
            }
            "send" => {
                let original = text("text");
                let message = if action == "edit" {
                    edited_text(&edits["text"], "the message").map_err(|f| Failed {
                        code: Some("text".into()),
                        ..f
                    })?
                } else {
                    original.clone()
                };
                if contains_secret_shape(&message) {
                    return Err(failed_as(
                        400,
                        "secret",
                        "the message carries a secret-shaped string (ADR-0127 §6) — it was not sent",
                    ));
                }
                let edited_by_user = message != original;
                p.perform(Act::Send {
                    session: text("sessionId"),
                    text: message,
                    kind: text("kind"),
                    grounds: act["grounds"].clone(),
                    ledger_id: owned(&item["ledgerId"]),
                    edited_by_user,
                    reopens_scope: act["reopensScope"] == true,
                })
                .await
                .map(|done| Done {
                    edited_by_user,
                    ..done
                })
            }
            "notice" => {
                if contains_secret_shape(&text("text")) {
                    return Err(failed_as(
                        400,
                        "secret",
                        "the notice carries a secret-shaped string (ADR-0127 §6) — it was not posted",
                    ));
                }
                p.perform(Act::Notice {
                    text: text("text"),
                    ttl_hours: act.get("ttlHours").cloned(),
                })
                .await
            }
            "queue" => {
                let card = &item["queue"];
                match str_of(act, "what") {
                    "guard" => {
                        if card["kind"] != "guard" {
                            return Err(failed(409, "this card carries no guard command"));
                        }
                        p.perform(Act::ApproveGuard(str_of(card, "command").into()))
                            .await
                    }
                    "merge" => {
                        if card["kind"] != "merge" {
                            return Err(failed(409, "this card carries no merge authorisation"));
                        }
                        p.perform(Act::ApproveMerge(card["proposal"].clone())).await
                    }
                    "grant" => {
                        if card["kind"] != "grant" {
                            return Err(failed(409, "this card carries no permission"));
                        }
                        p.perform(Act::GiveGrant {
                            proposal: card["proposal"].clone(),
                            card: str_of(item, "id").into(),
                        })
                        .await
                    }
                    "command" => {
                        if card["kind"] != "command" {
                            return Err(failed(409, "this card carries no command"));
                        }
                        p.perform(Act::GiveCommand {
                            proposal: card["proposal"].clone(),
                            card: str_of(item, "id").into(),
                        })
                        .await
                    }
                    "mandate" => {
                        if card["kind"] != "mandate" {
                            return Err(failed(409, "this card carries no mandate"));
                        }
                        p.perform(Act::GiveMandate {
                            proposal: card["proposal"].clone(),
                            card: str_of(item, "id").into(),
                        })
                        .await
                    }
                    _ => {
                        if card["kind"] != "entries" {
                            return Err(failed(409, "this card carries no entries"));
                        }
                        let mut chosen = card["entries"].as_array().cloned().unwrap_or_default();
                        if action == "approve-subset" {
                            let ids: Vec<&str> = edits["ids"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .collect();
                            if ids.is_empty() {
                                return Err(failed(400, "edits.ids names the entries to approve"));
                            }
                            let unknown: Vec<&str> = ids
                                .iter()
                                .copied()
                                .filter(|id| !chosen.iter().any(|e| e["id"] == *id))
                                .collect();
                            if !unknown.is_empty() {
                                return Err(failed(
                                    400,
                                    format!("not on this card: {}", unknown.join(", ")),
                                ));
                            }
                            chosen.retain(|e| ids.contains(&str_of(e, "id")));
                        }
                        p.perform(Act::ApproveEntries(chosen)).await
                    }
                }
            }
            "cancel" => p.perform(Act::Cancel(text("sessionId"))).await,
            "plan" => {
                p.perform(Act::ApprovePlan {
                    session: text("sessionId"),
                    digest: text("digest"),
                })
                .await
            }
            "worktrees" => {
                p.perform(Act::Worktrees {
                    op: text("op"),
                    slugs: act["slugs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(owned)
                        .collect(),
                    push: act["push"] == true,
                    open_merge_request: act["openMergeRequest"] == true,
                    seen: Seen::read(&act["seen"]),
                })
                .await
            }
            "close" => {
                p.perform(Act::Close {
                    session: text("sessionId"),
                    worktree: text("worktree"),
                    seen: Seen::read(&act["seen"]),
                })
                .await
            }
            "guardrail" => {
                if action == "raise-cap" {
                    let cap = &edits["capUsd"];
                    if !cap.is_number() {
                        return Err(failed(400, "edits.capUsd is required"));
                    }
                    p.perform(Act::Cap(cap.clone())).await?;
                }
                p.perform(Act::Resume).await
            }
            "new-tab" => self.perform_new_tab(project, item, action, edits, p).await,
            _ => Err(failed(409, "unknown act")),
        }
    }

    async fn perform_new_tab(
        &self,
        project: &str,
        item: &Value,
        action: &str,
        edits: &Value,
        p: &dyn Perform,
    ) -> Performed {
        let act = &item["act"];
        // What an earlier card of this request opened was taken back.
        let anew = act["tookBack"] == true;
        let used = !anew
            && self.list_inbox(project).iter().any(|i| {
                i["id"] != item["id"]
                    && i["state"] == "resolved"
                    && i["act"]["type"] == "new-tab"
                    && i["act"].get("requestId") == act.get("requestId")
            });
        if used {
            return Err(failed_as(
                409,
                "request-used",
                "that request already opened its tab — one request, one tab",
            ));
        }
        let mut shown_posture = act["posture"].clone();
        if let Some(wanted) = edits.get("posture") {
            let patch = posture::validate_posture_patch(wanted).map_err(|e| failed(400, e))?;
            let lookup = posture::lookup_in(p.model_costs().await);
            let widened: Vec<String> =
                posture::classify_posture_change(&act["posture"], &patch, &lookup)
                    .iter()
                    .filter(|c| c.direction == Direction::Widen)
                    .map(|c| c.text())
                    .collect();
            if !widened.is_empty() {
                return Err(failed_as(
                    409,
                    "widening",
                    format!(
                        "an edit may only narrow the posture shown: {}",
                        widened.join("; ")
                    ),
                ));
            }
            shown_posture = crate::queue::patched_posture(&shown_posture, &patch);
        } else if action == "edit"
            && ["firstMessage", "title", "delegation"]
                .iter()
                .all(|k| edits.get(k).is_none())
        {
            return Err(failed(
                400,
                "an edit changes the first message, the title, the posture or the delegation",
            ));
        }
        let shown = act["delegation"].as_str().unwrap_or("off");
        let rank = |d: &str| NEW_TAB_DELEGATIONS.iter().position(|x| *x == d);
        let mut delegation = shown.to_string();
        if let Some(wanted) = edits.get("delegation") {
            let Some(want) = wanted.as_str().filter(|w| rank(w).is_some()) else {
                return Err(failed(
                    400,
                    format!(
                        "edits.delegation must be one of {}",
                        NEW_TAB_DELEGATIONS.join(", ")
                    ),
                ));
            };
            // A level this does not know counts as `off`: nothing above it.
            if rank(want) < Some(rank(shown).unwrap_or(2)) {
                return Err(failed_as(
                    409,
                    "widening",
                    format!("an edit may only lower the delegation shown ({shown})"),
                ));
            }
            delegation = want.into();
        }
        let proposed = str_of(&item["newTab"], "firstMessage").to_string();
        let first = match edits.get("firstMessage") {
            Some(v) => edited_text(v, "the first message")?,
            None => proposed.clone(),
        };
        if first.is_empty() {
            return Err(failed(409, "the item has no first message"));
        }
        if contains_secret_shape(&first) {
            return Err(failed(
                400,
                "the first message carries a secret-shaped string (ADR-0127 §6)",
            ));
        }
        let title = match edits["title"].as_str() {
            Some(t) => match too_long("the title", js::trim(t), 120) {
                Some(why) => return Err(failed(400, why)),
                None => Some(js::trim(t).to_string()),
            },
            None => owned(&act["title"]),
        };
        let follow = (delegation != "off" && act["follow"].is_object()).then(|| {
            (
                str_of(&act["follow"], "until").to_string(),
                str_of(act, "requestId").to_string(),
            )
        });
        let opened = p
            .perform(Act::OpenTab(Box::new(NewTab {
                key: start_key(item),
                edited_by_user: first != proposed,
                first_message: first,
                title: title.filter(|t| !t.is_empty()),
                posture: shown_posture,
                grounds: act["grounds"].clone(),
                ledger_id: owned(&item["ledgerId"]),
                delegation,
                kind: None,
                follow,
                pull: owned(&act["pull"]),
            })))
            .await?;
        Ok(Done {
            edited_by_user: false,
            ..opened
        })
    }

    /// `actOnInboxItem`.
    pub async fn act_on_item(
        &self,
        project: &str,
        id: &str,
        action_id: &str,
        edits: &Value,
        p: &dyn Perform,
    ) -> Result<Acted, Failed> {
        self.act_on_state(project, id, None, action_id, edits, p)
            .await
    }

    /// `digest`: that of the act the click answers. A card can change while it
    /// is shown, and what was not shown is not consented to.
    pub(crate) async fn act_on_state(
        &self,
        project: &str,
        id: &str,
        digest: Option<&str>,
        action_id: &str,
        edits: &Value,
        p: &dyn Perform,
    ) -> Result<Acted, Failed> {
        let item = self
            .inbox_item(project, id)
            .ok_or_else(|| failed(404, "no inbox item with that id"))?;
        if item["state"] != "open" {
            let by = item["resolvedBy"]
                .as_str()
                .filter(|b| !b.is_empty())
                .map_or_else(String::new, |b| format!(" (by {b})"));
            return Err(failed(
                409,
                format!("the item is already {}{by}", str_of(&item, "state")),
            ));
        }
        if self.inbox_in_flight(id) {
            return Err(busy());
        }
        let offered = actions_for(&item);
        let action = offered
            .iter()
            .find(|a| a["id"] == action_id)
            .ok_or_else(|| {
                let ids: Vec<&str> = offered.iter().map(|a| str_of(a, "id")).collect();
                failed(400, format!("this item offers {}", ids.join(", ")))
            })?;
        // Checked and marked under one lock: two clicks cannot both act.
        if !lock(&self.in_flight).insert(id.to_string()) {
            return Err(busy());
        }
        let flight = InFlight {
            supervisor: self,
            id: id.into(),
        };
        // The card may have been settled or renewed between the read and the mark.
        let item = self
            .inbox_item(project, id)
            .filter(|i| i["state"] == "open")
            .ok_or_else(|| failed(409, "the item was already settled, a moment ago"))?;
        if digest.is_some_and(|d| item["rawAct"]["digest"] != d) {
            let why = "This card changed after the state you answered. Nothing was done. It now shows how it stands.";
            return Err(failed_as(409, "changed", why));
        }
        let by = p.hand().name();
        if action["role"] == "dismiss" {
            let settled = self
                .settle_inbox_item(project, id, "dismissed", by)
                .ok_or_else(|| failed(409, "the item was already settled, a moment ago"))?;
            self.end_follow_for(project, &item, "merge-dismissed");
            self.note_click(project, &item, action, by, None, false);
            if by == "user" {
                self.pair_click(project, &item, false);
            }
            return Ok(Acted {
                item: settled,
                message: None,
                session: None,
            });
        }
        let done = match self.perform_item(project, &item, action_id, edits, p).await {
            Ok(done) => done,
            Err(why) => {
                self.renew_card(project, &item).await;
                // Answered elsewhere while this click was on its way: the card
                // was left open for the click, and nothing else closes it.
                drop(flight);
                self.expire_stale(project);
                return Err(why);
            }
        };
        let settled = self
            .settle_inbox_item(project, id, "resolved", by)
            .or_else(|| self.inbox_item(project, id))
            .unwrap_or_else(|| item.clone());
        self.end_follow_for(project, &item, "merge-settled");
        self.note_click(
            project,
            &item,
            action,
            by,
            done.session.as_deref(),
            done.edited_by_user,
        );
        // What was approved counts from its line on, so what waits for it looks again.
        let waits = match str_of(&item["queue"], "kind") {
            "merge" => Some(("supervisor.merge", "approved")),
            "guard" => Some(("supervisor.queue", "guard")),
            _ => None,
        };
        if let Some((event, change)) = waits {
            self.announce(event, json!({"projectId": project, "change": change}));
        }
        if item["queue"]["kind"] == "mandate" {
            self.loops.control(project, "mandate");
        }
        if by == "user" {
            let consent = action["role"] == "consent";
            self.pair_click(project, &item, consent && !done.edited_by_user);
        }
        Ok(Acted {
            item: settled,
            message: done.message,
            session: done.session,
        })
    }

    fn end_follow_for(&self, project: &str, item: &Value, how: &str) {
        let origin = &item["origin"];
        if origin["kind"] != "follow" || item["act"]["type"] != "worktrees" {
            return;
        }
        self.end_follows(
            project,
            |f| f["id"] == origin["followId"] && f["until"] == "merge-ready",
            how,
        );
    }

    fn note_click(
        &self,
        project: &str,
        item: &Value,
        action: &Value,
        by: &str,
        opened: Option<&str>,
        edited_by_user: bool,
    ) {
        let raw = &item["rawAct"];
        let what = raw["summary"]
            .as_str()
            .unwrap_or_else(|| str_of(item, "kind"));
        let tail = opened.map_or_else(String::new, |s| format!(" (opened tab {s})"));
        let mut line = json!({
            "kind": "inbox",
            "by": by,
            "verb": format!("inbox.{}", str_of(action, "role")),
            "tab": item["sessionId"].as_str().or(opened),
            "wakeId": null,
            "reason": format!("{by}: {} — {what}{tail}", str_of(action, "label")),
            "reasonCode": action["id"],
        });
        if raw.is_object() {
            line["argsDigest"] = raw["digest"].clone();
            line["argSummary"] = raw["summary"].clone();
        }
        line["inboxItemId"] = item["id"].clone();
        if edited_by_user {
            line["editedByUser"] = true.into();
        }
        self.followups.ledger.append(project, &line);
    }
}
