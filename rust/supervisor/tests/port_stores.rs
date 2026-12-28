//! `supervisor-queue.test.ts` 105, 111, 130, 188 and 191,
//! `supervisor-merge.test.ts` 82, 184, 191, 199 and 210, and
//! `supervisor-notice.test.ts` 60, 101 and 106.

#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::PermissionsExt;

use common::{PROJECT, World};
use marvin_supervisor::inbox::{Draft, actions_for, build_raw_act};
use marvin_supervisor::merge::check_merge_proposal;
use serde_json::{Value, json};

fn entry(id: &str, extra: Value) -> Value {
    let mut out = json!({"id": id, "title": format!("Brief {id}"),
        "brief": format!("Do the work of {id}.\nSecond line.")});
    for (k, v) in extra.as_object().unwrap() {
        out[k] = v.clone();
    }
    out
}

fn posture() -> Value {
    json!({"model": "claude-sonnet-5", "advisorModel": null, "thinkingMode": "medium",
        "permissionStrategy": "gated", "mode": "plan", "personality": "marvin"})
}

fn started() -> World {
    let w = World::new();
    w.act(json!({"action": "start"}));
    *w.scene.world.lock().unwrap() = json!({"rows": [],
        "base": {"posture": posture(), "baseRef": "main", "baseSha": "abc"}});
    w
}

/// Each proposal is its own wake's: the same act twice inside ten minutes is
/// dropped before it is looked at.
async fn propose(w: &World, entries: Value) -> String {
    w.clock
        .0
        .fetch_add(11 * 60_000, std::sync::atomic::Ordering::SeqCst);
    w.verbs()
        .call("propose_queue", &json!({"entries": entries}))
        .await
}

#[tokio::test]
async fn a_wider_posture_is_marked_and_shown_whole() {
    let w = started();
    propose(
        &w,
        json!([entry("A", json!({"posture": {"model": "claude-opus-5"}}))]),
    )
    .await;
    let shown = &w.supervisor.list_inbox(PROJECT)[0]["queue"]["entries"][0];
    assert_eq!(shown["wider"], json!(["model"]), "{shown}");
    assert_eq!(
        (&shown["posture"]["model"], &shown["posture"]["mode"]),
        (&json!("claude-opus-5"), &json!("plan"))
    );
}

#[tokio::test]
async fn a_queue_that_is_wrong_is_refused_whole() {
    let w = started();
    w.act(json!({"action": "stop"}));
    let said = propose(&w, json!([entry("A", json!({}))])).await;
    assert!(said.starts_with("Refused"), "{said}");
    w.act(json!({"action": "start"}));
    let many: Vec<Value> = (0..21)
        .map(|i| entry(&format!("E{i}"), json!({})))
        .collect();
    let key = format!("key sk-ant-api03-{}", "a1".repeat(18));
    for bad in [
        json!([entry("has space", json!({}))]),
        json!([entry("A", json!({})), entry("A", json!({}))]),
        json!([entry("A", json!({"brief": key}))]),
        json!([entry(
            "A",
            json!({"scopeRef": {"path": "../outside.md", "heading": "H"}})
        )]),
        json!([entry(
            "A",
            json!({"scopeRef": {"path": "/etc/passwd", "heading": "H"}})
        )]),
        json!([entry("A", json!({"after": ["ghost"]}))]),
        Value::from(many),
    ] {
        let said = propose(&w, bad.clone()).await;
        assert!(said.starts_with("Refused"), "{bad}: {said}");
    }
    assert!(w.supervisor.list_inbox(PROJECT).is_empty());
    assert_eq!(w.supervisor.read_queue(PROJECT)["entries"], json!([]));
}

#[tokio::test]
async fn a_long_queue_without_a_scope_carries_a_warning() {
    let w = started();
    let six = |prefix: &str, scoped: bool| -> Value {
        (0..6)
            .map(|i| {
                let extra = if scoped && i == 0 {
                    json!({"scopeRef": {"path": "docs/plan.md", "heading": "Wave 8"}})
                } else {
                    json!({})
                };
                entry(&format!("{prefix}{i}"), extra)
            })
            .collect::<Vec<_>>()
            .into()
    };
    std::fs::create_dir_all(w.dir.path().join("repo/docs")).unwrap();
    std::fs::write(
        w.dir.path().join("repo/docs/plan.md"),
        "# Plan\n\n## Wave 8\n\ntext\n",
    )
    .unwrap();
    propose(&w, six("E", false)).await;
    propose(&w, six("F", true)).await;
    let cards = w.supervisor.list_inbox(PROJECT);
    assert_eq!(cards[0]["kind"], "queue");
    assert_eq!(cards[0]["queue"]["kind"], "entries");
    let warnings = cards[0]["queue"]["warnings"].as_array().unwrap();
    assert!(
        warnings[0].as_str().unwrap().contains("scopeRef"),
        "{warnings:?}"
    );
    assert_eq!(cards[1]["queue"]["warnings"], json!([]));
}

#[tokio::test]
async fn the_queue_file_is_the_users_alone() {
    let w = started();
    let mut one = entry("A", json!({}));
    one["posture"] = posture();
    one["wider"] = json!([]);
    w.supervisor.approve_entries(PROJECT, &[one]).unwrap();
    let file = w.supervisor.dir(PROJECT).unwrap().join("queue.json");
    let mode = std::fs::metadata(file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

fn proposal(extra: Value) -> Value {
    let mut out = json!({"target": "integration", "gate": "pnpm test:full",
        "timeoutMs": 1_800_000, "holds": [], "validForHours": 24,
        "timeZone": "Europe/Bucharest"});
    for (k, v) in extra.as_object().unwrap() {
        out[k] = v.clone();
    }
    out
}

#[tokio::test]
async fn a_merge_card_shows_the_gate_whole_and_must_be_opened() {
    let w = started();
    let gate = format!("pnpm test:full # {}", "x".repeat(400));
    // The card as the original's test builds it: the gate is longer than a
    // proposal may carry, and is still shown whole.
    let p = proposal(json!({"gate": gate}));
    let because = json!({"code": "human-only", "label": "x"});
    let mut draft = Draft::new(None, "queue", because, "shadow");
    draft.raw_act = build_raw_act("propose_merge", &p);
    draft.queue = json!({"kind": "merge", "proposal": p, "replaces": null});
    draft.act = json!({"type": "queue", "what": "merge"});
    let item = w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
    let summary = item["rawAct"]["summary"].as_str().unwrap();
    assert!(
        summary.contains("integration") && summary.contains(&gate),
        "{summary}"
    );
    assert!(
        summary.contains("no push, tag, merge request or CI"),
        "{summary}"
    );
    let approve = actions_for(&item)
        .into_iter()
        .find(|a| a["id"] == "approve")
        .unwrap();
    assert_eq!(
        (&approve["role"], &approve["requiresExpanded"]),
        (&json!("consent"), &json!(true))
    );
}

#[tokio::test]
async fn an_approval_is_shown_in_full() {
    let w = started();
    w.supervisor
        .approve_merge(
            PROJECT,
            &proposal(json!({"holds": [{"pathGlob": "scripts/gate/**",
                "window": {"from": "21:00", "to": "07:00"}}]})),
        )
        .unwrap();
    let auth = w.supervisor.merge_view(PROJECT)["authorisation"].clone();
    assert_eq!(
        (
            &auth["target"],
            &auth["gate"],
            &auth["timeZone"],
            &auth["holds"][0]["pathGlob"],
            &auth["expired"],
            &auth["timeoutSeconds"],
        ),
        (
            &json!("integration"),
            &json!("pnpm test:full"),
            &json!("Europe/Bucharest"),
            &json!("scripts/gate/**"),
            &json!(false),
            &json!(1800),
        ),
        "{auth}"
    );
}

#[test]
fn a_proposal_that_is_no_local_integration_branch_is_refused() {
    let secret = format!("curl -H 'x: sk-ant-api03-{}' u", "a1".repeat(18));
    for p in [
        json!({"target": "marvin/tab/x", "gate": "true"}),
        json!({"target": "-x", "gate": "true"}),
        json!({"target": "t", "gate": secret}),
        json!({"target": "t", "gate": "true", "timeoutMs": 5}),
    ] {
        assert!(check_merge_proposal(&p).is_err(), "{p}");
    }
}

#[tokio::test]
async fn a_hold_only_narrows_and_is_its_own() {
    let w = started();
    let s = &w.supervisor;
    assert!(s.hold_branch(PROJECT, "marvin/tab/a", "wait").is_err());
    s.approve_merge(PROJECT, &proposal(json!({}))).unwrap();
    s.hold_branch(PROJECT, "marvin/tab/a", "wait for the schema")
        .unwrap();
    assert!(s.hold_branch(PROJECT, "marvin/tab/a", "again").is_err());
    let held = s.read_merge(PROJECT)["holds"][0].clone();
    assert_eq!(
        (&held["branch"], &held["reason"], &held["by"]),
        (
            &json!("marvin/tab/a"),
            &json!("wait for the schema"),
            &json!("supervisor")
        )
    );
    assert!(s.release_own_hold(PROJECT, "marvin/tab/other").is_err());
    s.release_own_hold(PROJECT, "marvin/tab/a").unwrap();
    assert_eq!(s.read_merge(PROJECT)["holds"], json!([]));
}

#[tokio::test]
async fn a_hold_somebody_else_wrote_is_not_read() {
    let w = started();
    let s = &w.supervisor;
    s.approve_merge(PROJECT, &proposal(json!({}))).unwrap();
    let file = s.dir(PROJECT).unwrap().join("merge.json");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    raw["holds"] = json!([{"branch": "marvin/tab/a", "reason": "r",
        "at": "2027-01-15T08:00:00.000Z", "by": "user"}]);
    std::fs::write(&file, raw.to_string()).unwrap();
    assert_eq!(s.read_merge(PROJECT)["holds"], json!([]));
}

fn notices(w: &World) -> Vec<String> {
    marvin_files::notices::read_notices(&w.repo(), marvin_base::js::now_ms())
        .into_iter()
        .map(|n| format!("{} {}", n.author, n.text))
        .collect()
}

fn notice_lines(w: &World) -> Vec<Value> {
    w.supervisor
        .followups
        .ledger
        .read(PROJECT, None, None)
        .into_iter()
        .filter(|l| l["verb"] == "post_notice")
        .collect()
}

async fn post(w: &World, args: Value) -> String {
    w.clock
        .0
        .fetch_add(11 * 60_000, std::sync::atomic::Ordering::SeqCst);
    w.verbs().call("post_notice", &args).await
}

/// 60 and 101: off refuses, and so does a secret.
#[tokio::test]
async fn a_notice_is_refused_off_and_with_a_secret() {
    let w = World::new();
    w.scene.world.lock().unwrap()["rows"] = json!([]);
    let said = post(&w, json!({"text": "fine"})).await;
    assert!(said.starts_with("Refused"), "{said}");
    assert_eq!(notice_lines(&w)[0]["decision"], "refuse");
    assert_eq!(notice_lines(&w)[0]["reasonCode"], "off");
}

#[tokio::test]
async fn a_malformed_or_secret_notice_is_refused() {
    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    let secret = format!("use sk-ant-api03-{}", "a1".repeat(18));
    for args in [
        json!({"text": "  "}),
        json!({"text": "x".repeat(401)}),
        json!({"text": "ok", "ttlHours": 1000}),
        json!({"text": secret}),
    ] {
        let said = post(&w, args.clone()).await;
        assert!(said.starts_with("Refused"), "{args}: {said}");
    }
    assert!(notices(&w).is_empty());
    let decisions: Vec<Value> = notice_lines(&w)
        .iter()
        .map(|l| l["decision"].clone())
        .collect();
    assert_eq!(decisions, vec![json!("refuse"); 4]);
}

#[tokio::test]
async fn a_queue_file_with_entries_of_the_wrong_kind_is_kept_beside() {
    let w = started();
    let dir = w.supervisor.dir(PROJECT).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("queue.json"), r#"{"version":1,"entries":{"a":1}}"#).unwrap();
    w.supervisor.set_user_cap(PROJECT, Some(&json!(2))).unwrap();
    let kept = std::fs::read_dir(&dir).unwrap().flatten().any(|e| {
        e.file_name()
            .to_string_lossy()
            .starts_with("queue.json.unreadable-")
    });
    assert!(kept);
}
