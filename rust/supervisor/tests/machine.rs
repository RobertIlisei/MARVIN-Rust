//! The limits of the Mac (ADR-0152) on a real engine: what waits for them,
//! that it goes on by itself, and what becomes of a tab's program that grows.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use engine_world::*;
use marvin_followups::machine::Reading;
use marvin_supervisor::inbox::Draft;
use marvin_turns::answer::Hand;
use marvin_turns::reaper::{self, Tab};
use serde_json::{Value, json};

const CALM: Reading = Reading {
    free_memory_pct: 70.0,
    swap_gb: 0.0,
    free_disk_gb: 100.0,
    load: 1.0,
    cores: 8.0,
};

type Now = Arc<Mutex<Option<Reading>>>;

fn read_from(w: &World) -> Now {
    let now: Now = Arc::new(Mutex::new(Some(CALM)));
    let read = now.clone();
    w.followups
        .machine
        .set_reader(move || *read.lock().unwrap());
    now
}

fn full(now: &Now, free_memory_pct: f64) {
    *now.lock().unwrap() = Some(Reading {
        free_memory_pct,
        ..CALM
    });
}

fn set(w: &World, hand: Hand, limits: Value) -> (u16, Value) {
    let body = json!({"limits": limits}).to_string();
    let reply = w
        .supervisor
        .machine_post(Some(&w.token), hand, body.as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_user_sets_the_limits() {
    let w = World::new(json!([]));
    read_from(&w);
    let wanted = json!({"minFreeMemoryPct": 20, "maxProgramGb": 4, "stopPrograms": true});
    for hand in [Hand::External, Hand::Unkeyed] {
        assert_eq!(set(&w, hand, wanted.clone()).0, 403);
    }
    assert_eq!(set(&w, Hand::User, json!({"maxSwapGb": -1})).0, 400);
    assert_eq!(
        w.supervisor.machine_view()["limits"]["maxProgramGb"],
        Value::Null
    );
    let (status, view) = set(&w, Hand::User, wanted);
    assert_eq!((status, &view["held"]), (200, &Value::Null));
    assert_eq!(view["limits"]["stopPrograms"], true);
    assert_eq!(view["now"]["loadPerCore"], 0.125);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_tab_waits_with_one_reason_and_opens_by_itself() {
    let w = World::new(scripts(json!([tab_script()])));
    let now = read_from(&w);
    set(&w, Hand::User, json!({"minFreeMemoryPct": 20}));
    full(&now, 15.0);
    // The queue copies the posture of a tab that is there.
    w.tab("seed", "auto");
    w.start_supervisor(json!({}));
    let entries = json!({"entries": [{"id": "one", "title": "Widget", "brief": BRIEF}]});
    w.verbs().call("propose_queue", &entries).await;
    w.approve("queue").await;
    let entry = || w.supervisor.queue_view(PROJECT)["entries"][0].clone();
    w.until("it waits for the Mac", || {
        entry()["blocked"]["code"] == "machine"
    })
    .await;
    let first = entry()["blocked"].clone();
    assert!(
        first["reason"]
            .as_str()
            .unwrap()
            .contains("15 % of the memory")
    );
    // A little better is not yet good, and says nothing new.
    full(&now, 22.0);
    w.supervisor.open_queued(PROJECT).await;
    assert_eq!(entry()["blocked"], first);
    assert_eq!(w.metas().len(), 1);

    // The engine's own look finds the room; nobody else asks again.
    let mut feed = w.engine.turns.feed(PROJECT);
    w.runtime.machine_is(w.followups.machine.hold());
    w.runtime.machine_is(w.followups.machine.hold());
    full(&now, 60.0);
    w.runtime.machine_is(w.followups.machine.hold());
    let mut told = Vec::new();
    while let Some(event) = feed.try_recv() {
        if event.name == "supervisor.machine" {
            told.push(event.data["held"].is_string());
        }
    }
    // The engine's own look can have said the first one already.
    assert!(told == [true, false] || told == [false], "{told:?}");
    w.until("the tab opened", || entry()["status"] == "opened")
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_tab_is_not_opened_on_a_mac_at_its_limit() {
    let w = World::new(scripts(json!([tab_script()])));
    let now = read_from(&w);
    set(&w, Hand::User, json!({"minFreeMemoryPct": 20}));
    w.start_supervisor(json!({}));
    let posture = json!({"model": "claude-opus-5-5", "advisorModel": null, "personality": "marvin",
        "permissionStrategy": "gated", "thinkingMode": "high", "mode": "agent"});
    let because = json!({"code": "human-only", "label": "A new tab needs you", "rule": "ADR-0127"});
    let mut draft = Draft::new(None, "new-tab", because, "shadow");
    draft.new_tab = json!({"firstMessage": BRIEF, "title": "Widget", "posture": posture});
    draft.recommendation = json!({"actionId": "open", "text": "you asked"});
    draft.act = json!({"type": "new-tab", "requestId": "r1", "title": "Widget",
        "firstMessage": BRIEF, "delegation": "observe", "posture": posture, "grounds": []});
    let id = w.supervisor.add_inbox_item(PROJECT, draft).unwrap()["id"].clone();
    let click = async || {
        let body = json!({"projectId": PROJECT, "id": id, "actionId": "open"}).to_string();
        let hand = Hand::User;
        let reply = w
            .supervisor
            .inbox_post(Some(&w.token), hand, body.as_bytes())
            .await;
        let said = String::from_utf8(reply.body.to_vec()).unwrap();
        (reply.status, said)
    };
    full(&now, 5.0);
    let (status, said) = click().await;
    assert_eq!(status, 409, "{said}");
    assert!(said.contains("5 % of the memory"), "{said}");
    assert!(w.metas().is_empty());
    assert_eq!(w.supervisor.open_inbox(PROJECT).len(), 1, "the card stays");
    full(&now, 60.0);
    let (status, said) = click().await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(w.metas().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_that_is_due_waits_for_the_mac() {
    let w = World::new(json!([]));
    let now = read_from(&w);
    w.start_supervisor(json!({}));
    let body = json!({"projectId": PROJECT, "action": "propose", "name": "often",
        "command": "touch ran.txt", "folder": ".", "limitSeconds": 5, "startedBy": [],
        "times": [{"every": 30}], "late": "once", "perDay": 5});
    let said = w
        .supervisor
        .commands_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
    let said: Value = serde_json::from_slice(&said.body).unwrap();
    let yes = json!({"projectId": PROJECT, "id": said["itemId"], "actionId": "approve"});
    let given = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, yes.to_string().as_bytes())
        .await;
    assert_eq!(given.status, 200, "{said}");
    set(&w, Hand::User, json!({"minFreeMemoryPct": 20}));
    full(&now, 5.0);
    w.ahead
        .0
        .fetch_add(31 * 60_000, std::sync::atomic::Ordering::SeqCst);
    let look = || w.supervisor.start_due_commands(PROJECT, false);
    look();
    look();
    let view = w.supervisor.commands_view(PROJECT);
    assert_eq!(view["waiting"].as_array().unwrap().len(), 1);
    assert!(
        view["waiting"][0]["why"]
            .to_string()
            .contains("at its limit")
    );
    assert!(w.supervisor.command_runs(PROJECT).is_empty());
    // Not by the user's click either.
    let run = json!({"projectId": PROJECT, "action": "run", "name": "often"});
    let said = w
        .supervisor
        .commands_post(Some(&w.token), Hand::User, run.to_string().as_bytes());
    assert_eq!(said.status, 409);
    full(&now, 60.0);
    look();
    w.until("it ran", || {
        w.supervisor
            .command_runs(PROJECT)
            .iter()
            .any(|r| r["state"] == "ended")
    })
    .await;
    assert_eq!(w.supervisor.commands_view(PROJECT)["waiting"], json!([]));
}

/// A shell with a program below it that holds about 300 MB.
fn eater() -> Child {
    let text = "/usr/bin/perl -e '$x = \"a\" x 150_000_000; sleep 60'; true";
    Command::new("/bin/sh")
        .args(["-c", text])
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tabs_program_over_the_limit_is_told_once_and_ended_only_when_switched_on() {
    let w = World::new(json!([]));
    w.tab("tab", "gated");
    // One stands for the tab's `claude`; the other is nobody's.
    let (mut claude, mut other) = (eater(), eater());
    let tab = Tab {
        project: PROJECT.into(),
        session: "tab".into(),
    };
    let _own = reaper::own(claude.id(), tab);
    let programs = || reaper::tab_programs(&[]).unwrap();
    w.until("it is large", || {
        programs().iter().any(|p| p.bytes > 200 << 20)
    })
    .await;
    let cards = || {
        let all = w.supervisor.open_inbox(PROJECT);
        all.into_iter()
            .filter(|i| i["queue"]["kind"] == "program")
            .collect::<Vec<_>>()
    };
    let look = async || {
        let s = w.supervisor.clone();
        tokio::task::spawn_blocking(move || s.look_at_programs())
            .await
            .unwrap();
    };
    look().await;
    assert!(cards().is_empty(), "no limit, nothing said");
    set(&w, Hand::User, json!({"maxProgramGb": 1}));
    look().await;
    assert!(cards().is_empty());
    set(&w, Hand::User, json!({"maxProgramGb": 0.1}));
    look().await;
    look().await;
    let told = cards();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["sessionId"], "tab");
    let text = told[0]["queue"]["text"].to_string();
    assert!(
        text.contains("perl") && text.contains("still runs"),
        "{text}"
    );
    assert_eq!(programs().len(), 1);

    set(
        &w,
        Hand::User,
        json!({"maxProgramGb": 0.1, "stopPrograms": true}),
    );
    look().await;
    assert_eq!(cards().len(), 2);
    assert!(programs().is_empty());
    assert_eq!(w.actors("machine.program"), ["runtime", "runtime"]);
    // Nobody knows the sizes: said, as long as there is a limit for them.
    let unread = || w.supervisor.machine_view()["programsError"].clone();
    assert_eq!(unread(), Value::Null);
    w.supervisor.hold_to_limit(Err("it did not end".into()));
    assert!(unread().as_str().unwrap().contains("it did not end"));
    set(&w, Hand::User, json!({"minFreeDiskGb": 1}));
    assert_eq!(unread(), Value::Null);
    set(&w, Hand::User, json!({"maxProgramGb": 0.1}));
    look().await;
    assert_eq!(unread(), Value::Null);
    // The one above it went on by itself, and the other was not touched.
    assert!(claude.wait().unwrap().success());
    assert!(other.try_wait().unwrap().is_none());
    let below = reaper::list();
    let id = i32::try_from(other.id()).unwrap();
    let child = below.iter().find(|r| r.ppid == id).unwrap().pid;
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(child), None).unwrap();
    other.kill().unwrap();
    let _ = other.wait();
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child),
        nix::sys::signal::Signal::SIGKILL,
    );
}
