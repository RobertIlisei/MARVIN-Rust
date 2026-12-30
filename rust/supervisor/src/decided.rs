//! "Decided for you" (ADR-0151, decision 7): what was done under a mandate or a
//! one-time permission, newest first, and the few acts of it that can be taken back.

use std::path::Path;

use marvin_base::json::truthy;
use marvin_sessions::posture::{Actor, Patch, validate_posture_patch};
use marvin_turns::answer::Hand;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::mandate::Category;
use crate::program::PROGRAM;
use crate::util::str_of;

pub const MAX_SHOWN: usize = 200;
const UNDONE: &str = "decided.undone";

/// What undoing it would do.
enum Undo {
    Reopen(String),
    /// Queue entries that have not opened.
    Remove(Vec<String>),
    Reset {
        session: String,
        patch: Patch,
    },
}

impl Undo {
    fn what(&self) -> String {
        match self {
            Self::Reopen(_) => "Open the tab again.".into(),
            Self::Remove(ids) => {
                format!(
                    "Take what has not opened out of the queue: {}.",
                    ids.join(", ")
                )
            }
            Self::Reset { patch, .. } => {
                let back = [&patch.model, &patch.thinking_mode];
                let back: Vec<&str> = back.into_iter().flatten().map(String::as_str).collect();
                format!("Set it back to {}.", back.join(", "))
            }
        }
    }
}

fn is_decided(e: &Value) -> bool {
    (e["kind"] == "verb" || e["kind"] == "intent" || e["kind"] == PROGRAM)
        && !(str_of(e, "mandateId").is_empty() && str_of(e, "grantId").is_empty())
}

impl Supervisor {
    fn undoable(&self, project: &str, e: &Value) -> Result<Undo, String> {
        match str_of(e, "decision") {
            "act" => {}
            "" => return Err("Nothing says whether it happened; look at the tab.".into()),
            _ => return Err("It was not done.".into()),
        }
        let tab = str_of(e, "tab");
        match Category::ALL
            .into_iter()
            .find(|c| e["category"] == c.as_str())
        {
            Some(Category::Accept | Category::Close) => self.reopenable(project, tab, e),
            Some(Category::Open) if e["entries"].is_array() => {
                let queue = self.read_queue(project);
                let waits = |id: &&Value| {
                    queue["entries"].as_array().is_some_and(|all| {
                        all.iter().any(|q| {
                            q["id"] == **id
                                && q["status"] == "queued"
                                && q["mandateId"] == e["mandateId"]
                        })
                    })
                };
                let all = e["entries"].as_array().into_iter().flatten();
                let left: Vec<String> = all
                    .filter(waits)
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect();
                if left.is_empty() {
                    return Err("Every entry has opened, or is out of the queue.".into());
                }
                Ok(Undo::Remove(left))
            }
            Some(Category::Open) => Err("The tab was opened and has started; close it.".into()),
            Some(Category::Model) => self.resettable(project, tab, e),
            Some(Category::Questions) => {
                Err("The tab has read the answer; write to the tab instead.".into())
            }
            Some(Category::Plans) => {
                Err("The tab has started on the plan; stop it instead.".into())
            }
            _ => Err("The tab has done it; what it changed is in the tab's branch.".into()),
        }
    }

    fn reopenable(&self, project: &str, tab: &str, e: &Value) -> Result<Undo, String> {
        let meta = self
            .meta(project, tab)
            .ok_or("The tab's record is gone; its branch was kept.")?;
        let closed = meta.get("closedAt").and_then(Value::as_str).unwrap_or("");
        if closed.is_empty() {
            return Err("The tab is open again.".into());
        }
        if closed > str_of(e, "at") {
            return Err("The tab was opened and closed again since.".into());
        }
        let tree = meta.get("tree").cloned().unwrap_or_default();
        if tree["mode"] == "worktree" && !Path::new(str_of(&tree, "path")).is_dir() {
            return Err("The tab's folder was cleaned up since; its branch was kept.".into());
        }
        Ok(Undo::Reopen(tab.into()))
    }

    fn resettable(&self, project: &str, tab: &str, e: &Value) -> Result<Undo, String> {
        let set = &e["rawAct"]["input"]["posture"];
        let now = self
            .meta(project, tab)
            .filter(|m| !truthy(m.get("closedAt")))
            .and_then(|m| m.get("posture").cloned())
            .ok_or("The tab is closed.")?;
        let mut back = Map::new();
        for (key, value) in set.as_object().into_iter().flatten() {
            if now[key] != *value {
                return Err("It was changed again since.".into());
            }
            if e["previous"][key].is_null() {
                return Err("The tab had no setting of its own before.".into());
            }
            back.insert(key.clone(), e["previous"][key].clone());
        }
        let patch = validate_posture_patch(&back.into())
            .map_err(|_| "What it was before is not recorded.")?;
        Ok(Undo::Reset {
            session: tab.into(),
            patch,
        })
    }

    /// Newest first, at most `limit`.
    pub fn decided(&self, project: &str, limit: usize) -> Vec<Value> {
        let entries = self.followups.ledger.read(project, None, None);
        let undone = |id: &str| {
            let of = |l: &&Value| l["verb"] == UNDONE && l["undoes"] == id;
            entries.iter().find(of).map(|l| l["at"].clone())
        };
        entries
            .iter()
            .rev()
            .filter(|e| is_decided(e))
            .take(limit)
            .map(|e| {
                let id = str_of(e, "id");
                let undone = undone(id);
                let undo = match &undone {
                    Some(_) => Err("It was undone.".into()),
                    None => self.undoable(project, e),
                };
                let undo = match undo {
                    Ok(undo) => json!({"possible": true, "what": undo.what()}),
                    Err(why) => json!({"possible": false, "why": why}),
                };
                let label = Category::ALL
                    .into_iter()
                    .find(|c| e["category"] == c.as_str())
                    .map_or("Allowed once by you", Category::label);
                let outcome = match str_of(e, "decision") {
                    "act" => "done",
                    "" => "unknown",
                    _ => "failed",
                };
                json!({"id": id, "at": e["at"], "verb": e["verb"], "tab": e["tab"],
                    "tabTitle": self.tab_title(project, str_of(e, "tab")),
                    "category": e["category"], "label": label, "by": e["by"].as_str().unwrap_or("supervisor"), "mandateId": e["mandateId"], "grantId": e["grantId"],
                    "reason": e["reason"], "grounds": e["grounds"], "rawAct": e["rawAct"],
                    "outcome": outcome, "undoneAt": undone, "undo": undo})
            })
            .collect()
    }

    /// The user takes one back.
    pub(crate) async fn undo_decided(
        &self,
        project: &str,
        id: &str,
        hand: Hand,
    ) -> Result<String, (u16, String)> {
        let entries = self.followups.ledger.read(project, None, None);
        let found = entries.iter().find(|e| is_decided(e) && e["id"] == id);
        let line = found.ok_or((404, "nothing was decided under that id".to_string()))?;
        let undo = self.undoable(project, line).map_err(|why| (409, why))?;
        let what = undo.what();
        match undo {
            Undo::Reopen(session) => {
                let body = json!({"projectId": project, "sessionId": session, "reopen": true});
                let reply = self.followups.meta_put(body.to_string().as_bytes()).await;
                if reply.status != 200 {
                    return Err((reply.status, "the tab could not be opened again".into()));
                }
            }
            Undo::Remove(ids) => {
                let removed = ids
                    .iter()
                    .filter(|id| self.remove_entry(project, id))
                    .count();
                if removed == 0 {
                    return Err((409, "they opened a moment ago".into()));
                }
            }
            Undo::Reset { session, patch } => self
                .change_posture(project, &session, &patch, Actor::User)
                .await
                .map_err(|f| (f.status, f.error))?,
        }
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": UNDONE, "by": hand.name(), "tab": line["tab"], "wakeId": null,
                "undoes": id, "reason": format!("{}: {what}", hand.name())}),
        );
        Ok(what)
    }
}
