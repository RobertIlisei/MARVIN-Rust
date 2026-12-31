//! `reply`, `follow` and `unfollow`: the conversation. None authorises
//! anything.

use marvin_base::js;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use super::{MAX_MESSAGE_CHARS, UNWRITTEN, Verbs, head, new_id, put, trimmed_arg};
use crate::follows::{Opened, REQUEST_WINDOW_MS};
use crate::messages::MAX_REPLY_REFS;
use crate::policy::{GroundRef, resolve_ground};
use crate::util::{str_of, too_long};

impl Verbs {
    /// The links of a reply, built from what exists: never from the model's
    /// labels.
    fn resolve_refs(&self, raw: &Value) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let tabs = self.cx.deps.tabs();
        for r in raw.as_array().into_iter().flatten() {
            if out.len() >= MAX_REPLY_REFS || !r.is_object() {
                continue;
            }
            let kind = str_of(r, "kind");
            let id = str_of(r, "id");
            if id.is_empty()
                || js::len(id) > 200
                || out.iter().any(|x| x["kind"] == kind && x["id"] == id)
            {
                continue;
            }
            let label = match kind {
                "tab" => tabs
                    .iter()
                    .find(|(t, _)| t == id && !self.supervisor.is_supervisor_session(id))
                    .map(|(_, title)| title.clone().unwrap_or_else(|| id.to_string())),
                "ledger" => self
                    .supervisor
                    .followups
                    .ledger
                    .read(&self.cx.project, None, None)
                    .iter()
                    .find(|e| e["id"] == id)
                    .map(|e| {
                        let decision = e["decision"]
                            .as_str()
                            .filter(|d| !d.is_empty())
                            .map_or_else(String::new, |d| format!(" → {d}"));
                        format!("{}{decision}", str_of(e, "verb"))
                    }),
                "item" => self.supervisor.inbox_item(&self.cx.project, id).map(|i| {
                    i["rawAct"]["summary"]
                        .as_str()
                        .unwrap_or_else(|| str_of(&i, "kind"))
                        .to_string()
                }),
                _ => None,
            };
            if let Some(label) = label {
                out.push(json!({"kind": kind, "id": id, "label": head(&label, 120)}));
            }
        }
        out
    }

    pub(super) fn reply(&self, args: &Value) -> String {
        let conversation = self.message_wake();
        let follows = if conversation {
            &[][..]
        } else {
            &self.cx.follows[..]
        };
        let refuse =
            |code: &str, why: &str| self.note("reply", None, "refuse", code, why, json!({}));
        let named = args["followId"].as_str().filter(|f| !f.is_empty());
        let news = self.cx.news.filter(|_| !conversation && named.is_none());
        if !conversation && follows.is_empty() && news.is_none() {
            return refuse(
                "no-conversation",
                "no conversation is open this wake — only a wake the user's message started, one about a followed tab, or one about a command, merge or chain that ended can reply",
            );
        }
        let mut followed = None;
        if !conversation && news.is_none() {
            followed = match named {
                Some(id) => follows.iter().find(|f| f.id == id),
                None if follows.len() == 1 => follows.first(),
                None => None,
            };
            if followed.is_none() {
                let all: Vec<String> = follows
                    .iter()
                    .map(|f| format!("{} (tab {})", f.id, f.session))
                    .collect();
                let why = format!("a report names the follow it is about: {}", all.join(", "));
                return refuse("follow", &why);
            }
        }
        let text = trimmed_arg(args, "text");
        if let Some(why) = too_long("the reply", &text, MAX_MESSAGE_CHARS) {
            return refuse("text", &why);
        }
        if text.is_empty() {
            return refuse(
                "text",
                &format!("a reply needs 1–{MAX_MESSAGE_CHARS} characters"),
            );
        }
        if contains_secret_shape(&text) {
            return refuse(
                "secret",
                "the reply carries a secret-shaped string (ADR-0127 §6)",
            );
        }
        let mut raw_items: Vec<Value> = match self.cx.wake_id.as_deref() {
            Some(wake) => self
                .supervisor
                .open_inbox(&self.cx.project)
                .iter()
                .filter(|i| i["wakeId"] == wake)
                .map(|i| i["id"].clone())
                .collect(),
            None => Vec::new(),
        };
        if news.is_none() {
            raw_items.extend(args["items"].as_array().into_iter().flatten().cloned());
        }
        let items = match followed {
            _ if news.is_some() => self
                .supervisor
                .items_for_event(&self.cx.project, &raw_items),
            Some(f) => self
                .supervisor
                .items_for_follow(&self.cx.project, &raw_items, &f.id),
            None => self.supervisor.items_for_conversation(
                &self.cx.project,
                &raw_items,
                self.message_ids(),
            ),
        };
        let refs = self.resolve_refs(&args["refs"]);
        let verb = if followed.is_some() || news.is_some() {
            "report"
        } else {
            "reply"
        };
        let line = new_id();
        let tab = followed.map(|f| f.session.clone());
        if !self.intent(&line, verb, tab.as_deref(), &json!({"kind": "message"})) {
            return refuse("ledger", UNWRITTEN);
        }
        let sent = self
            .cx
            .deps
            .post_reply(&text, &items, &refs, followed.map(|f| f.id.as_str()));
        let message = match sent {
            Ok(message) => message,
            Err(why) => {
                let extra = json!({"id": line});
                return self.note("reply", None, "refuse", "perform-failed", &why, extra);
            }
        };
        let cards = if items.is_empty() {
            String::new()
        } else {
            format!("; cards {}", items.join(", "))
        };
        let links = if refs.is_empty() {
            String::new()
        } else {
            format!("; refs {}", refs.len())
        };
        let mut entry = json!({"id": line, "kind": "message", "verb": verb, "by": "supervisor", "tab": tab,
            "wakeId": self.cx.wake_id,
            "reason": match (followed, news) {
                (Some(_), _) => "supervisor: reported on a followed tab",
                (None, Some(_)) => "supervisor: told the user what ended",
                (None, None) => "supervisor: replied to the user",
            },
            "reasonCode": verb,
            "argSummary": format!("message {message}{cards}{links}")});
        put(
            &mut entry,
            "origin",
            match (followed, news) {
                (Some(f), _) => Some(json!({"kind": "follow", "followId": f.id})),
                (None, Some(what)) => Some(json!({"kind": "event", "trigger": what})),
                (None, None) => None,
            },
        );
        self.append(&entry);
        if verb == "report" {
            "Reported to the user.".into()
        } else {
            "Sent to the user.".into()
        }
    }

    pub(super) fn follow(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let until = if args["until"] == "merge-ready" {
            "merge-ready"
        } else {
            "scope-met"
        };
        let digest = digest_args(&json!({"until": until}));
        let refuse = |code: &str, why: &str| {
            let tab = Some(tab.as_str()).filter(|t| !t.is_empty());
            self.note(
                "follow",
                tab,
                "refuse",
                code,
                why,
                json!({"argsDigest": digest}),
            )
        };
        if self.state()["mode"] == "off" {
            return refuse("off", "the supervisor is off");
        }
        if self.supervisor.is_supervisor_session(&tab) {
            return refuse(
                "supervisor-session",
                "a supervisor session is never a target (no recursion)",
            );
        }
        if !self.visible(&tab) {
            let why =
                format!("tab {tab} is not delegated to you — the user sets its delegation first");
            return refuse("delegation", &why);
        }
        if !self.cx.deps.tabs().iter().any(|(t, _)| *t == tab) {
            return refuse("no-tab", &format!("no open tab {tab}"));
        }
        let refs = GroundRef::list(args.get("grounds"));
        let now = self.supervisor.now_ms();
        let request = self.with_ground(None, |ctx| {
            refs.iter()
                .take(10)
                .filter(|g| g.kind == "message")
                .filter(|g| resolve_ground(g, ctx).provenance != "unresolved")
                .find_map(|g| {
                    let id = g
                        .reference
                        .split_once('#')
                        .map_or(g.reference.as_str(), |(id, _)| id);
                    let id = js::trim(id);
                    let said = self.cx.deps.message(id).filter(|m| !m.external)?;
                    let at = js::date_parse(&said.at)?;
                    (now - at <= REQUEST_WINDOW_MS).then(|| id.to_string())
                })
        });
        let Some(request) = request else {
            return refuse(
                "no-request",
                "a follow is opened only on the user's request — cite their message as `message:<id>#<a verbatim quote>`, from the last 24 hours",
            );
        };
        let line = new_id();
        if !self.intent(&line, "follow", Some(&tab), &json!({"argsDigest": digest})) {
            return refuse("ledger", UNWRITTEN);
        }
        // The outcome closes the intent, so it carries the intent's id.
        let ended = |code: &str, why: &str| {
            let extra = json!({"id": line, "argsDigest": digest});
            self.note("follow", Some(&tab), "refuse", code, why, extra)
        };
        match self
            .supervisor
            .open_follow(&self.cx.project, &tab, until, &request)
        {
            Err(why) => ended("perform-failed", &why),
            Ok(Opened::Cap(open)) => {
                let all: Vec<String> = open
                    .iter()
                    .map(|f| {
                        format!(
                            "{} (tab {}, until {})",
                            str_of(f, "id"),
                            str_of(f, "sessionId"),
                            str_of(f, "until")
                        )
                    })
                    .collect();
                let why = format!(
                    "{} follows are open, the most a project keeps — tell the user, and list them so they can stop one: {}",
                    open.len(),
                    all.join("; ")
                );
                ended("follow-cap", &why)
            }
            Ok(Opened::Follow { follow, created }) => {
                let id = str_of(&follow, "id").to_string();
                self.append(
                    &json!({"id": line, "kind": "verb", "verb": "follow", "tab": tab,
                    "wakeId": self.cx.wake_id,
                    "reason": format!("following the tab until {until}, at the user's request"),
                    "reasonCode": if created { "follow" } else { "follow-updated" },
                    "argsDigest": digest,
                    "argSummary": format!("follow {id} until {until}; request {request}")}),
                );
                format!(
                    "Following tab {tab} until {until} (follow {id}). Its own triggers may now be reported to the user; nothing else changes."
                )
            }
        }
    }

    pub(super) fn unfollow(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let project = &self.cx.project;
        let open = self
            .supervisor
            .list_follows(project, Some("open"), Some(&tab));
        if open.is_empty() {
            let why = format!("no open follow on tab {tab}");
            let tab = Some(tab.as_str()).filter(|t| !t.is_empty());
            return self.note("unfollow", tab, "refuse", "no-follow", &why, json!({}));
        }
        let line = new_id();
        if !self.intent(&line, "unfollow", Some(&tab), &json!({})) {
            return self.note(
                "unfollow",
                Some(&tab),
                "refuse",
                "ledger",
                UNWRITTEN,
                json!({}),
            );
        }
        let ids: Vec<&str> = open.iter().map(|f| str_of(f, "id")).collect();
        for id in &ids {
            self.supervisor.end_follow(project, id, "unfollow");
        }
        self.append(&json!({"id": line, "kind": "verb", "verb": "unfollow", "tab": tab,
            "wakeId": self.cx.wake_id, "reason": "stopped following the tab", "reasonCode": "unfollow",
            "argSummary": format!("follow {}", ids.join(", "))}));
        format!("Stopped following tab {tab}.")
    }
}
