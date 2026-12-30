//! The handlers of this package's routes. The application checks the client
//! header (and reads the token header) before it calls them.

use std::sync::Arc;

use marvin_base::paths::{is_safe_id, is_safe_project_dir};
use marvin_base::{js, json};
use marvin_files::ctx::Ctx;
use marvin_files::reply::{Reply, Step, stop};
use marvin_files::routes::{Query, body_of, trimmed};
use marvin_notes::plans::{seed, state as plan_state};
use marvin_sessions::posture::{self, Actor, ModelLookup, Outcome};
use marvin_sessions::{meta, recovery};
use marvin_turns::answer::Hand;
use marvin_turns::pending::EXTERNAL;
use marvin_turns::registry::Event;
use serde_json::{Map, Value, json};

use crate::Followups;
use crate::followups::EngineTurns;
use crate::stop_all;
use crate::supervisor::ledger::digest_args;

const TOKEN_REFUSAL: &str = "notice routes need the per-boot capability token (ADR-0131)";
const MAX_POSTURE_BODY: usize = 8 * 1024;
const MAX_NOTICE_BODY: usize = 8 * 1024;
const MAX_RESUME_PROMPT: usize = 16_000;
const GROUND_KINDS: [&str; 6] = ["plan", "dod", "adr", "memory", "charter", "file"];

pub(crate) fn done(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

fn no_store(reply: Reply) -> Reply {
    reply.header("cache-control", "no-store")
}

/// A query value, trimmed; an empty one is none.
pub(crate) fn param(query: &Query, key: &str) -> Option<String> {
    let value = js::trim(query.get(key)?);
    (!value.is_empty()).then(|| value.to_string())
}

fn field(body: &Value, key: &str) -> Step<String> {
    Ok(trimmed(body.get(key))?.unwrap_or_default())
}

/// A field read with `typeof x === "string"`: anything else is absent.
fn string_field(body: &Value, key: &str) -> String {
    body.get(key)
        .and_then(Value::as_str)
        .map(|s| js::trim(s).to_string())
        .unwrap_or_default()
}

/// The two ids of a request about one tab, safe as file names.
pub(crate) fn safe_ids(project: &str, session: &str, refusal: &str) -> Step<()> {
    if project.is_empty()
        || session.is_empty()
        || !is_safe_project_dir(project)
        || !is_safe_id(session)
    {
        return stop(Reply::error(400, refusal));
    }
    Ok(())
}

impl Followups {
    pub(crate) fn work_dir(&self, project: &str) -> Step<String> {
        let found = marvin_files::projects::get_project(&self.data, &Value::from(project));
        match found {
            Err(why) => Err(why.into()),
            Ok(record) => match record.and_then(|r| r["workDir"].as_str().map(str::to_string)) {
                Some(dir) => Ok(dir),
                None => stop(Reply::error(404, marvin_base::projects::UNKNOWN_PROJECT)),
            },
        }
    }

    fn meta(&self, project: &str, session: &str) -> Step<Option<meta::Meta>> {
        meta::read_session_meta(&self.data, project, session).or_else(|_| stop(Reply::thrown()))
    }

    pub(crate) fn turn_live(&self, session: &str) -> bool {
        self.engine()
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()))
    }

    pub(crate) fn announce(&self, name: &'static str, data: Value) {
        if let Some(engine) = self.engine() {
            engine.turns.announce(Event {
                name,
                data: Arc::new(data),
            });
        }
    }

    /// `GET /api/session/stop-all`.
    pub fn stop_all_get(&self, query: &Query) -> Reply {
        let Some(session) = param(query, "marvinSessionId") else {
            return Reply::error(400, "marvinSessionId is required");
        };
        let Some(engine) = self.engine() else {
            return Reply::thrown();
        };
        let scope = stop_all::preview(
            &EngineTurns(engine),
            &self.jobs,
            &self.wakeups,
            &session,
            param(query, "projectId").as_deref(),
        );
        let mut body = scope.to_json();
        body["summary"] = scope.describe().map_or(Value::Null, Value::from);
        Reply::ok(&body)
    }

    /// `POST /api/session/stop-all`.
    pub fn stop_all_post(&self, body: &[u8]) -> Reply {
        done((|| {
            let body = body_of(body, "invalid json")?;
            let session = field(&body, "marvinSessionId")?;
            if session.is_empty() {
                return stop(Reply::error(400, "marvinSessionId is required"));
            }
            let project = field(&body, "projectId")?;
            let Some(engine) = self.engine() else {
                return stop(Reply::thrown());
            };
            Ok(Reply::ok(&stop_all::stop_all(
                &EngineTurns(engine),
                &self.jobs,
                &self.wakeups,
                &session,
                (!project.is_empty()).then_some(project.as_str()),
            )))
        })())
    }

    /// `POST /api/sessions/attention`.
    pub fn attention_post(&self, body: &[u8]) -> Reply {
        done((|| {
            let body = body_of(body, "invalid JSON body")?;
            let project = string_field(&body, "projectId");
            let session = string_field(&body, "marvinSessionId");
            safe_ids(
                &project,
                &session,
                "projectId and marvinSessionId are required",
            )?;
            let Some(record) = self.meta(&project, &session)? else {
                return stop(Reply::error(404, marvin_base::projects::NO_CONVERSATION));
            };
            let had = record.get("attention").is_some_and(|a| !a.is_null());
            if had {
                let _ = meta::update_session_meta(
                    &self.data,
                    &project,
                    &session,
                    &[("attention", None)],
                    self.clock.now_ms(),
                );
            }
            Ok(Reply::ok(&json!({"ok": true, "dismissed": had})))
        })())
    }

    /// `GET /api/sessions/interrupted`.
    pub fn interrupted_get(&self, query: &Query) -> Reply {
        done((|| {
            let Some(project) = param(query, "projectId") else {
                return stop(Reply::error(400, "projectId is required"));
            };
            self.work_dir(&project)?;
            let find = recovery::Find {
                include_marked: true,
                ..recovery::Find::at(self.clock.now_ms())
            };
            let found =
                recovery::find_interrupted_sessions(&self.data, &project, find, &|session| {
                    self.turn_live(session)
                });
            let Ok(found) = found else {
                return stop(Reply::thrown());
            };
            let rows: Vec<Value> = found.iter().map(recovery::Interrupted::to_json).collect();
            Ok(no_store(Reply::ok(&json!({"sessions": rows}))))
        })())
    }

    /// `PUT /api/sessions/posture`. `token` is the capability header.
    pub async fn posture_put(
        &self,
        token: Option<&str>,
        hand: Hand,
        body: &[u8],
        lookup: &(dyn Fn(&str) -> Option<posture::ModelCost> + Sync),
    ) -> Reply {
        let raw = String::from_utf8_lossy(body);
        if js::len(&raw) > MAX_POSTURE_BODY {
            return Reply::error(413, "body too large");
        }
        let body = match json::parse(&raw) {
            None => return Reply::error(400, "invalid JSON body"),
            Some(Value::Null) => return Reply::thrown(),
            Some(body) => body,
        };
        let project = string_field(&body, "projectId");
        let session = string_field(&body, "marvinSessionId");
        if project.is_empty() || session.is_empty() {
            return Reply::error(400, "projectId and marvinSessionId are required");
        }
        // An engine without a key cannot tell who asks: every client is the user.
        let user = match hand.own_if_keyed() {
            Ok(()) => Actor::User,
            Err(_) => Actor::External,
        };
        let actor = match body.get("actor") {
            None => user,
            Some(Value::String(a)) if a == "user" => user,
            Some(Value::String(a)) if a == "supervisor" => Actor::Supervisor,
            Some(_) => return Reply::error(400, "actor must be \"user\" or \"supervisor\""),
        };
        if actor == Actor::Supervisor && !self.supervisor.verify_token(token) {
            return Reply::error(
                403,
                "the supervisor actor needs the per-boot capability token (ADR-0127 §5)",
            );
        }
        let patch =
            match posture::validate_posture_patch(body.get("posture").unwrap_or(&Value::Null)) {
                Ok(patch) => patch,
                Err(why) => return Reply::error(400, &why),
            };
        let digest = digest_args(&patch_json(&patch));
        let _held = match self.engine() {
            Some(engine) => Some(engine.hold_session(&session).await),
            None => None,
        };
        let lookup: &ModelLookup = lookup;
        let outcome = posture::apply_posture_change(
            &self.data,
            &project,
            &session,
            &patch,
            actor,
            lookup,
            self.clock.now_ms(),
        );
        let grounds = grounds_of(&body);
        let ledger = |note: Option<posture::LedgerNote>| {
            let Some(note) = note else { return };
            if actor != Actor::Supervisor || !is_safe_project_dir(&project) {
                return;
            }
            self.ledger.append(
                &project,
                &json!({
                    "kind": "verb",
                    "verb": "set_posture",
                    "tab": session,
                    "wakeId": null,
                    "mode": "autonomous",
                    "decision": note.decision,
                    "reason": note.reason,
                    "argsDigest": digest,
                    "grounds": grounds,
                }),
            );
        };
        match outcome {
            Err(_) => Reply::thrown(),
            Ok(Outcome::Refused {
                status,
                error,
                changes,
                ledger: note,
            }) => {
                ledger(note);
                let mut out = json!({"error": error});
                if !changes.is_empty() {
                    let widened: Vec<&str> = changes
                        .iter()
                        .filter(|c| c.direction == posture::Direction::Widen)
                        .map(|c| c.field)
                        .collect();
                    out["changes"] = changes.iter().map(change_json).collect();
                    if !widened.is_empty() {
                        out["widened"] = widened.into();
                    }
                }
                Reply::json(status, &out)
            }
            Ok(Outcome::Applied {
                meta: next,
                changes,
                revision,
                live,
                ledger: note,
            }) => {
                self.announce(
                    "session.posture",
                    json!({"projectId": project, "marvinSessionId": session,
                           "postureRevision": revision, "postureSource": actor.as_str()}),
                );
                let mut applied = Vec::new();
                if let Some(engine) = self.engine()
                    && let Some(turn) = engine.turns.get(&session).filter(|t| !t.ended())
                    && (live.permission_strategy.is_some() || live.mode.is_some())
                {
                    crate::lock(&engine.narrowings).set(&turn.turn, &live);
                    for change in &changes {
                        match change.field {
                            "permissionStrategy" if live.permission_strategy.is_some() => {
                                applied.push("permissionStrategy");
                            }
                            "mode" if live.mode.is_some() => applied.push("mode"),
                            _ => {}
                        }
                    }
                }
                ledger(note);
                let mut out = Map::new();
                for key in ["posture", "postureRevision", "postureSource"] {
                    if let Some(v) = next.get(key) {
                        out.insert(key.into(), v.clone());
                    }
                }
                out.insert("changes".into(), changes.iter().map(change_json).collect());
                out.insert("liveApplied".into(), applied.into());
                Reply::ok(&Value::Object(out))
            }
        }
    }

    /// A turn that takes a cut-off session up again, `external` when another
    /// program asks for it. Refused as the route refuses: (status, code, message).
    pub async fn resume_session(
        &self,
        project: &str,
        session: &str,
        prompt: Option<&str>,
        external: bool,
    ) -> Result<(), (u16, &'static str, String)> {
        let no = |status, code, why: &str| Err((status, code, why.to_string()));
        if self.turn_live(session) {
            return no(
                409,
                "turn-live",
                "a turn is already running in this session",
            );
        }
        let record = match meta::read_session_meta(&self.data, project, session) {
            Ok(Some(record)) => record,
            Ok(None) => return no(404, "no-meta", "no session record to resume from"),
            Err(why) => return Err((500, "unreadable", why.to_string())),
        };
        if !meta::resolve_session_cwd(&record).1 {
            return no(409, "worktree-missing", "the session's worktree is missing");
        }
        let Some(engine) = self.engine() else {
            return no(500, "no-engine", "no engine is wired");
        };
        let wakeup = recovery::build_resume_record(
            &engine.policy,
            &self.data,
            &record,
            prompt,
            self.clock.now_ms(),
        )
        .map_err(|why| (500, "unreadable", why.to_string()))?;
        let Value::Object(mut wakeup) = wakeup else {
            return no(500, "unreadable", "no resume record");
        };
        if external {
            wakeup.insert(EXTERNAL.into(), true.into());
        }
        drop(
            self.wakeups
                .fire_now(marvin_turns::host::WakeupRecord(wakeup))
                .await,
        );
        Ok(())
    }

    /// `POST /api/sessions/resume`.
    pub async fn resume_post(&self, hand: Hand, body: &[u8]) -> Reply {
        let step: Step<_> = (|| {
            let body = body_of(body, "invalid JSON body")?;
            let project = field(&body, "projectId")?;
            let session = field(&body, "marvinSessionId")?;
            safe_ids(
                &project,
                &session,
                "projectId and marvinSessionId are required",
            )?;
            self.work_dir(&project)?;
            let prompt = string_field(&body, "prompt");
            let long = js::len(&prompt);
            if long > MAX_RESUME_PROMPT {
                let why = format!(
                    "the prompt is {long} characters long; the limit is {MAX_RESUME_PROMPT}"
                );
                return stop(Reply::error(400, &why));
            }
            Ok((project, session, prompt))
        })();
        let (project, session, prompt) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        let prompt = (!prompt.is_empty()).then_some(prompt.as_str());
        let external = hand == Hand::External;
        match self
            .resume_session(&project, &session, prompt, external)
            .await
        {
            Ok(()) => Reply::json(202, &json!({"queued": true})),
            Err((status, code, error)) => {
                Reply::json(status, &json!({"error": error, "code": code}))
            }
        }
    }

    /// `POST /api/sessions/sync`.
    pub async fn sync_post(&self, hand: Hand, body: &[u8]) -> Reply {
        let step: Step<_> = (|| {
            let body = body_of(body, "invalid JSON body")?;
            let project = field(&body, "projectId")?;
            let session = field(&body, "marvinSessionId")?;
            safe_ids(
                &project,
                &session,
                "projectId and marvinSessionId are required",
            )?;
            let work_dir = self.work_dir(&project)?;
            Ok((project, session, work_dir))
        })();
        let (project, session, work_dir) = match step {
            Ok(found) => found,
            Err(reply) => return *reply,
        };
        match self
            .trees
            .sync_with_target(&project, &session, &work_dir, hand == Hand::External)
            .await
        {
            Ok(out) => Reply::json(
                202,
                &json!({"queued": true, "branch": out["branch"], "target": out["target"]}),
            ),
            Err(no) => Reply::json(no.status, &json!({"error": no.error, "code": no.code})),
        }
    }

    /// `PUT /api/sessions/plans?projectId&sessionId`.
    pub fn plans_put(&self, query: &Query, body: &[u8]) -> Reply {
        let (Some(project), Some(session)) = (param(query, "projectId"), param(query, "sessionId"))
        else {
            return Reply::error(400, "projectId and sessionId are required");
        };
        let Some(body) = marvin_files::routes::json_body(body) else {
            return Reply::error(400, "body must be JSON");
        };
        let before =
            plan_state::read_plan_state(&self.data, &project, &session).unwrap_or_default();
        let merged = seed::merge_client_plan_state(&before, &body);
        match plan_state::write_plan_state(&self.data, &project, &session, &merged) {
            Ok(()) => Reply::ok(&json!({"ok": true})),
            Err(why) => Reply::error(400, &why),
        }
    }

    /// `GET /api/wakeups`.
    pub fn wakeups_get(&self, query: &Query) -> Reply {
        let rows: Vec<Value> = self
            .wakeups
            .list(
                param(query, "projectId").as_deref(),
                param(query, "sessionId").as_deref(),
            )
            .iter()
            .map(|w| {
                let mut row = Map::new();
                for key in [
                    "id",
                    "projectId",
                    "marvinSessionId",
                    "reason",
                    "createdAt",
                    "fireAt",
                    // Set while the tab waits for a place under the limit.
                    "placeSince",
                ] {
                    if let Some(v) = w.0.get(key) {
                        row.insert(key.into(), v.clone());
                    }
                }
                let deferrals = w.0.get("deferrals").filter(|v| !v.is_null());
                row.insert("deferrals".into(), deferrals.cloned().unwrap_or(0.into()));
                Value::Object(row)
            })
            .collect();
        no_store(Reply::ok(&json!({"wakeups": rows})))
    }

    /// `DELETE /api/wakeups`.
    pub fn wakeups_delete(&self, query: &Query) -> Reply {
        let Some(id) = param(query, "id") else {
            return Reply::error(400, "id is required");
        };
        if !self
            .wakeups
            .cancel(&id, param(query, "projectId").as_deref())
        {
            return Reply::error(404, &format!("no wakeup \"{id}\""));
        }
        Reply::ok(&json!({"ok": true}))
    }

    /// `GET /api/background-jobs`.
    pub fn jobs_get(&self, query: &Query) -> Reply {
        let jobs: Vec<Value> = self
            .jobs
            .list(param(query, "sessionId").as_deref())
            .iter()
            .map(crate::jobs::Summary::to_json)
            .collect();
        no_store(Reply::ok(&json!({"jobs": jobs})))
    }

    /// `DELETE /api/background-jobs`.
    pub fn jobs_delete(&self, query: &Query) -> Reply {
        let Some(id) = param(query, "id") else {
            return Reply::error(400, "id is required");
        };
        if !self.jobs.cancel(&id) {
            return Reply::error(404, &format!("no background job \"{id}\""));
        }
        Reply::ok(&json!({"ok": true}))
    }

    /// `POST /api/notices`.
    pub fn notices_post(&self, token: Option<&str>, body: &[u8]) -> Reply {
        done((|| {
            if !self.supervisor.verify_token(token) {
                return stop(Reply::error(403, TOKEN_REFUSAL));
            }
            if body.len() > MAX_NOTICE_BODY {
                return stop(Reply::error(413, "body too large"));
            }
            let body = body_of(body, "invalid JSON body")?;
            let work_dir = self.work_dir(&string_field(&body, "projectId"))?;
            let text = body.get("text").and_then(Value::as_str);
            if text.is_some_and(marvin_sessions::secrets::contains_secret_shape) {
                return stop(Reply::error(
                    400,
                    "the notice carries a secret-shaped string — it was not posted",
                ));
            }
            let added = marvin_files::notices::add_notice(
                &work_dir,
                text,
                "user",
                body.get("ttlHours"),
                self.clock.now_ms(),
            );
            match added {
                Err(why) => stop(Reply::error(500, &why.to_string())),
                Ok(Err(refused)) => Ok(Reply::json(
                    if refused == marvin_files::notices::Refusal::Full {
                        409
                    } else {
                        400
                    },
                    &json!({"error": refused.error(), "code": refusal_code(refused)}),
                )),
                Ok(Ok(notice)) => Ok(Reply::ok(&json!({"notice": notice}))),
            }
        })())
    }

    /// `DELETE /api/notices`.
    pub fn notices_delete(&self, token: Option<&str>, query: &Query) -> Reply {
        done((|| {
            if !self.supervisor.verify_token(token) {
                return stop(Reply::error(403, TOKEN_REFUSAL));
            }
            let work_dir = self.work_dir(&param(query, "projectId").unwrap_or_default())?;
            let id = param(query, "id").unwrap_or_default();
            let retired = !id.is_empty()
                && match marvin_files::notices::retire_notice(&work_dir, &id, self.clock.now_ms()) {
                    Ok(retired) => retired,
                    Err(why) => return stop(Reply::error(500, &why.to_string())),
                };
            if !retired {
                return stop(Reply::error(404, &format!("no live notice \"{id}\"")));
            }
            Ok(Reply::ok(&json!({"ok": true})))
        })())
    }

    /// `GET /api/backlog/counts`.
    pub fn backlog_counts(&self, query: &Query) -> Reply {
        let found = marvin_base::projects::validate_project_cwd(&self.data, query.get("workDir"));
        let work_dir = match found {
            Ok(dir) => dir,
            Err((status, error)) => return Reply::error(status, &error),
        };
        let Ok(snap) = marvin_notes::backlog::live::hub().snapshot(&work_dir) else {
            return Reply::thrown();
        };
        no_store(Reply::ok(&json!({
            "workDir": work_dir,
            "revision": snap.revision,
            "counts": snap.counts.to_json(),
        })))
    }
}

fn refusal_code(refusal: marvin_files::notices::Refusal) -> &'static str {
    use marvin_files::notices::Refusal;
    match refusal {
        Refusal::Text => "text",
        Refusal::Ttl => "ttl",
        Refusal::Full => "full",
    }
}

fn change_json(change: &posture::FieldChange) -> Value {
    let mut out = Map::new();
    out.insert("field".into(), change.field.into());
    if let Some(from) = &change.from {
        out.insert("from".into(), from.clone());
    }
    out.insert("to".into(), change.to.clone().into());
    let direction = match change.direction {
        posture::Direction::Narrow => "narrow",
        posture::Direction::Widen => "widen",
        posture::Direction::Same => "same",
    };
    out.insert("direction".into(), direction.into());
    Value::Object(out)
}

/// The patch as the ledger digests it, in the order the original builds it.
fn patch_json(patch: &posture::Patch) -> Value {
    Value::Object(
        ["model", "thinkingMode", "permissionStrategy", "mode"]
            .into_iter()
            .filter_map(|k| Some((k.to_string(), patch.get(k)?.into())))
            .collect(),
    )
}

fn grounds_of(body: &Value) -> Vec<Value> {
    body.get("grounds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let kind = g.get("kind").and_then(Value::as_str)?;
            let reference = g.get("ref").and_then(Value::as_str)?;
            GROUND_KINDS.contains(&kind).then(|| {
                json!({"kind": kind, "ref": js::slice_to(reference, 500),
                       "provenance": "unresolved"})
            })
        })
        .take(10)
        .collect()
}

/// `GET /api/audit/auto`: the newest entries of a project's auto-mode audit.
pub fn audit_auto(ctx: &Ctx, query: &Query) -> Reply {
    let limit = query
        .get("limit")
        .filter(|l| !l.is_empty())
        .and_then(|l| {
            let l = js::trim(l);
            let digits: String = l
                .strip_prefix('+')
                .unwrap_or(l)
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            (!digits.is_empty()).then(|| digits.parse::<usize>().unwrap_or(500))
        })
        .filter(|n| *n > 0)
        .map_or(50, |n| n.min(500));
    let Some(cwd) = param(query, "cwd") else {
        return Reply::json(
            400,
            &json!({"error": "cwd is required", "code": "missing-cwd"}),
        );
    };
    let root = match marvin_files::fs_sandbox::check_fs_path(ctx, &cwd, &cwd, true, true) {
        Err(why) => return *Box::<Reply>::from(why),
        Ok(Ok(found)) => found.absolute_path,
        Ok(Err(no)) => {
            return Reply::json(
                400,
                &json!({"error": marvin_files::fs_sandbox::describe(no.error, &cwd),
                        "code": no.error.code()}),
            );
        }
    };
    let text = std::fs::read(std::path::Path::new(&root).join(".marvin/auto-audit.jsonl"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let lines: Vec<&str> = text
        .split('\n')
        .filter(|l| !js::trim(l).is_empty())
        .collect();
    let entries: Vec<Value> = lines
        .iter()
        .skip(lines.len().saturating_sub(limit))
        .rev()
        .filter_map(|l| json::parse(l))
        .collect();
    no_store(Reply::ok(&json!({"entries": entries})))
}
