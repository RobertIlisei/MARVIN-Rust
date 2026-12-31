//! The daily report and the status page (ADR-0155), on a real engine.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::sync::atomic::Ordering;

use engine_world::*;
use marvin_base::tz;
use marvin_files::routes::Query;
use marvin_supervisor::inbox::Draft;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

fn later(w: &World, minutes: i64) {
    w.ahead.0.fetch_add(minutes * 60_000, Ordering::SeqCst);
}

/// The time on the Mac's clock in so many minutes.
fn clock(w: &World, minutes: i64) -> String {
    let at = tz::here().local_of(w.supervisor.now_ms()) / 60_000 + minutes;
    let at = at.rem_euclid(24 * 60);
    format!("{:02}:{:02}", at / 60, at % 60)
}

fn set(w: &World, hand: Hand, at: Value) -> u16 {
    let body = json!({"projectId": PROJECT, "at": at}).to_string();
    w.supervisor
        .report_post(Some(&w.token), hand, body.as_bytes())
        .status
}

async fn view(w: &World) -> Value {
    let query = Query::of(Some("projectId=proj"));
    let reply = w.supervisor.report_get(Some(&w.token), &query).await;
    assert_eq!(reply.status, 200);
    serde_json::from_slice(&reply.body).unwrap()
}

fn card(w: &World, summary: &str) {
    let because = json!({"code": "human-only", "label": "Yours", "rule": "ADR-0151"});
    let mut draft = Draft::new(None, "queue", because, "shadow");
    draft.raw_act = json!({"tool": "x", "summary": summary, "digest": summary});
    w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
}

/// How many reports there are after a look. The engine's own look may have
/// come first, so the file is what counts.
async fn look(w: &World) -> usize {
    w.supervisor.daily_report(PROJECT).await;
    view(w).await["reports"].as_array().unwrap().len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_report_comes_once_a_day_and_wakes_nobody() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    w.tab("tab", "gated");
    card(&w, "Merge the made up branch");
    let mut feed = w.engine.turns.feed(PROJECT);
    assert_eq!(look(&w).await, 0, "off until the user gives it a time");
    let soon = json!({"at": clock(&w, 60)});
    for hand in [Hand::External, Hand::Unkeyed] {
        assert_eq!(set(&w, hand, soon.clone()), 403);
    }
    assert_eq!(set(&w, Hand::User, json!({"every": 60})), 400);
    assert_eq!(set(&w, Hand::User, soon), 200);
    assert_eq!(look(&w).await, 0);
    later(&w, 61);
    assert_eq!(look(&w).await, 1);
    assert_eq!(look(&w).await, 1, "once is once");
    let mut said = Vec::new();
    w.until("it is announced", || {
        while let Some(event) = feed.try_recv() {
            if event.name == "supervisor.report" {
                said.push(event.data.to_string());
            }
        }
        !said.is_empty()
    })
    .await;
    assert_eq!(said.len(), 1);
    assert!(!said[0].contains("Merge the made up branch"), "{said:?}");

    let w = w.restarted();
    assert_eq!(look(&w).await, 1, "nor after a restart");
    let kept = view(&w).await["reports"].clone();
    let text = kept[0]["text"].as_str().unwrap();
    let waits = "## Waits for you\n\n- Merge the made up branch (for 1 h)";
    assert!(text.contains(waits), "{text}");
    assert!(text.contains("## Open tabs\n\n- "), "{text}");
    assert!(text.contains("## Merged\n\nNothing."), "{text}");
    assert!(!text.contains("notes"), "{text}");

    // Two days asleep are one report, and a day later there is the next.
    later(&w, 2 * 24 * 60);
    assert_eq!(look(&w).await, 2);
    later(&w, 24 * 60);
    assert_eq!(look(&w).await, 3);
    assert!(!w.ledger().iter().any(|l| l["kind"] == "wake"));
    assert_eq!(set(&w, Hand::User, Value::Null), 200);
    later(&w, 3 * 24 * 60);
    assert_eq!(look(&w).await, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_page_says_what_the_records_say() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let ledger = &w.followups.ledger;
    ledger.append(
        PROJECT,
        &json!({"kind": "verb", "verb": "merge.failed", "tab": null,
        "wakeId": null, "decision": "refuse", "reason": "one/branch: the merge failed"}),
    );
    ledger.append(
        PROJECT,
        &json!({"kind": "verb", "verb": "merge.merged", "tab": null,
        "wakeId": null, "decision": "act", "reason": "two/branch merged into main"}),
    );
    let page = view(&w).await["page"].clone();
    let lines = |id: &str| {
        let all = page["sections"].as_array().unwrap();
        all.iter().find(|s| s["id"] == id).unwrap()["lines"].clone()
    };
    assert_eq!(lines("wrong"), json!(["one/branch: the merge failed"]));
    assert_eq!(lines("merged"), json!(["two/branch merged into main"]));
    assert!(lines("cost")[0].as_str().unwrap().contains("$0.00"));
    assert!(
        page["state"].as_str().unwrap().contains("proposes"),
        "{page}"
    );

    // What is older than a day is not of today.
    later(&w, 25 * 60);
    let page = view(&w).await["page"].clone();
    assert!(!page["text"].as_str().unwrap().contains("two/branch"));

    // The project chooses the sections; its words are headings at most.
    let file = w.repo().join(".marvin/status-page.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let shape = json!({"title": "Our day", "sections": [{"id": "cost", "title": "Money"}, "x"]});
    std::fs::write(file, shape.to_string()).unwrap();
    let page = view(&w).await["page"].clone();
    assert_eq!(page["title"], "Our day");
    assert_eq!(page["sections"].as_array().unwrap().len(), 1);
    assert_eq!(page["sections"][0]["title"], "Money");
    assert!(
        page["shapeError"]
            .as_str()
            .unwrap()
            .starts_with("1 section(s)")
    );
}

/// A branch whose tab is done waits for the user when nothing merges it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_branch_that_nothing_merges_waits_for_the_user() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let (branch, _) = finished_tab(&w, "done").await;
    let waiting = |page: &Value| {
        let all = page["page"]["sections"].as_array().unwrap();
        all.iter().find(|s| s["id"] == "waiting").unwrap()["lines"].to_string()
    };
    let page = view(&w).await;
    let line = format!("The finished branch {branch}: merge it or discard it");
    assert!(waiting(&page).contains(&line), "{page}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_section_shows_the_newest_and_says_how_many_are_left_out() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let add = |verb: &str, n: usize| {
        let line = json!({"kind": "verb", "verb": verb, "tab": null, "wakeId": null,
            "decision": "act", "reason": format!("{verb} number {n}.")});
        w.followups.ledger.append(PROJECT, &line);
    };
    // The first thing that went wrong is a command's, so it is the oldest.
    let at = marvin_base::js::iso(w.supervisor.now_ms());
    let run = [
        json!({"what": "started", "run": "r", "name": "nightly", "by": "time", "at": at}),
        json!({"what": "ended", "run": "r", "ok": false, "state": "ended", "exitCode": 1,
            "seconds": 1, "at": at}),
    ];
    let mut run = run.map(|l| format!("{l}\n")).concat();
    for n in 1..=22 {
        let id = format!("r{n}");
        for line in [
            json!({"what": "started", "run": id, "name": format!("check-{n}."), "by": "time", "at": at}),
            json!({"what": "ended", "run": id, "ok": true, "state": "ended", "exitCode": 0,
                "seconds": 1, "at": at}),
        ] {
            run.push_str(&format!("{line}\n"));
        }
    }
    let file = w
        .ground
        .root
        .join("data/supervisor/proj/command-runs.jsonl");
    std::fs::write(file, run).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    for n in 1..=22 {
        add("merge.failed", n);
        add("merge.merged", n);
    }
    let page = view(&w).await["page"].clone();
    let lines = |id: &str| -> Vec<String> {
        let all = page["sections"].as_array().unwrap();
        let one = all.iter().find(|s| s["id"] == id).unwrap();
        serde_json::from_value(one["lines"].clone()).unwrap()
    };
    for (id, verb, left) in [("wrong", "merge.failed", 3), ("merged", "merge.merged", 2)] {
        let lines = lines(id);
        assert_eq!(lines.len(), 21, "{lines:?}");
        assert_eq!(lines[0], format!("{left} older ones are left out"));
        assert_eq!(lines[1], format!("{verb} number 3."));
        assert_eq!(lines[20], format!("{verb} number 22."));
    }
    let lines = lines("commands");
    assert_eq!(lines.len(), 21, "{lines:?}");
    assert_eq!(lines[0], "3 older ones are left out");
    assert!(lines[1].contains("check-3."), "{lines:?}");
    assert!(lines[20].contains("check-22."), "{lines:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_beside_the_projects_is_no_project() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    assert!(w.ground.root.join("data/supervisor/token").is_file());
    assert_eq!(w.supervisor.enabled_projects(), [PROJECT]);
    let w = w.restarted();
    assert_eq!(w.supervisor.enabled_projects(), [PROJECT]);
}
