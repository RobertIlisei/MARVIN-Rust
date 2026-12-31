//! The `/api/supervisor` routes, as `body + token -> Reply`. The app adds
//! the client header check to every POST. Each route wants the capability
//! token, and no answer carries it.

use std::sync::Arc;

use marvin_base::paths::is_safe_project_dir;
use marvin_base::{js, json};
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::machine::Limits;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::secrets::contains_secret_shape;
use marvin_turns::answer::{Hand, NOT_THE_USER};
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::control::TOKEN_REFUSAL;
use crate::inbox::{Draft, build_raw_act};
use crate::merge::check_merge_proposal;
use crate::messages::{
    MAX_IMAGE_BYTES, MAX_IMAGES_PER_MESSAGE, MAX_USER_MESSAGE_CHARS, parse_images,
};
use crate::perform::Hands;
use crate::queue::guard_command_error;
use crate::reminders::Reminders;
use crate::rights;
use crate::status::{stats, suggested_bar};
use crate::util::{str_of, too_long};
use crate::view::LedgerQuery;
use crate::web::Sources;

type Step = Result<Reply, Box<Reply>>;

const STATES: [&str; 5] = ["open", "resolved", "dismissed", "superseded", "all"];
const DECISIONS: [&str; 5] = ["propose", "act", "escalate", "refuse", "drop"];
/// A long text is refused by its own limit, with its length, and not here.
/// Room for the text of one file.
const MAX_GRANT_BODY: usize = 256 * 1024;
const MAX_TEXT_BODY: usize = 512 * 1024;
const MAX_MESSAGE_BODY: usize =
    MAX_TEXT_BODY + MAX_IMAGES_PER_MESSAGE * ((MAX_IMAGE_BYTES * 4).div_ceil(3) + 4);

fn answer(step: Step) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

fn refuse<T>(status: u16, error: &str) -> Result<T, Box<Reply>> {
    if error == NOT_THE_USER {
        let body = json!({"error": error, "code": "user-only"});
        return Err(Box::new(Reply::json(status, &body)));
    }
    Err(Box::new(Reply::error(status, error)))
}

fn fresh(value: &Value) -> Reply {
    Reply::ok(value).header("cache-control", "no-store")
}

/// The JSON body of a POST, at most `most` long.
fn parsed(body: &[u8], most: usize) -> Result<Value, Box<Reply>> {
    let raw = String::from_utf8_lossy(body);
    if js::len(&raw) > most {
        return refuse(413, "body too large");
    }
    match json::parse(&raw) {
        None => refuse(400, "invalid JSON body"),
        Some(Value::Null) => Err(Box::new(Reply::thrown())),
        Some(v) => Ok(v),
    }
}

fn field(body: &Value, key: &str) -> String {
    body[key].as_str().map_or("", js::trim).to_string()
}

/// The listed act the body names, "" for one the route does not know, or the
/// refusal when it is the user's alone and this is not their hand.
fn act_of(route: &str, action: &str, hand: Hand) -> Result<&'static str, Box<Reply>> {
    let Some(right) = rights::of(route, action) else {
        return Ok("");
    };
    match right.check(hand, false) {
        Ok(()) => Ok(right.action),
        Err(why) => refuse(403, why),
    }
}

fn project_of(value: Option<&str>) -> Result<String, Box<Reply>> {
    let project = value.map_or("", js::trim).to_string();
    if !is_safe_project_dir(&project) {
        return refuse(400, "invalid projectId");
    }
    Ok(project)
}

/// The zone the machine is in, as `Intl` names it.
fn time_zone() -> String {
    std::env::var("TZ")
        .ok()
        .filter(|z| !z.is_empty())
        .or_else(|| {
            let link = std::fs::read_link("/etc/localtime").ok()?;
            let text = link.to_string_lossy().into_owned();
            text.split_once("zoneinfo/").map(|(_, z)| z.to_string())
        })
        .unwrap_or_else(|| "UTC".into())
}

impl Supervisor {
    fn authorised(&self, token: Option<&str>) -> Result<(), Box<Reply>> {
        if self.followups.supervisor.verify_token(token) {
            Ok(())
        } else {
            refuse(403, TOKEN_REFUSAL)
        }
    }

    fn known_work_dir(&self, project: &str) -> Result<String, Box<Reply>> {
        match self.work_dir(project) {
            Some(dir) => Ok(dir),
            None => refuse(404, marvin_base::projects::UNKNOWN_PROJECT),
        }
    }

    fn state_and_status(&self, state: Value) -> Value {
        let mut status = self.status(&state);
        status["answersFor"] = self.answers_for(str_of(&state, "projectId")).into();
        json!({"state": state, "status": status})
    }

    /// `GET /api/supervisor`.
    pub fn status_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = query.get("projectId").map_or("", js::trim);
            if project.is_empty() {
                return refuse(400, "projectId is required");
            }
            self.loops.ensure();
            Ok(fresh(&self.state_and_status(self.state(project))))
        })())
    }

    /// `POST /api/supervisor`.
    pub fn status_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            let body = parsed(body, MAX_TEXT_BODY)?;
            self.loops.ensure();
            match self.apply_action_by(&body, token, hand) {
                Ok(state) => Ok(Reply::ok(&self.state_and_status(state))),
                Err((status, error)) => refuse(status, &error),
            }
        })())
    }

    /// `GET /api/supervisor/stats`.
    pub fn stats_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let entries = self.followups.ledger.read(&project, None, None);
            Ok(fresh(
                &json!({"stats": stats(&entries), "suggestedBar": suggested_bar()}),
            ))
        })())
    }

    /// `GET /api/supervisor/ledger`.
    pub fn ledger_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let set = |v: Option<&str>| {
                v.map(js::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            };
            let session = set(query.get("sessionId").or_else(|| query.get("tab")));
            let decision = set(query.get("decision"));
            if decision.as_deref().is_some_and(|d| !DECISIONS.contains(&d)) {
                return refuse(
                    400,
                    "decision must be propose, act, escalate, refuse or drop",
                );
            }
            let n = js::number(query.get("limit").unwrap_or("50"));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let limit = if n.is_finite() {
                n.trunc().clamp(1.0, 500.0) as usize
            } else {
                50
            };
            let before = query
                .get("before")
                .filter(|b| !b.is_empty())
                .map(js::number)
                .filter(|n| n.is_finite());
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let before = before.map(|n| n.trunc().max(0.0) as u64);
            let view = self.ground_view(&project, &self.work_dir(&project).unwrap_or_default());
            let page = LedgerQuery {
                before,
                limit,
                session: session.as_deref(),
                decision: decision.as_deref(),
            };
            Ok(fresh(&self.project_ledger(&project, &page, &view)))
        })())
    }

    /// `POST /api/supervisor/reveal`.
    pub fn reveal_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 2 * 1024)?;
            let project = field(&body, "projectId");
            let ledger = field(&body, "ledgerId");
            act_of("/reveal", "", hand)?;
            if !is_safe_project_dir(&project) {
                return refuse(400, "invalid projectId");
            }
            if ledger.is_empty() || js::len(&ledger) > 100 {
                return refuse(400, "ledgerId required");
            }
            match self.reveal_proposal(&project, &ledger) {
                Ok(()) => Ok(Reply::ok(&json!({"ok": true}))),
                Err((status, error)) => refuse(status, &error),
            }
        })())
    }

    /// `GET /api/supervisor/follows`.
    pub fn follows_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let all = self.list_follows(&project, None, None);
            let ended: Vec<&Value> = all.iter().filter(|f| f["state"] == "ended").collect();
            let shown = all
                .iter()
                .filter(|f| f["state"] == "open")
                .chain(ended[ended.len().saturating_sub(20)..].iter().copied());
            let follows: Vec<Value> = shown
                .map(|f| {
                    let mut f = f.clone();
                    f["tabTitle"] = self.tab_title(&project, str_of(&f, "sessionId"));
                    f
                })
                .collect();
            Ok(fresh(&json!({"follows": follows})))
        })())
    }

    /// `POST /api/supervisor/follows`.
    pub fn follows_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            if act_of("/follows", str_of(&body, "action"), hand)? != "stop" {
                return refuse(400, "action must be \"stop\"");
            }
            let id = field(&body, "id");
            let Some(current) = (!id.is_empty())
                .then(|| self.get_follow(&project, &id))
                .flatten()
            else {
                return refuse(404, "no follow with that id");
            };
            let Some(ended) = self.end_follow(&project, &id, hand.name()) else {
                return refuse(409, "the follow has already ended");
            };
            self.followups.ledger.append(
                &project,
                &json!({"kind": "control", "verb": "follow.stop", "by": hand.name(), "tab": current["sessionId"],
                    "wakeId": null, "reason": format!("{}: stopped following the tab", hand.name()),
                    "reasonCode": "follow-stop", "argSummary": format!("follow {id}")}),
            );
            Ok(Reply::ok(&json!({"follow": ended})))
        })())
    }

    /// `GET /api/supervisor/notes`: what the supervisor keeps for itself.
    pub fn notes_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            Ok(fresh(&self.notes_view(&project)))
        })())
    }

    /// `POST /api/supervisor/notes`: the user edits or deletes one.
    pub fn notes_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, MAX_TEXT_BODY)?;
            let project = project_of(body["projectId"].as_str())?;
            let name = field(&body, "name");
            let action = act_of("/notes", str_of(&body, "action"), hand)?;
            let done = match action {
                "write" => self
                    .write_note(&project, &name, str_of(&body, "text"), hand.name())
                    .map(|_| ()),
                "delete" => self.delete_note(&project, &name),
                _ => return refuse(400, "action must be \"write\" or \"delete\""),
            };
            if let Err((status, why)) = done {
                return refuse(status, &why);
            }
            self.followups.ledger.append(
                &project,
                &json!({"kind": "control", "verb": format!("notes.{action}"), "by": hand.name(), "tab": null,
                    "wakeId": null, "reason": format!("{}: changed the supervisor's notes", hand.name()),
                    "reasonCode": "note", "argSummary": format!("{action} {name}")}),
            );
            Ok(Reply::ok(&self.notes_view(&project)))
        })())
    }

    /// Cards whose question or confirm is gone.
    pub fn expire_stale(&self, project: &str) {
        let Some(engine) = self.engine() else { return };
        for item in self.open_inbox(project) {
            let card = &item["linkedConfirm"];
            if !card.is_object() {
                continue;
            }
            let (turn, tool_use) = (str_of(card, "turnId"), str_of(card, "toolUseId"));
            if engine.confirms.raised(turn, tool_use).is_none() {
                self.resolve_inbox_for_confirm(project, tool_use, false);
            }
        }
    }

    /// `GET /api/supervisor/inbox`.
    pub fn inbox_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let state = query
                .get("state")
                .map(js::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("open");
            if !STATES.contains(&state) {
                return refuse(
                    400,
                    "state must be open, resolved, dismissed, superseded or all",
                );
            }
            let work_dir = self.known_work_dir(&project)?;
            self.expire_stale(&project);
            let all = self.list_inbox(&project);
            let view = self.ground_view(&project, &work_dir);
            let id = query.get("id").filter(|id| !id.is_empty());
            let whole = query.get("whole") == Some("1");
            let items: Vec<Value> = all
                .iter()
                .filter(|i| state == "all" || i["state"] == state)
                .filter(|i| id.is_none_or(|id| i["id"] == id))
                .map(|i| {
                    if whole {
                        self.project_inbox_item(i, &view, &all)
                    } else {
                        self.short_inbox_item(i, &view, &all)
                    }
                })
                .collect();
            Ok(fresh(&json!({"items": items})))
        })())
    }

    /// `POST /api/supervisor/inbox`: the user's click on a card.
    pub async fn inbox_post(
        self: &Arc<Self>,
        token: Option<&str>,
        hand: Hand,
        body: &[u8],
    ) -> Reply {
        let step: Result<_, Box<Reply>> = (|| {
            self.authorised(token)?;
            let body = parsed(body, MAX_TEXT_BODY)?;
            let project = project_of(body["projectId"].as_str())?;
            let id = field(&body, "id");
            let action = field(&body, "actionId");
            if id.is_empty() || js::len(&id) > 100 || action.is_empty() || js::len(&action) > 40 {
                return refuse(400, "id and actionId are required");
            }
            if body.get("edits").is_some_and(|e| !e.is_object()) {
                return refuse(400, "edits must be an object");
            }
            let digest = match &body["digest"] {
                Value::Null => None,
                Value::String(d) if !d.is_empty() && js::len(d) <= 100 => Some(d.clone()),
                _ => return refuse(400, "digest must be the one of the card's rawAct"),
            };
            act_of("/inbox", &action, hand)?;
            let work_dir = self.known_work_dir(&project)?;
            let edits = body
                .get("edits")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            Ok((project, work_dir, id, digest, action, edits))
        })();
        let (project, work_dir, id, digest, action, edits) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        self.loops.ensure();
        let hands = Hands {
            supervisor: self.clone(),
            project: project.clone(),
            work_dir: work_dir.clone(),
            token: token.map(str::to_string),
            hand,
            under: None,
        };
        match self
            .act_on_state(&project, &id, digest.as_deref(), &action, &edits, &hands)
            .await
        {
            Err(f) => {
                let mut out = json!({"error": f.error});
                if f.code.as_deref() == Some("changed")
                    && let Some(item) = self.inbox_item(&project, &id)
                {
                    let all = self.list_inbox(&project);
                    let view = self.ground_view(&project, &work_dir);
                    out["item"] = self.short_inbox_item(&item, &view, &all);
                }
                if let Some(code) = f.code.filter(|c| !c.is_empty()) {
                    out["code"] = code.into();
                }
                Reply::json(f.status, &out)
            }
            Ok(acted) => {
                let all = self.list_inbox(&project);
                let view = self.ground_view(&project, &work_dir);
                let mut outcome = json!({});
                if let Some(message) = acted.message.filter(|m| !m.is_empty()) {
                    outcome["message"] = message.into();
                }
                if let Some(session) = acted.session {
                    outcome["marvinSessionId"] = session.into();
                }
                Reply::ok(&json!({"ok": true,
                    "item": self.short_inbox_item(&acted.item, &view, &all), "outcome": outcome}))
            }
        }
    }

    /// `GET /api/supervisor/message`.
    pub fn message_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let messages: Vec<Value> = self
                .list_messages(&project, Some(100))
                .into_iter()
                .map(|mut m| {
                    let attached = m.get_mut("attachments").and_then(Value::as_array_mut);
                    for a in attached.into_iter().flatten() {
                        a["path"] = self
                            .attachment_path(&project, a)
                            .map_or(Value::Null, |p| p.to_string_lossy().into_owned().into());
                    }
                    m
                })
                .collect();
            Ok(fresh(&json!({"messages": messages})))
        })())
    }

    /// `POST /api/supervisor/message`.
    pub fn message_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            act_of("/message", "", hand)?;
            if body.len() > MAX_MESSAGE_BODY {
                return refuse(413, "body too large");
            }
            let body = match json::parse(&String::from_utf8_lossy(body)) {
                None => return refuse(400, "invalid JSON body"),
                Some(Value::Null) => return Err(Box::new(Reply::thrown())),
                Some(v) => v,
            };
            let project = project_of(body["projectId"].as_str())?;
            let images = match parse_images(body.get("images")) {
                Ok(images) => images,
                Err((status, error)) => return refuse(status, &error),
            };
            let text = field(&body, "text");
            if let Some(why) = too_long("the message", &text, MAX_USER_MESSAGE_CHARS) {
                return refuse(400, &why);
            }
            if text.is_empty() && images.is_empty() {
                return refuse(
                    400,
                    &format!(
                        "text must be 1–{MAX_USER_MESSAGE_CHARS} characters, or empty beside an image"
                    ),
                );
            }
            if contains_secret_shape(&text) {
                return refuse(
                    400,
                    "the message carries a secret-shaped string — it was not sent",
                );
            }
            let seen: Vec<&str> = body["imageText"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let seen = js::slice_to(&seen.join("\n"), 64_000);
            if !seen.is_empty() && contains_secret_shape(&seen) {
                return refuse(
                    400,
                    "an attached image appears to show a secret — it was not sent",
                );
            }
            if self.state(&project)["mode"] == "off" {
                return refuse(409, "the supervisor is off — start it first");
            }
            self.loops.ensure();
            let Ok(message) = self.add_message_from(&project, &text, &images, hand) else {
                return Err(Box::new(Reply::thrown()));
            };
            let bytes: usize = images.iter().map(|i| i.data.len()).sum();
            let id = str_of(&message, "id");
            let with_images = if images.is_empty() {
                String::new()
            } else {
                format!(
                    " · {} image{}, {} KB",
                    images.len(),
                    if images.len() == 1 { "" } else { "s" },
                    (bytes + 512) / 1024
                )
            };
            self.followups.ledger.append(
                &project,
                &json!({"kind": "message", "verb": "message", "by": hand.name(), "tab": null, "wakeId": null,
                    "reason": format!("{}: wrote to the supervisor", hand.name()), "reasonCode": "user-message",
                    "argSummary": format!("message {id}{with_images}")}),
            );
            self.loops.note_user_message(&project, id);
            let mut reply = json!({"id": id, "at": message["at"]});
            if self.stopped(&project).is_some() {
                reply["held"] = true.into();
                reply["notice"] = "The emergency stop is on. Your message is kept; the supervisor answers it after you release the stop.".into();
            }
            Ok(Reply::ok(&reply))
        })())
    }

    /// `GET /api/supervisor/queue`.
    pub fn queue_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(fresh(&self.queue_view(&project)))
        })())
    }

    /// A card the user writes to themselves.
    fn own_card(&self, project: &str, draft: Draft) -> Result<Reply, Box<Reply>> {
        match self.add_inbox_item(project, draft) {
            Ok(item) => Ok(Reply::ok(&json!({"ok": true, "itemId": item["id"]}))),
            Err(_) => Err(Box::new(Reply::thrown())),
        }
    }

    fn mode_at_creation(&self, project: &str) -> &'static str {
        if self.state(project)["mode"] == "autonomous" {
            "autonomous"
        } else {
            "shadow"
        }
    }

    /// `GET /api/supervisor/pull` (ADR-0139).
    pub fn pull_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let work_dir = self.known_work_dir(&project)?;
            Ok(fresh(&self.pull_view(&project, &work_dir)))
        })())
    }

    /// `POST /api/supervisor/pull`.
    pub fn pull_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 80 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            let act = act_of("/pull", str_of(&body, "action"), hand)?;
            let work_dir = self.known_work_dir(&project)?;
            self.loops.ensure_queue_opener();
            let id = field(&body, "id");
            let reason = field(&body, "reason");
            let words = |key: &str| -> Vec<String> {
                body[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|w| w.as_str().unwrap_or_default().to_string())
                    .collect()
            };
            let done = match act {
                action @ ("set" | "reload") => {
                    let policy = (action == "set").then_some(&body["policy"]);
                    self.set_pull_policy(&project, &work_dir, policy)
                        .map(drop)
                        .map_err(|why| (400, why))
                }
                "off" => self
                    .pull_off(&project, hand.name())
                    .map_err(|why| (500, why)),
                "ready" => {
                    let reason = if reason.is_empty() {
                        "marked by hand"
                    } else {
                        &reason
                    };
                    self.mark_ready(
                        &project,
                        &work_dir,
                        crate::pull::OWNER,
                        &id,
                        words("needs"),
                        words("tags"),
                        reason,
                        &json!([]),
                    )
                    .map(drop)
                    .map_err(|(_, why)| (409, why))
                }
                "unready" => match self.unmark(&project, &work_dir, hand.name(), &id, &reason) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err((404, format!("\"{id}\" is not marked ready"))),
                    Err(why) => Err((500, why)),
                },
                _ => return refuse(400, "action must be set, reload, off, ready or unready"),
            };
            match done {
                Ok(()) => Ok(Reply::ok(&self.pull_view(&project, &work_dir))),
                Err((status, why)) => refuse(status, &why),
            }
        })())
    }

    /// `GET /api/supervisor/templates`; `path` names a file to read before it
    /// is approved.
    pub fn templates_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let work_dir = self.known_work_dir(&project)?;
            let path = query.get("path").filter(|p| !p.is_empty());
            Ok(fresh(&self.templates_view(&project, &work_dir, path)))
        })())
    }

    /// `POST /api/supervisor/templates`.
    pub fn templates_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 8 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            let act = act_of("/templates", str_of(&body, "action"), hand)?;
            let work_dir = self.known_work_dir(&project)?;
            let field = |key: &str| field(&body, key);
            let done = match act {
                "approve" => self.approve_text(
                    &project,
                    &work_dir,
                    &field("name"),
                    &field("path"),
                    &field("kind"),
                    &field("digest"),
                ),
                "remove" => self.remove_text(&project, &field("name")),
                _ => return refuse(400, "action must be approve or remove"),
            };
            match done {
                Ok(()) => Ok(Reply::ok(&self.templates_view(&project, &work_dir, None))),
                Err((status, why)) => refuse(status, &why),
            }
        })())
    }

    /// `POST /api/supervisor/queue`.
    pub fn queue_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 8 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            self.loops.ensure_queue_opener();
            let id = field(&body, "id");
            match act_of("/queue", str_of(&body, "action"), hand)? {
                "cap" => {
                    if let Err(why) = self.set_user_cap(&project, body.get("cap"), hand) {
                        let status = if why == NOT_THE_USER { 403 } else { 400 };
                        return refuse(status, &why);
                    }
                }
                action @ ("working" | "kind-limit") => {
                    let name = field(&body, "kind");
                    let name = (action == "kind-limit").then_some(name.as_str());
                    let right = rights::of("/queue", action);
                    let limit = body.get("limit");
                    if let Some(right) = right
                        && let Err((status, why)) =
                            self.set_place_limit(&project, name, limit, hand, right)
                    {
                        return refuse(status, &why);
                    }
                }
                "restore-cap" => {
                    if let Err(why) = self.restore_cap(&project) {
                        return refuse(409, &why);
                    }
                }
                "release" => {
                    if id.is_empty() || !self.release_entry(&project, &id) {
                        return refuse(404, &format!("no held or failed entry \"{id}\""));
                    }
                }
                "remove" => {
                    if id.is_empty() || !self.remove_entry(&project, &id) {
                        return refuse(404, &format!("no entry \"{id}\" that can be removed"));
                    }
                }
                "propose-guard" => {
                    if let Some(why) = guard_command_error(body.get("command")) {
                        return refuse(400, &why);
                    }
                    let command = field(&body, "command");
                    let guard = self.read_queue(&project)["guard"].clone();
                    let previous = guard["command"].clone();
                    if previous == command.as_str() && self.guard_counts(&project, &guard) {
                        return refuse(409, "that command is already the approved guard");
                    }
                    let because = json!({"code": "human-only", "label": "A command the runtime executes is the user's to set", "rule": "ADR-0133 decision 1"});
                    let mut draft =
                        Draft::new(None, "queue", because, self.mode_at_creation(&project));
                    draft.raw_act = build_raw_act("propose_guard", &json!({"command": command}));
                    draft.queue =
                        json!({"kind": "guard", "command": command, "previous": previous});
                    draft.recommendation = json!({"actionId": "approve",
                        "text": "You wrote this command; approve it here to set it."});
                    draft.act = json!({"type": "queue", "what": "guard"});
                    draft.dedupe_key = Some(format!(
                        "queue-guard:{}",
                        digest_args(
                            &json!({"command": command, "previous": previous, "at": self.now_ms()})
                        )
                    ));
                    return self.own_card(&project, draft);
                }
                _ => {
                    return refuse(
                        400,
                        "action must be cap, working, kind-limit, restore-cap, release, remove or propose-guard",
                    );
                }
            }
            Ok(Reply::ok(
                &json!({"ok": true, "queue": self.queue_view(&project)}),
            ))
        })())
    }

    /// `GET /api/supervisor/mandates`.
    pub fn mandates_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(fresh(&self.mandates_view(&project)))
        })())
    }

    /// `POST /api/supervisor/mandates`: asks for one, or takes one back.
    pub fn mandates_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 8 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            let action = act_of("/mandates", str_of(&body, "action"), hand)?;
            match self.mandate_action(&project, action, &body, hand) {
                Ok(said) => Ok(Reply::ok(&said)),
                Err((status, why)) => refuse(status, &why),
            }
        })())
    }

    /// `GET /api/supervisor/decided`.
    pub fn decided_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            let all = self.decided(&project, crate::decided::MAX_SHOWN);
            Ok(fresh(&json!({"decided": all})))
        })())
    }

    /// `POST /api/supervisor/decided`: the user takes one back.
    pub async fn decided_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        let step: Result<_, Box<Reply>> = (|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            if act_of("/decided", str_of(&body, "action"), hand)?.is_empty() {
                return refuse(400, "action must be undo");
            }
            Ok((project, field(&body, "id")))
        })();
        let (project, id) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        match self.undo_decided(&project, &id, hand).await {
            Ok(done) => Reply::ok(&json!({"ok": true, "message": done})),
            Err((status, why)) => Reply::error(status, &why),
        }
    }

    /// `GET /api/supervisor/grants`.
    pub fn grants_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            Ok(fresh(&self.grants_view(&project)))
        })())
    }

    /// `POST /api/supervisor/grants`: `propose` raises the card, never gives.
    pub fn grants_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, MAX_GRANT_BODY)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            let action = act_of("/grants", str_of(&body, "action"), hand)?;
            match self.grant_action(&project, action, &body, hand) {
                Ok(said) => Ok(Reply::ok(&said)),
                Err((status, why)) => refuse(status, &why),
            }
        })())
    }

    /// `GET /api/supervisor/machine`: one set of limits for the whole Mac.
    pub fn machine_get(&self, token: Option<&str>, _: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            Ok(fresh(&self.machine_view()))
        })())
    }

    /// `POST /api/supervisor/machine`: all the limits, those left out are none.
    pub fn machine_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            act_of("/machine", "", hand)?;
            if !body["limits"].is_object() {
                return refuse(400, "limits is missing");
            }
            let limits = match Limits::read(&body["limits"]) {
                Ok(limits) => limits,
                Err(why) => return refuse(400, &why),
            };
            if let Err(why) = self.followups.machine.set_limits(&limits) {
                return refuse(500, &why);
            }
            Ok(Reply::ok(&self.machine_view()))
        })())
    }

    /// `GET /api/supervisor/reminders`: when what waits is said again.
    pub fn reminders_get(&self, token: Option<&str>, _: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            Ok(fresh(&json!({"reminders": self.reminders().to_json()})))
        })())
    }

    /// `POST /api/supervisor/reminders`.
    pub fn reminders_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            act_of("/reminders", "", hand)?;
            let reminders = match Reminders::read(&body["reminders"]) {
                Ok(reminders) => reminders,
                Err(why) => return refuse(400, &why),
            };
            if let Err(why) = self.set_reminders(&reminders) {
                return refuse(500, &why);
            }
            Ok(Reply::ok(&json!({"reminders": reminders.to_json()})))
        })())
    }

    /// `GET /api/supervisor/web`: the sites a web helper may read.
    pub fn web_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(fresh(&self.web_view(&project)))
        })())
    }

    /// `POST /api/supervisor/web`: the whole list; an empty one is no helper.
    pub fn web_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 16 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            act_of("/web", "", hand)?;
            let sources = match Sources::read(&body["sources"]) {
                Ok(sources) => sources,
                Err(why) => return refuse(400, &why),
            };
            if let Err(why) = self.set_web_sources(&project, &sources) {
                return refuse(500, &why);
            }
            Ok(Reply::ok(&self.web_view(&project)))
        })())
    }

    /// `GET /api/supervisor/report`: the status page and the daily reports.
    pub async fn report_get(
        self: &std::sync::Arc<Self>,
        token: Option<&str>,
        query: &Query,
    ) -> Reply {
        let project = (|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(project)
        })();
        match project {
            Ok(project) => fresh(&self.report_view(&project).await),
            Err(refused) => answer(Err(refused)),
        }
    }

    /// `POST /api/supervisor/report`: when the daily report comes, or never.
    pub fn report_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            act_of("/report", "", hand)?;
            let Some(at) = body.get("at") else {
                return refuse(400, "at is missing: a time, or null for never");
            };
            match self.set_report_time(&project, at) {
                Ok(()) => Ok(Reply::ok(&json!({"ok": true}))),
                Err(why) => refuse(400, &why),
            }
        })())
    }

    /// `GET /api/supervisor/commands`.
    pub fn commands_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(fresh(&self.commands_view(&project)))
        })())
    }

    /// `POST /api/supervisor/commands`: `propose` raises the card, `run` is the
    /// user's click on an approved one.
    pub fn commands_post(
        self: &std::sync::Arc<Self>,
        token: Option<&str>,
        hand: Hand,
        body: &[u8],
    ) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 16 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            let action = act_of("/commands", str_of(&body, "action"), hand)?;
            // What a run left behind at a restart is told before anything new starts.
            self.loops.ensure();
            match self.command_action(&project, action, &body, hand) {
                Ok(said) => Ok(Reply::ok(&said)),
                Err((status, why)) => refuse(status, &why),
            }
        })())
    }

    /// `GET /api/supervisor/merge`.
    pub fn merge_get(&self, token: Option<&str>, query: &Query) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let project = project_of(query.get("projectId"))?;
            self.known_work_dir(&project)?;
            Ok(fresh(&self.merge_view(&project)))
        })())
    }

    /// `POST /api/supervisor/merge`.
    pub async fn merge_post(&self, token: Option<&str>, hand: Hand, body: &[u8]) -> Reply {
        let step: Result<_, Box<Reply>> = (|| {
            self.authorised(token)?;
            let body = parsed(body, 16 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            let work_dir = self.known_work_dir(&project)?;
            let action = act_of("/merge", str_of(&body, "action"), hand)?;
            Ok((body, action, project, work_dir))
        })();
        let (body, action, project, work_dir) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        self.loops.ensure_merge_runner();
        match action {
            "propose" => return self.propose_merge(&project, &work_dir, &body).await,
            "revoke" => {
                let target = field(&body, "target");
                let ended = if target.is_empty() {
                    self.revoke_merge(&project)
                } else {
                    self.revoke_target(&project, &target)
                };
                if !ended {
                    return Reply::error(409, "there is no authorisation to revoke");
                }
                self.loops.stop_merge(&project);
            }
            "release-hold" => {
                let branch = field(&body, "branch");
                if branch.is_empty() || !self.release_hold_as_user(&project, &branch) {
                    return Reply::error(404, &format!("no hold on \"{branch}\""));
                }
            }
            "priority" => {
                let on = body["on"] != false;
                if let Err(why) = self.set_priority(&project, &field(&body, "branch"), on) {
                    return Reply::error(400, &why);
                }
            }
            "retry" => {
                self.forget_tests(&project);
                self.loops.kick_merge(&project);
            }
            _ => {
                return Reply::error(
                    400,
                    "action must be propose, revoke, release-hold, priority or retry",
                );
            }
        }
        Reply::ok(&json!({"ok": true, "merge": self.merge_view(&project)}))
    }

    async fn propose_merge(&self, project: &str, work_dir: &str, body: &Value) -> Reply {
        let mut raw = json!({});
        for key in [
            "target",
            "gate",
            "holds",
            "validForHours",
            "group",
            "culprit",
            "takes",
            "carries",
        ] {
            if let Some(v) = body.get(key) {
                raw[key] = v.clone();
            }
        }
        if let Some(seconds) = body.get("timeoutSeconds") {
            raw["timeoutMs"] = seconds
                .as_f64()
                .map_or_else(|| seconds.clone(), |s| crate::util::number(s * 1000.0));
        }
        // The card shows each script's text, and the click is for that text.
        for script in body["scripts"].as_array().into_iter().flatten() {
            let path = str_of(script, "path");
            let text = match crate::templates::committed(work_dir, path) {
                Ok(text) => text,
                Err(why) => return Reply::error(400, &why),
            };
            let digest = crate::merge::text_digest(&text);
            let script =
                json!({"path": path, "files": script["files"], "text": text, "digest": digest});
            match raw["scripts"].as_array_mut() {
                Some(all) => all.push(script),
                None => raw["scripts"] = json!([script]),
            }
        }
        let proposal = match check_merge_proposal(&raw) {
            Ok(p) => p,
            Err(why) => return Reply::error(400, &why),
        };
        if let Some(why) = self.merge_collision(project, &proposal) {
            return Reply::error(409, &why);
        }
        let target = str_of(&proposal, "target").to_string();
        let branch = format!("refs/heads/{target}^{{commit}}");
        let git = self.followups.trees.git();
        if !git
            .read_ok(work_dir, &["rev-parse", "--verify", "--quiet", &branch])
            .await
        {
            return Reply::error(
                400,
                &format!("there is no local branch \"{target}\" to merge into"),
            );
        }
        let m = self.read_merge(project);
        let (same, beside): (Vec<_>, Vec<_>) =
            crate::merge::authorisations(&m).partition(|a| a["target"] == proposal["target"]);
        let replaces = same.first().map_or(
            Value::Null,
            |a| json!({"target": a["target"], "gate": a["gate"]}),
        );
        let beside: Vec<&Value> = beside.iter().map(|a| &a["target"]).collect();
        let mut proposal = proposal;
        proposal["timeZone"] = time_zone().into();
        let because = json!({"code": "human-only", "label": "Merging is the user's — a standing authorisation is theirs to give", "rule": "ADR-0134"});
        let mut draft = Draft::new(None, "queue", because, self.mode_at_creation(project));
        draft.raw_act = build_raw_act("propose_merge", &proposal);
        let mut dated = proposal.clone();
        dated["at"] = self.now_ms().into();
        draft.dedupe_key = Some(format!("merge-auth:{}", digest_args(&dated)));
        draft.queue = json!({"kind": "merge", "proposal": proposal, "replaces": replaces,
            "beside": beside});
        draft.recommendation = json!({"actionId": "approve",
            "text": "You wrote this; approve it here to start it. It merges only into the named local branch and never pushes."});
        draft.act = json!({"type": "queue", "what": "merge"});
        answer(self.own_card(project, draft))
    }
}
