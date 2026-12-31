//! `supervisor-queue.ts`: the briefs the user approved once, as a list. The
//! runtime opens them; the supervisor can only propose, hold and lower.

use std::collections::HashSet;
use std::path::Path;

use marvin_base::{fsx, js, json};
use marvin_sessions::posture::{Patch, validate_posture_patch};
use marvin_sessions::secrets::contains_secret_shape;
use marvin_turns::answer::Hand;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::Supervisor;
use crate::send::MAX_SUPERVISOR_MESSAGE_CHARS;
use crate::util::{lock, str_of, too_long, warn, write_private};

pub const QUEUE_EXPIRY_MS: i64 = 7 * 24 * 3600 * 1000;
pub const DEFAULT_QUEUE_CAP: u64 = 1;
pub const MAX_QUEUE_CAP: u64 = 20;
pub const MAX_QUEUE_ENTRIES: usize = 50;
pub const MAX_PROPOSAL_ENTRIES: usize = 20;
pub const MAX_GUARD_CHARS: usize = 1000;
pub const MAX_HOLD_REASON_CHARS: usize = 300;
const SCOPE_REF_WARN_ABOVE: usize = 5;
const STATUSES: [&str; 6] = [
    "queued", "opening", "opened", "expired", "removed", "failed",
];

pub fn empty_queue() -> Value {
    json!({"version": 1, "cap": DEFAULT_QUEUE_CAP, "capLowered": null, "guard": null, "guardLast": null, "entries": []})
}

pub(crate) fn entry_id(text: &str) -> bool {
    let b = text.as_bytes();
    (1..=40).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
}

fn sized(v: &Value, max: usize) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty() && js::len(s) <= max)
}

fn iso(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| js::date_parse(s).is_some())
}

fn integer(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.fract() == 0.0)
}

/// The user's cap, or the lower one of an alarm.
pub fn effective_cap(q: &Value) -> u64 {
    let cap = q["cap"].as_u64().unwrap_or(DEFAULT_QUEUE_CAP);
    match q["capLowered"]["to"].as_f64() {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(to) => cap.min(to.max(0.0) as u64),
        None => cap,
    }
}

fn read_scope_ref(v: &Value) -> Option<Value> {
    let path = sized(&v["path"], 200)?;
    let heading = sized(&v["heading"], 200)?;
    Some(json!({"path": path, "heading": heading}))
}

fn read_entry(o: &Value) -> Option<Value> {
    // The supervisor's own approval stands only with the mandate it was under.
    let mandate = (o["approvedBy"] == "supervisor")
        .then(|| sized(&o["mandateId"], 100))
        .flatten();
    if (o["approvedBy"] != "user" && mandate.is_none()) || iso(&o["approvedAt"]).is_none() {
        return None;
    }
    if !o["id"].as_str().is_some_and(entry_id)
        || sized(&o["title"], 120).is_none()
        || sized(&o["brief"], MAX_SUPERVISOR_MESSAGE_CHARS).is_none()
    {
        return None;
    }
    if !o["posture"].is_object() || !o["posture"]["model"].is_string() {
        return None;
    }
    if !o["status"].as_str().is_some_and(|s| STATUSES.contains(&s)) {
        return None;
    }
    let texts = |v: &Value, keep: &dyn Fn(&str) -> bool, most: usize| -> Vec<Value> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter(|x| x.as_str().is_some_and(keep))
            .take(most)
            .cloned()
            .collect()
    };
    let mut out = Map::new();
    for key in ["id", "title", "brief", "posture"] {
        out.insert(key.into(), o[key].clone());
    }
    out.insert("wider".into(), texts(&o["wider"], &|_| true, 8).into());
    let after = texts(&o["after"], &entry_id, 10);
    if !after.is_empty() {
        out.insert("after".into(), after.into());
    }
    if let Some(scope) = read_scope_ref(&o["scopeRef"]) {
        out.insert("scopeRef".into(), scope);
    }
    if o["kind"].as_str().is_some_and(entry_id) {
        out.insert("kind".into(), o["kind"].clone());
    }
    out.insert("approvedAt".into(), o["approvedAt"].clone());
    out.insert("approvedBy".into(), o["approvedBy"].clone());
    if let Some(id) = mandate {
        out.insert("mandateId".into(), id.into());
        if o["grounds"].is_array() {
            out.insert("grounds".into(), o["grounds"].clone());
        }
    }
    out.insert("status".into(), o["status"].clone());
    if iso(&o["openedAt"]).is_some() {
        out.insert("openedAt".into(), o["openedAt"].clone());
    }
    for key in ["openedSessionId", "openedBranch"] {
        if o[key].is_string() {
            out.insert(key.into(), o[key].clone());
        }
    }
    if let (Some(reason), Some(at)) = (
        sized(&o["hold"]["reason"], MAX_HOLD_REASON_CHARS),
        iso(&o["hold"]["at"]),
    ) {
        out.insert("hold".into(), json!({"reason": reason, "at": at}));
    }
    let blocked = &o["blocked"];
    if let (Some(code), Some(reason), Some(at)) = (
        blocked["code"].as_str(),
        blocked["reason"].as_str(),
        iso(&blocked["at"]),
    ) {
        out.insert(
            "blocked".into(),
            json!({"code": code, "reason": js::slice_to(reason, 400), "at": at}),
        );
    }
    Some(Value::Object(out))
}

fn read_guard(guard: &Value) -> Value {
    match (
        sized(&guard["command"], MAX_GUARD_CHARS),
        iso(&guard["approvedAt"]),
    ) {
        (Some(command), Some(at)) if guard["approvedBy"] == "user" => {
            json!({"command": command, "approvedAt": at, "approvedBy": "user"})
        }
        _ => Value::Null,
    }
}

fn read_queue_file(path: &Path) -> Value {
    let raw = fsx::read_text(path).ok().and_then(|t| json::parse(&t));
    raw.filter(Value::is_object)
        .map_or_else(empty_queue, |raw| queue_of(&raw))
}

fn queue_of(raw: &Value) -> Value {
    let cap = integer(&raw["cap"])
        .filter(|n| (0.0..=20.0).contains(n))
        .map_or_else(|| DEFAULT_QUEUE_CAP.into(), |_| raw["cap"].clone());
    let lowered = &raw["capLowered"];
    let guard = &raw["guard"];
    let last = &raw["guardLast"];
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for e in raw["entries"].as_array().into_iter().flatten() {
        if let Some(entry) = read_entry(e)
            && entries.len() < MAX_QUEUE_ENTRIES * 4
            && seen.insert(str_of(&entry, "id").to_string())
        {
            entries.push(entry);
        }
    }
    let capped = match (
        integer(&lowered["to"]),
        integer(&lowered["from"]),
        iso(&lowered["at"]),
        lowered["reason"].as_str(),
    ) {
        (Some(_), Some(_), Some(at), Some(reason)) => json!({
            "from": lowered["from"], "to": lowered["to"],
            "reason": js::slice_to(reason, MAX_HOLD_REASON_CHARS), "at": at,
        }),
        _ => Value::Null,
    };
    let approved = read_guard(guard);
    let guard_last = match (iso(&last["at"]), last["ok"].as_bool()) {
        (Some(at), Some(ok)) => json!({
            "at": at, "ok": ok,
            "exitCode": if last["exitCode"].is_number() { last["exitCode"].clone() } else { Value::Null },
            "timedOut": last["timedOut"] == true,
        }),
        _ => Value::Null,
    };
    json!({"version": 1, "cap": cap, "capLowered": capped, "guard": approved, "guardLast": guard_last, "entries": entries})
}

/// Why this may not be the guard command.
pub fn guard_command_error(command: Option<&Value>) -> Option<String> {
    let text = command
        .and_then(Value::as_str)
        .filter(|c| !js::trim(c).is_empty() && js::len(c) <= MAX_GUARD_CHARS && !c.contains('\0'));
    match text {
        None => Some(format!(
            "the guard command is 1–{MAX_GUARD_CHARS} characters"
        )),
        Some(c) if contains_secret_shape(c) => {
            Some("the command carries a secret-shaped string (ADR-0127 §6)".into())
        }
        Some(_) => None,
    }
}

/// A posture as a tab would get it: the base, with what the patch sets.
pub fn patched_posture(base: &Value, patch: &Patch) -> Value {
    marvin_sessions::posture::patched(base, patch)
}

/// Whether a tab with this posture asks before all but a read.
pub(crate) fn is_gated(posture: &Value) -> bool {
    posture["permissionStrategy"] == "gated"
}

/// What a mandate reads of queue entries.
pub fn texts_and_wider(entries: &[Value]) -> (Vec<String>, Vec<String>) {
    let texts = |e: &Value| ["title", "brief"].map(|key| str_of(e, key).to_string());
    let wider = |e: &Value| {
        let all = e["wider"].as_array().cloned().unwrap_or_default();
        all.iter().map(crate::util::show).collect::<Vec<_>>()
    };
    (
        entries.iter().flat_map(texts).collect(),
        entries.iter().flat_map(wider).collect(),
    )
}

pub struct Proposal {
    pub entries: Vec<Value>,
    pub warnings: Vec<String>,
    pub dedupe_key: String,
}

impl Supervisor {
    pub fn read_queue(&self, project: &str) -> Value {
        match self.dir(project) {
            Some(dir) => read_queue_file(&dir.join("queue.json")),
            None => empty_queue(),
        }
    }

    /// The approved guard command, for whoever must ask it first. A queue file
    /// or a guard that is there and cannot be read is not "no guard".
    pub fn queue_guard(&self, project: &str) -> Result<Option<String>, String> {
        let unread = |what: &str| {
            Err(format!(
                "{what} could not be read, so the guard command is not known — set it again"
            ))
        };
        let Some(file) = self.dir(project).map(|d| d.join("queue.json")) else {
            return Ok(None);
        };
        let text = match fsx::read_text(&file) {
            Ok(text) => text,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => String::from("{}"),
            Err(_) => return unread("the queue file"),
        };
        let Some(raw) = json::parse(&text).filter(Value::is_object) else {
            return unread("the queue file");
        };
        let guard = read_guard(&raw["guard"]);
        if guard.is_null() && !raw["guard"].is_null() {
            return unread("the approved guard");
        }
        match self.guard_refused(project, &guard) {
            Some(why) => Err(why),
            None => Ok(guard["command"].as_str().map(str::to_string)),
        }
    }

    /// One read, change and write under the lock. A refusal writes nothing.
    pub fn update_queue<T>(
        &self,
        project: &str,
        change: &str,
        f: impl FnOnce(&mut Value) -> Result<T, String>,
    ) -> Result<T, String> {
        let _held = lock(&self.queue_file);
        let file = self.dir(project).ok_or("invalid projectId")?;
        let file = file.join("queue.json");
        let held = fsx::read_to_change(&file, Value::is_object)?;
        let mut q = held.map_or_else(empty_queue, |raw| queue_of(&raw));
        let out = f(&mut q)?;
        self.ensure_dir(project)?;
        write_private(&file, &q, |v| v["entries"].is_array())
            .inspect_err(|why| warn(&format!("[supervisor] queue not saved: {why}")))?;
        self.announce(
            "supervisor.queue",
            json!({"projectId": project, "change": change}),
        );
        Ok(out)
    }

    pub fn approve_entries(&self, project: &str, entries: &[Value]) -> Result<usize, String> {
        self.approve_entries_as(project, entries, None)
    }

    /// By the user, or by the supervisor under the mandate named.
    pub(crate) fn approve_entries_as(
        &self,
        project: &str,
        entries: &[Value],
        mandate: Option<(&str, &[Value])>,
    ) -> Result<usize, String> {
        let at = self.now_iso();
        self.update_queue(project, "approved", |q| {
            let held = q["entries"].as_array().cloned().unwrap_or_default();
            let live = held
                .iter()
                .filter(|e| e["status"] != "removed" && e["status"] != "expired")
                .count();
            if live + entries.len() > MAX_QUEUE_ENTRIES {
                return Err(format!("a queue holds at most {MAX_QUEUE_ENTRIES} entries"));
            }
            let mut known: HashSet<&str> = held.iter().map(|e| str_of(e, "id")).collect();
            for e in entries {
                if known.contains(str_of(e, "id")) {
                    return Err(format!(
                        "an entry named \"{}\" is already in the queue",
                        str_of(e, "id")
                    ));
                }
            }
            known.extend(entries.iter().map(|e| str_of(e, "id")));
            for e in entries {
                for a in e["after"].as_array().into_iter().flatten() {
                    let a = a.as_str().unwrap_or_default();
                    if !known.contains(a) {
                        return Err(format!(
                            "\"{}\" comes after \"{a}\", which is not in the queue — approve it with the list",
                            str_of(e, "id")
                        ));
                    }
                }
            }
            if let Some(all) = q["entries"].as_array_mut() {
                for e in entries {
                    let mut e = e.clone();
                    e["approvedAt"] = at.clone().into();
                    e["approvedBy"] = "user".into();
                    if let Some((id, grounds)) = mandate {
                        e["approvedBy"] = "supervisor".into();
                        e["mandateId"] = id.into();
                        e["grounds"] = grounds.to_vec().into();
                    }
                    e["status"] = "queued".into();
                    all.push(e);
                }
            }
            Ok(entries.len())
        })
    }

    pub fn set_user_cap(
        &self,
        project: &str,
        cap: Option<&Value>,
        hand: Hand,
    ) -> Result<(), String> {
        let Some(cap) = cap.and_then(integer).filter(|n| (0.0..=20.0).contains(n)) else {
            return Err(format!(
                "the cap is a whole number from 0 to {MAX_QUEUE_CAP}"
            ));
        };
        let cap = crate::util::number(cap);
        let before = self.update_queue(project, "cap", |q| {
            if cap.as_f64() > q["cap"].as_f64() {
                hand.own()?;
            }
            Ok(std::mem::replace(&mut q["cap"], cap.clone()))
        })?;
        if before != cap {
            let reason = format!("{}: open tabs at most {cap}, before {before}", hand.name());
            self.followups.ledger.append(
                project,
                &json!({"kind": "control", "verb": "queue.cap", "by": hand.name(), "tab": null,
                    "wakeId": null, "reason": reason, "reasonCode": "cap"}),
            );
        }
        Ok(())
    }

    pub fn set_guard(&self, project: &str, command: &str) -> Result<(), String> {
        let at = self.now_iso();
        self.update_queue(project, "guard", |q| {
            q["guard"] = json!({"command": command, "approvedAt": at, "approvedBy": "user"});
            q["guardLast"] = Value::Null;
            Ok(())
        })
    }

    fn change_entry(
        &self,
        project: &str,
        change: &str,
        id: &str,
        f: impl FnOnce(&mut Value) -> bool,
    ) -> bool {
        let mut done = false;
        let _ = self.update_queue(project, change, |q| {
            if let Some(e) = q["entries"]
                .as_array_mut()
                .and_then(|all| all.iter_mut().find(|e| e["id"] == id))
            {
                done = f(e);
            }
            Ok(())
        });
        done
    }

    /// The user's yes: an entry the supervisor approved is theirs from here.
    pub fn release_entry(&self, project: &str, id: &str) -> bool {
        let failed = self.read_queue(project)["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["id"] == id)
            .map(crate::opener::start_key);
        if let Some(key) = failed {
            // The user looked at that tab and wants another one.
            self.forget_start(project, &key, Some(crate::starts::Stage::Failed));
        }
        let at = self.now_iso();
        self.change_entry(project, "released", id, |e| {
            if e["status"] != "queued" && e["status"] != "failed" && e["status"] != "opening" {
                return false;
            }
            if let Some(map) = e.as_object_mut() {
                map.shift_remove("hold");
                if map.shift_remove("mandateId").is_some() {
                    map.insert("approvedBy".into(), "user".into());
                    map.insert("approvedAt".into(), at.into());
                }
            }
            e["status"] = "queued".into();
            e["blocked"] = Value::Null;
            true
        })
    }

    pub fn remove_entry(&self, project: &str, id: &str) -> bool {
        self.change_entry(project, "removed", id, |e| {
            if e["status"] == "opened" || e["status"] == "removed" {
                return false;
            }
            e["status"] = "removed".into();
            true
        })
    }

    /// The supervisor may lower the cap in an alarm, never raise it.
    pub fn lower_cap(&self, project: &str, to: u64, reason: &str) -> Result<(u64, u64), String> {
        let at = self.now_iso();
        self.update_queue(project, "cap-lowered", |q| {
            let current = effective_cap(q);
            if to >= current {
                return Err(format!(
                    "the cap is {current}; the supervisor may lower it, never raise it"
                ));
            }
            let from = q["capLowered"]
                .get("from")
                .filter(|v| !v.is_null())
                .unwrap_or(&q["cap"])
                .clone();
            q["capLowered"] = json!({"from": from, "to": to,
                "reason": js::slice_to(reason, MAX_HOLD_REASON_CHARS), "at": at});
            Ok((current, to))
        })
    }

    /// Back to the user's number.
    pub fn restore_cap(&self, project: &str) -> Result<u64, String> {
        self.update_queue(project, "cap-restored", |q| {
            if q["capLowered"].is_null() {
                return Err("the cap is not lowered — nothing to restore".into());
            }
            q["capLowered"] = Value::Null;
            Ok(q["cap"].as_u64().unwrap_or(DEFAULT_QUEUE_CAP))
        })
    }

    pub fn hold_entry(&self, project: &str, id: &str, reason: &str) -> Result<(), String> {
        let at = self.now_iso();
        self.update_queue(project, "held", |q| {
            let entry = q["entries"]
                .as_array_mut()
                .and_then(|all| all.iter_mut().find(|e| e["id"] == id))
                .filter(|e| e["status"] == "queued");
            let Some(entry) = entry else {
                return Err(format!("no queued entry \"{id}\""));
            };
            entry["hold"] =
                json!({"reason": js::slice_to(reason, MAX_HOLD_REASON_CHARS), "at": at});
            Ok(())
        })
    }

    /// The list `propose_queue` puts on a card, or why there is none.
    pub fn build_proposal(
        &self,
        project: &str,
        raw: Option<&Value>,
        base: &Value,
        wider_of: &dyn Fn(&Patch) -> Vec<String>,
    ) -> Result<Proposal, String> {
        let raw = raw
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= MAX_PROPOSAL_ENTRIES)
            .ok_or_else(|| format!("a proposal lists 1–{MAX_PROPOSAL_ENTRIES} entries"))?;
        let q = self.read_queue(project);
        let held = q["entries"].as_array().cloned().unwrap_or_default();
        let taken: HashSet<&str> = held
            .iter()
            .filter(|e| e["status"] != "removed" && e["status"] != "expired")
            .map(|e| str_of(e, "id"))
            .collect();
        let mut ids: HashSet<String> = taken.iter().map(|s| (*s).to_string()).collect();
        let mut own = HashSet::new();
        for r in raw {
            let id = js::trim(str_of(r, "id")).to_string();
            if !entry_id(&id) {
                let got = r
                    .get("id")
                    .map_or_else(|| "undefined".into(), json::stringify);
                return Err(format!(
                    "an entry id is 1–40 characters of letters, digits, \".\", \"_\" or \"-\" (got {got})"
                ));
            }
            if taken.contains(id.as_str()) || !own.insert(id.clone()) {
                return Err(format!("the id \"{id}\" is already used"));
            }
            ids.insert(id);
        }
        let mut entries = Vec::new();
        for r in raw {
            let id = js::trim(str_of(r, "id")).to_string();
            let title = js::trim(str_of(r, "title")).to_string();
            let brief = js::trim(str_of(r, "brief"));
            if title.is_empty() {
                return Err(format!("entry \"{id}\" needs a title"));
            }
            if let Some(why) = too_long("the title", &title, 120)
                .or_else(|| too_long("the brief", brief, MAX_SUPERVISOR_MESSAGE_CHARS))
            {
                return Err(format!("entry \"{id}\": {why}"));
            }
            if brief.is_empty() {
                return Err(format!(
                    "entry \"{id}\": the brief needs 1–{MAX_SUPERVISOR_MESSAGE_CHARS} characters"
                ));
            }
            if contains_secret_shape(brief) || contains_secret_shape(&title) {
                return Err(format!(
                    "entry \"{id}\" carries a secret-shaped string (ADR-0127 §6)"
                ));
            }
            let patch = match r.get("posture") {
                Some(p) if p.as_object().is_some_and(|m| !m.is_empty()) => {
                    validate_posture_patch(p).map_err(|e| format!("entry \"{id}\": {e}"))?
                }
                _ => Patch::default(),
            };
            let mut after = Vec::new();
            if let Some(v) = r.get("after") {
                let bad = || {
                    format!("entry \"{id}\": `after` names other entries of the queue, at most 10")
                };
                let all = v.as_array().filter(|a| a.len() <= 10).ok_or_else(bad)?;
                for a in all {
                    let a = a
                        .as_str()
                        .filter(|a| ids.contains(*a) && *a != id)
                        .ok_or_else(bad)?;
                    if !after.iter().any(|x| x == a) {
                        after.push(a.to_string());
                    }
                }
            }
            let mut scope = None;
            if let Some(v) = r.get("scopeRef") {
                scope = read_scope_ref(v).filter(|s| {
                    let p = str_of(s, "path");
                    !Path::new(p).is_absolute() && !p.split(['/', '\\']).any(|part| part == "..")
                });
                if scope.is_none() {
                    return Err(format!(
                        "entry \"{id}\": scopeRef is {{ path, heading }} — a path inside the project, and a heading of its plan document"
                    ));
                }
            }
            let mut entry = json!({"id": id, "title": title, "brief": brief,
                "posture": patched_posture(base, &patch), "wider": wider_of(&patch)});
            if let Some(kind) = r.get("kind").filter(|k| !k.is_null()) {
                let known = self.limits_of(project).kinds;
                let kind = kind.as_str().unwrap_or_default();
                if !known.contains_key(kind) {
                    let names: Vec<&str> = known.keys().map(String::as_str).collect();
                    return Err(format!(
                        "entry \"{id}\": the kinds of work are the user's to name; they named: {}",
                        if names.is_empty() {
                            "none".into()
                        } else {
                            names.join(", ")
                        }
                    ));
                }
                entry["kind"] = kind.into();
            }
            if !after.is_empty() {
                entry["after"] = after.into();
            }
            if let Some(scope) = scope {
                entry["scopeRef"] = scope;
            }
            entries.push(entry);
        }
        let mut warnings = Vec::new();
        let total = taken.len() + entries.len();
        let pending = |e: &Value| e["status"] == "queued" || e["status"] == "opening";
        if total > SCOPE_REF_WARN_ABOVE
            && !entries.iter().any(|e| e.get("scopeRef").is_some())
            && !held
                .iter()
                .any(|e| pending(e) && e.get("scopeRef").is_some())
        {
            warnings.push(format!("This queue holds {total} entries and none names a scopeRef — nothing checks any of them against the plan before it opens."));
        }
        let digest: String =
            Sha256::digest(json::stringify(&Value::from(entries.clone())).as_bytes())
                .iter()
                .take(8)
                .map(|b| format!("{b:02x}"))
                .collect();
        Ok(Proposal {
            entries,
            warnings,
            dedupe_key: format!("queue:{digest}"),
        })
    }

    pub fn queue_view(&self, project: &str) -> Value {
        let q = self.read_queue(project);
        let all = q["entries"].as_array().cloned().unwrap_or_default();
        let mut position = 0;
        let mut entries = Vec::new();
        for e in all.iter().filter(|e| e["status"] != "removed") {
            let pending = e["status"] == "queued" || e["status"] == "opening";
            if pending {
                position += 1;
            }
            let head = str_of(e, "brief")
                .split('\n')
                .take(3)
                .collect::<Vec<_>>()
                .join("\n");
            let posture = &e["posture"];
            let text = |key: &str, none: &str| match posture.get(key) {
                None | Some(Value::Null) => none.to_string(),
                Some(v) => crate::util::show(v),
            };
            let expires =
                js::date_parse(str_of(e, "approvedAt")).map(|at| js::iso(at + QUEUE_EXPIRY_MS));
            let null = Value::Null;
            let or_null = |key: &str| e.get(key).unwrap_or(&null).clone();
            entries.push(json!({
                "id": e["id"],
                "title": e["title"],
                "briefHead": js::slice_to(&head, 400),
                "status": e["status"],
                "position": if pending { Value::from(position) } else { Value::Null },
                "after": e.get("after").cloned().unwrap_or_else(|| json!([])),
                "scopeRef": or_null("scopeRef"),
                "kind": or_null("kind"),
                "posture": {"model": posture["model"], "effort": text("thinkingMode", ""),
                    "strategy": text("permissionStrategy", ""), "mode": text("mode", "agent")},
                "wider": e["wider"],
                "approvedAt": e["approvedAt"],
                "approvedBy": e["approvedBy"],
                "expiresAt": expires,
                "openedAt": or_null("openedAt"),
                "openedSessionId": or_null("openedSessionId"),
                "hold": or_null("hold"),
                "blocked": if e["status"] == "queued" || e["status"] == "failed" { or_null("blocked") } else { Value::Null },
            }));
        }
        let guard = match q["guard"].as_object() {
            Some(g) => json!({"command": g.get("command"), "approvedAt": g.get("approvedAt")}),
            None => Value::Null,
        };
        json!({
            "cap": q["cap"],
            "effectiveCap": effective_cap(&q),
            "capLowered": q["capLowered"],
            "places": self.places_view(project),
            "guard": guard,
            "guardLast": q["guardLast"],
            "entries": entries,
            "asOf": self.now_iso(),
        })
    }
}
