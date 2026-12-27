//! `supervisor-m5-consent.test.ts`: the user's click on a card.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicI64;

use common::{EPOCH, Fake, Idle, Manual, PROJECT, Scene};
use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_followups::Followups;
use marvin_supervisor::inbox::{Draft, build_raw_act};
use marvin_supervisor::{NoLoop, Supervisor};
use marvin_trees::Trees;
use serde_json::{Value, json};

struct World {
    _dir: tempfile::TempDir,
    supervisor: Arc<Supervisor>,
    fake: Arc<Fake>,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir(dir.path().join("data"));
        let trees = Trees::new(data.clone(), Vec::new(), Arc::new(Idle), Locks::default());
        let clock = Arc::new(Manual(AtomicI64::new(EPOCH)));
        let followups = Followups::new(data, String::new(), clock, trees);
        followups.supervisor.boot(&followups.ledger).unwrap();
        let supervisor = Supervisor::new(followups, Arc::new(NoLoop), Box::new(|| json!({})));
        let fake = Arc::new(Fake {
            scene: Arc::new(Scene::default()),
            supervisor: supervisor.clone(),
            wake_id: None,
            conversation: None,
        });
        Self {
            _dir: dir,
            supervisor,
            fake,
        }
    }

    /// A new-tab card for the request `r`, at a gated posture.
    fn new_tab(&self, key: &str) -> String {
        let because = json!({"code": "human-only", "label": "l", "rule": "r"});
        let mut draft = Draft::new(None, "new-tab", because, "shadow");
        draft.raw_act = build_raw_act("new_session", &json!({"firstMessage": "start"}));
        draft.new_tab = json!({"requestId": "r", "firstMessage": "start", "title": "t",
            "posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated", "mode": "plan"},
            "delegation": "answer-questions"});
        draft.act = json!({"type": "new-tab", "requestId": "r", "delegation": "answer-questions",
            "posture": draft.new_tab["posture"]});
        draft.dedupe_key = Some(key.into());
        let item = self.supervisor.add_inbox_item(PROJECT, draft).unwrap();
        item["id"].as_str().unwrap().to_string()
    }

    async fn click(&self, id: &str, action: &str, edits: Value) -> Result<(), u16> {
        self.supervisor
            .act_on_item(PROJECT, id, action, &edits, self.fake.as_ref())
            .await
            .map(|_| ())
            .map_err(|f| f.status)
    }

    fn performed(&self) -> Vec<Value> {
        self.fake.scene.performed.lock().unwrap().clone()
    }

    fn state_of(&self, id: &str) -> Value {
        self.supervisor.inbox_item(PROJECT, id).unwrap()["state"].clone()
    }
}

#[tokio::test]
async fn an_edit_that_widens_is_refused_and_opens_nothing() {
    for posture in [
        json!({"permissionStrategy": "full"}),
        json!({"mode": "agent"}),
        json!({"model": "claude-opus-5"}),
    ] {
        let w = World::new();
        let id = w.new_tab("a");
        let got = w.click(&id, "edit", json!({"posture": posture})).await;
        assert!(got.is_err(), "{posture}");
        assert_eq!(w.performed(), Vec::<Value>::new(), "{posture}");
        assert_eq!(w.state_of(&id), "open");
    }
}

#[tokio::test]
async fn one_click_one_tab_and_one_request_one_tab() {
    let w = World::new();
    let first = w.new_tab("a");
    let (a, b) = tokio::join!(
        w.click(&first, "open", json!({})),
        w.click(&first, "open", json!({}))
    );
    assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
    let second = w.new_tab("b");
    assert!(w.click(&second, "open", json!({})).await.is_err());
    assert_eq!(w.performed().len(), 1);
}

#[tokio::test]
async fn an_action_not_offered_or_a_settled_card_does_nothing() {
    let w = World::new();
    let id = w.new_tab("a");
    assert!(w.click(&id, "allow", json!({})).await.is_err());
    assert_eq!(w.click(&id, "dismiss", json!({})).await, Ok(()));
    assert!(w.click(&id, "open", json!({})).await.is_err());
    assert_eq!(w.performed(), Vec::<Value>::new());
}
