//! `turn-orchestrator.ts`: one turn from its start to its end, and the turns
//! that follow it.

use std::sync::{Arc, Mutex};

use marvin_base::async_lock::LockGuard;
use marvin_base::{js, json};
use marvin_sessions::attention::{self, Facts};
use marvin_sessions::meta::{self, Meta, TurnStart};
use marvin_sessions::posture::{api_posture_hold, lookup_in, scheduled_turn_posture};
use marvin_sessions::recovery::{classify_turn_failure, unknown_outcome_notice};
use marvin_sessions::transcript::append_session_turn;
use marvin_sessions::wait_stretch;
use marvin_sessions::watch::plan_progress;
use serde_json::{Map, Value, json};

use crate::confirms::CardSummary;
use crate::engine::{Engine, lock};
use crate::host::{BoxFuture, RunInput, RunResult, StartTurn, TurnDone, TurnHost, WakeupRecord};
use crate::registry::{Event, Kind, LiveTurn, NewTurn, SUPERVISOR_CANCEL_MESSAGE, Terminal};
use crate::supervisor::{Marks, TouchBy};
use crate::turn_input::TurnInput;
use crate::{effort, pending, telemetry, transient};

pub const PORT_BLOCK_SIZE: u64 = 10;

/// `session:<id>`: everything that starts, closes or moves one chat tab.
pub use marvin_base::keyed_lock::session_lock_key;

/// What `runDetachedTurn` is given; the turn itself names the session.
#[derive(Debug, Clone, Default)]
pub struct TurnParams {
    pub message: String,
    pub cwd: String,
    pub work_dir: Option<String>,
    pub session_context: Option<String>,
    pub session_tree: Option<Value>,
    pub model: String,
    pub advisor_model: Option<String>,
    pub permission_strategy: String,
    pub playwright_enabled: Option<bool>,
    pub mode: Option<String>,
    pub thinking_mode: String,
    pub advisor_thinking_mode: Option<String>,
    pub session_id: Option<String>,
    pub append_system_prompt: String,
    pub personality: String,
    pub plan_context: Option<String>,
    pub queued_id: Option<String>,
    pub wakeup_depth: Option<i64>,
}

/// The paragraph that tells the model which tree it is in.
pub fn session_context(
    tree: &Value,
    work_dir: &str,
    setup: Option<&Value>,
    port_base: impl FnOnce(&str) -> Option<u64>,
) -> Option<String> {
    let text = |key| tree.get(key).and_then(Value::as_str).unwrap_or_default();
    let list = |of: Option<&Value>, key: &str| -> Vec<String> {
        of.and_then(|v| v.get(key))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    if text("mode") != "worktree" {
        let lane = list(Some(tree), "lane");
        return (!lane.is_empty()).then(|| {
            format!(
                "This tab shares the project checkout with other sessions and owns these paths: {}. Edits outside them and HEAD-moving git commands raise a confirm.",
                lane.join(", ")
            )
        });
    }
    let (symlinked, copied) = (list(setup, "symlinked"), list(setup, "copied"));
    let or_none = |s: String| if s.is_empty() { "none".into() } else { s };
    let prepared = if symlinked.is_empty() && copied.is_empty() {
        String::new()
    } else {
        format!(
            " Dependencies are shared with the main checkout by symlink ({}); ignored files copied in: {}. Do not reinstall dependencies unless a symlinked directory is missing.",
            or_none(symlinked.join(", ")),
            or_none(
                copied
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    };
    let excluded = list(setup, "sparseExclude");
    let sparse = if excluded.is_empty() {
        String::new()
    } else {
        format!(
            " This worktree is a sparse checkout: {} {} deliberately not checked out. Read them from the main checkout ({work_dir}) when you need them; do not create files under them here — git will not see them.",
            excluded.join(", "),
            if excluded.len() == 1 { "is" } else { "are" },
        )
    };
    let reserved = list(setup, "notApplied");
    let not_applied = if reserved.is_empty() {
        String::new()
    } else {
        format!(
            " From .marvin/worktree.json, env not applied: {} (reserved names). Say so if a command needed one.",
            reserved.join(", ")
        )
    };
    let unanswered = if setup
        .and_then(|s| s.get("gitUnanswered"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        let left_out = if list(setup, "symlinked").is_empty() {
            "nothing was symlinked or copied"
        } else {
            "no file was copied"
        };
        format!(
            " Git did not say which files are ignored, so {left_out} into this worktree; the next tab asks again. Say so if a dependency or an env file is missing."
        )
    } else {
        String::new()
    };
    let path = text("path");
    let ports = port_base(path).map_or_else(String::new, |base| {
        format!(
            " This tab has ports {base}-{} to itself (MARVIN_PORT_BASE, MARVIN_PORT_COUNT): use them for any server you start.",
            base + PORT_BLOCK_SIZE - 1
        )
    });
    Some(format!(
        "You are working in an isolated git worktree at {path} on branch {} (cut from {}). The project checkout at {work_dir} is read-only from this tab; edits belong in the worktree, relative paths already resolve there; the same tracked files exist in both, so name files by their worktree path, not the main checkout's. Reading from the main checkout is allowed; a command that writes into it raises a confirm. Commit on this branch — the user merges.{prepared}{sparse}{not_applied}{unanswered}{ports} The backlog under THIS worktree's .marvin/backlog is a stale snapshot: use backlog_list / backlog_add / backlog_claim, which read the live store. Other tabs run at the same time — before fixing something you found on your own, check backlog_list for a matching item marked doing (another tab holds it), and claim the item you take.",
        text("branch"),
        js::slice_to(text("base"), 7),
    ))
}

/// Records and sends for one running turn.
struct Host {
    engine: Arc<Engine>,
    turn: Arc<LiveTurn>,
    cwd: String,
    queued_id: Option<String>,
    capture: Mutex<Option<Value>>,
    /// Why the transcript could not be written. The turn is stopped.
    failed: Mutex<Option<String>>,
}

impl Host {
    fn dequeue(&self) {
        if let Some(id) = &self.queued_id {
            // A message left in the queue is sent again, never lost.
            let _ = self
                .engine
                .pending
                .remove(&self.turn.project, &self.turn.session, id);
        }
    }

    /// A turn whose record cannot be kept does not go on.
    fn append(&self, record: &Value) -> bool {
        match self
            .engine
            .append(&self.turn.project, &self.turn.session, record)
        {
            Ok(()) => true,
            Err(error) => {
                lock(&self.failed).get_or_insert(error);
                self.turn.abort();
                false
            }
        }
    }

    fn record(&self, kind: &'static str, key: &'static str, data: &Value) -> bool {
        let mut record = json!({"type": kind, "at": js::now_iso()});
        record[key] = data.clone();
        self.append(&record)
    }

    fn activity(&self, change: Option<marvin_sessions::activity::Activity>) {
        self.engine.announce_activity(&self.turn, change);
    }
}

impl TurnHost for Host {
    fn before_start(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if lock(&self.capture).is_none() {
                let tree = std::fs::canonicalize(&self.cwd)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| self.cwd.clone());
                let _held = self.engine.locks.hold(&format!("rewind-tree:{tree}")).await;
                let turn = &self.turn;
                let capture = self
                    .engine
                    .parts
                    .trees
                    .begin_capture(&turn.project, &turn.session, &turn.turn, &self.cwd)
                    .await;
                *lock(&self.capture) = capture;
            }
            self.dequeue();
        })
    }

    fn before_change(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let capture = lock(&self.capture).clone();
            if let Some(capture) = capture {
                let stopped = Box::pin(self.turn.abort_signal());
                self.engine
                    .parts
                    .trees
                    .await_capture(capture, stopped)
                    .await;
            }
        })
    }

    fn event(&self, event: Value) {
        let _order = self.turn.order();
        if !self.record("cli.event", "event", &event) {
            return;
        }
        let change = lock(&self.engine.activities).note_event(
            &self.turn.session,
            &self.turn.turn,
            &event,
            js::now_ms(),
        );
        let context =
            lock(&self.engine.contexts).note_event(&self.turn.session, &self.turn.turn, &event);
        self.engine
            .turns
            .emit(&self.turn, "cli.event", Arc::new(event));
        self.activity(change);
        if let Some(context) = context {
            self.engine.turns.announce(Event {
                name: "session.context",
                data: Arc::new(json!({
                    "marvinSessionId": self.turn.session,
                    "projectId": self.turn.project,
                    "turnId": self.turn.turn,
                    "context": context,
                })),
            });
        }
    }

    fn confirm_request(&self, payload: Value) {
        let _order = self.turn.order();
        let text = |key| {
            payload
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let (tool_use, tool_name) = (text("toolUseId"), text("toolName"));
        if !self.record("confirm.request", "payload", &payload) {
            // Nobody can be shown the card, so nobody can allow the call.
            self.engine.confirms.clear(&self.turn.turn);
            return;
        }
        let turn = &self.turn;
        self.engine
            .turns
            .emit_and(turn, "confirm.request", Arc::new(payload.clone()), || {
                self.engine
                    .confirms
                    .attach_payload(&turn.turn, &tool_use, payload);
            });
        // The card as the sessions feed shows it, so that a reader needs no
        // second request before it can offer an answer.
        let open = self.engine.confirms.open(&turn.turn);
        let row = open.iter().find(|c| c.tool_use == tool_use);
        let mut data = row.map_or_else(
            || json!({"turnId": turn.turn, "toolUseId": tool_use, "toolName": tool_name, "whole": false}),
            |card| self.engine.card_row(card),
        );
        data["marvinSessionId"] = turn.session.as_str().into();
        data["projectId"] = turn.project.as_str().into();
        self.engine.turns.announce(Event {
            name: "confirm.pending",
            data: Arc::new(data),
        });
    }

    fn worktree_finished(&self, payload: Value) {
        let _order = self.turn.order();
        if self.record("worktree.finished", "payload", &payload) {
            self.engine
                .turns
                .emit(&self.turn, "worktree.finished", Arc::new(payload));
        }
    }
}

/// A `turn.started` payload: sent as is, and recorded behind `type` and `at`.
pub fn started_record(payload: &Value) -> Value {
    let mut record = Map::new();
    record.insert("type".into(), "turn.started".into());
    record.insert("at".into(), js::now_iso().into());
    record.extend(json::spread(payload));
    Value::Object(record)
}

/// `external`: the words are another program's, not the user's.
pub fn user_record(message: &str, external: bool) -> Value {
    let mut record = json!({"type": "turn.user", "at": js::now_iso(), "message": message});
    if external {
        record["author"] = pending::EXTERNAL.into();
    }
    record
}

fn meta_text<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value.and_then(|v| v.get(key)).and_then(Value::as_str)
}

impl Engine {
    /// A card that waits, as the feed and the watch rows show it.
    pub fn card_row(&self, card: &CardSummary) -> Value {
        let mut out = card.to_json();
        if let Some(category) = self.parts.oversight.handed_as(&card.turn, &card.tool_use) {
            out["handedAs"] = category.into();
        }
        out
    }

    /// `appendSessionTurn`.
    pub fn append(&self, project: &str, session: &str, record: &Value) -> Result<(), String> {
        append_session_turn(&self.data, project, session, record).map_err(|e| e.to_string())
    }

    fn announce_activity(
        &self,
        turn: &LiveTurn,
        change: Option<marvin_sessions::activity::Activity>,
    ) {
        let Some(change) = change else { return };
        let mut data = json!({
            "marvinSessionId": turn.session,
            "projectId": turn.project,
            "turnId": turn.turn,
            "state": change.state,
        });
        if let Some(tool) = change.tool {
            data["tool"] = tool.into();
        }
        self.turns.announce(Event {
            name: "session.activity",
            data: Arc::new(data),
        });
    }

    /// The session's record, or nothing when it is missing or cannot be read.
    pub fn meta(&self, project: &str, session: &str) -> Option<Meta> {
        meta::read_session_meta(&self.data, project, session)
            .ok()
            .flatten()
    }

    fn patch_meta(&self, project: &str, session: &str, patch: meta::Patch) {
        // Bookkeeping: a turn does not fail on it.
        let _ = meta::update_session_meta(&self.data, project, session, patch, js::now_ms());
    }

    pub fn sdk_session(&self, project: &str, session: &str) -> Option<String> {
        let id = lock(&self.sdk_ids).last(&self.data, project, session);
        id.ok()?.as_str().filter(|s| !s.is_empty()).map(Into::into)
    }

    fn busy(&self, session: &str) -> bool {
        self.turns.get(session).is_some_and(|t| !t.ended())
    }

    pub async fn hold_session(&self, session: &str) -> LockGuard {
        self.locks.hold(&session_lock_key(session)).await
    }

    fn own_waits(&self, turn: &LiveTurn) -> (usize, Option<String>) {
        self.parts.followups.own_waits(&turn.project, &turn.session)
    }

    /// The meta at a turn's start.
    fn note_start(&self, turn: &LiveTurn) {
        let (project, session) = (&turn.project, &turn.session);
        let start = TurnStart {
            human: turn.kind == Kind::Human,
            by_supervisor: turn.by_supervisor,
        };
        if meta::clears_scope_met(start) {
            self.patch_meta(project, session, &[("scopeMetAt", None)]);
        }
        meta::with_meta_lock(project, session, || {
            let now = js::now_ms();
            let patch = meta::attention_at_start(start, self.meta(project, session).as_ref(), now);
            let _ = meta::update_held(&self.data, project, session, &patch, now);
        });
        let event = wait_stretch::Event::Start {
            start,
            pending: self.own_waits(turn).0 > 0,
        };
        wait_stretch::settle(&self.data, project, session, event, js::now_ms());
    }

    fn settle_wait_at_end(&self, turn: &LiveTurn) {
        let (_, since) = self.own_waits(turn);
        let event = wait_stretch::Event::End {
            files_edited: turn.files_edited(),
            wait_start: since.as_deref(),
        };
        wait_stretch::settle(
            &self.data,
            &turn.project,
            &turn.session,
            event,
            js::now_ms(),
        );
    }

    /// The rewind note, what a cut-off turn left open, and the caller's context.
    fn turn_context(&self, turn: &LiveTurn, params: &TurnParams) -> Option<String> {
        let (project, session) = (&turn.project, &turn.session);
        let record = self.meta(project, session);
        let note = record
            .as_ref()
            .and_then(|m| m.get("rewindNote"))
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        if note.is_some() {
            self.patch_meta(project, session, &[("rewindNote", None)]);
        }
        let unknown =
            unknown_outcome_notice(&self.policy, &self.data, project, session, Some(&turn.turn))
                .ok()
                .flatten()
                .filter(|u| !params.message.contains(u.as_str()));
        let parts: Vec<String> = [note, unknown, params.plan_context.clone()]
            .into_iter()
            .flatten()
            .filter(|p| !p.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// Books a turn's cost and returns it, when it is known.
    async fn record_spend(
        &self,
        turn: &LiveTurn,
        params: &TurnParams,
        result: &RunResult,
    ) -> Option<f64> {
        let auth = result.auth_mode.clone().or_else(|| {
            self.parts
                .around
                .provider_is_openrouter()
                .then(|| "openrouter".to_string())
        });
        let estimate = if auth.as_deref() == Some("openrouter") {
            self.parts
                .around
                .estimated_cost(&params.model, result.token_usage.as_ref())
                .await
        } else {
            None
        };
        let mut input = json!({
            "projectId": turn.project,
            "marvinSessionId": turn.session,
            "tokenUsage": result.token_usage,
            "model": params.model,
            "advisorModel": params.advisor_model,
            "sdk": {
                "sessionId": result.session_id,
                "totalCostUsd": result.cost_usd,
                "modelUsage": result.model_usage,
            },
        });
        if let Some(auth) = auth {
            input["authMode"] = auth.into();
        }
        if let Some(estimate) = estimate {
            input["estimateUsd"] = estimate.into();
        }
        let id = uuid::Uuid::new_v4().to_string();
        match self
            .cost
            .record_turn_cost(&self.data, &input, &id, js::now_ms())
        {
            Ok(entry) => entry
                .filter(|e| e["costKind"] != "unknown")
                .and_then(|e| e["costUsd"].as_f64()),
            Err(error) => {
                telemetry::warn(&format!(
                    "[marvin.cost] could not record turn cost: {error:?}"
                ));
                None
            }
        }
    }

    fn auto_continue(&self, turn: &LiveTurn, params: &TurnParams, error: &str) {
        let verdict = transient::classify(error);
        let depth = params.wakeup_depth.unwrap_or(0);
        let attempt = depth + 1;
        let give_up = attempt > transient::MAX_AUTO_CONTINUES;
        let note = |decision: &str, reason: String| {
            telemetry::log(json!({
                "kind": "turn.autocontinue",
                "projectId": turn.project,
                "decision": decision,
                "reason": reason,
                "error": js::slice_to(error, 160),
            }));
        };
        if !verdict.transient || give_up {
            let reason = if give_up {
                format!("attempt {attempt} > cap {}", transient::MAX_AUTO_CONTINUES)
            } else {
                verdict.reason
            };
            return note("no-retry", reason);
        }
        let delay = transient::delay_seconds(depth);
        let work_dir = params.work_dir.as_ref().unwrap_or(&params.cwd);
        let mut request = json!({
            "marvinSessionId": turn.session,
            "projectId": turn.project,
            "cwd": params.cwd,
            "workDir": work_dir,
            "model": params.model,
            "advisorModel": params.advisor_model,
            "personality": params.personality,
            "permissionStrategy": params.permission_strategy,
            "thinkingMode": params.thinking_mode,
            "delaySeconds": delay,
            "reason": format!("auto-continue after an interruption (attempt {attempt}/{})", transient::MAX_AUTO_CONTINUES),
            "prompt": transient::continue_prompt(error, attempt),
            "schedulingDepth": depth,
        });
        if let Some(playwright) = params.playwright_enabled {
            request["playwrightEnabled"] = playwright.into();
        }
        if let Some(effort) = &params.advisor_thinking_mode {
            request["advisorThinkingMode"] = effort.clone().into();
        }
        let marks = self.marks(&turn.project, &turn.session, &turn.turn);
        for (key, value) in marks.record() {
            request[key] = value;
        }
        match self.parts.followups.schedule(request) {
            Ok(()) => note("scheduled", format!("{} in {delay}s", verdict.reason)),
            Err(why) => note("schedule-failed", why),
        }
    }

    /// Runs one registered turn to its end, however the program ends.
    pub fn run_detached(
        self: &Arc<Self>,
        turn: Arc<LiveTurn>,
        params: TurnParams,
    ) -> BoxFuture<'static, ()> {
        let engine = self.clone();
        Box::pin(async move { engine.run_turn(turn, params).await })
    }

    async fn run_turn(self: Arc<Self>, turn: Arc<LiveTurn>, params: TurnParams) {
        let input = Arc::new(TurnInput::default());
        turn.set_input(Some(input.clone()));

        let change =
            lock(&self.activities).set(&turn.session, &turn.turn, "thinking", None, js::now_ms());
        self.announce_activity(&turn, change);
        let kept = self.meta(&turn.project, &turn.session);
        lock(&self.contexts).start(
            &turn.session,
            &turn.turn,
            &params.model,
            kept.as_ref().and_then(|m| m.get("context")),
        );
        let refused = self
            .parts
            .runner
            .refusal(&params.cwd, params.work_dir.as_deref());
        let tab_tree = params
            .work_dir
            .as_ref()
            .filter(|w| !w.is_empty() && **w != params.cwd)
            .filter(|_| refused.is_none());
        if let Some(work_dir) = tab_tree {
            self.parts
                .around
                .refresh_tab_graph(work_dir, &params.cwd, "turn-start");
        }
        self.note_start(&turn);
        if turn.external {
            self.note_external_turn(&turn);
        }
        let context = self.turn_context(&turn, &params);

        let host = Arc::new(Host {
            engine: self.clone(),
            turn: turn.clone(),
            cwd: params.cwd.clone(),
            queued_id: params.queued_id.clone(),
            capture: Mutex::default(),
            failed: Mutex::default(),
        });
        let run = RunInput {
            message: params.message.clone(),
            input: input.clone(),
            turn: turn.clone(),
            plan_context: context,
            session_context: params.session_context.clone(),
            cwd: params.cwd.clone(),
            session_tree: params.session_tree.clone(),
            work_dir: params.work_dir.clone(),
            model: params.model.clone(),
            advisor_model: params.advisor_model.clone(),
            advisor_thinking_mode: params.advisor_thinking_mode.clone(),
            turn_id: turn.turn.clone(),
            session_id: params.session_id.clone(),
            permission_strategy: params.permission_strategy.clone(),
            playwright_enabled: params.playwright_enabled,
            mode: params.mode.clone(),
            thinking_mode: params.thinking_mode.clone(),
            append_system_prompt: params.append_system_prompt.clone(),
            marvin_session_id: turn.session.clone(),
            project_id: turn.project.clone(),
            personality: params.personality.clone(),
            wakeup_depth: params.wakeup_depth,
        };
        // Its own task: a fault in it ends this turn, not the engine.
        let (runner, to_runner) = (self.parts.runner.clone(), host.clone());
        let finished = tokio::spawn(async move {
            match refused {
                Some(why) => RunResult::failed(why),
                None => runner.run(run, to_runner).await,
            }
        })
        .await;
        // Read before the aborts below, which are the engine's and not a Stop.
        let mut stopped = turn.aborted();
        let mut result = finished.unwrap_or_else(|e| {
            turn.abort();
            RunResult::failed(format!("the turn failed inside MARVIN: {e}"))
        });
        if result.fault {
            stopped = false;
        } else if let Some(error) = lock(&host.failed).take() {
            result = RunResult::failed(error);
            stopped = false;
        }

        host.dequeue();
        self.confirms.clear(&turn.turn);
        self.subagents.clear(&turn.turn);
        if let Some(capture) = lock(&host.capture).take() {
            self.parts.trees.end_capture(capture);
        }
        if let Some(work_dir) = tab_tree {
            self.parts
                .around
                .refresh_tab_graph(work_dir, &params.cwd, "turn-end");
        }
        turn.set_input(None);
        input.close();
        lock(&self.activities).clear(&turn.session);
        for text in input.drain_unconsumed() {
            let external = turn.is_external(&text);
            let kept = self.pending.enqueue_from(
                &turn.project,
                &turn.session,
                &text,
                js::now_ms(),
                false,
                external,
            );
            if let Err(why) = kept {
                telemetry::warn(&format!(
                    "[turn] a message could not be queued again: {why}"
                ));
            }
        }

        self.keep_marks(&turn);

        if result.ok {
            self.completed(&turn, &params, result).await;
        } else {
            self.failed(&turn, &params, result, stopped).await;
        }
        lock(&self.contexts).finish(&turn.session, &turn.turn);
        if !self.turns.get(&turn.session).is_some_and(|t| !t.ended()) {
            self.parts.trees.turn_over(&turn.project, &turn.session);
        }
        self.drain_queued(turn, params);
    }

    async fn failed(&self, turn: &LiveTurn, params: &TurnParams, result: RunResult, stopped: bool) {
        let (project, session) = (&turn.project, &turn.session);
        // A turn that fails while the engine stops was cut off by it, whatever
        // its program said on the way out.
        let message = if self.stopping() && !stopped && !result.fault {
            "subprocess received SIGTERM"
        } else {
            result.error.as_deref().unwrap_or("Unknown error")
        };
        let failure = classify_turn_failure(message, stopped);
        let by_supervisor = failure.cancelled && turn.cancelled_by_supervisor();
        let error = if by_supervisor {
            SUPERVISOR_CANCEL_MESSAGE.to_string()
        } else {
            failure.error.clone()
        };
        let mut payload = json!({ "error": error });
        if by_supervisor {
            payload["cancelledBy"] = "supervisor".into();
        }
        let mut record = json!({"type": "turn.error", "at": js::now_iso(), "error": error});
        if let Some(author) = turn.author() {
            record["author"] = author.into();
        }
        if let Some(code) = result.code {
            payload["code"] = code.into();
            record["code"] = code.into();
        }
        if failure.interrupted {
            for target in [&mut payload, &mut record] {
                target["interrupted"] = true.into();
                target["code"] = "interrupted".into();
            }
        }
        if failure.cancelled {
            payload["cancelled"] = true.into();
            payload["code"] = "stopped".into();
        }
        if let Err(why) = self.append(project, session, &record) {
            telemetry::warn(&format!("[turn] turn.error could not be recorded: {why}"));
        }
        let outcome = if failure.cancelled {
            "stopped"
        } else if failure.interrupted {
            "interrupted"
        } else {
            "error"
        };
        self.settle_wait_at_end(turn);
        let mut last = json!({
            "turnId": turn.turn,
            "startedAt": js::iso(turn.started_at),
            "endedAt": js::now_iso(),
            "outcome": outcome,
        });
        if by_supervisor {
            last["stoppedBy"] = "supervisor".into();
        }
        last["error"] = js::slice_to(&error, 200).into();
        let context = lock(&self.contexts).kept(session, &turn.turn);
        let facts = self.stop_facts(turn, params, &result, false);
        meta::with_meta_lock(project, session, || {
            let held = self
                .meta(project, session)
                .and_then(|m| m.get("failedTurnsInARow").and_then(Value::as_u64));
            let failed = meta::next_failed_turns_in_a_row(held, outcome);
            let mut patch = vec![
                ("lastTurn", Some(last)),
                ("failedTurnsInARow", failed.map(Into::into)),
            ];
            patch.extend(context.map(|c| ("context", Some(c))));
            // What the user stopped is not told to them as paused.
            patch.extend(if failure.cancelled && !by_supervisor {
                vec![(attention::ASIDE, None)]
            } else {
                self.settle_attention(turn, &facts)
            });
            let _ = meta::update_held(&self.data, project, session, &patch, js::now_ms());
        });
        if turn.by_supervisor {
            let cost = self.record_spend(turn, params, &result).await;
            self.parts.oversight.tab_spend(project, cost);
        }
        if !failure.cancelled && !result.fault {
            self.auto_continue(turn, params, &error);
        }
        self.turns.end(
            turn,
            Terminal {
                name: "turn.error",
                data: payload,
            },
        );
    }

    /// What a turn's end says about whether the tab stopped for the user.
    fn stop_facts<'a>(
        &self,
        turn: &'a LiveTurn,
        params: &TurnParams,
        result: &'a RunResult,
        ended_well: bool,
    ) -> Facts<'a> {
        let plan = plan_progress(&self.data, &turn.project, &turn.session);
        let depth = params.wakeup_depth.unwrap_or(0);
        Facts {
            turn_id: &turn.turn,
            final_text: result.final_text.as_deref().unwrap_or_default(),
            asked_user_question: result.asked_user_question,
            scope_met: result.scope_met,
            waiting_on_own: self.parts.followups.waiting(&turn.session),
            chain_cap: result.chain_cap.clone(),
            prose_question_off: self.parts.around.prose_question_off(&turn.project),
            // A turn that failed stopped on its error, not on the limit.
            at_limit: ended_well && self.parts.followups.at_limit(depth),
            plan_open: plan.and_then(|p| p["open"].as_u64()),
        }
    }

    /// Its patch, for a caller that holds the lock of the session's record.
    fn settle_attention(&self, turn: &LiveTurn, facts: &Facts) -> attention::Patch {
        let meta = self.meta(&turn.project, &turn.session);
        let aside = meta.as_ref().and_then(|m| m.get(attention::ASIDE));
        attention::settle(facts, aside.filter(|a| a.is_object()), js::now_ms())
    }

    async fn completed(&self, turn: &LiveTurn, params: &TurnParams, result: RunResult) {
        let (project, session) = (&turn.project, &turn.session);
        let cost = self.record_spend(turn, params, &result).await;
        let record = json!({
            "type": "turn.completed",
            "at": js::now_iso(),
            "durationMs": result.duration_ms,
            "costUsd": cost,
            "tokenUsage": result.token_usage,
            "sessionId": result.session_id,
        });
        if let Err(why) = self.append(project, session, &record) {
            telemetry::warn(&format!(
                "[turn] turn.completed could not be recorded: {why}"
            ));
        }
        if let Some(id) = &result.session_id {
            lock(&self.sdk_ids).remember(project, session, id);
        }
        self.settle_wait_at_end(turn);
        let last = json!({
            "turnId": turn.turn,
            "startedAt": js::iso(turn.started_at),
            "endedAt": js::now_iso(),
            "outcome": "completed",
        });
        let now = js::now_ms();
        let mut patch = vec![("lastTurn", Some(last)), ("failedTurnsInARow", None)];
        let context = lock(&self.contexts).kept(session, &turn.turn);
        patch.extend(context.map(|c| ("context", Some(c))));
        if let Some(at) = meta::scope_met_at_end(result.scope_met, now) {
            patch.push(("scopeMetAt", Some(at.into())));
        }
        let facts = self.stop_facts(turn, params, &result, true);
        meta::with_meta_lock(project, session, || {
            patch.extend(self.settle_attention(turn, &facts));
            let _ = meta::update_held(&self.data, project, session, &patch, now);
        });
        self.name_branch(turn, params).await;
        if turn.by_supervisor {
            self.parts.oversight.tab_spend(project, cost);
        }
        self.parts.around.poll_balance();
        self.parts.around.touch_project(project);
        let mut data = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                data.insert(key.into(), value);
            }
        };
        put("sessionId", result.session_id.map(Into::into));
        put("durationMs", result.duration_ms);
        put("costUsd", Some(cost.into()));
        put("tokenUsage", result.token_usage);
        put("marvinSessionId", Some(session.clone().into()));
        put("turnId", Some(turn.turn.clone().into()));
        self.turns.end(
            turn,
            Terminal {
                name: "turn.completed",
                data: Value::Object(data),
            },
        );
    }

    async fn name_branch(&self, turn: &LiveTurn, params: &TurnParams) {
        let (project, session) = (&turn.project, &turn.session);
        let Some(mut tree) = self
            .meta(project, session)
            .and_then(|m| m.get("tree").cloned())
        else {
            return;
        };
        if tree["mode"] != "worktree" {
            return;
        }
        let work_dir = params.work_dir.as_ref().unwrap_or(&params.cwd);
        let Some((from, to)) = self.parts.trees.name_branch(work_dir, session).await else {
            return;
        };
        tree["branch"] = to.clone().into();
        self.patch_meta(project, session, &[("tree", Some(tree.clone()))]);
        self.turns.announce(Event {
            name: "session.tree",
            data: Arc::new(json!({"marvinSessionId": session, "projectId": project, "tree": tree})),
        });
        telemetry::log(json!({
            "kind": "worktree.session.renamed",
            "marvinSessionId": session,
            "from": from,
            "to": to,
        }));
    }

    /// A tab without a model of its own runs on the default one.
    async fn or_default(&self, model: &str) -> String {
        if model.is_empty() {
            self.parts.around.default_model().await
        } else {
            model.to_string()
        }
    }

    fn drain_queued(self: &Arc<Self>, turn: Arc<LiveTurn>, params: TurnParams) {
        if self.stopping() || self.pending.list(&turn.project, &turn.session).is_empty() {
            return;
        }
        let engine = self.clone();
        let (project, session) = (turn.project.clone(), turn.session.clone());
        tokio::spawn(async move { engine.start_queued(project, session, params).await });
    }

    /// Starts a turn with what waited in the queue, on the previous turn's
    /// settings narrowed by what the tab holds now.
    fn start_queued(
        self: Arc<Self>,
        project: String,
        session: String,
        prev: TurnParams,
    ) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let held = self.hold_session(&session).await;
            if self.busy(&session) || self.stopping() {
                return;
            }
            let tab = self.meta(&project, &session);
            let acked = tab
                .as_ref()
                .and_then(|m| m.get("postureAck"))
                .and_then(Value::as_f64);
            let over = api_posture_hold(tab.as_ref(), acked);
            let costs = self.parts.around.model_costs().await;
            let lookup = lookup_in(costs.into_iter().collect());
            let armed = self.or_default(&prev.model).await;
            let posture = scheduled_turn_posture(
                &armed,
                &prev.permission_strategy,
                &prev.thinking_mode,
                prev.mode.as_deref(),
                tab.as_ref().and_then(|m| m.get("posture")),
                over.as_ref(),
                &lookup,
            );
            // A turn started past the lock, or a stop, while the models loaded.
            if self.busy(&session) || self.stopping() {
                return;
            }
            // An unreadable queue is left for the next turn.
            let Ok(messages) = self.pending.drain(&project, &session) else {
                return;
            };
            let Some(message) = pending::render_prompt(&messages, js::now_ms()) else {
                return;
            };
            // One message of several is enough: they become one text.
            let external = messages.iter().any(|m| m.external);
            let touched = external
                .then(|| self.last_touch(&project, &session))
                .flatten();
            telemetry::log(json!({"kind": "turn.queue.drain", "projectId": project}));
            let turn = self.turns.register(NewTurn {
                turn: uuid::Uuid::new_v4().to_string(),
                session: session.clone(),
                project: project.clone(),
                kind: Kind::Human,
                by_supervisor: false,
                external,
            });
            if let Some(by) = touched {
                self.mark_turn_touched(&project, &session, &turn.turn, by);
            }
            if let Err(why) = self.append(&project, &session, &user_record(&message, external)) {
                telemetry::warn(&format!(
                    "[turn] a queued message could not be recorded: {why}"
                ));
            }
            let session_id = self
                .sdk_session(&project, &session)
                .or(prev.session_id.clone());
            let payload = json!({
                "marvinSessionId": session,
                "projectId": project,
                "model": posture.model,
                "advisorModel": prev.advisor_model,
                "runtimeMode": if prev.advisor_model.is_some() { "advisor" } else { "opus" },
                "personality": prev.personality,
                "permissionStrategy": posture.permission_strategy,
                "playwrightEnabled": prev.playwright_enabled.unwrap_or(false),
                "mode": posture.mode,
                "thinkingMode": posture.thinking_mode,
                "advisorThinkingMode": prev.advisor_thinking_mode,
                "sdkSessionFresh": session_id.is_none(),
                "turnId": turn.turn,
                "queued": true,
            });
            self.turns
                .emit(&turn, "turn.started", Arc::new(payload.clone()));
            let _ = self.append(&project, &session, &started_record(&payload));
            drop(held);
            let params = TurnParams {
                message,
                session_id,
                queued_id: None,
                model: posture.model,
                permission_strategy: posture.permission_strategy,
                mode: Some(posture.mode),
                thinking_mode: posture.thinking_mode,
                wakeup_depth: Some(0),
                ..prev
            };
            self.run_detached(turn, params).await;
        })
    }

    /// Messages a restart left waiting for a turn of their own.
    pub async fn start_messages_left_by_restart(self: &Arc<Self>) {
        for (project, session) in self.pending.sessions_with_start_now() {
            let Some(record) = self.meta(&project, &session) else {
                continue;
            };
            if json::truthy(record.get("closedAt")) {
                continue;
            }
            let (cwd, present) = meta::resolve_session_cwd(&record);
            if !present {
                continue;
            }
            let posture = record.get("posture");
            let text = |key| meta_text(posture, key).map(str::to_string);
            let work_dir = record
                .get("workDir")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let tree = record.get("tree").cloned().unwrap_or_default();
            let personality = text("personality").unwrap_or_default();
            let params = TurnParams {
                cwd,
                session_context: self.session_context_of(&tree, &work_dir, record.get("setup")),
                session_tree: Some(tree),
                model: text("model").unwrap_or_default(),
                advisor_model: text("advisorModel").filter(|m| !m.is_empty()),
                permission_strategy: text("permissionStrategy").unwrap_or_default(),
                playwright_enabled: posture
                    .and_then(|p| p.get("playwrightEnabled"))
                    .and_then(Value::as_bool),
                mode: text("mode"),
                thinking_mode: text("thinkingMode").unwrap_or_default(),
                advisor_thinking_mode: text("advisorThinkingMode"),
                append_system_prompt: self
                    .parts
                    .prompts
                    .system_prompt(&work_dir, &personality, false)
                    .await,
                personality,
                work_dir: Some(work_dir),
                ..TurnParams::default()
            };
            tokio::spawn(self.clone().start_queued(project, session, params));
        }
    }

    pub fn session_context_of(
        &self,
        tree: &Value,
        work_dir: &str,
        setup: Option<&Value>,
    ) -> Option<String> {
        session_context(tree, work_dir, setup, |path| {
            self.parts.trees.port_base(work_dir, path)
        })
    }

    /// A turn a wakeup, a finished job or a resume asks for. Nothing when it was
    /// not started.
    pub async fn start_scheduled(self: &Arc<Self>, record: WakeupRecord) -> Option<TurnDone> {
        let project = record.text("projectId")?.to_string();
        let session = record.text("marvinSessionId")?.to_string();
        let armed_cwd = record.text("cwd")?.to_string();
        let work_dir = record.text("workDir").unwrap_or(&armed_cwd).to_string();
        let tab = self.meta(&project, &session);
        let (cwd, present) = match &tab {
            Some(tab) => meta::resolve_session_cwd(tab),
            None => (armed_cwd, true),
        };
        if !present {
            let skipped = json!({
                "type": "turn.error",
                "at": js::now_iso(),
                "error": format!("wakeup skipped — the session's worktree is missing ({cwd})"),
                "code": "worktree-missing",
            });
            let _ = self.append(&project, &session, &skipped);
            if record.text("author") == Some("supervisor") {
                let (code, why) = ("worktree-missing", "the tab's worktree is missing");
                self.parts.oversight.dropped(&record, code, why).await;
            }
            return None;
        }
        let tree = tab.as_ref().and_then(|m| m.get("tree").cloned());
        let setup = tab.as_ref().and_then(|m| m.get("setup"));
        let context = tree
            .as_ref()
            .and_then(|t| self.session_context_of(t, &work_dir, setup));
        let by_supervisor = record.text("author") == Some("supervisor");
        let prompt = record.text("prompt").unwrap_or_default();
        let message = if by_supervisor {
            prompt.to_string()
        } else {
            format!(
                "[scheduled wakeup — {}]\n\n{prompt}",
                record.text("reason").unwrap_or_default()
            )
        };
        let personality = record.text("personality").unwrap_or_default().to_string();
        let append_system_prompt = self
            .parts
            .prompts
            .system_prompt(&work_dir, &personality, false)
            .await;
        let resume = self.sdk_session(&project, &session);
        let costs = self.parts.around.model_costs().await;
        let armed_model = self
            .or_default(record.text("model").unwrap_or_default())
            .await;

        let held = self.hold_session(&session).await;
        let later = || {
            let busy = self.busy(&session) || self.parts.trees.is_rewinding(&session);
            self.stopping() || self.parts.followups.defer_if_busy(&record, busy)
        };
        if later() {
            return None;
        }
        let oversight = &self.parts.oversight;
        if by_supervisor {
            if let Some((code, why)) = oversight.fire_refusal(&record).await {
                drop(held);
                oversight.dropped(&record, code, &why).await;
                return None;
            }
            // A turn started past the lock while it was read.
            if later() {
                return None;
            }
        }
        // The supervisor's own message is its own, whatever came before.
        let marks = if by_supervisor {
            Marks {
                touched: Some(TouchBy::Message),
                external: false,
            }
        } else {
            self.marks_of(&project, &session, &record)
        };
        let mut user = user_record(&message, false);
        user["author"] = pending::RUNTIME.into();
        if by_supervisor {
            user["author"] = "supervisor".into();
            if let Some(mark) = record
                .0
                .get("supervisor")
                .filter(|m| json::truthy(Some(*m)))
            {
                user["supervisor"] = mark.clone();
            }
        }
        if let Err(why) = self.append(&project, &session, &user) {
            telemetry::warn(&format!(
                "[turn] a scheduled message could not be recorded: {why}"
            ));
            return None;
        }
        let turn = self.turns.register(NewTurn {
            turn: uuid::Uuid::new_v4().to_string(),
            session: session.clone(),
            project: project.clone(),
            kind: Kind::Machine,
            by_supervisor,
            external: marks.external,
        });
        let (engine, armed, started_at) = (self.clone(), record.clone(), turn.started_at);
        turn.set_on_preempted(Box::new(move || {
            engine.parts.followups.rearm_preempted(&armed, started_at);
        }));
        self.parts.followups.note_machine_turn(&session);
        if let Some(by) = marks.touched {
            self.mark_turn_touched(&project, &session, &turn.turn, by);
        }
        let tab = self.meta(&project, &session);
        let acked = tab
            .as_ref()
            .and_then(|m| m.get("postureAck"))
            .and_then(Value::as_f64);
        let over = api_posture_hold(tab.as_ref(), acked);
        let lookup = lookup_in(costs.into_iter().collect());
        let posture = scheduled_turn_posture(
            &armed_model,
            record.text("permissionStrategy").unwrap_or_default(),
            record.text("thinkingMode").unwrap_or_default(),
            record.text("mode"),
            tab.as_ref().and_then(|m| m.get("posture")),
            over.as_ref(),
            &lookup,
        );
        let effort = effort::clamp(
            record.text("effort"),
            Some(&posture.thinking_mode),
            &posture.model,
        );
        let advisor = record.text("advisorModel").map(str::to_string);
        let advisor_effort = record.text("advisorThinkingMode").map(str::to_string);
        let mut payload = json!({
            "marvinSessionId": session,
            "projectId": project,
            "model": posture.model,
            "advisorModel": advisor,
            "runtimeMode": if advisor.as_deref().is_some_and(|a| !a.is_empty()) { "advisor" } else { "opus" },
            "personality": personality,
            "permissionStrategy": posture.permission_strategy,
            "mode": posture.mode,
            "thinkingMode": effort,
            "advisorThinkingMode": advisor_effort,
            "sdkSessionFresh": resume.is_none(),
            "turnId": turn.turn,
        });
        if by_supervisor {
            payload["author"] = "supervisor".into();
        }
        self.turns
            .emit(&turn, "turn.started", Arc::new(payload.clone()));
        let _ = self.append(&project, &session, &started_record(&payload));
        drop(held);

        let params = TurnParams {
            message,
            cwd,
            work_dir: Some(work_dir),
            session_context: context,
            session_tree: tree,
            model: posture.model,
            advisor_model: advisor.filter(|a| !a.is_empty()),
            permission_strategy: posture.permission_strategy,
            playwright_enabled: record.0.get("playwrightEnabled").and_then(Value::as_bool),
            mode: Some(posture.mode),
            thinking_mode: effort.to_string(),
            advisor_thinking_mode: advisor_effort,
            session_id: resume,
            append_system_prompt,
            personality,
            plan_context: None,
            queued_id: None,
            wakeup_depth: record.0.get("depth").and_then(Value::as_i64),
        };
        Some(tokio::spawn(self.run_detached(turn, params)))
    }
}

/// [`StartTurn`] for the schedulers.
pub struct Starter(pub Arc<Engine>);

impl StartTurn for Starter {
    fn scheduled(&self, record: WakeupRecord) -> BoxFuture<'_, Option<TurnDone>> {
        Box::pin(self.0.start_scheduled(record))
    }
}
