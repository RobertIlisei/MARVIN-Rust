//! `supervisor-queue-opener.ts`: opens the tabs the user approved on a card,
//! and no other, one at a time, in a fresh worktree, under the cap.

use std::collections::HashSet;
use std::sync::Arc;

use marvin_base::{js, json};
use marvin_sessions::meta;
use marvin_trees::setup;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::locks::QUEUE_LOCK;
use crate::perform::{Act, Hands, NewTab, Perform};
use crate::queue::effective_cap;
use crate::util::{str_of, warn};
use crate::{scope, shell};

const OPEN_TAB_WINDOW_MS: i64 = 7 * 24 * 3600 * 1000;
const QUEUE_EXPIRY_MS: i64 = 7 * 24 * 3600 * 1000;
/// After these the tab does not exist, so the entry may be tried again.
const NOTHING_OPENED: [&str; 3] = ["worktree-failed", "meta-failed", "budget"];

fn entries(q: &Value) -> impl Iterator<Item = &Value> {
    q["entries"].as_array().into_iter().flatten()
}

fn block(code: &str, reason: String) -> Value {
    json!({"code": code, "reason": reason})
}

impl Supervisor {
    fn queue_line(&self, project: &str, line: Value) {
        let mut entry = json!({"kind": "control", "tab": null, "wakeId": null});
        if let (Some(entry), Value::Object(line)) = (entry.as_object_mut(), line) {
            entry.extend(line);
        }
        // A line that fails must not stop the queue; the entry's block says why.
        self.followups.ledger.append(project, &entry);
    }

    /// Changes entries of the queue; a failure to save stops the pass.
    fn edit_queue(
        &self,
        project: &str,
        change: &str,
        edit: impl FnOnce(&mut Value),
    ) -> Result<(), String> {
        self.update_queue(project, change, |q| {
            edit(q);
            Ok(())
        })
    }

    fn set_blocked(
        &self,
        project: &str,
        ids: &[String],
        with: Option<&Value>,
    ) -> Result<(), String> {
        let q = self.read_queue(project);
        let changed: Vec<&String> = ids
            .iter()
            .filter(|id| {
                entries(&q).any(|e| {
                    str_of(e, "id") == id.as_str()
                        && match with {
                            Some(with) => {
                                e["blocked"]["code"] != with["code"]
                                    || e["blocked"]["reason"] != with["reason"]
                            }
                            None => json::truthy(e.get("blocked")),
                        }
                })
            })
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let at = self.now_iso();
        self.edit_queue(project, "blocked", |f| {
            for e in f["entries"].as_array_mut().into_iter().flatten() {
                if changed.iter().any(|id| str_of(e, "id") == id.as_str()) {
                    e["blocked"] = with.map_or(Value::Null, |w| {
                        let mut b = w.clone();
                        b["at"] = at.as_str().into();
                        b
                    });
                }
            }
        })
    }

    fn open_tab_count(&self, project: &str) -> usize {
        let now = self.now_ms();
        let engine = self.engine();
        meta::list_session_metas(&self.data, project)
            .unwrap_or_default()
            .iter()
            .filter(|m| {
                let id = m
                    .get("marvinSessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if json::truthy(m.get("closedAt")) || self.is_supervisor_session(id) {
                    return false;
                }
                let live = engine
                    .as_ref()
                    .and_then(|e| e.turns.get(id))
                    .is_some_and(|t| !t.ended());
                let updated = m
                    .get("updatedAt")
                    .and_then(Value::as_str)
                    .and_then(js::date_parse);
                live || updated.is_some_and(|at| now - at < OPEN_TAB_WINDOW_MS)
            })
            .count()
    }

    /// The disk floor of a new worktree.
    pub(crate) fn disk_refusal(&self, work_dir: &str) -> Option<String> {
        const GB: f64 = (1u64 << 30) as f64;
        let floor = self
            .followups
            .trees
            .min_free_bytes(setup::read_setup_config(work_dir).min_free_gb);
        if floor <= 0.0 {
            return None;
        }
        // An unreadable volume is git's to report, with a real error.
        let stat = nix::sys::statvfs::statvfs(work_dir).ok()?;
        #[allow(clippy::cast_precision_loss)]
        let free = stat.blocks_available() as f64 * stat.fragment_size() as f64;
        (free < floor).then(|| {
            format!(
                "free disk space is below the worktree floor ({:.0} GB < {:.0} GB)",
                free / GB,
                floor / GB
            )
        })
    }

    async fn merged_branches(&self, work_dir: &str) -> Result<HashSet<String>, String> {
        Ok(self
            .followups
            .trees
            .reconcile(work_dir, self.now_ms())
            .await?
            .iter()
            .filter(|w| w.get("state").and_then(Value::as_str) == Some("merged"))
            .filter_map(|w| w.get("branch").and_then(Value::as_str).map(str::to_string))
            .collect())
    }

    fn entry_block(
        &self,
        project: &str,
        work_dir: &str,
        q: &Value,
        e: &Value,
        merged: &HashSet<String>,
    ) -> Option<Value> {
        if e["hold"].is_object() {
            return Some(block(
                "held",
                format!("held by the supervisor: {}", str_of(&e["hold"], "reason")),
            ));
        }
        for after in e["after"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let before = entries(q).find(|x| str_of(x, "id") == after);
            let status = before.map(|p| str_of(p, "status"));
            if matches!(status, None | Some("removed" | "expired" | "failed")) {
                return Some(block(
                    "after",
                    format!(
                        "waiting for \"{after}\", which is {} and will not merge",
                        status.unwrap_or("not in the queue")
                    ),
                ));
            }
            let branch = before
                .map(|p| str_of(p, "openedBranch"))
                .unwrap_or_default();
            if status != Some("opened") || branch.is_empty() {
                return Some(block(
                    "after",
                    format!("waiting for \"{after}\" to open and merge"),
                ));
            }
            if !merged.contains(branch) {
                return Some(block(
                    "after",
                    format!("waiting for \"{after}\" ({branch}) to be merged"),
                ));
            }
        }
        let held = scope::check(work_dir, e)?;
        if e["blocked"]["code"] != "scope" || e["blocked"]["reason"] != held.reason.as_str() {
            let id = str_of(e, "id");
            self.raise_scope_hold(project, id, &held.detail);
            self.queue_line(
                project,
                json!({"verb": "queue.scope", "decision": "escalate",
                    "reason": format!("held \"{id}\": {}", held.detail), "reasonCode": "scope",
                    "argsDigest": marvin_followups::supervisor::ledger::digest_args(&json!({"id": id}))}),
            );
        }
        Some(block("scope", held.reason))
    }

    fn raise_scope_hold(&self, project: &str, id: &str, detail: &str) {
        let mode = if self.state(project)["mode"] == "autonomous" {
            "autonomous"
        } else {
            "shadow"
        };
        let mut draft = Draft::new(
            None,
            "queue",
            json!({"code": "human-only",
                "label": format!("Queued brief \"{id}\" was held: its scope no longer holds"),
                "rule": "ADR-0133 decision 5"}),
            mode,
        );
        draft.raw_act = build_raw_act("queue_hold", &json!({"id": id, "detail": detail}));
        draft.queue = json!({"kind": "hold", "entryId": id, "detail": detail});
        draft.recommendation = json!({"actionId": "dismiss",
            "text": "Check the plan; remove the entry or fix the plan, then release it from the queue."});
        draft.dedupe_key = Some(format!(
            "queue-scope:{id}:{}",
            marvin_followups::supervisor::ledger::digest_args(&json!({"detail": detail}))
        ));
        // The entry is held and in the ledger either way.
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] no card for the held entry: {why}"));
        }
    }

    fn global_block(&self, project: &str, work_dir: &str, q: &Value) -> Option<Value> {
        let state = self.state(project);
        let refusal = if state["mode"] == "off" {
            Some("the supervisor is off")
        } else if state["paused"] == true {
            Some("the supervisor is paused")
        } else {
            None
        };
        if let Some(why) = refusal {
            return Some(block("supervisor", format!("{why} — the queue waits")));
        }
        let cap = effective_cap(q);
        let count = self.open_tab_count(project);
        if count as u64 >= cap {
            let lowered = if q["capLowered"].is_object() {
                format!(
                    " (lowered from {}: {})",
                    crate::util::show(&q["cap"]),
                    str_of(&q["capLowered"], "reason")
                )
            } else {
                String::new()
            };
            let s = if count == 1 { "" } else { "s" };
            return Some(block(
                "cap",
                format!("{count} tab{s} open, cap {cap}{lowered}"),
            ));
        }
        self.disk_refusal(work_dir).map(|why| block("disk", why))
    }

    async fn guard_block(
        &self,
        project: &str,
        work_dir: &str,
        q: &Value,
    ) -> Result<Option<Value>, String> {
        let Some(command) = q["guard"]["command"].as_str() else {
            return Ok(None);
        };
        let r = shell::run_guard(work_dir, command, shell::GUARD_TIMEOUT).await;
        let exit = if r.ok { Some(0) } else { r.exit_code };
        let at = self.now_iso();
        self.edit_queue(project, "blocked", |f| {
            f["guardLast"] =
                json!({"at": at, "ok": r.ok, "exitCode": exit, "timedOut": r.timed_out});
        })?;
        if r.ok {
            return Ok(None);
        }
        let why = if r.timed_out {
            "timed out".to_string()
        } else {
            match r.exit_code {
                None => format!("did not run: {}", r.detail),
                Some(code) => format!("exited {code}"),
            }
        };
        self.queue_line(
            project,
            json!({"verb": "queue.guard", "decision": "refuse",
                "reason": format!("the guard command {why} — the queue is held"), "reasonCode": "guard",
                "argsDigest": marvin_followups::supervisor::ledger::digest_args(&json!({"command": command}))}),
        );
        Ok(Some(block("guard", format!("the guard command {why}"))))
    }

    /// The one way a queued tab is opened. The entry is marked `opening`
    /// first, so a crash never opens it a second time.
    async fn open_entry(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        e: &Value,
    ) -> Result<bool, String> {
        let line = uuid::Uuid::new_v4().to_string();
        let id = str_of(e, "id").to_string();
        let of = |f: &mut Value, edit: &dyn Fn(&mut Value)| {
            for t in f["entries"].as_array_mut().into_iter().flatten() {
                if str_of(t, "id") == id {
                    edit(t);
                    break;
                }
            }
        };
        self.edit_queue(project, "opening", |f| {
            of(f, &|t| t["status"] = "opening".into())
        })?;
        let digest = marvin_followups::supervisor::ledger::digest_args(&json!({"id": id}));
        // Written before the tab exists, so that a crash leaves a trace.
        self.followups.ledger.intent(
            project,
            &json!({"id": line, "verb": "queue.opened", "tab": null, "wakeId": null,
                "reason": format!("opening queued entry \"{id}\""), "argsDigest": digest}),
        )?;
        let hands = Hands {
            supervisor: self.clone(),
            project: project.to_string(),
            work_dir: work_dir.to_string(),
            token: self.followups.supervisor.current_token(),
        };
        let opened = hands
            .perform(Act::OpenTab(Box::new(NewTab {
                first_message: str_of(e, "brief").to_string(),
                title: e["title"].as_str().map(str::to_string),
                posture: e["posture"].clone(),
                grounds: json!([]),
                ledger_id: Some(line.clone()),
                edited_by_user: false,
                delegation: "answer-questions".into(),
                follow: None,
            })))
            .await;
        let at = self.now_iso();
        match opened {
            Ok(done) => {
                let session = done.session.unwrap_or_default();
                let branch = self.meta(project, &session).and_then(|m| {
                    let tree = m.get("tree")?;
                    (tree["mode"] == "worktree")
                        .then(|| tree["branch"].as_str().map(str::to_string))?
                });
                self.edit_queue(project, "opened", |f| {
                    of(f, &|t| {
                        t["status"] = "opened".into();
                        t["openedAt"] = at.as_str().into();
                        t["openedSessionId"] = session.as_str().into();
                        if let Some(branch) = &branch {
                            t["openedBranch"] = branch.as_str().into();
                        }
                        t["blocked"] = Value::Null;
                    });
                })?;
                self.queue_line(
                    project,
                    json!({"id": line, "tab": session, "verb": "queue.opened", "decision": "act",
                        "reason": format!("opened queued entry \"{id}\" ({}) in a fresh worktree at the posture the user approved", str_of(e, "title")),
                        "reasonCode": "approved-queue", "argsDigest": digest}),
                );
                Ok(true)
            }
            Err(failed) => {
                let code = failed.code.unwrap_or_else(|| "refused".into());
                let tab_exists = !NOTHING_OPENED.contains(&code.as_str());
                self.edit_queue(project, "blocked", |f| {
                    of(f, &|t| {
                        t["status"] = if tab_exists { "failed" } else { "queued" }.into();
                        t["blocked"] = json!({"code": code, "reason": js::slice_to(&failed.error, 400), "at": at});
                    });
                })?;
                self.queue_line(
                    project,
                    json!({"id": line, "verb": "queue.refused", "decision": "refuse",
                        "reason": format!("could not open \"{id}\": {}", failed.error),
                        "reasonCode": code, "argsDigest": digest}),
                );
                Ok(false)
            }
        }
    }

    fn expire_queue(&self, project: &str) -> Result<(), String> {
        let now = self.now_ms();
        let stale: Vec<String> = entries(&self.read_queue(project))
            .filter(|e| {
                e["status"] == "queued"
                    && js::date_parse(str_of(e, "approvedAt"))
                        .is_some_and(|at| now - at > QUEUE_EXPIRY_MS)
            })
            .map(|e| str_of(e, "id").to_string())
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        self.edit_queue(project, "expired", |f| {
            for e in f["entries"].as_array_mut().into_iter().flatten() {
                if stale.iter().any(|id| id == str_of(e, "id")) {
                    e["status"] = "expired".into();
                }
            }
        })?;
        for id in stale {
            self.queue_line(
                project,
                json!({"verb": "queue.expired", "decision": "drop",
                    "reason": format!("\"{id}\" was not opened within 7 days of its approval — it expired; the user may approve it again"),
                    "reasonCode": "expired",
                    "argsDigest": marvin_followups::supervisor::ledger::digest_args(&json!({"id": id}))}),
            );
        }
        Ok(())
    }

    /// An entry left `opening` by a process that ended.
    fn interrupted_openings(&self, project: &str) -> Result<(), String> {
        let stuck: Vec<String> = entries(&self.read_queue(project))
            .filter(|e| e["status"] == "opening")
            .map(|e| str_of(e, "id").to_string())
            .collect();
        if stuck.is_empty() {
            return Ok(());
        }
        let at = self.now_iso();
        self.edit_queue(project, "blocked", |f| {
            for e in f["entries"].as_array_mut().into_iter().flatten() {
                if e["status"] == "opening" {
                    e["status"] = "failed".into();
                    e["blocked"] = json!({"code": "interrupted",
                        "reason": "an earlier opening did not finish — check the tab list, then release or remove this entry",
                        "at": at});
                }
            }
        })?;
        for id in stuck {
            self.queue_line(
                project,
                json!({"verb": "queue.refused", "decision": "refuse",
                    "reason": format!("\"{id}\" was mid-opening when the process ended — held for the user"),
                    "reasonCode": "interrupted"}),
            );
        }
        Ok(())
    }

    async fn queue_steps(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        opened: &mut Vec<String>,
    ) -> Result<(), String> {
        for _ in 0..50 {
            self.expire_queue(project)?;
            let q = self.read_queue(project);
            let merged = self.merged_branches(work_dir).await?;
            let mut eligible = Vec::new();
            for e in entries(&q).filter(|e| e["status"] == "queued") {
                match self.entry_block(project, work_dir, &q, e, &merged) {
                    Some(why) => {
                        self.set_blocked(project, &[str_of(e, "id").to_string()], Some(&why))?;
                    }
                    None => eligible.push(e.clone()),
                }
            }
            let Some(next) = eligible.first() else { break };
            let ids: Vec<String> = eligible
                .iter()
                .map(|e| str_of(e, "id").to_string())
                .collect();
            if let Some(why) = self.global_block(project, work_dir, &q) {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
            if let Some(why) = self.guard_block(project, work_dir, &q).await? {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
            // The guard took time: off, paused or full by now means wait.
            let q = self.read_queue(project);
            if let Some(why) = self.global_block(project, work_dir, &q) {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
            let id = str_of(next, "id").to_string();
            let Some(next) = entries(&q)
                .find(|e| str_of(e, "id") == id && e["status"] == "queued")
                .cloned()
            else {
                continue;
            };
            self.set_blocked(project, std::slice::from_ref(&id), None)?;
            if !self.open_entry(project, work_dir, &next).await? {
                break;
            }
            opened.push(id);
        }
        Ok(())
    }

    /// One pass of one project's queue. The caller lets one run at a time.
    /// What it answers: the entries it opened.
    pub async fn open_queued(self: &Arc<Self>, project: &str) -> Vec<String> {
        let mut opened = Vec::new();
        let Some(work_dir) = self.work_dir(project) else {
            return opened;
        };
        if !entries(&self.read_queue(project))
            .any(|e| e["status"] == "queued" || e["status"] == "opening")
        {
            return opened;
        }
        if !self.acquire_lock(project, QUEUE_LOCK) {
            self.queue_line(
                project,
                json!({"verb": "queue.refused", "decision": "refuse",
                    "reason": "another process holds this project's opener lock — this one opens nothing",
                    "reasonCode": "lock-held"}),
            );
            return opened;
        }
        let done = match self.interrupted_openings(project) {
            Ok(()) => self.queue_steps(project, &work_dir, &mut opened).await,
            Err(why) => Err(why),
        };
        if let Err(why) = done {
            self.queue_line(
                project,
                json!({"verb": "queue.error", "decision": "refuse",
                    "reason": format!("the opener failed: {}", js::slice_to(&why, 200)),
                    "reasonCode": "opener-error"}),
            );
        }
        opened
    }
}
