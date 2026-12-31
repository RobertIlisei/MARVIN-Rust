//! One identity for each start of a tab (step 4.4 of the mandate plan). What
//! asked for the tab is the key: a queue entry, the user's request, a pulled
//! item. The tab's session id is chosen and stored under that key before its
//! worktree is made. Asking again, a slow answer and a restart find the same
//! id and go on from where the start stands, so one key is never two tabs.

use std::collections::{HashMap, HashSet};

use marvin_base::{fsx, js, json};
use marvin_trees::stop::cleaning_until;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::perform::{Failed, NewTab, Under, failed_as};
use crate::send::{Message, is_first};
use crate::stop::STOP_CODE;
use crate::util::{lock, str_of, warn, write_private};

const FILE: &str = "starts.json";
/// Newest kept, of those that are over.
const MAX_OVER: usize = 500;
/// The key of a tab's record that says what asked for it.
pub(crate) const START_KEY: &str = "startKey";

/// How far a start is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Its tree, its record or its message may be missing.
    Making,
    /// The message was handed over; it may still wait for its turn.
    Sent,
    /// The message is in the tab's conversation.
    Done,
    /// The tab is there, its message was refused.
    Failed,
}

impl Stage {
    const fn name(self) -> &'static str {
        match self {
            Self::Making => "making",
            Self::Sent => "sent",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    fn of(name: &str) -> Option<Self> {
        [Self::Making, Self::Sent, Self::Done, Self::Failed]
            .into_iter()
            .find(|s| s.name() == name)
    }

    fn over(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Start {
    pub key: String,
    pub session: String,
    pub stage: Stage,
    pub at: String,
    /// The tab as it was asked for, until the start is over.
    pub tab: Value,
    /// Its message was dropped, `code` and `reason`: the opener takes the tab
    /// back.
    pub dropped: Value,
}

/// Where the first message of a tab is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum First {
    Written,
    Waiting,
    Missing,
}

#[derive(Default)]
pub(crate) struct Starts {
    all: Vec<Start>,
    /// The unfinished ones an earlier process left. Only these are taken up
    /// again; what this process began is still at work or ended by its own
    /// means.
    left: HashSet<String>,
    /// This process has looked at them.
    looked: bool,
}

fn read(raw: &Value) -> Option<Vec<Start>> {
    raw["starts"]
        .as_array()?
        .iter()
        .map(|s| {
            Some(Start {
                key: s["key"].as_str()?.into(),
                session: s["session"].as_str().filter(|s| !s.is_empty())?.into(),
                stage: Stage::of(str_of(s, "stage"))?,
                at: s["at"].as_str()?.into(),
                tab: s["tab"].clone(),
                dropped: s["dropped"].clone(),
            })
        })
        .collect()
}

pub(crate) fn tab_to_json(tab: &NewTab) -> Value {
    json!({
        "key": tab.key, "firstMessage": tab.first_message, "title": tab.title,
        "posture": tab.posture, "grounds": tab.grounds, "ledgerId": tab.ledger_id,
        "editedByUser": tab.edited_by_user, "delegation": tab.delegation, "kind": tab.kind,
        "follow": tab.follow.as_ref().map(|(until, request)| json!([until, request])),
        "pull": tab.pull,
    })
}

pub(crate) fn tab_of(v: &Value) -> Option<NewTab> {
    let text = |key: &str| v[key].as_str().map(str::to_string);
    Some(NewTab {
        key: text("key")?,
        first_message: text("firstMessage")?,
        title: text("title"),
        posture: v["posture"].is_object().then(|| v["posture"].clone())?,
        grounds: v["grounds"].clone(),
        ledger_id: text("ledgerId"),
        edited_by_user: v["editedByUser"] == true,
        delegation: text("delegation")?,
        kind: text("kind"),
        follow: v["follow"][0]
            .as_str()
            .zip(v["follow"][1].as_str())
            .map(|(until, request)| (until.into(), request.into())),
        pull: text("pull"),
    })
}

/// The mandate a start began under.
pub(crate) fn under_of(tab: &Value) -> Option<Under> {
    let text = |key: &str| tab["under"][key].as_str().map(str::to_string);
    Some(Under {
        mandate: text("mandate")?,
        ledger_id: text("ledgerId")?,
        grounds: tab["under"]["grounds"].as_array()?.clone(),
    })
}

pub(crate) type Step = Box<dyn Fn(&str) + Send + Sync>;

impl Supervisor {
    /// The named points of a start (the crash test).
    pub fn set_start_step(&self, step: Box<dyn Fn(&str) + Send + Sync>) {
        let _ = self.start_step.set(step);
    }

    pub(crate) fn start_at(&self, name: &str) {
        if let Some(step) = self.start_step.get() {
            step(name);
        }
    }

    /// One read or change of a project's starts. A file that is there and
    /// cannot be read may name a tab, so nothing is started until it is
    /// mended.
    fn with_starts<T>(
        &self,
        project: &str,
        f: impl FnOnce(&mut Starts) -> (T, bool),
    ) -> Result<T, String> {
        let mut held: std::sync::MutexGuard<'_, HashMap<String, Starts>> = lock(&self.starts);
        if !held.contains_key(project) {
            let dir = self.dir(project).ok_or("invalid projectId")?;
            let all = match fsx::read_text(&dir.join(FILE)) {
                Ok(text) => json::parse(&text).as_ref().and_then(read),
                Err(why) if why.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
                Err(_) => None,
            }
            .ok_or_else(|| {
                format!("{FILE} cannot be read, so it is not known which tabs were started")
            })?;
            let left = all
                .iter()
                .filter(|s| !s.stage.over())
                .map(|s| s.key.clone())
                .collect();
            held.insert(
                project.into(),
                Starts {
                    all,
                    left,
                    looked: false,
                },
            );
        }
        let Some(starts) = held.get_mut(project) else {
            return Err("the starts are not held".into());
        };
        let before = starts.all.clone();
        let (out, changed) = f(starts);
        if changed {
            let over = starts.all.iter().filter(|s| s.stage.over()).count();
            let mut drop = over.saturating_sub(MAX_OVER);
            starts.all.retain(|s| {
                let gone = drop > 0 && s.stage.over();
                drop -= usize::from(gone);
                !gone
            });
            let rows: Vec<Value> = starts
                .all
                .iter()
                .map(|s| {
                    let mut row = json!({"key": s.key, "session": s.session,
                        "stage": s.stage.name(), "at": s.at});
                    if !s.stage.over() {
                        row["tab"] = s.tab.clone();
                        if s.dropped.is_object() {
                            row["dropped"] = s.dropped.clone();
                        }
                    }
                    row
                })
                .collect();
            let saved = self.ensure_dir(project).and_then(|dir| {
                let kept = json!({"version": 1, "starts": rows});
                write_private(&dir.join(FILE), &kept, Value::is_object)
            });
            if let Err(why) = saved {
                starts.all = before;
                return Err(why);
            }
        }
        Ok(out)
    }

    /// The start of this key: the one there is, or a new one, stored.
    pub(crate) fn begin_start(
        &self,
        project: &str,
        tab: &NewTab,
        under: Option<&Under>,
    ) -> Result<Start, String> {
        let at = self.now_iso();
        let mut asked = tab_to_json(tab);
        if let Some(under) = under {
            asked["under"] = json!({"mandate": under.mandate, "ledgerId": under.ledger_id,
                "grounds": under.grounds});
        }
        self.with_starts(project, |starts| {
            if let Some(known) = starts.all.iter().find(|s| s.key == tab.key) {
                return (known.clone(), false);
            }
            let made = Start {
                key: tab.key.clone(),
                session: uuid::Uuid::new_v4().to_string(),
                stage: Stage::Making,
                at,
                tab: asked,
                dropped: Value::Null,
            };
            starts.all.push(made.clone());
            (made, true)
        })
    }

    pub(crate) fn start_of(&self, project: &str, key: &str) -> Option<Start> {
        self.with_starts(project, |starts| {
            (starts.all.iter().find(|s| s.key == key).cloned(), false)
        })
        .ok()?
    }

    /// The tabs of the starts whose key begins so.
    pub(crate) fn started_for(&self, project: &str, key: &str) -> Vec<String> {
        self.with_starts(project, |starts| {
            let of = starts.all.iter().filter(|s| s.key.starts_with(key));
            (of.map(|s| s.session.clone()).collect(), false)
        })
        .unwrap_or_default()
    }

    pub(crate) fn settle_start(&self, project: &str, key: &str, stage: Stage) {
        let done = self.with_starts(project, |starts| {
            starts.left.remove(key);
            match starts.all.iter_mut().find(|s| s.key == key) {
                Some(s) if s.stage != stage => {
                    s.stage = stage;
                    ((), true)
                }
                _ => ((), false),
            }
        });
        // What is not saved is looked at again after a restart.
        if let Err(why) = done {
            warn(&format!("[supervisor] a start could not be settled: {why}"));
        }
    }

    /// Nothing is there for this key, or the user asks for it anew.
    pub(crate) fn forget_start(&self, project: &str, key: &str, only: Option<Stage>) {
        let done = self.with_starts(project, |starts| {
            let before = starts.all.len();
            starts
                .all
                .retain(|s| s.key != key || only.is_some_and(|only| s.stage != only));
            let gone = starts.all.len() != before;
            if gone {
                starts.left.remove(key);
            }
            ((), gone)
        });
        if let Err(why) = done {
            warn(&format!(
                "[supervisor] a start could not be forgotten: {why}"
            ));
        }
    }

    /// The first message of a tab that has none yet, once.
    pub(crate) async fn send_first(
        &self,
        project: &str,
        session: &str,
        tab: &NewTab,
        under: Option<&Under>,
    ) -> Result<(), Failed> {
        // Stored before it goes: after a restart the conversation says whether
        // it arrived.
        self.settle_start(project, &tab.key, Stage::Sent);
        self.start_at("start.sending");
        let sent = match self.first_message(project, session) {
            First::Missing => {
                self.send_to_tab(Message {
                    project,
                    session,
                    text: &tab.first_message,
                    kind: if under.is_some() {
                        "mandated-brief"
                    } else {
                        "first-message"
                    },
                    grounds: tab.grounds.clone(),
                    ledger_id: under
                        .map(|u| u.ledger_id.as_str())
                        .or(tab.ledger_id.as_deref()),
                    edited_by_user: tab.edited_by_user,
                    bound: None,
                })
                .await
            }
            First::Written | First::Waiting => Ok(true),
        };
        if let Err(why) = sent {
            self.settle_start(project, &tab.key, Stage::Failed);
            return Err(failed_as(
                409,
                // Not the stop's own code: this tab exists.
                if why.code == STOP_CODE {
                    "first-message-stopped"
                } else {
                    why.code
                },
                format!(
                    "the tab opened, but its first message was refused: {}",
                    why.reason
                ),
            ));
        }
        match self.first_message(project, session) {
            First::Written => self.settle_start(project, &tab.key, Stage::Done),
            First::Waiting => {}
            First::Missing => {
                self.settle_start(project, &tab.key, Stage::Failed);
                return Err(failed_as(
                    409,
                    "first-message-dropped",
                    "the tab opened, but its first message did not reach it",
                ));
            }
        }
        Ok(())
    }

    /// Waiting is asked first: a message only ever moves from there into the
    /// conversation.
    pub(crate) fn first_message(&self, project: &str, session: &str) -> First {
        let first = |r: &Map<String, Value>| {
            r.get("author").is_some_and(|a| a == "supervisor")
                && r.get("supervisor").is_some_and(is_first)
        };
        let wakeups = &self.followups.wakeups;
        if wakeups.places(project).0.iter().any(|s| s == session)
            || wakeups
                .list(Some(project), Some(session))
                .iter()
                .any(|w| first(&w.0))
        {
            return First::Waiting;
        }
        let Some(file) = self.data.session_file(project, session) else {
            return First::Missing;
        };
        match fsx::read_text(&file) {
            Ok(text) => {
                let there = text
                    .lines()
                    .filter(|l| l.contains("\"supervisor\""))
                    .filter_map(json::parse)
                    .any(|r| r.as_object().is_some_and(first));
                if there {
                    First::Written
                } else {
                    First::Missing
                }
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => First::Missing,
            // It may be in there: once at most.
            Err(_) => First::Written,
        }
    }

    /// The start of this tab whose message was handed over.
    pub(crate) fn sent_start(&self, project: &str, session: &str) -> Option<Start> {
        self.with_starts(project, |starts| {
            let sent = |s: &&Start| s.session == session && s.stage == Stage::Sent;
            (starts.all.iter().find(sent).cloned(), false)
        })
        .ok()?
    }

    /// The first message of this tab was dropped, or its wakeup was ended. The
    /// opener takes the tab back: here its start may still be under way.
    pub(crate) fn drop_start(&self, project: &str, session: &str, code: &str, why: &str) {
        let done = self.with_starts(project, |starts| {
            let sent = |s: &&mut Start| s.session == session && s.stage == Stage::Sent;
            let Some(start) = starts.all.iter_mut().find(sent) else {
                return (false, false);
            };
            start.dropped = json!({"code": code, "reason": why});
            (true, true)
        });
        match done {
            Ok(true) => self.loops.look_again(project, 0),
            Ok(false) => {}
            // After a restart the message is missing, and that is looked at.
            Err(why) => warn(&format!("[supervisor] a start could not be ended: {why}")),
        }
    }

    pub(crate) fn dropped_starts(&self, project: &str) -> Vec<(Start, Option<NewTab>)> {
        self.with_starts(project, |starts| {
            let dropped = |s: &&Start| s.stage == Stage::Sent && s.dropped.is_object();
            let all = starts.all.iter().filter(dropped);
            (all.map(|s| (s.clone(), tab_of(&s.tab))).collect(), false)
        })
        .unwrap_or_default()
    }

    /// The starts an earlier process left unfinished, oldest first.
    pub(crate) fn left_starts(
        &self,
        project: &str,
    ) -> Result<Vec<(Start, Option<NewTab>)>, String> {
        self.with_starts(project, |starts| {
            let mut left: Vec<_> = starts
                .all
                .iter()
                .filter(|s| starts.left.contains(&s.key))
                .map(|s| (s.clone(), tab_of(&s.tab)))
                .collect();
            left.sort_by_key(|(s, _)| js::date_parse(&s.at));
            (left, false)
        })
    }

    /// True once per process when there were starts before it.
    pub(crate) fn first_look_at_starts(&self, project: &str) -> bool {
        self.with_starts(project, |starts| {
            let first = !std::mem::replace(&mut starts.looked, true);
            (first && !starts.all.is_empty(), false)
        })
        .unwrap_or(true)
    }

    pub(crate) fn start_is_left(&self, project: &str, key: &str) -> bool {
        self.with_starts(project, |starts| (starts.left.contains(key), false))
            .unwrap_or(false)
    }

    /// One that cannot be read counts: the tab is there.
    pub(crate) fn has_record(&self, project: &str, session: &str) -> bool {
        self.data
            .session_meta_file(project, session)
            .is_some_and(|file| file.exists())
    }

    /// The tab's tree goes, if nobody wrote to the tab, nothing runs in it and
    /// its tree holds no work. The caller holds the session.
    async fn take_back_tree(
        &self,
        project: &str,
        work_dir: &str,
        session: &str,
    ) -> Result<(), String> {
        let written = self
            .data
            .session_file(project, session)
            .is_none_or(|file| file.exists());
        let live = self
            .engine()
            .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()));
        if written || live {
            return Err("somebody wrote to it".into());
        }
        let meta = self
            .meta(project, session)
            .ok_or("its record cannot be read")?;
        let own = meta.get("tree").and_then(Value::as_object);
        let own = own.filter(|t| t.get("mode").is_some_and(|m| m == "worktree"));
        let own = own.ok_or("it works in the shared checkout now")?;
        let trees = &self.followups.trees;
        let listed = trees.find_session_worktree(work_dir, session);
        let record = listed.unwrap_or_else(|| own.clone());
        cleaning_until(
            self.halt(project).listen(),
            trees.take_back_unused(work_dir, &record),
        )
        .await
    }

    /// Takes back a start whose mandate no longer covers it, the tab's record
    /// with it. In doubt whether somebody used the tab in the meantime it
    /// stays, and the error says why.
    pub(crate) async fn take_back_start(
        &self,
        project: &str,
        work_dir: &str,
        start: &Start,
    ) -> Result<(), String> {
        let session = start.session.as_str();
        // To the end of the removal: a message of the user's waits for it, and
        // then finds the tab whole or gone.
        let engine = self.engine();
        let _held = match &engine {
            Some(engine) => Some(engine.hold_session(session).await),
            None => None,
        };
        if self.has_record(project, session) {
            if let Err(why) = self.take_back_tree(project, work_dir, session).await {
                self.settle_start(project, &start.key, Stage::Failed);
                return Err(why);
            }
            self.end_follows(project, |f| f["sessionId"] == session, "closed");
            if let Err(why) = self.undelegate(project, session) {
                warn(&format!("[supervisor] a tab kept its delegation: {why}"));
            }
            if let Some(file) = self.data.session_meta_file(project, session)
                && let Err(why) = std::fs::remove_file(file)
            {
                warn(&format!("[supervisor] a tab's record stayed: {why}"));
            }
            self.announce(
                "session.closed",
                json!({"marvinSessionId": session, "projectId": project}),
            );
        }
        self.abandon_start(project, work_dir, start).await;
        Ok(())
    }

    /// Takes back what a start made that will not go on: only while the tab
    /// has no record, so nobody ever saw it.
    pub(crate) async fn abandon_start(&self, project: &str, work_dir: &str, start: &Start) {
        if self.has_record(project, &start.session) {
            self.settle_start(project, &start.key, Stage::Failed);
            return;
        }
        let trees = &self.followups.trees;
        trees.recover_interrupted(work_dir).await;
        if let Some(record) = trees.find_session_worktree(work_dir, &start.session)
            && let Err(why) = cleaning_until(
                self.halt(project).listen(),
                trees.take_back_unused(work_dir, &record),
            )
            .await
        {
            warn(&format!("[supervisor] the tree of a start stays: {why}"));
            // No tab holds it, so the user can remove it with the others.
            let closed = trees.mark_session_closed(work_dir, &start.session, self.now_ms());
            if let Err(why) = closed {
                warn(&format!("[supervisor] its record was not changed: {why}"));
            }
        }
        self.forget_start(project, &start.key, None);
    }
}
