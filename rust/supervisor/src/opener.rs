//! `supervisor-queue-opener.ts`: opens the tabs the user approved on a card,
//! and no other, one at a time, in a fresh worktree, under the cap.

use std::collections::HashSet;
use std::sync::Arc;

use marvin_base::{js, json};
use marvin_trees::setup;
use marvin_trees::stop::unless_stopped;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::locks::QUEUE_LOCK;
use crate::mandate::Raw;
use crate::perform::{Act, Failed, Hands, MANDATE_CODE, NewTab, Perform, Under};
use crate::queue::{effective_cap, is_gated};
use crate::starts::{Stage, Start, under_of};
use crate::stop::STOP_CODE;
use crate::util::{str_of, to_you, warn};
use crate::{scope, shell};

const OPEN_TAB_WINDOW_MS: i64 = 7 * 24 * 3600 * 1000;
const QUEUE_EXPIRY_MS: i64 = 7 * 24 * 3600 * 1000;
/// After these the tab does not exist, so the entry may be tried again.
pub(crate) const NOTHING_OPENED: [&str; 7] = [
    "worktree-failed",
    "meta-failed",
    "budget",
    "machine",
    "start-unrecorded",
    STOP_CODE,
    MANDATE_CODE,
];

const STOPPED_PASS: &str = "ended by the emergency stop";

fn entries(q: &Value) -> impl Iterator<Item = &Value> {
    q["entries"].as_array().into_iter().flatten()
}

/// The identity of the start of an entry. An entry approved again is another
/// one.
pub(crate) fn start_key(e: &Value) -> String {
    format!("queue:{}:{}", str_of(e, "id"), str_of(e, "approvedAt"))
}

const GB: f64 = (1u64 << 30) as f64;

pub(crate) fn free_disk_gb(work_dir: &str) -> Option<f64> {
    let stat = nix::sys::statvfs::statvfs(work_dir).ok()?;
    #[allow(clippy::cast_precision_loss)]
    let free = stat.blocks_available() as f64 * stat.fragment_size() as f64;
    Some(free / GB)
}

fn block(code: &str, reason: String) -> Value {
    json!({"code": code, "reason": reason})
}

impl Supervisor {
    fn queue_line(&self, project: &str, line: Value) {
        let mut entry = json!({"kind": "control", "by": "marvin", "tab": null, "wakeId": null});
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

    /// The tabs that take a place under the cap. One whose record cannot be
    /// read takes one too while its turn runs or its file is recent.
    pub(crate) fn open_tab_count(&self, project: &str) -> Result<usize, String> {
        let Some(dir) = self.data.sessions_dir(project) else {
            return Ok(0);
        };
        let names = match marvin_base::fsx::read_dir_names(&dir) {
            Ok(names) => names,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(why) => return Err(format!("the open tabs could not be read ({why})")),
        };
        let now = self.now_ms();
        let engine = self.engine();
        let recent = |at: i64| now - at < OPEN_TAB_WINDOW_MS;
        Ok(names
            .iter()
            .filter(|name| {
                let Some(id) = name.strip_suffix(".meta.json") else {
                    return false;
                };
                if self.is_supervisor_session(id) {
                    return false;
                }
                let live = || {
                    engine
                        .as_ref()
                        .and_then(|e| e.turns.get(id))
                        .is_some_and(|t| !t.ended())
                };
                match self.meta(project, id) {
                    Some(m) if json::truthy(m.get("closedAt")) => false,
                    Some(m) => {
                        live()
                            || m.get("updatedAt")
                                .and_then(Value::as_str)
                                .and_then(js::date_parse)
                                .is_some_and(recent)
                    }
                    None => {
                        #[allow(clippy::cast_possible_truncation)]
                        let changed = std::fs::metadata(dir.join(name))
                            .map(|m| marvin_base::fsx::mtime_ms(&m) as i64);
                        live() || changed.map_or(true, recent)
                    }
                }
            })
            .count())
    }

    /// The disk floor of a new worktree.
    pub(crate) fn disk_refusal(&self, work_dir: &str) -> Option<String> {
        let floor = self
            .followups
            .trees
            .min_free_bytes(setup::read_setup_config(work_dir).min_free_gb);
        if floor <= 0.0 {
            return None;
        }
        // An unreadable volume is git's to report, with a real error.
        let (free, floor) = (free_disk_gb(work_dir)?, floor / GB);
        (free < floor).then(|| {
            format!("free disk space is below the worktree floor ({free:.0} GB < {floor:.0} GB)")
        })
    }

    pub(crate) async fn merged_branches(
        &self,
        project: &str,
        work_dir: &str,
    ) -> Result<HashSet<String>, String> {
        let trees = &self.followups.trees;
        let halt = self.halt(project).listen();
        Ok(
            unless_stopped(halt, trees.reconcile(work_dir, self.now_ms()))
                .await
                .ok_or(STOPPED_PASS)??
                .iter()
                .filter(|w| w.get("state").and_then(Value::as_str) == Some("merged"))
                .filter_map(|w| w.get("branch").and_then(Value::as_str).map(str::to_string))
                .collect(),
        )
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
        if let Some(mandate) = e["mandateId"].as_str() {
            let (texts, wider) = crate::queue::texts_and_wider(std::slice::from_ref(e));
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            let gated = is_gated(&e["posture"]);
            let grounds = e["grounds"].as_array().map_or(&[][..], Vec::as_slice);
            let own = self.own_words(project, &texts, gated, grounds);
            let raw = Raw::Open {
                texts: &texts,
                wider: &wider,
                gated,
                own: &own,
            };
            if let Err(why) = self.under(project, None, &raw, mandate, || ()) {
                // A pause or a stop passes; anything else is the user's to decide.
                if let Some(pause) = self.global_pause(project) {
                    return Some(pause);
                }
                let reason = format!("approved under a mandate that no longer covers it: {why}");
                if e["blocked"]["code"] != MANDATE_CODE {
                    self.raise_mandate_hold(project, str_of(e, "id"), &reason);
                }
                return Some(block(MANDATE_CODE, reason));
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
        self.raise_hold(
            project,
            id,
            detail,
            json!({"code": "human-only",
                "label": format!("Queued brief \"{id}\" was held: its scope no longer holds"),
                "rule": "ADR-0133 decision 5"}),
            "Check the plan; remove the entry or fix the plan, then release it from the queue.",
        );
    }

    fn raise_mandate_hold(&self, project: &str, id: &str, detail: &str) {
        self.raise_hold(
            project,
            id,
            detail,
            json!({"code": "human-only",
                "label": format!("Queued brief \"{id}\" waits for you: the supervisor's mandate for it ended"),
                "rule": "ADR-0151"}),
            "Release the entry from the queue to open it, or remove it.",
        );
    }

    fn raise_hold(&self, project: &str, id: &str, detail: &str, because: Value, text: &str) {
        let mode = if self.state(project)["mode"] == "autonomous" {
            "autonomous"
        } else {
            "shadow"
        };
        let mut draft = Draft::new(None, "queue", because, mode);
        draft.raw_act = build_raw_act("queue_hold", &json!({"id": id, "detail": detail}));
        draft.queue = json!({"kind": "hold", "entryId": id, "detail": detail});
        draft.recommendation = json!({"actionId": "dismiss", "text": text});
        draft.dedupe_key = Some(format!(
            "queue-scope:{id}:{}",
            marvin_followups::supervisor::ledger::digest_args(&json!({"detail": detail}))
        ));
        // The entry is held and in the ledger either way.
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] no card for the held entry: {why}"));
        }
    }

    fn global_pause(&self, project: &str) -> Option<Value> {
        if let Some(why) = self.stopped(project) {
            return Some(block(STOP_CODE, why.into()));
        }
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
        None
    }

    pub(crate) fn global_block(&self, project: &str, work_dir: &str, q: &Value) -> Option<Value> {
        if let Some(why) = self.global_pause(project) {
            return Some(why);
        }
        let cap = effective_cap(q);
        let count = match self.open_tab_count(project) {
            Ok(count) => count,
            Err(why) => return Some(block("cap", format!("{why} — the queue waits"))),
        };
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
        if let Some(why) = self.followups.machine.hold() {
            return Some(block("machine", why));
        }
        self.disk_refusal(work_dir).map(|why| block("disk", why))
    }

    pub(crate) async fn guard_block(
        &self,
        project: &str,
        work_dir: &str,
    ) -> Result<Option<Value>, String> {
        let command = match self.queue_guard(project) {
            Ok(None) => return Ok(None),
            Ok(Some(command)) => command,
            Err(why) => return Ok(Some(block("guard", why))),
        };
        let halt = self.halt(project);
        let r = shell::run_guard(work_dir, &command, shell::GUARD_TIMEOUT, &halt).await;
        if let Some(why) = self.stopped(project) {
            return Ok(Some(block(STOP_CODE, why.into())));
        }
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
        self.start_at("start.asked");
        let tab = NewTab {
            key: start_key(e),
            first_message: str_of(e, "brief").to_string(),
            title: e["title"].as_str().map(str::to_string),
            posture: e["posture"].clone(),
            // Read again at each step: a mandate's tab needs a reason too.
            grounds: e["grounds"].as_array().cloned().unwrap_or_default().into(),
            ledger_id: Some(line.clone()),
            edited_by_user: false,
            delegation: "answer-questions".into(),
            kind: e["kind"].as_str().map(str::to_string),
            follow: None,
            pull: None,
        };
        let under = e["mandateId"].as_str().map(|id| Under {
            mandate: id.to_string(),
            ledger_id: line.clone(),
            grounds: Vec::new(),
        });
        // Before the entry says `opening`: one that says so and has no start
        // is of an engine that kept none.
        self.begin_start(project, &tab, under.as_ref())?;
        self.edit_queue(project, "opening", |f| {
            of(f, &|t| t["status"] = "opening".into())
        })?;
        self.start_at("start.opening");
        let digest = marvin_followups::supervisor::ledger::digest_args(&json!({"id": id}));
        // Written before the tab exists, so that a crash leaves a trace.
        self.followups.ledger.intent(
            project,
            &json!({"id": line, "verb": "queue.opened", "tab": null, "wakeId": null,
                "reason": format!("opening queued entry \"{id}\""), "argsDigest": digest}),
        )?;
        let hands = Hands {
            under,
            ..self.hands(project, work_dir)
        };
        let opened = hands.perform(Act::OpenTab(Box::new(tab))).await;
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
                let mut code = failed.code.unwrap_or_else(|| "refused".into());
                if code == MANDATE_CODE {
                    match self.global_pause(project) {
                        Some(pause) => code = str_of(&pause, "code").into(),
                        None => self.raise_mandate_hold(project, &id, &failed.error),
                    }
                }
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

    /// The starts of an earlier process: each goes on from where it stands.
    /// They had their place before the restart, so they are not asked for one
    /// again; the message still waits for the working limit.
    async fn go_on_with_starts(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        opened: &mut Vec<String>,
    ) -> Result<(), String> {
        // A tab may have been told and its card not settled.
        for item in self.open_inbox(project) {
            let key = crate::actions::start_key(&item);
            if self
                .start_of(project, &key)
                .is_some_and(|s| s.stage == Stage::Done)
            {
                self.settle_card_of(project, &key);
            }
        }
        let left = self.left_starts(project)?;
        for (start, tab) in &left {
            if self.stopped(project).is_some() {
                return Ok(());
            }
            let queued = start.key.starts_with("queue:");
            let wanted = |e: &&Value| {
                start_key(e) == start.key && (e["status"] == "queued" || e["status"] == "opening")
            };
            let q = self.read_queue(project);
            let entry = entries(&q).find(wanted).cloned();
            if let Some(entry) = entry {
                if self.open_entry(project, work_dir, &entry).await? {
                    opened.push(str_of(&entry, "id").into());
                }
                continue;
            }
            let Some(tab) = tab.as_ref().filter(|_| {
                // An entry that was removed or has expired is not wanted now.
                start.stage == Stage::Sent || !queued
            }) else {
                self.abandon_start(project, work_dir, start).await;
                self.queue_line(
                    project,
                    json!({"verb": "start.abandoned", "decision": "drop", "tab": start.session,
                        "reason": format!("the start \"{}\" was cut off and is not wanted any more — what it had made was taken back", start.key),
                        "reasonCode": "interrupted"}),
                );
                continue;
            };
            let under = under_of(&start.tab);
            let hands = Hands {
                under: under.clone(),
                ..self.hands(project, work_dir)
            };
            let went = hands.perform(Act::OpenTab(Box::new(tab.clone()))).await;
            let (decision, reason) = match &went {
                Ok(_) => ("act", "went on with".to_string()),
                Err(why) => ("refuse", format!("could not go on with ({})", why.error)),
            };
            self.queue_line(
                project,
                json!({"verb": "start.continued", "decision": decision, "tab": start.session,
                    "reason": format!("{reason} the start \"{}\" that a restart cut off", start.key),
                    "reasonCode": "interrupted"}),
            );
            if let Some(under) = &under {
                self.note_continued(project, start, under, went.as_ref().err());
            }
            match &went {
                Ok(_) => self.settle_card_of(project, &start.key),
                Err(why) if why.code.as_deref() == Some(MANDATE_CODE) => {
                    let what = "A restart cut this start off, and it was taken back";
                    self.raise_start_card(project, work_dir, tab, what, &why.error)
                        .await;
                }
                // The user's yes opens another tab.
                Err(why)
                    if under.is_some() && why.code.as_deref() == Some("first-message-refused") =>
                {
                    self.forget_start(project, &start.key, None);
                    let what = "A restart cut this start off";
                    self.raise_start_card(project, work_dir, tab, what, &why.error)
                        .await;
                }
                Err(_) => {}
            }
        }
        // The tab was told, and the entry does not say so yet.
        let q = self.read_queue(project);
        let told = |e: &&Value| {
            e["status"] == "opening" && self.start_of(project, &start_key(e)).is_some()
        };
        for entry in entries(&q).filter(told) {
            if self.open_entry(project, work_dir, entry).await? {
                opened.push(str_of(entry, "id").into());
            }
        }
        self.interrupted_openings(project)
    }

    /// Tabs whose first message was dropped while it waited. An empty one is
    /// taken back, and what asked for it says so: the entry waits in the queue
    /// again, the item is open again, or the user gets the card to open it.
    async fn take_back_dropped(&self, project: &str, work_dir: &str) {
        for (start, tab) in self.dropped_starts(project) {
            let session = start.session.as_str();
            let _one = match self.engine() {
                Some(engine) => {
                    let name = format!("start:{project}:{}", start.key);
                    Some(engine.locks.hold(&name).await)
                }
                None => None,
            };
            // Another pass may have been here meanwhile.
            let same = |s: Start| s.session == session && s.dropped.is_object();
            if !self.start_of(project, &start.key).is_some_and(same) {
                continue;
            }
            let closed = self
                .meta(project, session)
                .is_some_and(|m| json::truthy(m.get("closedAt")));
            if closed {
                self.settle_start(project, &start.key, Stage::Failed);
                continue;
            }
            let taken = self.take_back_start(project, work_dir, &start).await;
            let gone = taken.is_ok();
            let what = match taken {
                Ok(()) => "Its first message was not sent, so the empty tab was taken back".into(),
                Err(kept) => format!("Its first message was not sent; the tab stays ({kept})"),
            };
            let why = str_of(&start.dropped, "reason");
            let said = format!("{what}: {why}");
            self.queue_line(
                project,
                json!({"verb": "start.abandoned", "decision": "drop", "tab": session,
                    "reason": said, "reasonCode": start.dropped["code"]}),
            );
            let at = self.now_iso();
            let mut queued = false;
            let edited = self.edit_queue(project, "blocked", |f| {
                for e in f["entries"].as_array_mut().into_iter().flatten() {
                    if e["status"] != "opened" || e["openedSessionId"] != session {
                        continue;
                    }
                    queued = true;
                    if gone {
                        e["status"] = "queued".into();
                        for key in ["openedAt", "openedSessionId", "openedBranch"] {
                            e[key] = Value::Null;
                        }
                    } else {
                        e["status"] = "failed".into();
                        e["blocked"] =
                            json!({"code": "first-message-dropped", "reason": said, "at": at});
                    }
                }
            });
            if let Err(why) = edited {
                warn(&format!(
                    "[supervisor] the queue still names a tab that was taken back: {why}"
                ));
            }
            let Some(tab) = tab.filter(|_| !queued) else {
                continue;
            };
            if tab.pull.is_some() {
                self.release_pull(project, work_dir, &start.key, &said);
                continue;
            }
            if !gone {
                // The user's yes opens another tab.
                self.forget_start(project, &start.key, None);
            }
            self.raise_start_card(project, work_dir, &tab, &what, why)
                .await;
        }
    }

    /// What became of an act under a mandate whose outcome a restart left open.
    fn note_continued(&self, project: &str, start: &Start, under: &Under, failed: Option<&Failed>) {
        let ledger = &self.followups.ledger;
        let known = ledger.read(project, None, None);
        let intent = known
            .iter()
            .find(|l| l["kind"] == "intent" && l["id"] == under.ledger_id.as_str());
        let Some(mut line) = intent.cloned() else {
            return;
        };
        line["kind"] = "verb".into();
        match failed {
            None => {
                line["decision"] = "act".into();
                line["reason"] = "done under your mandate, after a restart".into();
                line["reasonCode"] = "mandate".into();
                line["openedSessionId"] = start.session.as_str().into();
            }
            Some(why) => {
                line["decision"] = "refuse".into();
                line["reason"] = format!("could not after a restart: {}", why.error).into();
                line["reasonCode"] = why.code.as_deref().unwrap_or("perform-failed").into();
            }
        }
        ledger.append(project, &line);
    }

    /// The tab a mandate no longer opens, for the user to open.
    async fn raise_start_card(
        &self,
        project: &str,
        work_dir: &str,
        tab: &NewTab,
        what: &str,
        why: &str,
    ) {
        let because = json!({"code": "human-only", "label": "Opening a tab is the user's act", "rule": "ADR-0151"});
        let mut draft = Draft::new(None, "new-tab", because, "shadow");
        draft.raw_act = build_raw_act(
            "new_session",
            &json!({"title": tab.title, "firstMessage": tab.first_message,
                "tree": "worktree", "posture": tab.posture}),
        );
        let request = tab.key.strip_prefix("request:").unwrap_or(&tab.key);
        let by = if request.starts_with(crate::verbs::investigate::REQUEST) {
            "supervisor"
        } else {
            "user-message"
        };
        let follow = tab
            .follow
            .as_ref()
            .map(|(until, _)| json!({"until": until}));
        let by = json!({"kind": by, "ref": request});
        draft.new_tab = self.own_tab_card(project, work_dir, tab, &by).await;
        draft.recommendation = json!({"actionId": "open",
            "text": format!("{what}: {}", to_you(why))});
        draft.grounds = tab.grounds.as_array().cloned().unwrap_or_default();
        draft.act = json!({"type": "new-tab", "requestId": request, "title": tab.title,
            "posture": tab.posture, "grounds": tab.grounds, "delegation": tab.delegation,
            "follow": follow, "tookBack": true});
        draft.dedupe_key = Some(format!("start:{}", tab.key));
        if let Err(why) = self.ask_anew(project, draft) {
            warn(&format!("[supervisor] no card for the start: {why}"));
        }
    }

    /// The card whose click began this start.
    fn settle_card_of(&self, project: &str, key: &str) {
        for item in self.open_inbox(project) {
            let id = str_of(&item, "id");
            if item["act"]["type"] == "new-tab"
                && crate::actions::start_key(&item) == key
                && !self.inbox_in_flight(id)
            {
                self.settle_inbox_item(project, id, "resolved", "user");
            }
        }
    }

    pub(crate) fn hands(self: &Arc<Self>, project: &str, work_dir: &str) -> Hands {
        Hands {
            supervisor: self.clone(),
            project: project.to_string(),
            work_dir: work_dir.to_string(),
            token: self.followups.supervisor.current_token(),
            hand: Hand::Unkeyed,
            under: None,
        }
    }

    /// An entry left `opening` by a process that kept no record of the start.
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
            let merged = self.merged_branches(project, work_dir).await?;
            let mut eligible = Vec::new();
            for e in entries(&q).filter(|e| e["status"] == "queued") {
                match self.entry_block(project, work_dir, &q, e, &merged) {
                    Some(why) => {
                        self.set_blocked(project, &[str_of(e, "id").to_string()], Some(&why))?;
                    }
                    None => eligible.push(e.clone()),
                }
            }
            if eligible.is_empty() {
                break;
            }
            let ids: Vec<String> = eligible
                .iter()
                .map(|e| str_of(e, "id").to_string())
                .collect();
            if let Some(why) = self.global_block(project, work_dir, &q) {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
            // A kind that is full holds its own entries, not the others.
            let mut next = None;
            for e in &eligible {
                match self.place_refusal(project, e["kind"].as_str()) {
                    Some(why) => {
                        let ids = [str_of(e, "id").to_string()];
                        self.set_blocked(project, &ids, Some(&block("working", why)))?;
                    }
                    None => {
                        next = Some(str_of(e, "id").to_string());
                        break;
                    }
                }
            }
            let Some(id) = next else { break };
            if let Some(why) = self.guard_block(project, work_dir).await? {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
            // The guard took time: off, paused or full by now means wait.
            let q = self.read_queue(project);
            if let Some(why) = self.global_block(project, work_dir, &q) {
                self.set_blocked(project, &ids, Some(&why))?;
                break;
            }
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
        if self.stopped(project).is_some() {
            return opened;
        }
        let left = self.left_starts(project).map_or(true, |l| !l.is_empty());
        let first = self.first_look_at_starts(project);
        if !left
            && !first
            && self.dropped_starts(project).is_empty()
            && !self.pulls_matter(project)
            && !entries(&self.read_queue(project))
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
        self.take_back_dropped(project, &work_dir).await;
        let state = self.state(project);
        let done = if state["mode"] == "off" || state["paused"] == true {
            Ok(())
        } else {
            self.go_on_with_starts(project, &work_dir, &mut opened)
                .await
        };
        let done = match done {
            Ok(()) => self.queue_steps(project, &work_dir, &mut opened).await,
            Err(why) => Err(why),
        };
        // What the user asked for by name goes first.
        if done.is_ok() {
            self.pull_ready(project, &work_dir, &mut opened).await;
        }
        if let Err(why) = done
            && self.stopped(project).is_none()
        {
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
