//! `supervisor-inbox-perform.ts`: what a click on a card does. The click is
//! the user's consent for the act the card shows, and nothing else.

use std::collections::HashMap;
use std::sync::Arc;

use marvin_base::js;
use marvin_claude::PermissionResult;
use marvin_files::notices::Refusal;
use marvin_followups::supervisor::acts::classify_human_only_act;
use marvin_sessions::posture::{self, Actor, ModelCost, Patch};
use marvin_trees::merge_request::MergeRequestInput;
use marvin_trees::worktrees::Prepare;
use marvin_turns::answer::Decision;
use marvin_turns::confirms::Rule;
use marvin_turns::host::BoxFuture;
use marvin_turns::supervisor::{TouchBy, human_only};
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::follows::Opened;
use crate::send::Message;
use crate::util::str_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub status: u16,
    pub error: String,
    pub code: Option<String>,
}

pub fn failed(status: u16, error: impl Into<String>) -> Failed {
    Failed {
        status,
        error: error.into(),
        code: None,
    }
}

pub fn failed_as(status: u16, code: &str, error: impl Into<String>) -> Failed {
    Failed {
        code: Some(code.into()),
        ..failed(status, error)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub message: Option<String>,
    pub session: Option<String>,
    pub edited_by_user: bool,
}

pub fn said(message: impl Into<String>) -> Done {
    Done {
        message: Some(message.into()),
        ..Done::default()
    }
}

pub type Performed = Result<Done, Failed>;

pub struct NewTab {
    pub first_message: String,
    pub title: Option<String>,
    pub posture: Value,
    pub grounds: Value,
    pub ledger_id: Option<String>,
    pub edited_by_user: bool,
    pub delegation: String,
    /// `until` and the request.
    pub follow: Option<(String, String)>,
}

/// One act a card may carry out.
pub enum Act {
    Answer {
        turn: String,
        tool_use: String,
        answers: Map<String, Value>,
        other: Map<String, Value>,
    },
    Confirm {
        turn: String,
        tool_use: String,
        allow: bool,
    },
    Posture {
        session: String,
        patch: Value,
    },
    Send {
        session: String,
        text: String,
        kind: String,
        grounds: Value,
        ledger_id: Option<String>,
        edited_by_user: bool,
        reopens_scope: bool,
    },
    Notice {
        text: String,
        ttl_hours: Option<Value>,
    },
    ApproveEntries(Vec<Value>),
    ApproveGuard(String),
    ApproveMerge(Value),
    Cancel(String),
    Worktrees {
        op: String,
        slugs: Vec<String>,
        push: bool,
        open_merge_request: bool,
    },
    Close {
        session: String,
        worktree: String,
    },
    OpenTab(Box<NewTab>),
    Cap(Value),
    Resume,
}

/// Who carries the acts out; a test stands in for it.
pub trait Perform: std::marker::Send + Sync {
    fn perform(&self, act: Act) -> BoxFuture<'_, Performed>;
    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>>;
}

/// The project's own hands.
pub struct Hands {
    pub supervisor: Arc<Supervisor>,
    pub project: String,
    pub work_dir: String,
    pub token: Option<String>,
}

impl Perform for Hands {
    fn perform(&self, act: Act) -> BoxFuture<'_, Performed> {
        Box::pin(self.run(act))
    }

    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>> {
        Box::pin(async move { self.supervisor.model_costs().await })
    }
}

impl Supervisor {
    pub async fn model_costs(&self) -> HashMap<String, ModelCost> {
        match self.engine() {
            Some(engine) => engine
                .parts
                .around
                .model_costs()
                .await
                .into_iter()
                .collect(),
            None => HashMap::new(),
        }
    }

    /// `resolveConfirm`. A supervisor's answer is checked against the act
    /// itself here, after the verb that classified it: the second lock.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_confirm(
        &self,
        turn: &str,
        tool_use: &str,
        allow: bool,
        message: Option<&str>,
        by_supervisor: bool,
        grounds: Option<Value>,
        ledger_id: Option<&str>,
    ) -> Result<(), Failed> {
        let gone = || {
            failed(
                409,
                "no pending confirm with that id — already answered, or never raised",
            )
        };
        let engine = self.engine().ok_or_else(gone)?;
        let (Some((tool, rule)), Some(input)) = (
            engine.confirms.raised(turn, tool_use),
            engine.confirms.original_input(turn, tool_use),
        ) else {
            return Err(gone());
        };
        if rule == Some(Rule::AskUserQuestion) {
            return Err(failed(400, "that is a question — answer it by label"));
        }
        if by_supervisor {
            if engine.is_user_only_confirm(turn, tool_use)
                || rule.is_some_and(human_only)
                || rule != Some(Rule::Gated)
            {
                return Err(failed(
                    409,
                    "only the user can answer this confirm (ADR-0127 §4–§5)",
                ));
            }
            let owner = engine.turns.by_turn_id(turn);
            let meta = owner
                .as_ref()
                .and_then(|o| self.meta(&o.project, &o.session));
            let cwd = meta.as_ref().map_or_else(
                || {
                    std::env::current_dir()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                },
                |m| marvin_sessions::meta::resolve_session_cwd(m).0,
            );
            let mode = meta
                .as_ref()
                .and_then(|m| m.get("tree"))
                .and_then(|t| t["mode"].as_str());
            if classify_human_only_act(&tool, &input, &cwd, mode).is_some() {
                return Err(failed(
                    409,
                    "that act is on the human-only list (ADR-0127 §4) — only the user answers it",
                ));
            }
            if let Some(owner) = owner {
                engine.mark_turn_touched(&owner.project, &owner.session, turn, TouchBy::Confirm);
            }
        }
        let message = message
            .map(js::trim)
            .filter(|m| !m.is_empty())
            .map(|m| js::slice_to(m, 500));
        let result = if allow {
            PermissionResult::Allow {
                updated_input: Some(input),
                updated_permissions: None,
            }
        } else {
            PermissionResult::Deny {
                message: message.clone().unwrap_or_else(|| {
                    if by_supervisor {
                        "the MARVIN supervisor denied the tool use".into()
                    } else {
                        "user denied the tool use".into()
                    }
                }),
                interrupt: false,
            }
        };
        let decision = Decision {
            turn,
            tool_use,
            allow,
            by_supervisor,
            message: message.as_deref().filter(|_| !allow),
            grounds,
            ledger_id,
            answer_values: None,
        };
        if !engine.decide(decision, result) {
            return Err(failed(409, "the confirm was answered a moment ago"));
        }
        Ok(())
    }
}

impl Hands {
    async fn run(&self, act: Act) -> Performed {
        let s = &self.supervisor;
        let (project, work_dir) = (self.project.as_str(), self.work_dir.as_str());
        let no_engine = || failed(500, "no engine to carry the act out");
        match act {
            Act::Answer {
                turn,
                tool_use,
                answers,
                other,
            } => s
                .engine()
                .ok_or_else(no_engine)?
                .answer_question(&turn, &tool_use, &answers, &other, false, None, None)
                .map(|_| Done::default())
                .map_err(|r| failed(r.status, r.error)),
            Act::Confirm {
                turn,
                tool_use,
                allow,
            } => s
                .resolve_confirm(&turn, &tool_use, allow, None, false, None, None)
                .map(|()| Done::default()),
            Act::Posture { session, patch } => {
                let patch = posture::validate_posture_patch(&patch).map_err(|e| failed(400, e))?;
                s.change_posture(project, &session, &patch, Actor::User)
                    .await
                    .map(|_| Done::default())
            }
            Act::Send {
                session,
                text,
                kind,
                grounds,
                ledger_id,
                edited_by_user,
                reopens_scope,
            } => {
                let closed = s
                    .meta(project, &session)
                    .is_some_and(|m| marvin_base::json::truthy(m.get("scopeMetAt")));
                if !reopens_scope && closed {
                    return Err(failed_as(
                        409,
                        "scope-met",
                        "the tab closed its scope since this card was raised — reopening it is a scope review's card, or a message you type in the tab",
                    ));
                }
                let message = Message {
                    project,
                    session: &session,
                    text: &text,
                    kind: &kind,
                    grounds,
                    ledger_id: ledger_id.as_deref(),
                    edited_by_user,
                };
                match s.send_to_tab(message).await {
                    Ok(true) => Ok(said("queued until the tab's turn ends")),
                    Ok(false) => Ok(said("sent")),
                    Err(why) => Err(failed_as(409, why.code, why.reason)),
                }
            }
            Act::Notice { text, ttl_hours } => {
                match marvin_files::notices::add_notice(
                    work_dir,
                    Some(&text),
                    "supervisor",
                    ttl_hours.as_ref(),
                    s.now_ms(),
                ) {
                    Ok(Ok(_)) => Ok(said("posted to every tab")),
                    Ok(Err(why)) => {
                        let status = if matches!(why, Refusal::Full) {
                            409
                        } else {
                            400
                        };
                        Err(failed(status, why.error()))
                    }
                    Err(why) => Err(failed(500, why.to_string())),
                }
            }
            Act::ApproveGuard(command) => s
                .set_guard(project, &command)
                .map(|()| said("the guard command is approved"))
                .map_err(|e| failed(500, e)),
            Act::ApproveMerge(proposal) => {
                let expires = s
                    .approve_merge(project, &proposal)
                    .map_err(|e| failed(409, e))?;
                Ok(said(format!(
                    "standing merge into {} approved until {expires}",
                    str_of(&proposal, "target")
                )))
            }
            Act::ApproveEntries(entries) => {
                let added = s
                    .approve_entries(project, &entries)
                    .map_err(|e| failed(409, e))?;
                Ok(said(format!(
                    "approved {added} — the runtime opens them as slots free"
                )))
            }
            Act::Cancel(session) => {
                let engine = s.engine().ok_or_else(no_engine)?;
                if engine.turns.cancel(&session, "user") {
                    Ok(Done::default())
                } else {
                    Err(failed(409, "the tab has no turn running"))
                }
            }
            Act::Worktrees {
                op,
                slugs,
                push,
                open_merge_request,
            } => {
                s.integrate(work_dir, &op, slugs, push, open_merge_request)
                    .await
            }
            Act::Close { session, worktree } => {
                let body = json!({"projectId": project, "marvinSessionId": session,
                    "worktree": worktree, "commitFirst": worktree == "keep"});
                let reply = s
                    .close_tab(marvin_base::json::stringify(&body).as_bytes())
                    .await;
                let body = marvin_base::json::parse(&String::from_utf8_lossy(&reply.body))
                    .unwrap_or(Value::Null);
                if reply.status == 200 {
                    Ok(said(body["message"].as_str().unwrap_or("closed")))
                } else {
                    Err(Failed {
                        status: reply.status,
                        error: body["error"].as_str().unwrap_or("could not close").into(),
                        code: body["code"].as_str().map(str::to_string),
                    })
                }
            }
            Act::OpenTab(tab) => self.open_tab(*tab).await,
            Act::Cap(cap) => s
                .apply_action(
                    &json!({"projectId": project, "action": "cap", "capUsd": cap}),
                    self.token.as_deref(),
                )
                .map(|_| Done::default())
                .map_err(|(status, error)| failed(status, error)),
            Act::Resume => s
                .apply_action(
                    &json!({"projectId": project, "action": "resume"}),
                    self.token.as_deref(),
                )
                .map(|_| Done::default())
                .map_err(|(status, error)| failed(status, error)),
        }
    }

    /// `openSupervisorTab`: a fresh worktree, the posture shown, one message.
    async fn open_tab(&self, tab: NewTab) -> Performed {
        let s = &self.supervisor;
        let (project, work_dir) = (self.project.as_str(), self.work_dir.as_str());
        if s.over_budget(&s.state(project)) {
            return Err(failed_as(
                409,
                "budget",
                "the supervisor's daily cap is reached — raise it first",
            ));
        }
        let session = uuid::Uuid::new_v4().to_string();
        let prepared = s
            .followups
            .trees
            .create_prepared_session_worktree(work_dir, &session, tab.title.as_deref(), false)
            .await
            .map_err(|why| {
                failed_as(
                    409,
                    "worktree-failed",
                    format!("worktree could not be created: {why}"),
                )
            })?;
        let record = &prepared.record;
        let mut tree = json!({"mode": "worktree"});
        for key in ["slug", "path", "branch", "base", "baseRef"] {
            if let Some(v) = record
                .get(key)
                .filter(|v| marvin_base::json::truthy(Some(v)))
            {
                tree[key] = v.clone();
            }
        }
        let mut patch = vec![
            ("posture", Some(tab.posture.clone())),
            ("tree", Some(tree.clone())),
        ];
        if let Some(title) = tab.title.as_deref().filter(|t| !t.is_empty()) {
            patch.push(("title", Some(title.into())));
        }
        let meta = marvin_sessions::meta::upsert_session_meta(
            &s.data,
            project,
            &session,
            marvin_sessions::meta::Seed {
                work_dir: work_dir.into(),
                tree: tree.clone(),
                posture: tab.posture.clone(),
            },
            &patch,
            s.now_ms(),
        );
        if !matches!(meta, Ok(Some(_))) {
            s.followups
                .trees
                .discard_fresh_session_worktree(work_dir, record)
                .await;
            return Err(failed_as(
                500,
                "meta-failed",
                "the tab's record could not be written; nothing was opened",
            ));
        }
        s.announce(
            "session.tree",
            json!({"marvinSessionId": session, "projectId": project, "tree": tree}),
        );
        let mut note = None;
        if !tab.delegation.is_empty() && tab.delegation != "off" {
            let delegated = s.apply_action(
                &json!({"projectId": project, "action": "delegate",
                    "marvinSessionId": session, "level": tab.delegation}),
                self.token.as_deref(),
            );
            match (delegated, &tab.follow) {
                (Err((_, why)), _) => note = Some(format!("not delegated: {why}")),
                (Ok(_), Some((until, request))) => {
                    if let Ok(Opened::Cap(open)) = s.open_follow(project, &session, until, request)
                    {
                        note = Some(format!(
                            "not followed: {} follows are already open — stop one to follow this tab",
                            open.len()
                        ));
                    }
                }
                (Ok(_), None) => {}
            }
        }
        let sent = s
            .send_to_tab(Message {
                project,
                session: &session,
                text: &tab.first_message,
                kind: "first-message",
                grounds: tab.grounds,
                ledger_id: tab.ledger_id.as_deref(),
                edited_by_user: tab.edited_by_user,
            })
            .await;
        if let Err(why) = sent {
            return Err(failed_as(
                409,
                why.code,
                format!(
                    "the tab opened, but its first message was refused: {}",
                    why.reason
                ),
            ));
        }
        Ok(Done {
            message: note,
            session: Some(session),
            edited_by_user: false,
        })
    }
}

impl Supervisor {
    /// `applyPostureChange`: written, told, and a narrowing laid on the
    /// running turn. A widening never reaches one.
    pub async fn change_posture(
        &self,
        project: &str,
        session: &str,
        patch: &Patch,
        actor: Actor,
    ) -> Result<(), Failed> {
        let lookup = posture::lookup_in(self.model_costs().await);
        let engine = self.engine();
        let _held = match &engine {
            Some(engine) => Some(engine.hold_session(session).await),
            None => None,
        };
        let outcome = posture::apply_posture_change(
            &self.data,
            project,
            session,
            patch,
            actor,
            &lookup,
            self.now_ms(),
        );
        match outcome {
            Err(_) => Err(failed(500, "the tab's record could not be read")),
            Ok(posture::Outcome::Refused { status, error, .. }) => Err(failed(status, error)),
            Ok(posture::Outcome::Applied { revision, live, .. }) => {
                self.announce(
                    "session.posture",
                    json!({"projectId": project, "marvinSessionId": session,
                           "postureRevision": revision, "postureSource": actor.as_str()}),
                );
                if let Some(engine) = engine
                    && let Some(turn) = engine.turns.get(session).filter(|t| !t.ended())
                    && (live.permission_strategy.is_some() || live.mode.is_some())
                {
                    crate::util::lock(&engine.narrowings).set(&turn.turn, &live);
                }
                Ok(())
            }
        }
    }
}

impl Supervisor {
    /// The user's integration act, as the worktrees routes run it.
    async fn integrate(
        &self,
        work_dir: &str,
        op: &str,
        slugs: Vec<String>,
        push: bool,
        open_merge_request: bool,
    ) -> Performed {
        let trees = &self.followups.trees;
        let refused = |why: String| failed(409, why);
        match op {
            "merge" => {
                let slug = slugs.first().map_or("", String::as_str);
                let out = trees.merge_worktree(work_dir, slug).await;
                if out.ok {
                    Ok(said(out.message))
                } else {
                    Err(refused(out.message))
                }
            }
            "merge-all" => {
                let out = trees
                    .merge_all(work_dir)
                    .await
                    .map_err(|e| failed(500, e))?;
                match out.stopped {
                    Some(stopped) => Err(refused(stopped.message)),
                    None => Ok(said(format!("merged {}", out.merged.len()))),
                }
            }
            "prepare-mr" => {
                let prepare: Prepare = Box::new(move |path: String| {
                    Box::pin(async move {
                        let (config, ..) = trees.read_or_detect_setup(work_dir).await;
                        trees
                            .prepare_setup(work_dir, &path, &config)
                            .await
                            .map(drop)
                    })
                });
                let input = MergeRequestInput {
                    slugs,
                    name: None,
                    message: None,
                    push,
                    open_merge_request,
                    target: None,
                    prepare: Some(prepare),
                };
                let out = trees
                    .prepare_merge_request(work_dir, input)
                    .await
                    .map_err(|e| failed(500, e))?;
                if out.ok {
                    Ok(said(out.summary))
                } else {
                    Err(refused(out.summary))
                }
            }
            "drop" => {
                for slug in &slugs {
                    let (ok, message) = trees
                        .discard_worktree(work_dir, slug)
                        .await
                        .map_err(|e| failed(500, e))?;
                    if !ok {
                        return Err(refused(message));
                    }
                }
                Ok(said(format!("dropped {}", slugs.join(", "))))
            }
            _ => Err(failed(409, "unknown act")),
        }
    }
}
