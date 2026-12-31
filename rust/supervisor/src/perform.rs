//! `supervisor-inbox-perform.ts`: what a click on a card does. The click is
//! the user's consent for the act the card shows, and nothing else.

use std::collections::HashMap;
use std::sync::Arc;

use marvin_base::js;
use marvin_claude::PermissionResult;
use marvin_files::notices::Refusal;
use marvin_followups::supervisor::acts::classify_human_only_act;
use marvin_sessions::posture::{self, Actor, ModelCost, ModelLookup, Patch};
use marvin_trees::merge_request::MergeRequestInput;
use marvin_trees::seen::Seen;
use marvin_trees::stop::{cleaning_until, until_stopped};
use marvin_trees::worktrees::Prepare;
use marvin_turns::answer::{AnsweredBy, Decision, Hand};
use marvin_turns::confirms::Rule;
use marvin_turns::engine::Engine;
use marvin_turns::host::BoxFuture;
use marvin_turns::supervisor::{TouchBy, human_only};
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::follows::Opened;
use crate::inbox::raw_act;
use crate::mandate::{Category, Mandate, Raw, closing_question};
use crate::ordinary::{Tree, why};
use crate::queue::is_gated;
use crate::send::Message;
use crate::starts::{First, Stage, tab_of, under_of};
use crate::stop::STOP_CODE;
use crate::util::{str_of, to_you, warn};
use crate::verbs::plan_card;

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

#[derive(Clone)]
pub struct NewTab {
    /// What asked for it; one key is one tab, however often it is asked.
    pub key: String,
    pub first_message: String,
    pub title: Option<String>,
    pub posture: Value,
    pub grounds: Value,
    pub ledger_id: Option<String>,
    pub edited_by_user: bool,
    pub delegation: String,
    /// The kind of work, for the limits by kind.
    pub kind: Option<String>,
    /// `until` and the request.
    pub follow: Option<(String, String)>,
    /// The backlog item it is pulled for (ADR-0139).
    pub pull: Option<String>,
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
        message: Option<String>,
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
    /// The mandate of a card, and the card's id.
    GiveMandate {
        proposal: Value,
        card: String,
    },
    /// The one-time permission of a card, and the card's id.
    GiveGrant {
        proposal: Value,
        card: String,
    },
    /// The named command of a card, and the card's id.
    GiveCommand {
        proposal: Value,
        card: String,
    },
    /// The plan a tab waits with, by the digest of its text.
    ApprovePlan {
        session: String,
        digest: String,
    },
    Cancel(String),
    Worktrees {
        op: String,
        slugs: Vec<String>,
        push: bool,
        open_merge_request: bool,
        /// The commits on the card.
        seen: Option<Seen>,
    },
    Close {
        session: String,
        worktree: String,
        seen: Option<Seen>,
    },
    OpenTab(Box<NewTab>),
    Cap(Value),
    Resume,
}

/// Who carries the acts out; a test stands in for it.
pub trait Perform: std::marker::Send + Sync {
    fn perform(&self, act: Act) -> BoxFuture<'_, Performed>;
    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>>;
    fn hand(&self) -> Hand {
        Hand::Unkeyed
    }
}

/// The mandate an act of the supervisor is carried out under, instead of a
/// click of the user (ADR-0151).
#[derive(Debug, Clone)]
pub struct Under {
    pub mandate: String,
    pub ledger_id: String,
    pub grounds: Vec<Value>,
}

/// The mandate does not cover the act where it takes effect.
pub const MANDATE_CODE: &str = "mandate";

fn uncovered(why: impl Into<String>) -> Failed {
    failed_as(409, MANDATE_CODE, why)
}

/// The project's own hands.
pub struct Hands {
    pub supervisor: Arc<Supervisor>,
    pub project: String,
    pub work_dir: String,
    pub token: Option<String>,
    /// Whose click it is.
    pub hand: Hand,
    pub under: Option<Under>,
}

impl Perform for Hands {
    fn perform(&self, act: Act) -> BoxFuture<'_, Performed> {
        Box::pin(self.run(act))
    }

    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>> {
        Box::pin(async move { self.supervisor.model_costs().await })
    }

    fn hand(&self) -> Hand {
        self.hand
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

    /// The folder and the tree mode of the tab a turn runs in.
    pub(crate) fn tree_of_turn(&self, engine: &Engine, turn: &str) -> (String, Option<String>) {
        let owner = engine.turns.by_turn_id(turn);
        let meta = owner.and_then(|o| self.meta(&o.project, &o.session));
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
            .and_then(|t| t["mode"].as_str())
            .map(str::to_string);
        (cwd, mode)
    }

    /// The category of mandate a card that waits is the supervisor's under. None:
    /// no mandate ever covers it, and it is not given to the supervisor.
    pub(crate) fn card_category(&self, turn: &str, tool_use: &str) -> Option<Category> {
        let engine = self.engine()?;
        let (tool, rule) = engine.confirms.raised(turn, tool_use)?;
        if rule? == Rule::AskUserQuestion {
            return Some(Category::Questions);
        }
        let input = engine.confirms.original_input(turn, tool_use)?;
        let (cwd, mode) = self.tree_of_turn(&engine, turn);
        let raw = Raw::Card {
            rule,
            tool: &tool,
            input: &input,
            tree: Tree {
                cwd: &cwd,
                mode: mode.as_deref(),
            },
        };
        match rule? {
            // One no mandate covers is given to it too: it says why it leaves
            // it to the user.
            Rule::Gated => Some(raw.classify().unwrap_or_else(|_| raw.about())),
            // Of the user's own cards only an additive database change can have
            // a mandate.
            Rule::SupervisorTouched => raw.classify().ok(),
            _ => None,
        }
    }

    /// A card the supervisor is not woken for, when a mandate stands for its
    /// kind: the user sees how many there are, and why.
    pub(crate) fn note_left_card(&self, project: &str, session: &str, turn: &str, tool_use: &str) {
        let Some(engine) = self.engine() else { return };
        let (Some((tool, rule)), Some(input)) = (
            engine.confirms.raised(turn, tool_use),
            engine.confirms.original_input(turn, tool_use),
        ) else {
            return;
        };
        let tree = self.tree_of_turn(&engine, turn);
        let raw = Raw::Card {
            rule,
            tool: &tool,
            input: &input,
            tree: Tree {
                cwd: &tree.0,
                mode: tree.1.as_deref(),
            },
        };
        let Some(mandate) = self.beside(project, &raw) else {
            return;
        };
        if let Err(why) = self.covering(project, Some(session), &raw, None) {
            let foreign = engine.confirms.from_foreign_server(turn, tool_use);
            let shown = raw_act(&tool, &input, foreign);
            let line = json!({"verb": "confirm", "tab": session, "turnId": turn,
                "toolUseId": tool_use, "wakeId": null,
                "rawAct": {"summary": shown["summary"], "digest": shown["digest"]}});
            self.note_miss(project, &mandate, &why, line);
        }
    }

    /// The act itself is one that ADR-0127 §4 leaves to the user, seen from the
    /// tree of the tab that asks.
    fn human_only_act(
        &self,
        engine: &Engine,
        (turn, tool_use): (&str, &str),
        tool: &str,
        input: &Value,
    ) -> bool {
        let (cwd, mode) = self.tree_of_turn(engine, turn);
        let foreign = engine.confirms.from_foreign_server(turn, tool_use);
        classify_human_only_act(tool, input, &cwd, mode.as_deref(), foreign).is_some()
    }

    /// Whether only the user may allow this card, for the rule that raised it
    /// or for its act.
    pub fn only_the_user_allows(&self, turn: &str, tool_use: &str) -> bool {
        let Some(engine) = self.engine() else {
            return true;
        };
        let raised = engine.confirms.raised(turn, tool_use);
        let input = engine.confirms.original_input(turn, tool_use);
        raised.zip(input).is_some_and(|((tool, rule), input)| {
            rule.is_some_and(human_only)
                || self.human_only_act(&engine, (turn, tool_use), &tool, &input)
        })
    }

    /// `resolveConfirm`. A supervisor's answer is checked against the act
    /// itself here, after the verb that classified it: the second lock. Under a
    /// mandate that one must cover the act here as well, and nothing else lets
    /// it through.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_confirm(
        &self,
        turn: &str,
        tool_use: &str,
        allow: bool,
        message: Option<&str>,
        by: AnsweredBy,
        grounds: Option<Value>,
        ledger_id: Option<&str>,
        mandate: Option<&str>,
    ) -> Result<(), Failed> {
        let gone = || {
            failed(
                409,
                "no pending confirm with that id — already answered, or never raised",
            )
        };
        let engine = self.engine().ok_or_else(gone)?;
        let by_supervisor = by == AnsweredBy::Supervisor;
        let (Some((tool, rule)), Some(input)) = (
            engine.confirms.raised(turn, tool_use),
            engine.confirms.original_input(turn, tool_use),
        ) else {
            return Err(gone());
        };
        if rule == Some(Rule::AskUserQuestion) {
            return Err(failed(400, "that is a question — answer it by label"));
        }
        if by_supervisor && mandate.is_none() {
            if engine.is_user_only_confirm(turn, tool_use)
                || rule.is_some_and(human_only)
                || rule != Some(Rule::Gated)
            {
                return Err(failed(
                    409,
                    "only the user can answer this confirm (ADR-0127 §4–§5)",
                ));
            }
            if self.human_only_act(&engine, (turn, tool_use), &tool, &input) {
                return Err(failed(
                    409,
                    "that act is on the human-only list (ADR-0127 §4) — only the user answers it",
                ));
            }
        }
        let tree = self.tree_of_turn(&engine, turn);
        let raw = Raw::Card {
            rule,
            tool: &tool,
            input: &input,
            tree: Tree {
                cwd: &tree.0,
                mode: tree.1.as_deref(),
            },
        };
        let owner = engine.turns.by_turn_id(turn);
        let message = message
            .map(js::trim)
            .filter(|m| !m.is_empty())
            .map(|m| js::slice_to(m, 500));
        let result = if allow {
            PermissionResult::Allow {
                updated_input: Some(input.clone()),
                updated_permissions: None,
            }
        } else {
            PermissionResult::Deny {
                message: by.denial(message.as_deref()),
                interrupt: false,
            }
        };
        let decision = Decision {
            turn,
            tool_use,
            allow,
            by,
            message: message.as_deref().filter(|_| !allow),
            grounds,
            ledger_id,
            mandate,
            grant: None,
            answer_values: None,
        };
        let decided = || {
            if by_supervisor && let Some(owner) = &owner {
                engine.mark_turn_touched(&owner.project, &owner.session, turn, TouchBy::Confirm);
            }
            engine.decide(decision, result)
        };
        let done = match (mandate, &owner) {
            (None, _) => decided(),
            (Some(id), Some(owner)) => self
                .under(&owner.project, Some(&owner.session), &raw, id, decided)
                .map_err(uncovered)?,
            (Some(_), None) => return Err(gone()),
        };
        if !done {
            return Err(failed(
                409,
                "the confirm was already answered, a moment ago",
            ));
        }
        Ok(())
    }

    /// `answer_question` under a mandate: the question is read again.
    fn answer_under(
        &self,
        turn: &str,
        tool_use: &str,
        answers: &Map<String, Value>,
        other: &Map<String, Value>,
        under: &Under,
    ) -> Result<(), Failed> {
        let gone = || {
            failed(
                409,
                "no pending question with that id — already answered, or never asked",
            )
        };
        let engine = self.engine().ok_or_else(gone)?;
        let input = engine.confirms.original_input(turn, tool_use);
        let (Some(owner), Some(input)) = (engine.turns.by_turn_id(turn), input) else {
            return Err(gone());
        };
        let questions = crate::verbs::tabs::parse_questions(&input);
        let texts = crate::verbs::tabs::question_texts(&questions, other);
        let raw = Raw::Question(&texts);
        self.under(
            &owner.project,
            Some(&owner.session),
            &raw,
            &under.mandate,
            || {
                engine.answer_question(
                    turn,
                    tool_use,
                    answers,
                    other,
                    AnsweredBy::Supervisor,
                    Some(under.grounds.clone().into()),
                    Some(&under.ledger_id),
                    Some(&under.mandate),
                )
            },
        )
        .map_err(uncovered)?
        .map(|_| ())
        .map_err(|r| failed(r.status, r.error))
    }

    /// The plans of a tab as they are stored, all of it: what an approval is
    /// bound to.
    pub fn whole_plan(&self, project: &str, session: &str) -> String {
        marvin_notes::plans::state::read_plan_state(&self.data, project, session)
            .ok()
            .filter(|state| marvin_base::json::truthy(Some(state)))
            .map(|state| marvin_base::json::stringify_indent(&state, 1))
            .unwrap_or_default()
    }

    /// Every text of the tab since it was last spoken to. Nothing when that
    /// is more than the end of its record holds.
    pub fn last_message(&self, project: &str, session: &str) -> String {
        let tail =
            marvin_sessions::transcript::load_session_tail(&self.data, project, session, 200.0);
        let turns: Vec<Value> = tail
            .ok()
            .flatten()
            .map(|tail| {
                let read =
                    |l: &marvin_sessions::transcript::Line| marvin_base::json::parse(&l.json);
                tail.turns.iter().filter_map(read).collect()
            })
            .unwrap_or_default();
        let Some(asked) = turns.iter().rposition(|t| t["type"] == "turn.user") else {
            return String::new();
        };
        let mut out = Vec::new();
        for t in &turns[asked..] {
            if t["type"] != "cli.event" || t["event"]["type"] != "assistant" {
                continue;
            }
            for b in t["event"]["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if b["type"] == "text" {
                    out.push(str_of(b, "text").to_string());
                }
            }
        }
        out.join("\n")
    }

    /// What the user lets a new tab have: the posture of the open tab they used
    /// last. While none is open, what they approved with the mandate for
    /// opening tabs, else what the tab had that they closed last. What the
    /// supervisor opened or changed itself is no measure of it, and neither is
    /// a tab that is not known to be the user's.
    pub(crate) fn users_posture(&self, project: &str) -> Option<Value> {
        self.open_posture(project)
            .or_else(|| self.mandated_posture(project))
            .or_else(|| self.posture_of_newest(project, false))
    }

    /// The posture of the open tab the user used last.
    pub(crate) fn open_posture(&self, project: &str) -> Option<Value> {
        self.posture_of_newest(project, true)
    }

    fn posture_of_newest(&self, project: &str, open: bool) -> Option<Value> {
        let mut all: Vec<_> = marvin_sessions::meta::list_session_metas(&self.data, project)
            .ok()?
            .into_iter()
            .filter(|m| {
                let text = |key: &str| m.get(key).and_then(Value::as_str).unwrap_or_default();
                let id = text("marvinSessionId");
                marvin_base::json::truthy(m.get("closedAt")) != open
                    && text("postureSource") != "supervisor"
                    && !self.is_supervisor_session(id)
                    && !self.opened_by_supervisor(project, id)
            })
            .filter_map(|m| {
                let text = |key: &str| Some(m.get(key)?.as_str()?.to_string());
                let (at, id) = (text("updatedAt")?, text("marvinSessionId")?);
                Some((at, id, m.get("posture")?.clone()))
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all.into_iter()
            .rev()
            .find(|(_, id, _)| self.begun_by_user(project, id))
            .map(|(.., posture)| posture)
    }

    /// How a new tab's posture differs from the one of the user's newest tab.
    pub(crate) async fn beside_users(
        &self,
        project: &str,
        wanted: &Value,
    ) -> Result<Vec<posture::FieldChange>, Failed> {
        let base = self
            .users_posture(project)
            .ok_or_else(|| uncovered("no tab of the user's shows what a new one may have"))?;
        let mut fields = json!({});
        for key in ["model", "thinkingMode", "permissionStrategy", "mode"] {
            if let Some(v) = wanted.get(key).filter(|v| !v.is_null()) {
                fields[key] = v.clone();
            }
        }
        // In Plan the other one is the advisor's.
        if let Some(own) = posture::own_model(wanted) {
            fields["model"] = own.into();
        }
        let patch = posture::validate_posture_patch(&fields).map_err(|e| failed(400, e))?;
        let lookup = posture::lookup_in(self.model_costs().await);
        Ok(posture::classify_posture_change(&base, &patch, &lookup))
    }

    /// A message under a mandate answers the question the tab stopped at, and
    /// is nothing else. When the tab stopped there.
    pub(crate) fn covers_reply(
        &self,
        project: &str,
        session: &str,
        text: &str,
        mandate: &str,
    ) -> Result<String, String> {
        let meta = self.meta(project, session);
        let attention = meta.as_ref().and_then(|m| m.get("attention"));
        let (stop, asked) = attention
            .and_then(|a| Some((a, closing_question(a)?)))
            .ok_or("the tab does not wait with a question")?;
        let since = str_of(stop, "since").to_string();
        let texts = [text, asked];
        let raw = Raw::Reply(&texts);
        self.under(project, Some(session), &raw, mandate, || since)
    }

    /// The new tab's posture has nothing wider than the user's own.
    async fn covers_opening(
        &self,
        project: &str,
        tab: &NewTab,
        mandate: &str,
    ) -> Result<(), Failed> {
        let changes = self.beside_users(project, &tab.posture).await?;
        let wider: Vec<String> = changes
            .iter()
            .filter(|c| c.direction == posture::Direction::Widen)
            .map(posture::FieldChange::text)
            .collect();
        let texts = [
            tab.title.as_deref().unwrap_or_default(),
            tab.first_message.as_str(),
        ];
        let gated = is_gated(&tab.posture);
        let grounds = tab.grounds.as_array().map_or(&[][..], Vec::as_slice);
        let own = self.own_words(project, &texts, gated, grounds);
        let raw = Raw::Open {
            texts: &texts,
            wider: &wider,
            gated,
            own: &own,
        };
        self.under(project, None, &raw, mandate, || ())
            .map_err(uncovered)
    }

    /// The tab's watch row as it is now, its `unreviewed` read from the branch
    /// as a whole.
    pub(crate) async fn closing_row(
        &self,
        project: &str,
        work_dir: &str,
        session: &str,
    ) -> Result<Value, Failed> {
        let engine = self
            .engine()
            .ok_or_else(|| failed(500, "no engine to carry the act out"))?;
        let only = vec![session.to_string()];
        let rows = self
            .followups
            .watch_rows(&engine, project, work_dir, only, true, None)
            .await
            .map_err(|why| failed(500, why))?;
        let mut row = rows
            .into_iter()
            .find(|r| r["marvinSessionId"] == session)
            .ok_or_else(|| failed(409, "the tab is gone"))?;
        self.note_reviews(project, work_dir, &mut row).await;
        Ok(row)
    }

    /// Adds to the row the reviews that the tab's branch as a whole lacks.
    pub(crate) async fn note_reviews(&self, project: &str, work_dir: &str, row: &mut Value) {
        let meta = self.meta(project, str_of(row, "marvinSessionId"));
        let reviewed = meta.as_ref().and_then(|m| m.get("reviewed"));
        note_unreviewed(work_dir, row, reviewed.unwrap_or(&Value::Null)).await;
    }

    /// The tab as it is now can be closed under the mandate.
    async fn covers_closing(
        &self,
        project: &str,
        work_dir: &str,
        session: &str,
        worktree: &str,
        mandate: &str,
    ) -> Result<Mandate, Failed> {
        let row = self.closing_row(project, work_dir, session).await?;
        let met = self
            .meta(project, session)
            .is_some_and(|m| marvin_base::json::truthy(m.get("scopeMetAt")));
        let raw = Raw::Close {
            row: &row,
            worktree,
            scope_met: met,
        };
        self.covering(project, Some(session), &raw, Some(mandate))
            .and_then(|m| {
                if m.on {
                    Ok(m)
                } else {
                    Err(why(
                        "shadow",
                        "in shadow",
                        "the mandate is in shadow; it does nothing",
                    ))
                }
            })
            .map_err(uncovered)
    }
}

/// Adds to the row the reviews that the tab's branch as a whole lacks. The
/// marks its session keeps know only what a check saw.
async fn note_unreviewed(work_dir: &str, row: &mut Value, reviewed: &Value) {
    let tree = &row["worktree"];
    let into = [&tree["target"], &tree["base"]]
        .into_iter()
        .find_map(Value::as_str);
    let (Some(into), Some(branch)) = (into, tree["branch"].as_str()) else {
        return;
    };
    if tree["mergedInto"].is_string() {
        return;
    }
    let missing = marvin_hooks::missing_reviews(work_dir, into, branch, reviewed)
        .await
        .unwrap_or_else(|| vec![marvin_hooks::Review::PrReview.name().into()]);
    let marked = crate::facts::names(&row["unreviewed"]);
    let mut all: Vec<String> = marked.into_iter().map(str::to_string).collect();
    all.extend(missing);
    all.sort();
    all.dedup();
    if !all.is_empty() {
        row["unreviewed"] = all.into();
    }
}

impl Hands {
    async fn run(&self, act: Act) -> Performed {
        let s = &self.supervisor;
        let (project, work_dir) = (self.project.as_str(), self.work_dir.as_str());
        let under = self.under.as_ref();
        let mandate = under.map(|u| u.mandate.as_str());
        let by = match under {
            Some(_) => AnsweredBy::Supervisor,
            None => AnsweredBy::Request(self.hand),
        };
        let no_engine = || failed(500, "no engine to carry the act out");
        // Ending a turn is what a stop is for; everything else waits.
        if let Some(why) = s.stopped(project)
            && !matches!(act, Act::Cancel(_))
        {
            return Err(failed_as(409, STOP_CODE, why));
        }
        // Only these are read again against the mandate below.
        let read_again = matches!(
            act,
            Act::Answer { .. }
                | Act::Confirm { .. }
                | Act::Posture { .. }
                | Act::ApproveEntries(_)
                | Act::ApprovePlan { .. }
                | Act::Close { .. }
                | Act::OpenTab(_)
                | Act::Send { .. }
        );
        if under.is_some() && !read_again {
            return Err(uncovered("no mandate covers this act"));
        }
        match act {
            Act::Answer {
                turn,
                tool_use,
                answers,
                other,
            } if let Some(under) = under => s
                .answer_under(&turn, &tool_use, &answers, &other, under)
                .map(|()| Done::default()),
            Act::Answer {
                turn,
                tool_use,
                answers,
                other,
            } => s
                .engine()
                .ok_or_else(no_engine)?
                .answer_question(&turn, &tool_use, &answers, &other, by, None, None, None)
                .map(|_| Done::default())
                .map_err(|r| failed(r.status, r.error)),
            Act::Confirm {
                turn,
                tool_use,
                allow,
                message,
            } => s
                .resolve_confirm(
                    &turn,
                    &tool_use,
                    allow,
                    message.as_deref(),
                    by,
                    under.map(|u| u.grounds.clone().into()),
                    under.map(|u| u.ledger_id.as_str()),
                    mandate,
                )
                .map(|()| Done::default()),
            Act::Posture { session, patch } => {
                let patch = posture::validate_posture_patch(&patch).map_err(|e| failed(400, e))?;
                let actor = match under {
                    Some(_) => Actor::Mandated(&["model", "thinkingMode"]),
                    None => Actor::User,
                };
                s.change_posture_under(
                    project,
                    &session,
                    &patch,
                    actor,
                    mandate.map(|id| (id, None)),
                )
                .await
                .map(|_| Done::default())
            }
            Act::GiveMandate { proposal, card } => {
                self.hand
                    .own()
                    .map_err(|why| failed_as(403, "user-only", why))?;
                let given = s
                    .give_mandate(project, &proposal, &card)
                    .map_err(|e| failed(409, e))?;
                Ok(said(format!(
                    "\"{}\" is {} until {}",
                    given.category.label(),
                    if given.on { "on" } else { "in shadow" },
                    js::iso(given.expires_ms)
                )))
            }
            Act::GiveGrant { proposal, card } => {
                self.hand
                    .own()
                    .map_err(|why| failed_as(403, "user-only", why))?;
                s.give_grant(project, &proposal, &card)
                    .map_err(|e| failed(409, e))?;
                Ok(said("allowed once"))
            }
            Act::GiveCommand { proposal, card } => {
                self.hand
                    .own()
                    .map_err(|why| failed_as(403, "user-only", why))?;
                let name = s
                    .give_command(project, &proposal, &card)
                    .map_err(|e| failed(409, e))?;
                Ok(said(format!("\"{name}\" is approved")))
            }
            Act::ApprovePlan { session, digest } => {
                s.approve_plan(project, &session, &digest, under).await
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
                let bound = match under {
                    Some(under) => {
                        let since = s
                            .covers_reply(project, &session, &text, &under.mandate)
                            .map_err(uncovered)?;
                        let stop = json!({"mandate": under.mandate, "since": since});
                        Some(("answers", stop))
                    }
                    None => None,
                };
                let message = Message {
                    project,
                    session: &session,
                    text: &text,
                    kind: &kind,
                    grounds: under.map_or(grounds, |u| u.grounds.clone().into()),
                    ledger_id: under.map(|u| u.ledger_id.as_str()).or(ledger_id.as_deref()),
                    edited_by_user,
                    bound,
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
                let added = match mandate {
                    None => s.approve_entries(project, &entries),
                    Some(id) => {
                        let grounds = under.map(|u| u.grounds.clone()).unwrap_or_default();
                        let (texts, wider) = crate::queue::texts_and_wider(&entries);
                        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                        let gated = entries.iter().all(|e| is_gated(&e["posture"]));
                        let own = s.own_words(project, &texts, gated, &grounds);
                        let raw = Raw::Open {
                            texts: &texts,
                            wider: &wider,
                            gated,
                            own: &own,
                        };
                        s.under(project, None, &raw, id, || {
                            s.approve_entries_as(project, &entries, Some((id, &grounds)))
                        })
                        .map_err(uncovered)?
                    }
                }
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
                seen,
            } => {
                let act = json!({"type": "worktrees", "op": op, "slugs": slugs});
                let seen = s.as_on_card(work_dir, &act, seen).await?;
                s.integrate(work_dir, &op, slugs, push, open_merge_request, seen)
                    .await
            }
            Act::Close {
                session,
                worktree,
                seen,
            } => {
                if let Some(id) = mandate {
                    s.covers_closing(project, work_dir, &session, &worktree, id)
                        .await?;
                }
                let act = json!({"type": "close", "sessionId": session, "worktree": worktree});
                let seen = s.as_on_card(work_dir, &act, seen).await?;
                let body = json!({"projectId": project, "marvinSessionId": session,
                    "worktree": worktree, "commitFirst": worktree == "keep",
                    "seen": seen.map(|s| s.value())});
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
        let under = self.under.as_ref();
        let _one = match s.engine() {
            Some(engine) => Some(
                engine
                    .locks
                    .hold(&format!("start:{project}:{}", tab.key))
                    .await,
            ),
            None => None,
        };
        // One that is under way has its tree already and goes on.
        if s.start_of(project, &tab.key).is_none()
            && let Some(why) = s.followups.machine.hold()
        {
            return Err(failed_as(409, "machine", why));
        }
        let start = s
            .begin_start(project, &tab, under)
            .map_err(|why| failed_as(500, "start-unrecorded", why))?;
        let session = start.session.clone();
        match start.stage {
            Stage::Making => {}
            // Cut off by a restart: whether the message went is looked up.
            Stage::Sent if s.start_is_left(project, &tab.key) => {}
            Stage::Sent | Stage::Done => {
                return Ok(Done {
                    message: Some("that tab is open already".into()),
                    session: Some(session),
                    edited_by_user: false,
                });
            }
            Stage::Failed => {
                return Err(failed_as(
                    409,
                    "first-message-refused",
                    format!("the tab {session} is open already, but its first message was refused"),
                ));
            }
        }
        s.start_at("start.recorded");
        // One that a restart cut off needs a mandate that stands now, not the
        // one it began with. A tab that has its message is past that.
        if let Some(under) = under
            && s.first_message(project, &session) == First::Missing
            && let Err(why) = s.covers_opening(project, &tab, &under.mandate).await
        {
            let Err(kept) = s.take_back_start(project, work_dir, &start).await else {
                return Err(why);
            };
            return Err(failed_as(
                409,
                "first-message-refused",
                format!(
                    "the tab {session} stays without its first message ({kept}): {}",
                    why.error
                ),
            ));
        }
        if s.start_is_left(project, &tab.key) {
            s.followups.trees.recover_interrupted(work_dir).await;
        }
        if let Err((code, why)) = s.begin_pull(project, work_dir, &tab, &session) {
            s.pull_refused(project, work_dir, &tab, &session, code);
            s.abandon_start(project, work_dir, &start).await;
            return Err(failed_as(409, code, why));
        }
        s.start_at("start.claimed");
        if !s.has_record(project, &session) {
            // What takes the tree back takes the start back with it.
            if let Err(why) = self.make_tab(&tab, &session).await {
                let code = why.code.as_deref().unwrap_or("refused");
                s.pull_refused(project, work_dir, &tab, &session, code);
                s.forget_start(project, &tab.key, None);
                return Err(why);
            }
        }
        s.pull_opened(project, work_dir, &tab, &session);
        let mut note = None;
        let chosen = s.state(project)["delegation"].get(&session).is_some();
        if !chosen && !tab.delegation.is_empty() && tab.delegation != "off" {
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
        s.start_at("start.delegated");
        s.send_first(project, &session, &tab, under)
            .await
            .inspect_err(|why| s.release_pull(project, work_dir, &tab.key, &why.error))?;
        s.start_at("start.sent");
        Ok(Done {
            message: note,
            session: Some(session),
            edited_by_user: false,
        })
    }

    /// The tree and the record of a new tab. When it fails nothing is left.
    async fn make_tab(&self, tab: &NewTab, session: &str) -> Result<(), Failed> {
        let s = &self.supervisor;
        let (project, work_dir) = (self.project.as_str(), self.work_dir.as_str());
        let trees = &s.followups.trees;
        let halt = s.halt(project);
        let halted = || {
            failed_as(
                409,
                STOP_CODE,
                "the emergency stop came; nothing was opened",
            )
        };
        let making =
            trees.create_prepared_session_worktree(work_dir, session, tab.title.as_deref(), false);
        let prepared = until_stopped(halt.listen(), making).await.map_err(|why| {
            if halt.aborted() {
                return halted();
            }
            failed_as(
                409,
                "worktree-failed",
                format!("worktree could not be created: {why}"),
            )
        })?;
        s.start_at("start.tree");
        let record = &prepared.record;
        let discard = async || {
            cleaning_until(
                halt.listen(),
                trees.discard_fresh_session_worktree(work_dir, record),
            )
            .await;
        };
        if s.stopped(project).is_some() {
            discard().await;
            return Err(halted());
        }
        // Making the tree took time: the mandate may be gone.
        if let Some(under) = &self.under
            && let Err(why) = s.covers_opening(project, tab, &under.mandate).await
        {
            discard().await;
            return Err(why);
        }
        if let Err(why) = s.note_opened_tab(project, session) {
            discard().await;
            return Err(failed_as(
                500,
                "meta-failed",
                format!(
                    "the tab could not be put on the list of the supervisor's tabs, so nothing was opened: {why}"
                ),
            ));
        }
        s.start_at("start.listed");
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
            (crate::starts::START_KEY, Some(tab.key.as_str().into())),
        ];
        if let Some(title) = tab.title.as_deref().filter(|t| !t.is_empty()) {
            patch.push(("title", Some(title.into())));
        }
        if let Some(kind) = &tab.kind {
            patch.push((crate::places::KIND_KEY, Some(kind.as_str().into())));
        }
        if let Some(item) = &tab.pull {
            patch.push((
                marvin_sessions::meta::PULLED_KEY,
                Some(item.as_str().into()),
            ));
        }
        let meta = marvin_sessions::meta::upsert_session_meta(
            &s.data,
            project,
            session,
            marvin_sessions::meta::Seed {
                work_dir: work_dir.into(),
                tree: tree.clone(),
                posture: tab.posture.clone(),
            },
            &patch,
            s.now_ms(),
        );
        if !matches!(meta, Ok(Some(_))) {
            discard().await;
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
        s.start_at("start.made");
        Ok(())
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
        self.change_posture_under(project, session, patch, actor, None)
            .await
    }

    async fn change_posture_under(
        &self,
        project: &str,
        session: &str,
        patch: &Patch,
        actor: Actor,
        // The mandate, and the plan when it is one that is approved.
        mandate: Option<(&str, Option<&str>)>,
    ) -> Result<(), Failed> {
        let lookup = posture::lookup_in(self.model_costs().await);
        let engine = self.engine();
        let _held = match &engine {
            Some(engine) => Some(engine.hold_session(session).await),
            None => None,
        };
        self.change_posture_held(project, session, patch, actor, mandate, &lookup)
    }

    /// The caller holds the session.
    fn change_posture_held(
        &self,
        project: &str,
        session: &str,
        patch: &Patch,
        actor: Actor,
        mandate: Option<(&str, Option<&str>)>,
        lookup: &ModelLookup,
    ) -> Result<(), Failed> {
        let change = || {
            posture::apply_posture_change(
                &self.data,
                project,
                session,
                patch,
                actor,
                lookup,
                self.now_ms(),
            )
        };
        let outcome = match mandate {
            None => change(),
            Some((id, plan)) => {
                let meta = self
                    .meta(project, session)
                    .ok_or_else(|| failed(404, "no such session"))?;
                let from = meta.get("posture").cloned().unwrap_or_default();
                let changes = posture::classify_posture_change(&from, patch, lookup);
                let said = self.last_message(project, session);
                let raw = match plan {
                    Some(text) => Raw::Plan {
                        mode: str_of(&from, "mode"),
                        text,
                        said: &said,
                    },
                    None => Raw::Posture(&changes),
                };
                self.under(project, Some(session), &raw, id, change)
                    .map_err(uncovered)?
            }
        };
        match outcome {
            Err(_) => Err(failed(500, "the tab's record could not be read")),
            Ok(posture::Outcome::Refused { status, error, .. }) => Err(failed(status, error)),
            Ok(posture::Outcome::Applied { revision, live, .. }) => {
                self.announce(
                    "session.posture",
                    json!({"projectId": project, "marvinSessionId": session,
                           "postureRevision": revision, "postureSource": actor.as_str()}),
                );
                if let Some(engine) = self.engine()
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
    /// The plan as it stands is approved: the tab leaves plan mode and is told.
    async fn approve_plan(
        &self,
        project: &str,
        session: &str,
        digest: &str,
        under: Option<&Under>,
    ) -> Performed {
        let text = self.whole_plan(project, session);
        if crate::mandate::plan_digest(&text) != digest {
            return Err(failed(409, "the plan changed since it was read"));
        }
        if let Some(why) = self.tab_send_refusal(project, session) {
            return Err(failed_as(409, why.code, why.reason));
        }
        let engine = self
            .engine()
            .ok_or_else(|| failed(500, "no engine to carry the act out"))?;
        if engine.turns.get(session).is_some_and(|t| !t.ended()) {
            return Err(failed(409, "a turn is running in this tab"));
        }
        let mode = self
            .meta(project, session)
            .and_then(|m| Some(m.get("posture")?["mode"].as_str()?.to_string()));
        if mode.as_deref() != Some("plan") {
            return Err(failed(409, "the tab has no plan waiting for a yes"));
        }
        let to = |mode: &str| Patch {
            mode: Some(mode.into()),
            ..Patch::default()
        };
        let (start, back) = (to("agent"), to("plan"));
        match under {
            None => {
                self.change_posture(project, session, &start, Actor::User)
                    .await?;
            }
            Some(under) => {
                let actor = Actor::Mandated(&["mode"]);
                let cover = Some((under.mandate.as_str(), Some(text.as_str())));
                self.change_posture_under(project, session, &start, actor, cover)
                    .await?;
            }
        }
        let bound = json!({"digest": digest, "after": self.last_turn_id(project, session),
            "mandate": under.map(|u| u.mandate.as_str())});
        let sent = self
            .send_to_tab(Message {
                project,
                session,
                text: "The plan you presented is approved as it stands. Start on it.",
                kind: if under.is_some() {
                    "plan-mandate"
                } else {
                    "plan-approved"
                },
                grounds: under.map_or(Value::Null, |u| u.grounds.clone().into()),
                ledger_id: under.map(|u| u.ledger_id.as_str()),
                edited_by_user: false,
                bound: Some(("plan", bound)),
            })
            .await;
        if let Err(why) = sent {
            // A tab that never heard of it keeps planning.
            self.change_posture(project, session, &back, Actor::Supervisor)
                .await?;
            return Err(failed_as(409, why.code, why.reason));
        }
        Ok(said("the plan is approved and the tab was told to start"))
    }

    pub(crate) fn last_turn_id(&self, project: &str, session: &str) -> String {
        self.meta(project, session)
            .and_then(|m| Some(m.get("lastTurn")?["turnId"].as_str()?.to_string()))
            .unwrap_or_default()
    }

    /// Why the tab does not wait for the approval of its plan any more.
    fn moved_on(&self, project: &str, session: &str, plan: &Value) -> Option<&'static str> {
        let engine = self.engine();
        if engine.is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended())) {
            return Some("a turn runs in the tab");
        }
        if plan["after"] != self.last_turn_id(project, session).as_str() {
            return Some("the tab has worked on since the plan was approved");
        }
        let meta = self.meta(project, session);
        let posture = meta.as_ref().and_then(|m| m.get("posture"));
        posture
            .is_none_or(|p| p["mode"] != "agent")
            .then_some("the tab was set to another mode since the plan was approved")
    }

    /// The approval of a plan waited: read again, and under a mandate that one
    /// must still cover it.
    pub(crate) fn plan_stands(
        &self,
        project: &str,
        session: &str,
        plan: &Value,
    ) -> Result<(), String> {
        if let Some(why) = self.moved_on(project, session, plan) {
            return Err(why.into());
        }
        let text = self.whole_plan(project, session);
        if plan["digest"] != crate::mandate::plan_digest(&text).as_str() {
            return Err("the plan changed since it was approved".into());
        }
        let Some(mandate) = plan["mandate"].as_str() else {
            return Ok(());
        };
        let raw = Raw::Plan {
            mode: "plan",
            text: &text,
            said: &self.last_message(project, session),
        };
        self.under(project, Some(session), &raw, mandate, || ())
    }

    /// The tab was not told that its plan is approved: it goes back to
    /// planning, unless a turn ran or somebody chose its mode since. The user
    /// is asked about the plan while it is the same.
    pub(crate) async fn ask_for_plan(&self, project: &str, session: &str, plan: &Value, why: &str) {
        let lookup = posture::lookup_in(self.model_costs().await);
        // A message of the user's that waited for the session has begun its
        // turn by now, and that turn keeps its mode.
        let engine = self.engine();
        let _held = match &engine {
            Some(engine) => Some(engine.hold_session(session).await),
            None => None,
        };
        if self.moved_on(project, session, plan).is_some() {
            return;
        }
        let back = Patch {
            mode: Some("plan".into()),
            ..Patch::default()
        };
        if let Err(why) =
            self.change_posture_held(project, session, &back, Actor::Supervisor, None, &lookup)
        {
            warn(&format!(
                "[supervisor] a tab was not set back to planning: {}",
                why.error
            ));
            return;
        }
        let shown = self.whole_plan(project, session);
        if plan["digest"] != crate::mandate::plan_digest(&shown).as_str() {
            return;
        }
        let text = format!(
            "Approve this plan; the tab starts on it. It was approved before, but the tab was not told: {}",
            to_you(why)
        );
        let title = self.tab_title(project, session);
        let card = plan_card(session, title, &shown, &text);
        if let Err(why) = self.ask_anew(project, card) {
            warn(&format!("[supervisor] no card for the plan: {why}"));
        }
    }

    /// The first message of a tab under a mandate waited: the mandate must
    /// still cover the tab as it was asked for.
    pub(crate) async fn first_stands(&self, project: &str, session: &str) -> Result<(), String> {
        let start = self.sent_start(project, session);
        let asked = start.and_then(|s| Some((tab_of(&s.tab)?, under_of(&s.tab)?)));
        let (tab, under) = asked.ok_or("it is not known any more what this tab was opened for")?;
        self.covers_opening(project, &tab, &under.mandate)
            .await
            .map_err(|why| why.error)
    }

    /// The user's integration act, as the worktrees routes run it.
    async fn integrate(
        &self,
        work_dir: &str,
        op: &str,
        slugs: Vec<String>,
        push: bool,
        open_merge_request: bool,
        seen: Option<Seen>,
    ) -> Performed {
        let trees = &self.followups.trees;
        let refused = |why: String| failed(409, why);
        match op {
            "merge" => {
                let slug = slugs.first().map_or("", String::as_str);
                let out = trees.merge_as_seen(work_dir, slug, seen.as_ref()).await;
                if out.ok {
                    Ok(said(out.message))
                } else {
                    Err(refused(out.message))
                }
            }
            "merge-all" => {
                let out = trees
                    .merge_all_as_seen(work_dir, seen.as_ref())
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
                    seen,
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
                        .discard_as_seen(work_dir, slug, seen.as_ref())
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
