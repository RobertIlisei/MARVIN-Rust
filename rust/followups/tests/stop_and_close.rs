//! `stop-all.test.ts` and `own-consequence-close.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::sync::Mutex;

use common::jobs::Jobbed;
use common::{PROJECT, input};
use marvin_followups::own_consequence::{Close, OwnBlocks};
use marvin_followups::stop_all::{Scope, Turns, preview, stop_all};
use marvin_hooks::{OwnConsequence, ParkedItem, own_change_consequences};
use marvin_notes::backlog::{
    AddInput, UpdateFields, add_backlog_item, list_backlog, update_backlog_item,
};
use marvin_sessions::meta::{Seed, read_session_meta, upsert_session_meta};
use serde_json::json;

fn scope(running: bool, jobs: usize, wakeups: usize) -> Scope {
    let pair = |i: usize| (i.to_string(), "x".to_string());
    Scope {
        turn_running: running,
        jobs: (0..jobs).map(pair).collect(),
        wakeups: (0..wakeups).map(pair).collect(),
    }
}

#[test]
fn describes_what_would_stop() {
    assert_eq!(scope(false, 0, 0).describe(), None);
    assert_eq!(scope(true, 0, 0).describe().unwrap(), "the running turn");
    assert_eq!(scope(false, 1, 0).describe().unwrap(), "1 background job");
    assert_eq!(scope(false, 2, 0).describe().unwrap(), "2 background jobs");
    assert_eq!(
        scope(true, 1, 2).describe().unwrap(),
        "the running turn, 1 background job and 2 scheduled wakeups"
    );
}

/// Records the order of what is cancelled, and what was left at that moment.
struct Watching<'a> {
    jobs: &'a Jobbed,
    cancelled: Mutex<Vec<(String, usize)>>,
}

impl Turns for Watching<'_> {
    fn holds_turn(&self, _: &str) -> bool {
        true
    }
    fn cancel(&self, session: &str) -> bool {
        self.cancelled.lock().unwrap().push((
            session.into(),
            self.jobs.wakeups.list(None, Some(session)).len(),
        ));
        true
    }
}

#[tokio::test]
async fn creators_end_before_the_turn_and_only_the_named_tab_is_touched() {
    let j = Jobbed::new();
    for session in ["session-a", "session-b"] {
        j.start_with(
            "sleep 5",
            "t",
            json!({"marvinSessionId": session, "projectId": PROJECT}),
        );
        j.wakeups
            .schedule(&input(
                json!({"marvinSessionId": session, "reason": session}),
            ))
            .unwrap();
    }
    let turns = Watching {
        jobs: &j,
        cancelled: Mutex::default(),
    };
    let found = preview(&turns, &j.jobs, &j.wakeups, "session-a", None);
    assert_eq!((found.jobs.len(), found.wakeups.len()), (1, 1));
    assert_eq!(found.wakeups[0].1, "session-a");

    let result = stop_all(&turns, &j.jobs, &j.wakeups, "session-a", Some(PROJECT));
    assert_eq!(
        result,
        json!({"turnCancelled": true, "jobsCancelled": 1, "wakeupsCancelled": 1, "failed": []})
    );
    assert_eq!(
        *turns.cancelled.lock().unwrap(),
        [("session-a".to_string(), 0)]
    );
    // A job is listed until its process is gone, as in the original.
    common::jobs::until(|| j.jobs.list(Some("session-a")).is_empty()).await;
    assert_eq!(j.jobs.list(Some("session-b")).len(), 1);
    assert_eq!(j.wakeups.list(None, Some("session-b")).len(), 1);

    assert_eq!(
        preview(&turns, &j.jobs, &j.wakeups, "", None),
        Scope::default()
    );
}

const SESSION: &str = "12d5b487-fe9f-47d8-8da6-88d8f3e0b083";
const SCOPE_MET: &str = "Everything is committed.\n\n**Scope met:** the terms are drafted. Anything else, or should I stop?\n<!-- marvin:scope-met -->";

struct Parked {
    dir: tempfile::TempDir,
    data: marvin_base::paths::DataDir,
    own: Vec<OwnConsequence>,
    item: String,
    blocks: OwnBlocks,
}

impl Parked {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(work.join(".marvin")).unwrap();
        let data = marvin_base::paths::DataDir(dir.path().join("data"));
        let seed = Seed {
            work_dir: work.to_string_lossy().into_owned(),
            tree: json!({"mode": "shared"}),
            posture: json!({"model": "m"}),
        };
        upsert_session_meta(&data, PROJECT, SESSION, seed, &[], 1).unwrap();
        add_backlog_item(
            &work,
            &AddInput {
                title: "After the export branch merges: align askExportBody wording".into(),
                body: Some(
                    "Names docs/notes/export-format-1.4-draft.md. Waits on the export branch."
                        .into(),
                ),
                provisional: true,
                session_id: Some(SESSION.into()),
                ..AddInput::default()
            },
        )
        .unwrap();
        let parked: Vec<ParkedItem> = list_backlog(&work, None)
            .into_iter()
            .map(|i| ParkedItem {
                id: i.id,
                title: i.title,
                body: i.body,
            })
            .collect();
        let item = parked[0].id.clone();
        let own = own_change_consequences(
            &parked,
            &["docs/notes/export-format-1.4-draft.md".to_string()],
            None,
        );
        assert_eq!(own.len(), 1);
        Self {
            dir,
            data,
            own,
            item,
            blocks: OwnBlocks::default(),
        }
    }

    fn work(&self) -> String {
        self.dir.path().join("work").to_string_lossy().into_owned()
    }

    fn settle(&self, text: &str) -> Vec<String> {
        let work_dir = self.work();
        self.blocks
            .settle(
                &self.data,
                &Close {
                    work_dir: &work_dir,
                    project: PROJECT,
                    session: SESSION,
                    final_text: text,
                    own: &self.own,
                    max_blocks: 2,
                },
            )
            .into_iter()
            .map(|a| a.id)
            .collect()
    }

    fn item(&self) -> marvin_notes::backlog::BacklogItem {
        list_backlog(Path::new(&self.work()), None)
            .into_iter()
            .find(|i| i.id == self.item)
            .unwrap()
    }

    fn hand_over(&self) -> String {
        format!(
            "{SCOPE_MET}\n\nHanded over: {} to the supervisor — it waits on the export branch merging, which this tab may not do",
            self.item
        )
    }
}

#[test]
fn asks_twice_then_lets_the_close_pass_and_notes_it() {
    let p = Parked::new();
    assert_eq!(p.settle(SCOPE_MET), std::slice::from_ref(&p.item));
    assert_eq!(p.settle(SCOPE_MET), std::slice::from_ref(&p.item));
    let meta = read_session_meta(&p.data, PROJECT, SESSION)
        .unwrap()
        .unwrap();
    assert_eq!(meta["ownConsequenceBlocks"][&p.item], 2);
    assert!(p.settle(SCOPE_MET).is_empty());
    let item = p.item();
    assert_eq!(item.status.as_str(), "provisional");
    assert!(
        item.body.contains("close allowed after 2 refusals"),
        "{}",
        item.body
    );
}

#[test]
fn the_brake_survives_a_restart() {
    let mut p = Parked::new();
    p.settle(SCOPE_MET);
    p.settle(SCOPE_MET);
    p.blocks = OwnBlocks::default();
    assert!(p.settle(SCOPE_MET).is_empty());
}

#[test]
fn a_hand_over_ends_the_asking_and_is_noted() {
    let p = Parked::new();
    assert!(p.settle(&p.hand_over()).is_empty());
    let item = p.item();
    assert_eq!(item.status.as_str(), "provisional");
    assert!(
        item.body
            .contains("handed over to the supervisor: it waits on the export branch merging")
    );
}

#[test]
fn a_hand_over_of_another_item_excuses_nothing() {
    let p = Parked::new();
    let text = format!("{SCOPE_MET}\n\nHanded over: some-other-item to a tab — not this one");
    assert_eq!(p.settle(&text), std::slice::from_ref(&p.item));
    assert!(!p.item().body.contains("handed over"));
    p.settle(&format!(
        "{SCOPE_MET}\n\nHanded over: nonexistent-item to the supervisor — whatever"
    ));
    assert!(!p.item().body.contains("handed over"));
}

#[test]
fn a_note_the_item_cannot_take_leaves_the_question_open() {
    let p = Parked::new();
    let fields = UpdateFields {
        note: Some("y".repeat(3950)),
        ..UpdateFields::default()
    };
    update_backlog_item(Path::new(&p.work()), &p.item, &fields, 1).unwrap();
    assert_eq!(p.settle(&p.hand_over()), std::slice::from_ref(&p.item));
    assert!(!p.item().body.contains("handed over"));
}
