//! The verbs' deps over the running engine.

use std::collections::HashMap;
use std::sync::Arc;

use marvin_base::{js, json};
use marvin_sessions::posture::{Actor, ModelCost, Patch};
use marvin_sessions::{meta, transcript};
use marvin_turns::answer::{AnsweredBy, Hand};
use marvin_turns::host::BoxFuture;
use marvin_turns::pending::{EXTERNAL, RUNTIME};
use serde_json::{Map, Value, json};

use super::{Answered, Confirmed, Deps, Outgoing, Pending, WakeFollow};
use crate::Supervisor;
use crate::perform::{Act, Hands, Perform, Performed, Under};
use crate::policy::Said;
use crate::send::Message;
use crate::util::{str_of, warn};

const TRANSCRIPT_TAIL_UNITS: usize = 8_000;
const BRIEF_BYTES: u64 = 512 * 1024;

pub struct Live {
    pub supervisor: Arc<Supervisor>,
    pub project: String,
    pub work_dir: String,
    pub wake_id: Option<String>,
    pub conversation: Option<Vec<String>>,
    pub follows: Vec<WakeFollow>,
    pub news: Option<&'static str>,
}

impl Live {
    fn meta(&self, session: &str) -> Option<meta::Meta> {
        self.supervisor.meta(&self.project, session)
    }

    fn meta_text(&self, session: &str, key: &str) -> Option<String> {
        self.meta(session)?.get(key)?.as_str().map(str::to_string)
    }

    fn open_metas(&self) -> Vec<meta::Meta> {
        meta::list_session_metas(&self.supervisor.data, &self.project)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| !json::truthy(m.get("closedAt")))
            .collect()
    }
}

fn said(record: &Value, text: &str) -> Said {
    Said {
        at: str_of(record, "at").into(),
        text: str_of(record, text).into(),
        external: record["author"] == EXTERNAL,
    }
}

impl Supervisor {
    /// The lines of a tab's messages at the start of its transcript. One that
    /// is too long to be read whole is cut.
    fn first_messages(&self, project: &str, session: &str) -> Option<Vec<String>> {
        use std::io::Read;
        let path = self
            .data
            .sessions_dir(project)?
            .join(format!("{session}.jsonl"));
        if !marvin_base::paths::is_safe_id(session) {
            return None;
        }
        let mut head = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(BRIEF_BYTES)
            .read_to_end(&mut head)
            .ok()?;
        let head = String::from_utf8_lossy(&head);
        let lines = head.split('\n').filter(|l| l.contains("\"turn.user\""));
        Some(lines.map(str::to_string).collect())
    }

    /// The first message of a tab that the supervisor did not write.
    pub(crate) fn brief(&self, project: &str, session: &str) -> Option<Said> {
        self.first_messages(project, session)?
            .iter()
            .filter_map(|l| json::parse(l))
            .find(|t| {
                t["type"] == "turn.user" && t["author"] != "supervisor" && t["message"].is_string()
            })
            .map(|t| said(&t, "message"))
    }

    /// Whether the user began this tab. What cannot be read is not the user's:
    /// another program chooses how long its message is.
    pub(crate) fn begun_by_user(&self, project: &str, session: &str) -> bool {
        let lines = self.first_messages(project, session).unwrap_or_default();
        let first = lines.first().and_then(|l| json::parse(l));
        first.is_some_and(|t| {
            t["type"] == "turn.user" && t["author"].is_null() && t["message"].is_string()
        })
    }
}

/// The last turns as the supervisor reads a tab: who said what, and the tools.
fn render_tail(turns: &[Value]) -> String {
    let mut out = Vec::new();
    for t in turns {
        if t["type"] == "turn.user" {
            let who = if t["author"] == "supervisor" {
                "supervisor (you, earlier — not the user)"
            } else if t["author"] == EXTERNAL {
                "another program (not the user)"
            } else if t["author"] == RUNTIME {
                "MARVIN (scheduled by the tab or started again, not the user)"
            } else {
                "user"
            };
            out.push(format!("{who}: {}", crate::util::show(&t["message"])));
        } else if t["type"] == "cli.event" && t["event"]["type"] == "assistant" {
            for b in t["event"]["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if b["type"] == "text"
                    && let Some(text) = b["text"].as_str()
                {
                    out.push(format!("assistant: {text}"));
                } else if b["type"] == "tool_use"
                    && let Some(name) = b["name"].as_str()
                {
                    out.push(format!("tool: {name}"));
                }
            }
        }
    }
    let text = out.join("\n");
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= TRANSCRIPT_TAIL_UNITS {
        return text;
    }
    let tail = &units[units.len() - TRANSCRIPT_TAIL_UNITS..];
    // Never half a surrogate pair.
    let skip = usize::from(tail.first().is_some_and(|u| (0xDC00..=0xDFFF).contains(u)));
    format!("…{}", String::from_utf16_lossy(&tail[skip..]))
}

impl Deps for Live {
    fn list_rows(&self) -> BoxFuture<'_, Vec<Value>> {
        Box::pin(async move {
            let s = &self.supervisor;
            let Some(engine) = s.engine() else {
                return Vec::new();
            };
            let delegated: Vec<String> = s.state(&self.project)["delegation"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            s.followups
                .watch_rows(
                    &engine,
                    &self.project,
                    &self.work_dir,
                    delegated,
                    false,
                    None,
                )
                .await
                .unwrap_or_else(|why| {
                    warn(&format!("[supervisor] the tabs could not be read: {why}"));
                    Vec::new()
                })
        })
    }

    fn pending(&self, turn: &str, tool_use: &str) -> Option<Pending> {
        let engine = self.supervisor.engine()?;
        let (tool, rule) = engine.confirms.raised(turn, tool_use)?;
        Some(Pending {
            tool,
            rule,
            input: engine.confirms.original_input(turn, tool_use)?,
            user_only: engine.is_user_only_confirm(turn, tool_use),
            foreign: engine.confirms.from_foreign_server(turn, tool_use),
        })
    }

    fn reviewed(&self, mut row: Value) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let s = &self.supervisor;
            s.note_reviews(&self.project, &self.work_dir, &mut row)
                .await;
            row
        })
    }

    fn transcript_tail(&self, session: &str) -> String {
        transcript::load_session_tail(&self.supervisor.data, &self.project, session, 80.0)
            .ok()
            .flatten()
            .map(|tail| {
                let turns: Vec<Value> = tail
                    .turns
                    .iter()
                    .filter_map(|l| json::parse(&l.json))
                    .collect();
                render_tail(&turns)
            })
            .unwrap_or_default()
    }

    fn brief(&self, session: &str) -> Option<Said> {
        self.supervisor.brief(&self.project, session)
    }

    fn tab_started_at(&self, session: &str) -> Option<i64> {
        js::date_parse(&self.meta_text(session, "createdAt")?)
    }

    fn last_message(&self, session: &str) -> String {
        self.supervisor.last_message(&self.project, session)
    }

    fn plan_text(&self, session: &str) -> String {
        self.supervisor.whole_plan(&self.project, session)
    }

    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>> {
        Box::pin(async move { self.supervisor.model_costs().await })
    }

    fn send_refusal(&self, session: &str) -> Option<(String, String)> {
        self.supervisor
            .tab_send_refusal(&self.project, session)
            .map(|r| (r.code.to_string(), r.reason))
    }

    fn queued_duplicate(&self, session: &str, text: &str) -> bool {
        self.supervisor
            .queued_duplicate(&self.project, session, text)
    }

    fn cold_tab(&self, session: &str) -> (Option<i64>, Option<u64>) {
        let ended = self.meta(session).and_then(|m| {
            m.get("lastTurn")?["endedAt"]
                .as_str()
                .and_then(js::date_parse)
        });
        let bytes = self
            .supervisor
            .data
            .sessions_dir(&self.project)
            .and_then(|d| std::fs::metadata(d.join(format!("{session}.jsonl"))).ok())
            .map(|m| m.len());
        (ended.map(|e| self.supervisor.now_ms() - e), bytes)
    }

    fn scope_met_at(&self, session: &str) -> Option<String> {
        self.meta_text(session, "scopeMetAt")
            .filter(|a| !a.is_empty())
    }

    fn failed_turns_in_a_row(&self, session: &str) -> u64 {
        self.meta(session)
            .and_then(|m| m.get("failedTurnsInARow")?.as_u64())
            .unwrap_or(0)
    }

    fn last_user_turn_at(&self, session: &str) -> Option<String> {
        self.meta_text(session, "lastUserTurnAt")
    }

    fn model_label(&self, model: &str) -> BoxFuture<'_, String> {
        let label = self.supervisor.model_label(model);
        Box::pin(async move { label })
    }

    fn worktrees(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let trees = &self.supervisor.followups.trees;
            let all = trees
                .reconcile(&self.work_dir, self.supervisor.now_ms())
                .await?;
            Ok(all
                .into_iter()
                .map(|w| {
                    let w = Value::Object(w);
                    let mut out = Map::new();
                    for key in ["slug", "branch", "state", "sessionId", "commits", "dirty"] {
                        if let Some(v) = w.get(key) {
                            out.insert(key.into(), v.clone());
                        }
                    }
                    Value::Object(out)
                })
                .collect())
        })
    }

    fn preview(&self, slugs: Option<Vec<String>>) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            self.supervisor
                .integration_preview(&self.work_dir, slugs.as_deref())
                .await
        })
    }

    fn seen(&self, act: Value) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.supervisor.seen_for(&self.work_dir, &act).await {
                Ok(seen) => seen.map_or(Value::Null, |s| s.value()),
                // The click finds nothing to compare and asks again.
                Err(why) => {
                    crate::util::warn(&format!("[supervisor] commits not read for a card: {why}"));
                    Value::Null
                }
            }
        })
    }

    fn sweep(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let trees = &self.supervisor.followups.trees;
            let out = trees
                .sweep(&self.work_dir, self.supervisor.now_ms())
                .await?;
            Ok(out
                .into_iter()
                .map(|o| {
                    json!({"slug": o.slug, "branch": o.branch, "deletedBranch": o.deleted_branch,
                        "reason": o.reason})
                })
                .collect())
        })
    }

    fn message(&self, id: &str) -> Option<Said> {
        let m = self.supervisor.get_user_message(&self.project, id)?;
        Some(said(&m, "text"))
    }

    fn new_tab_base(&self) -> BoxFuture<'_, Option<Value>> {
        Box::pin(async move {
            let s = &self.supervisor;
            let mut recent = meta::list_session_metas(&s.data, &self.project).unwrap_or_default();
            recent.retain(|m| {
                let id = m.get("marvinSessionId").and_then(Value::as_str);
                !s.is_supervisor_session(id.unwrap_or_default()) && json::truthy(m.get("posture"))
            });
            let updated = |m: &meta::Meta| {
                m.get("updatedAt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            recent.sort_by(|a, b| js::locale_compare(&updated(b), &updated(a)));
            let of = |m: &meta::Meta| m.get("posture").cloned();
            let posture = recent
                .iter()
                .find(|m| !json::truthy(m.get("closedAt")))
                .and_then(of)
                .or_else(|| s.users_posture(&self.project))
                .or_else(|| recent.first().and_then(of))?;
            let mut base = self.supervisor.tree_base(&self.work_dir).await;
            base["posture"] = posture;
            Some(base)
        })
    }

    fn post_reply(
        &self,
        text: &str,
        items: &[String],
        refs: &[Value],
        follow: Option<&str>,
    ) -> Result<String, String> {
        let followed = follow.and_then(|id| self.follows.iter().find(|f| f.id == id));
        let origin = match (&self.conversation, followed) {
            (Some(ids), _) => json!({"kind": "message", "messageIds": ids}),
            (None, Some(f)) => json!({"kind": "follow", "followId": f.id}),
            (None, None) => match self.news {
                Some(what) => json!({"kind": "event", "trigger": what}),
                None => return Err("a report names one of this wake's follows".into()),
            },
        };
        let wake = self.wake_id.as_deref().unwrap_or_default();
        let message = self.supervisor.add_supervisor_reply(
            &self.project,
            text,
            Some((wake, &origin)),
            items,
            refs,
        )?;
        Ok(str_of(&message, "id").to_string())
    }

    fn tabs(&self) -> Vec<(String, Option<String>)> {
        self.open_metas()
            .iter()
            .map(|m| {
                let text = |key: &str| m.get(key).and_then(Value::as_str).map(str::to_string);
                (text("marvinSessionId").unwrap_or_default(), text("title"))
            })
            .collect()
    }

    fn answer(&self, a: Answered) -> Result<(), String> {
        let engine = self.supervisor.engine().ok_or("no engine")?;
        engine
            .answer_question(
                &a.turn,
                &a.tool_use,
                &a.answers,
                &a.other,
                AnsweredBy::Supervisor,
                Some(a.grounds.into()),
                Some(&a.ledger_id),
                None,
            )
            .map(|_| ())
            .map_err(|r| r.error)
    }

    fn send(&self, m: Outgoing) -> BoxFuture<'_, Result<bool, (String, String)>> {
        Box::pin(async move {
            self.supervisor
                .send_to_tab(Message {
                    project: &self.project,
                    session: &m.session,
                    text: &m.text,
                    kind: m.kind,
                    grounds: m.grounds.into(),
                    ledger_id: Some(&m.ledger_id),
                    edited_by_user: false,
                    bound: None,
                })
                .await
                .map_err(|r| (r.code.to_string(), r.reason))
        })
    }

    fn cancel(&self, session: &str) -> bool {
        self.supervisor
            .engine()
            .is_some_and(|e| e.turns.cancel(session, "supervisor"))
    }

    fn set_posture(
        &self,
        session: &str,
        patch: Patch,
    ) -> BoxFuture<'_, Result<(), (String, String)>> {
        let session = session.to_string();
        Box::pin(async move {
            self.supervisor
                .change_posture(&self.project, &session, &patch, Actor::Supervisor)
                .await
                .map_err(|f| {
                    let code = if f.status == 409 {
                        "widening"
                    } else {
                        "perform-failed"
                    };
                    (code.to_string(), f.error)
                })
        })
    }

    fn confirm(&self, c: Confirmed) -> Result<(), String> {
        self.supervisor
            .resolve_confirm(
                &c.turn,
                &c.tool_use,
                c.allow,
                c.message.as_deref(),
                AnsweredBy::Supervisor,
                Some(c.grounds.into()),
                Some(&c.ledger_id),
                None,
            )
            .map_err(|f| f.error)
    }

    fn perform(&self, act: Act, under: Under) -> BoxFuture<'_, Performed> {
        Box::pin(async move {
            let hands = Hands {
                supervisor: self.supervisor.clone(),
                project: self.project.clone(),
                work_dir: self.work_dir.clone(),
                token: self.supervisor.followups.supervisor.current_token(),
                hand: Hand::Unkeyed,
                under: Some(under),
            };
            hands.perform(act).await
        })
    }
}
