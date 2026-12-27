//! `supervisor-m7-follow.test.ts`: 91, 103, 122, 147 (unfollow and a reply
//! with nobody to report to), 163, 222 and 231. (The trigger half of 147 is in
//! `port_loop.rs`, 240 in `port_engine.rs`, 133 in `decisions.rs`.)

#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use common::{Fake, PROJECT, World};
use marvin_supervisor::follows::{Opened, parse_follow_line};
use marvin_supervisor::inbox::Draft;
use marvin_supervisor::perform::{Failed, Perform};
use marvin_supervisor::verbs::{Verbs, WakeFollow};
use serde_json::{Value, json};

const TABS: [&str; 6] = ["tab-1", "tab-2", "tab-3", "tab-4", "tab-5", "tab-6"];

fn world() -> World {
    let w = World::new();
    w.act(json!({"action": "start"}));
    for id in TABS {
        w.act(json!({"action": "delegate", "marvinSessionId": id, "level": "answer-questions"}));
    }
    w.act(json!({"action": "delegate", "marvinSessionId": "tab-obs", "level": "observe"}));
    let row = |id: &str| {
        json!({"marvinSessionId": id, "projectId": PROJECT, "title": format!("title of {id}"),
            "pending": [], "tree": {"mode": "shared", "cwd": w.repo()}, "plan": null})
    };
    let tabs: Vec<Value> = TABS
        .iter()
        .chain(["tab-obs", "tab-off"].iter())
        .map(|id| json!({"id": id, "title": format!("title of {id}")}))
        .collect();
    let rows: Vec<Value> = TABS
        .iter()
        .chain(["tab-obs"].iter())
        .map(|id| row(id))
        .collect();
    let scope: Value = TABS
        .iter()
        .map(|id| (id.to_string(), Value::from("2026-10-31T10:00:00.000Z")))
        .collect::<serde_json::Map<_, _>>()
        .into();
    *w.scene.world.lock().unwrap() = json!({"rows": rows, "tabs": tabs, "scopeMetAt": scope});
    w
}

fn open(w: &World, tab: &str, request: &str) -> Value {
    match w
        .supervisor
        .open_follow(PROJECT, tab, "scope-met", request)
        .unwrap()
    {
        Opened::Follow { follow, .. } => follow,
        Opened::Cap(all) => panic!("{all:?}"),
    }
}

fn asked(w: &World, text: &str) -> (Verbs, String) {
    let id = w.supervisor.add_user_message(PROJECT, text, &[]).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    (w.verbs_for(Some(vec![id.clone()])), id)
}

fn all(w: &World) -> Vec<Value> {
    w.supervisor.list_follows(PROJECT, None, None)
}

#[tokio::test]
async fn a_follow_is_one_record_the_users_alone_and_ends_once() {
    let w = world();
    let follow = open(&w, "tab-1", "m1");
    let file = w.supervisor.dir(PROJECT).unwrap().join("follows.jsonl");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let id = follow["id"].as_str().unwrap();
    assert!(w.supervisor.end_follow(PROJECT, id, "unfollow").is_some());
    let now = all(&w);
    assert_eq!(now.len(), 1);
    assert_eq!(
        (&now[0]["state"], &now[0]["endedBy"], &now[0]["revision"]),
        (&json!("ended"), &json!("unfollow"), &json!(2))
    );
    assert!(w.supervisor.end_follow(PROJECT, id, "user").is_none());
}

#[tokio::test]
async fn a_line_it_did_not_write_is_skipped() {
    let w = world();
    open(&w, "tab-6", "m0");
    let file = w.supervisor.dir(PROJECT).unwrap().join("follows.jsonl");
    std::fs::remove_file(&file).unwrap();
    let good = json!({"id": "f1", "revision": 1, "createdAt": "2026-10-31T10:00:00.000Z",
        "sessionId": "tab-1", "until": "scope-met", "requestId": "m1", "state": "open",
        "endedAt": null, "endedBy": null});
    let with = |changes: Value| {
        let mut f = good.clone();
        for (k, v) in changes.as_object().unwrap() {
            f[k] = v.clone();
        }
        json!({"follow": f}).to_string()
    };
    let mut lines = vec![
        with(json!({})),
        with(json!({"id": "f2", "until": "forever"})),
        with(json!({"id": "f3", "sessionId": "../../etc/passwd"})),
        with(json!({"id": "f4", "state": "ended"})),
        with(json!({"id": "f5", "revision": 0})),
        with(json!({"id": "f6", "requestId": 42})),
        with(json!({"id": "f7", "endedBy": "user"})),
        "{torn".into(),
    ];
    lines.push(with(json!({"id": "f8", "sessionId": "x".repeat(5000)})));
    std::fs::write(&file, format!("{}\n", lines.join("\n"))).unwrap();
    let ids: Vec<Value> = all(&w).iter().map(|f| f["id"].clone()).collect();
    assert_eq!(ids, [json!("f1")]);
    assert!(parse_follow_line("[]").is_none());
}

#[tokio::test]
async fn a_sixth_follow_is_refused_with_the_five_listed() {
    let w = world();
    let (verbs, id) = asked(&w, "Follow every tab for me and tell me when each is done");
    let follow = |tab: &str| {
        json!({"marvinSessionId": tab, "until": "scope-met",
            "grounds": [{"kind": "message", "ref": format!("{id}#tell me when each is done")}]})
    };
    for tab in &TABS[..5] {
        let said = verbs.call("follow", &follow(tab)).await;
        assert!(said.starts_with("Following"), "{said}");
    }
    let said = verbs.call("follow", &follow("tab-6")).await;
    assert!(said.starts_with("Refused: 5 follows are open"), "{said}");
    let open = w.supervisor.list_follows(PROJECT, Some("open"), None);
    assert_eq!(open.len(), 5);
    for f in &open {
        assert!(said.contains(f["id"].as_str().unwrap()), "{said}");
    }
    let last = w
        .supervisor
        .followups
        .ledger
        .read(PROJECT, None, None)
        .pop()
        .unwrap();
    assert_eq!(
        (&last["verb"], &last["decision"], &last["reasonCode"]),
        (&json!("follow"), &json!("refuse"), &json!("follow-cap"))
    );
}

#[tokio::test]
async fn unfollow_stops_it_and_a_wake_with_nobody_cannot_report() {
    let w = world();
    open(&w, "tab-1", "m1");
    let said = w
        .verbs()
        .call("unfollow", &json!({"marvinSessionId": "tab-1"}))
        .await;
    assert!(said.contains("Stopped following"), "{said}");
    assert!(
        w.supervisor
            .list_follows(PROJECT, Some("open"), None)
            .is_empty()
    );
    let said = w
        .verbs()
        .call(
            "reply",
            &json!({"text": "tab-1 finished", "kind": "report"}),
        )
        .await;
    assert!(said.starts_with("Refused: no conversation"), "{said}");
    assert!(
        w.supervisor
            .list_messages(PROJECT, None)
            .iter()
            .all(|m| m["from"] != "supervisor")
    );
}

#[tokio::test]
async fn a_report_is_for_this_wakes_follows_and_its_refs_resolve_or_vanish() {
    let w = world();
    let (_, message) = asked(&w, "tell me when tab one is done");
    let follow = open(&w, "tab-1", &message);
    let follow_id = follow["id"].as_str().unwrap().to_string();
    let mut verbs = w.verbs();
    verbs.cx.follows = vec![WakeFollow {
        id: follow_id.clone(),
        session: "tab-1".into(),
        until: "scope-met".into(),
    }];
    // The stand-in reads the follow from the call, as the live one does.
    verbs.cx.deps = Arc::new(Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: Some("wake".into()),
        conversation: None,
    });
    let said = verbs
        .call(
            "reply",
            &json!({"text": "done?", "followId": "someone-elses"}),
        )
        .await;
    assert!(
        said.starts_with("Refused: a report names the follow"),
        "{said}"
    );
    let said = verbs
        .call(
            "review_scope",
            &json!({"marvinSessionId": "tab-1", "verdict": "ready",
                "text": "Every step is done and verified."}),
        )
        .await;
    let items = w.supervisor.list_inbox(PROJECT);
    let own = items
        .iter()
        .find(|i| i["sessionId"] == "tab-1")
        .unwrap_or_else(|| panic!("{said}"));
    assert_eq!(
        own["origin"],
        json!({"kind": "follow", "followId": follow_id})
    );
    assert!(items.iter().all(|i| i["kind"] != "integration"));
    assert_eq!(
        (&all(&w)[0]["state"], &all(&w)[0]["endedBy"]),
        (&json!("ended"), &json!("scope-met"))
    );
    let foreign = w
        .supervisor
        .add_inbox_item(
            PROJECT,
            Draft::new(
                Some("tab-2"),
                "scope",
                json!({"code": "human-only", "label": "x"}),
                "shadow",
            ),
        )
        .unwrap()["id"]
        .clone();
    let line = w
        .supervisor
        .followups
        .ledger
        .append(
            PROJECT,
            &json!({"kind": "verb", "verb": "send", "tab": "tab-1", "wakeId": null,
                "decision": "propose", "reason": "r"}),
        )
        .unwrap();
    let said = verbs
        .call(
            "reply",
            &json!({"text": "tab-1 met its scope.", "followId": follow_id,
                "items": [own["id"], foreign, "made-up"],
                "refs": [{"kind": "tab", "id": "tab-1"}, {"kind": "tab", "id": "no-such-tab"},
                    {"kind": "ledger", "id": line["id"]}, {"kind": "item", "id": own["id"]},
                    {"kind": "item", "id": "made-up"},
                    {"kind": "url", "id": "https://evil.example"}]}),
        )
        .await;
    assert_eq!(said, "Reported to the user.");
    let messages = w.supervisor.list_messages(PROJECT, None);
    let report = messages.iter().find(|m| m["from"] == "supervisor").unwrap();
    assert_eq!(report["kind"], "report");
    assert_eq!(
        report["origin"],
        json!({"kind": "follow", "followId": follow_id})
    );
    assert_eq!(report["items"], json!([own["id"]]));
    let refs = report["refs"].as_array().unwrap();
    assert_eq!(refs.len(), 3, "{refs:?}");
    assert_eq!(
        refs[0],
        json!({"kind": "tab", "id": "tab-1", "label": "title of tab-1"})
    );
    assert_eq!(
        refs[1],
        json!({"kind": "ledger", "id": line["id"], "label": "send → propose"})
    );
    assert!(
        refs[2]["label"]
            .as_str()
            .unwrap()
            .contains("Close tab tab-1"),
        "{refs:?}"
    );
    let last = w
        .supervisor
        .followups
        .ledger
        .read(PROJECT, None, None)
        .pop()
        .unwrap();
    assert_eq!(
        (&last["kind"], &last["verb"], &last["tab"]),
        (&json!("message"), &json!("report"), &json!("tab-1"))
    );
    // A report answers no message of the user's: it still waits for its reply.
    let waiting: Vec<Value> = w
        .supervisor
        .unanswered_user_messages(PROJECT)
        .iter()
        .map(|m| m["id"].clone())
        .collect();
    assert_eq!(waiting, [json!(message)]);
}

fn new_tab(w: &World, delegation: &str, request: &str) -> String {
    let because = json!({"code": "human-only", "label": "Opening a tab is the user's act"});
    let posture = json!({"model": "claude-sonnet-5", "advisorModel": null, "personality": "marvin",
        "permissionStrategy": "auto", "thinkingMode": "medium", "mode": "agent"});
    let mut draft = Draft::new(None, "new-tab", because, "shadow");
    draft.new_tab = json!({"firstMessage": "Fix it",
        "tree": {"baseRef": "main", "baseSha": null, "mode": "worktree"},
        "posture": {"model": "claude-sonnet-5", "modelLabel": "m", "effort": "", "strategy": "",
            "mode": "agent"},
        "wider": [], "requestedBy": {"kind": "user-message", "ref": request, "at": ""},
        "delegation": delegation, "follow": {"until": "merge-ready"}});
    draft.act = json!({"type": "new-tab", "requestId": request, "posture": posture, "grounds": [],
        "delegation": delegation, "follow": {"until": "merge-ready"}});
    let item = w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
    item["id"].as_str().unwrap().to_string()
}

async fn click(w: &World, id: &str, action: &str, edits: Value) -> Result<(), Failed> {
    let hands = Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: None,
        conversation: None,
    };
    w.supervisor
        .act_on_item(PROJECT, id, action, &edits, &hands as &dyn Perform)
        .await
        .map(|_| ())
}

#[tokio::test]
async fn delegation_is_lowered_on_the_accept_and_off_is_not_followed() {
    let w = world();
    let id = new_tab(&w, "answer-questions", "m1");
    click(&w, &id, "edit", json!({"delegation": "off"}))
        .await
        .unwrap();
    let opened = w.performed()[0]["openTab"].clone();
    assert_eq!(
        (&opened["delegation"], &opened["follow"]),
        (&json!("off"), &Value::Null)
    );
    let id = new_tab(&w, "answer-questions", "m2");
    click(&w, &id, "open", json!({})).await.unwrap();
    let opened = w.performed()[1]["openTab"].clone();
    assert_eq!(
        (&opened["delegation"], &opened["follow"]),
        (&json!("answer-questions"), &json!("merge-ready"))
    );
}

#[tokio::test]
async fn delegation_is_never_raised_past_the_card() {
    let w = world();
    let id = new_tab(&w, "observe", "m1");
    let refused = click(&w, &id, "edit", json!({"delegation": "answer-questions"}))
        .await
        .unwrap_err();
    assert_eq!(
        (refused.status, refused.code.as_deref()),
        (409, Some("widening"))
    );
    assert!(w.performed().is_empty());
}
