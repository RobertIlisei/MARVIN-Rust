//! The nine `/api/supervisor` routes, as `body + token -> Reply`. The app adds
//! the client header check to every POST. Each route wants the capability
//! token, and no answer carries it.

use std::sync::Arc;

use marvin_base::paths::is_safe_project_dir;
use marvin_base::{js, json};
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::secrets::contains_secret_shape;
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
use crate::status::{stats, suggested_bar};
use crate::util::str_of;
use crate::view::LedgerQuery;

type Step = Result<Reply, Box<Reply>>;

const STATES: [&str; 5] = ["open", "resolved", "dismissed", "superseded", "all"];
const DECISIONS: [&str; 5] = ["propose", "act", "escalate", "refuse", "drop"];
const MAX_MESSAGE_BODY: usize =
    16 * 1024 + MAX_IMAGES_PER_MESSAGE * ((MAX_IMAGE_BYTES * 4).div_ceil(3) + 4);

fn answer(step: Step) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

fn refuse<T>(status: u16, error: &str) -> Result<T, Box<Reply>> {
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
            None => refuse(404, "unknown project"),
        }
    }

    fn state_and_status(&self, state: Value) -> Value {
        let status = self.status(&state);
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
    pub fn status_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        answer((|| {
            let body = parsed(body, 8 * 1024)?;
            self.loops.ensure();
            match self.apply_action(&body, token) {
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
    pub fn reveal_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 2 * 1024)?;
            let project = field(&body, "projectId");
            let ledger = field(&body, "ledgerId");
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
                    f["tabTitle"] = self
                        .meta(&project, str_of(&f, "sessionId"))
                        .and_then(|m| m.get("title").cloned())
                        .unwrap_or(Value::Null);
                    f
                })
                .collect();
            Ok(fresh(&json!({"follows": follows})))
        })())
    }

    /// `POST /api/supervisor/follows`.
    pub fn follows_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 4 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            if body["action"] != "stop" {
                return refuse(400, "action must be \"stop\"");
            }
            let id = field(&body, "id");
            let Some(current) = (!id.is_empty())
                .then(|| self.get_follow(&project, &id))
                .flatten()
            else {
                return refuse(404, "no follow with that id");
            };
            let Some(ended) = self.end_follow(&project, &id, "user") else {
                return refuse(409, "the follow has already ended");
            };
            self.followups.ledger.append(
                &project,
                &json!({"kind": "control", "verb": "follow.stop", "tab": current["sessionId"],
                    "wakeId": null, "reason": "user: stopped following the tab",
                    "reasonCode": "follow-stop", "argSummary": format!("follow {id}")}),
            );
            Ok(Reply::ok(&json!({"follow": ended})))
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
            let items: Vec<Value> = all
                .iter()
                .filter(|i| state == "all" || i["state"] == state)
                .map(|i| self.project_inbox_item(i, &view, &all))
                .collect();
            Ok(fresh(&json!({"items": items})))
        })())
    }

    /// `POST /api/supervisor/inbox`: the user's click on a card.
    pub async fn inbox_post(self: &Arc<Self>, token: Option<&str>, body: &[u8]) -> Reply {
        let step: Result<_, Box<Reply>> = (|| {
            self.authorised(token)?;
            let body = parsed(body, 16 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            let id = field(&body, "id");
            let action = field(&body, "actionId");
            if id.is_empty() || js::len(&id) > 100 || action.is_empty() || js::len(&action) > 40 {
                return refuse(400, "id and actionId are required");
            }
            if body.get("edits").is_some_and(|e| !e.is_object()) {
                return refuse(400, "edits must be an object");
            }
            let work_dir = self.known_work_dir(&project)?;
            let edits = body
                .get("edits")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            Ok((project, work_dir, id, action, edits))
        })();
        let (project, work_dir, id, action, edits) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        self.loops.ensure();
        let hands = Hands {
            supervisor: self.clone(),
            project: project.clone(),
            work_dir: work_dir.clone(),
            token: token.map(str::to_string),
        };
        match self
            .act_on_item(&project, &id, &action, &edits, &hands)
            .await
        {
            Err(f) => {
                let mut out = json!({"error": f.error});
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
                    "item": self.project_inbox_item(&acted.item, &view, &all), "outcome": outcome}))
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
    pub fn message_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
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
            if (text.is_empty() && images.is_empty()) || js::len(&text) > MAX_USER_MESSAGE_CHARS {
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
            let Ok(message) = self.add_user_message(&project, &text, &images) else {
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
                &json!({"kind": "message", "verb": "message", "tab": null, "wakeId": null,
                    "reason": "user: wrote to the supervisor", "reasonCode": "user-message",
                    "argSummary": format!("message {id}{with_images}")}),
            );
            self.loops.note_user_message(&project, id);
            Ok(Reply::ok(&json!({"id": id, "at": message["at"]})))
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

    /// `POST /api/supervisor/queue`.
    pub fn queue_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        answer((|| {
            self.authorised(token)?;
            let body = parsed(body, 8 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            self.known_work_dir(&project)?;
            self.loops.ensure_queue_opener();
            let id = field(&body, "id");
            match body["action"].as_str() {
                Some("cap") => {
                    if let Err(why) = self.set_user_cap(&project, body.get("cap")) {
                        return refuse(400, &why);
                    }
                }
                Some("restore-cap") => {
                    if let Err(why) = self.restore_cap(&project) {
                        return refuse(409, &why);
                    }
                }
                Some("release") => {
                    if id.is_empty() || !self.release_entry(&project, &id) {
                        return refuse(404, &format!("no held or failed entry \"{id}\""));
                    }
                }
                Some("remove") => {
                    if id.is_empty() || !self.remove_entry(&project, &id) {
                        return refuse(404, &format!("no entry \"{id}\" that can be removed"));
                    }
                }
                Some("propose-guard") => {
                    if let Some(why) = guard_command_error(body.get("command")) {
                        return refuse(400, &why);
                    }
                    let command = field(&body, "command");
                    let previous = self.read_queue(&project)["guard"]["command"].clone();
                    if previous == command.as_str() {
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
                        "action must be cap, restore-cap, release, remove or propose-guard",
                    );
                }
            }
            Ok(Reply::ok(
                &json!({"ok": true, "queue": self.queue_view(&project)}),
            ))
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
    pub async fn merge_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        let step: Result<_, Box<Reply>> = (|| {
            self.authorised(token)?;
            let body = parsed(body, 16 * 1024)?;
            let project = project_of(body["projectId"].as_str())?;
            let work_dir = self.known_work_dir(&project)?;
            Ok((body, project, work_dir))
        })();
        let (body, project, work_dir) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        self.loops.ensure_merge_runner();
        match body["action"].as_str() {
            Some("propose") => return self.propose_merge(&project, &work_dir, &body).await,
            Some("revoke") => {
                if !self.revoke_merge(&project) {
                    return Reply::error(409, "there is no authorisation to revoke");
                }
                self.loops.stop_merge(&project);
            }
            Some("release-hold") => {
                let branch = field(&body, "branch");
                if branch.is_empty() || !self.release_hold_as_user(&project, &branch) {
                    return Reply::error(404, &format!("no hold on \"{branch}\""));
                }
            }
            Some("retry") => self.loops.kick_merge(&project),
            _ => {
                return Reply::error(400, "action must be propose, revoke, release-hold or retry");
            }
        }
        Reply::ok(&json!({"ok": true, "merge": self.merge_view(&project)}))
    }

    async fn propose_merge(&self, project: &str, work_dir: &str, body: &Value) -> Reply {
        let mut raw = json!({});
        for key in ["target", "gate", "holds", "validForHours"] {
            if let Some(v) = body.get(key) {
                raw[key] = v.clone();
            }
        }
        if let Some(seconds) = body.get("timeoutSeconds") {
            raw["timeoutMs"] = seconds
                .as_f64()
                .map_or_else(|| seconds.clone(), |s| crate::util::number(s * 1000.0));
        }
        let proposal = match check_merge_proposal(&raw) {
            Ok(p) => p,
            Err(why) => return Reply::error(400, &why),
        };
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
        let current = self.read_merge(project)["authorisation"].clone();
        let replaces = if current.is_null() {
            Value::Null
        } else {
            json!({"target": current["target"], "gate": current["gate"]})
        };
        let mut proposal = proposal;
        proposal["timeZone"] = time_zone().into();
        let because = json!({"code": "human-only", "label": "Merging is the user's — a standing authorisation is theirs to give", "rule": "ADR-0134"});
        let mut draft = Draft::new(None, "queue", because, self.mode_at_creation(project));
        draft.raw_act = build_raw_act("propose_merge", &proposal);
        let mut dated = proposal.clone();
        dated["at"] = self.now_ms().into();
        draft.dedupe_key = Some(format!("merge-auth:{}", digest_args(&dated)));
        draft.queue = json!({"kind": "merge", "proposal": proposal, "replaces": replaces});
        draft.recommendation = json!({"actionId": "approve",
            "text": "You wrote this; approve it here to start it. It merges only into the named local branch and never pushes."});
        draft.act = json!({"type": "queue", "what": "merge"});
        answer(self.own_card(project, draft))
    }
}
