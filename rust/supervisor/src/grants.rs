//! One-time permissions (ADR-0151, decisions 2 and 3): the user allows one act
//! by its exact input, in one tab, once, until a time. The act may be one no
//! mandate covers. The engine answers the card when it comes; no model is asked
//! and none can ask for one.

use std::collections::BTreeMap;
use std::path::Path;

use marvin_base::js;
use marvin_base::json::{parse, truthy};
use marvin_claude::PermissionResult;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_turns::answer::{AnsweredBy, Decision, Hand};
use marvin_turns::confirms::Rule;
use marvin_turns::supervisor::TouchBy;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::nameable::nameable;
use crate::ordinary::Tree;
use crate::util::{append_line, clock, lock, str_of};

const FILE: &str = "grants.jsonl";
pub const MAX_HOURS: i64 = 24;
const MAX_PINNED_BYTES: u64 = 20 * 1024 * 1024;

/// What the user names is what the tab must ask for: a description the model
/// writes anew each time is no part of the act.
fn act_of(tool: &str, input: &Value) -> Value {
    let mut input = input.clone();
    if tool == "Bash"
        && let Some(map) = input.as_object_mut()
    {
        map.shift_remove("description");
        map.shift_remove("timeout");
    }
    json!({"toolName": tool, "input": input})
}

/// The files that decide what the act does, each by its content.
pub(crate) fn pinned(files: &[String]) -> Result<BTreeMap<String, String>, String> {
    let one = |file: &String| {
        let path = Path::new(file);
        let content = match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "none".to_string(),
            Ok(m) if m.is_file() && m.len() <= MAX_PINNED_BYTES => {
                let bytes = std::fs::read(path).map_err(|e| format!("{file}: {e}"))?;
                Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            }
            _ => return Err(format!("{file} cannot be read whole")),
        };
        Ok((file.clone(), content))
    };
    files.iter().map(one).collect()
}

/// One line of the record that gave a permission, with what became of it.
struct Held {
    grant: Value,
    /// `used` or `withdrawn`, and when.
    over: Option<(String, String)>,
}

impl Supervisor {
    /// Nothing is left out: a line that does not parse may be the one that says
    /// a permission was used.
    fn held_grants(&self, project: &str) -> Result<Vec<Held>, String> {
        let path = self.dir(project).ok_or("invalid projectId")?.join(FILE);
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| "the record is damaged")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("the record cannot be read: {e}")),
        };
        let mut all: Vec<Held> = Vec::new();
        for line in text.lines() {
            let line = parse(line).ok_or("the record is damaged")?;
            let grant = &line["grant"];
            let id = str_of(grant, "id");
            let known = all.iter_mut().find(|h| str_of(&h.grant, "id") == id);
            match (str_of(&line, "what"), known) {
                ("given", None) if !id.is_empty() => all.push(Held {
                    grant: grant.clone(),
                    over: None,
                }),
                (what @ ("used" | "withdrawn"), Some(held)) => {
                    let at = str_of(&line, "at").to_string();
                    held.over.get_or_insert((what.to_string(), at));
                }
                _ => return Err("the record is damaged".into()),
            }
        }
        Ok(all)
    }

    /// Why it counts for nothing, although nothing says that it is over.
    fn refused_grant(&self, project: &str, grant: &Value, ledger: &[Value]) -> Option<String> {
        let id = str_of(grant, "id");
        if ledger.iter().any(|l| l["grantId"] == id) {
            return Some("the ledger says that it was used".into());
        }
        if self.now_ms() < js::date_parse(str_of(grant, "createdAt")).unwrap_or(i64::MAX) {
            return Some("the clock stands before the time it was given".into());
        }
        let card = self.inbox_item(project, str_of(grant, "cardId"));
        let shown = card.filter(|c| {
            c["state"] == "resolved" && c["resolvedBy"] == "user" && c["queue"]["kind"] == "grant"
        });
        let same = shown.is_some_and(|c| {
            ["sessionId", "act", "pins", "expiresAt"]
                .iter()
                .all(|k| c["queue"]["proposal"][*k] == grant[*k])
        });
        (!same).then(|| "the card you allowed it on does not say this".into())
    }

    fn grant_state(
        &self,
        project: &str,
        held: &Held,
        ledger: &[Value],
    ) -> (String, Option<String>) {
        if let Some((what, _)) = &held.over {
            return (what.clone(), None);
        }
        if self.now_ms() >= js::date_parse(str_of(&held.grant, "expiresAt")).unwrap_or(0) {
            return ("expired".into(), None);
        }
        match self.refused_grant(project, &held.grant, ledger) {
            Some(why) => ("refused".into(), Some(why)),
            None => ("waiting".into(), None),
        }
    }

    /// The tab's folder and tree mode, if it is an open tab of the user's.
    fn tree_of_tab(&self, project: &str, session: &str) -> Result<(String, String), String> {
        let meta = self
            .meta(project, session)
            .filter(|m| !truthy(m.get("closedAt")) && !self.is_supervisor_session(session))
            .ok_or("no open tab with that id")?;
        let mode = meta
            .get("tree")
            .and_then(|t| t["mode"].as_str())
            .unwrap_or("shared")
            .to_string();
        Ok((marvin_sessions::meta::resolve_session_cwd(&meta).0, mode))
    }

    /// The act and the files that decide it, as they are now.
    fn named_act(
        &self,
        project: &str,
        session: &str,
        act: &Value,
    ) -> Result<BTreeMap<String, String>, String> {
        let (cwd, mode) = self.tree_of_tab(project, session)?;
        let tree = Tree {
            cwd: &cwd,
            mode: Some(&mode),
        };
        pinned(&nameable(str_of(act, "toolName"), &act["input"], &tree)?)
    }

    fn check_expiry(&self, expires: &str) -> Result<(), String> {
        let (now, until) = (self.now_ms(), js::date_parse(expires).unwrap_or(0));
        if until <= now || until > now + MAX_HOURS * 60 * 60_000 {
            return Err(format!(
                "expiresAt must be in the future and at most {MAX_HOURS} hours away"
            ));
        }
        Ok(())
    }

    fn propose_grant(&self, project: &str, body: &Value) -> Result<Value, String> {
        let (session, tool) = (str_of(body, "marvinSessionId"), str_of(body, "toolName"));
        let expires = str_of(body, "expiresAt");
        self.check_expiry(expires)?;
        let act = act_of(tool, &body["input"]);
        let pins = self.named_act(project, session, &act)?;
        let title = self
            .meta(project, session)
            .and_then(|m| m.get("title").cloned())
            .unwrap_or_default();
        let files: Vec<&String> = pins.keys().collect();
        let until = js::date_parse(expires).map_or_else(|| expires.to_string(), clock);
        let mut text = vec![
            "Once, in this tab only, and only for exactly the act shown above.".to_string(),
            format!(
                "Until {until}. It is used up before the act starts, also when the act then fails."
            ),
        ];
        if !files.is_empty() {
            let names: Vec<&str> = files.iter().map(|f| f.as_str()).collect();
            text.push(format!(
                "Only while these files are as they are now: {}.",
                names.join(", ")
            ));
        }
        text.push(
            "Not checked: what other files, the branch, a server or another place hold by then."
                .into(),
        );
        text.push("Not in a turn that another program started or wrote into.".into());
        text.push(
            "The tab may ask for it at any moment until then, also while you are away.".into(),
        );
        let because = json!({"code": "human-only", "label": "A one-time permission is yours to give", "rule": "ADR-0151"});
        let mut draft = Draft::new(Some(session), "queue", because, "shadow");
        draft.tab_title = title;
        draft.raw_act = build_raw_act(tool, &act["input"]);
        let proposal =
            json!({"sessionId": session, "act": act, "pins": pins, "expiresAt": expires});
        draft.queue = json!({"kind": "grant", "proposal": proposal, "text": text});
        draft.recommendation = json!({"actionId": "approve",
            "text": "You asked for this; approve it here to give it."});
        draft.act = json!({"type": "queue", "what": "grant"});
        draft.dedupe_key = Some(format!(
            "grant:{}",
            digest_args(&json!({"proposal": proposal, "at": self.now_ms()}))
        ));
        self.add_inbox_item(project, draft)
    }

    /// The user's click on the card.
    pub(crate) fn give_grant(
        &self,
        project: &str,
        proposal: &Value,
        card: &str,
    ) -> Result<(), String> {
        let _held = lock(&self.mandate_file);
        self.held_grants(project)?;
        self.check_expiry(str_of(proposal, "expiresAt"))?;
        let session = str_of(proposal, "sessionId");
        let pins = self.named_act(project, session, &proposal["act"])?;
        if json!(pins) != proposal["pins"] {
            return Err("a file that decides what it does has changed since the card".into());
        }
        let mut grant = proposal.clone();
        grant["id"] = uuid::Uuid::new_v4().to_string().into();
        grant["createdAt"] = self.now_iso().into();
        grant["cardId"] = card.into();
        self.write_grant(project, "given", &grant)?;
        self.grant_line(
            project,
            "grant.given",
            &grant,
            "user",
            "user: allowed one act once",
        );
        Ok(())
    }

    fn write_grant(&self, project: &str, what: &str, grant: &Value) -> Result<(), String> {
        let path = self.ensure_dir(project)?.join(FILE);
        let line = json!({"at": self.now_iso(), "what": what, "grant": grant});
        append_line(&path, &line)
    }

    fn grant_line(&self, project: &str, verb: &str, grant: &Value, by: &str, reason: &str) {
        let act = &grant["act"];
        let shown = build_raw_act(str_of(act, "toolName"), &act["input"]);
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": verb, "by": by, "tab": grant["sessionId"], "wakeId": null,
                "permissionId": grant["id"], "inboxItemId": grant["cardId"], "reason": reason,
                "argSummary": shown["summary"], "reasonCode": "grant"}),
        );
        self.announce(
            "supervisor.grants",
            json!({"projectId": project, "id": grant["id"]}),
        );
    }

    fn withdraw_grant(&self, project: &str, id: &str, hand: Hand) -> Result<(), (u16, String)> {
        let _held = lock(&self.mandate_file);
        let all = self.held_grants(project).map_err(|why| (500, why))?;
        let Some(held) = all.iter().find(|h| h.grant["id"] == id) else {
            return Err((404, "no permission with that id".into()));
        };
        if held.over.is_some() {
            return Err((409, "it is over already".into()));
        }
        self.write_grant(project, "withdrawn", &json!({"id": id}))
            .map_err(|why| (500, why))?;
        let reason = format!("{}: withdrew it", hand.name());
        self.grant_line(
            project,
            "grant.withdrawn",
            &held.grant,
            hand.name(),
            &reason,
        );
        Ok(())
    }

    pub(crate) fn grant_action(
        &self,
        project: &str,
        action: &str,
        body: &Value,
        hand: Hand,
    ) -> Result<Value, (u16, String)> {
        match action {
            "propose" => self
                .propose_grant(project, body)
                .map(|item| json!({"ok": true, "itemId": item["id"]}))
                .map_err(|why| (400, why)),
            "withdraw" => {
                self.withdraw_grant(project, str_of(body, "id"), hand)?;
                Ok(self.grants_view(project))
            }
            _ => Err((400, "action must be propose or withdraw".into())),
        }
    }

    /// What the window shows, newest first.
    pub fn grants_view(&self, project: &str) -> Value {
        let ledger = self.followups.ledger.read(project, None, None);
        let (all, error) = match self.held_grants(project) {
            Ok(all) => (all, None),
            Err(why) => (Vec::new(), Some(format!("{why}; none counts"))),
        };
        let shown: Vec<Value> = all
            .iter()
            .rev()
            .map(|h| {
                let (state, why) = self.grant_state(project, h, &ledger);
                let act = &h.grant["act"];
                json!({"id": h.grant["id"], "marvinSessionId": h.grant["sessionId"],
                    "tabTitle": self.tab_title(project, str_of(&h.grant, "sessionId")),
                    "rawAct": build_raw_act(str_of(act, "toolName"), &act["input"]),
                    "createdAt": h.grant["createdAt"], "expiresAt": h.grant["expiresAt"],
                    "state": state, "why": why, "endedAt": h.over.as_ref().map(|o| &o.1)})
            })
            .collect();
        json!({"grants": shown, "error": error, "maxHours": MAX_HOURS})
    }

    /// Answers a card the user allowed beforehand. True: it is answered.
    ///
    /// It is used up, and that is on the disk, before anything else happens.
    pub(crate) fn use_grant(
        &self,
        project: &str,
        session: &str,
        turn: &str,
        tool_use: &str,
    ) -> bool {
        let _held = lock(&self.mandate_file);
        let state = self.state(project);
        if self.stopped(project).is_some() || state["mode"] == "off" || state["paused"] == true {
            return false;
        }
        let Ok(all) = self.held_grants(project) else {
            return false;
        };
        if all.iter().all(|h| h.over.is_some()) {
            return false;
        }
        let Some(engine) = self.engine() else {
            return false;
        };
        // Another program must not have the tab use up what is the user's.
        let live = engine.turns.by_turn_id(turn);
        if live.is_none_or(|t| t.heard_external()) {
            return false;
        }
        let (Some((tool, Some(rule))), Some(input)) = (
            engine.confirms.raised(turn, tool_use),
            engine.confirms.original_input(turn, tool_use),
        ) else {
            return false;
        };
        // What another open tab does at that moment cannot be allowed ahead.
        if !matches!(
            rule,
            Rule::Gated | Rule::SupervisorTouched | Rule::MeteredCi | Rule::Discard
        ) {
            return false;
        }
        let act = act_of(&tool, &input);
        let ledger = self.followups.ledger.read(project, None, None);
        let Some(held) = all.iter().find(|h| {
            h.grant["sessionId"] == session
                && h.grant["act"] == act
                && self.grant_state(project, h, &ledger).0 == "waiting"
        }) else {
            return false;
        };
        let grant = &held.grant;
        let now = self.named_act(project, session, &act);
        if !now.is_ok_and(|pins| json!(pins) == grant["pins"]) {
            return false;
        }
        let id = str_of(grant, "id");
        if self
            .write_grant(project, "used", &json!({"id": id}))
            .is_err()
        {
            return false;
        }
        let line_id = uuid::Uuid::new_v4().to_string();
        let shown = build_raw_act(&tool, &input);
        let mut line = json!({"id": line_id, "verb": "confirm", "tab": session, "wakeId": null,
            "turnId": turn, "toolUseId": tool_use, "grantId": id, "argSummary": shown["summary"],
            "rawAct": shown, "grounds": [], "reasonCode": "grant",
            "reason": "about to: the act you allowed once"});
        if self.followups.ledger.intent(project, &line).is_err() {
            return false;
        }
        engine.mark_turn_touched(project, session, turn, TouchBy::Confirm);
        let decision = Decision {
            turn,
            tool_use,
            allow: true,
            by: AnsweredBy::Supervisor,
            ledger_id: Some(&line_id),
            grant: Some(id),
            ..Decision::default()
        };
        let allow = PermissionResult::Allow {
            updated_input: Some(input),
            updated_permissions: None,
        };
        let done = engine.decide(decision, allow);
        line["kind"] = "verb".into();
        line["decision"] = if done { "act" } else { "refuse" }.into();
        line["reason"] = if done {
            "you allowed this act once"
        } else {
            "the card was answered a moment ago; the permission is used up"
        }
        .into();
        self.followups.ledger.append(project, &line);
        self.announce("supervisor.grants", json!({"projectId": project, "id": id}));
        done
    }
}
