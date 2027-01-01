//! `status-after-restart.test.ts`, `control-tools-deferred.test.ts` and the
//! posture, attention and long-id route cases. The client-header refusals are
//! the application's.

#![allow(clippy::unwrap_used)]

#[path = "common/app.rs"]
mod app;

use std::collections::HashSet;

use app::{App, PROJECT, body, query, write};
use marvin_sessions::recovery::{Find, find_interrupted_sessions, mark_interrupted_at_boot};
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

fn ago(minutes: i64) -> String {
    marvin_base::js::iso(marvin_base::js::now_ms() - minutes * 60_000)
}

fn user() -> Value {
    json!({"type": "turn.user", "at": ago(30), "message": "do the thing"})
}
fn started(turn: &str) -> Value {
    json!({"type": "turn.started", "at": ago(20), "turnId": turn, "model": "m"})
}
fn completed() -> Value {
    json!({"type": "turn.completed", "at": ago(25), "durationMs": 1})
}
fn event(bytes: usize) -> Value {
    json!({"type": "cli.event", "at": ago(10),
           "event": {"type": "assistant", "pad": "x".repeat(bytes)}})
}
/// More than one tail read: the turn's start is far above the end of the file.
fn long_output() -> Vec<Value> {
    (0..40).map(|_| event(20_000)).collect()
}
fn previous(outcome: &str) -> Value {
    json!({"turnId": "t1", "startedAt": ago(30), "endedAt": ago(25), "outcome": outcome})
}

fn tab(app: &App, id: &str, lines: &[Value], meta: Value) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    write(
        app.data.0.join(format!("sessions/{PROJECT}/{id}.jsonl")),
        &text,
    );
    app.meta(id, meta);
}

fn mark(app: &App) -> usize {
    let projects = [(PROJECT.to_string(), app.repo.clone())];
    let now = marvin_base::js::now_ms();
    mark_interrupted_at_boot(&app.data, &projects, now, &HashSet::new()).unwrap()
}

/// The engine's start, then the tab's row.
async fn boot(app: &App, id: &str) -> Value {
    mark(app);
    app.followups.start().await.unwrap();
    app.row(id, false).await
}

#[tokio::test]
async fn a_turn_cut_off_reads_interrupted_not_working() {
    let app = App::new();
    tab(&app, "s", &[user(), started("t2"), event(0)], json!({}));
    let row = boot(&app, "s").await;
    assert_eq!(row["state"], "interrupted");
    assert_eq!(row["turn"], Value::Null);
    assert_eq!(row["activity"], Value::Null);
}

#[tokio::test]
async fn long_output_and_an_older_scope_met_do_not_hide_the_cut() {
    let app = App::new();
    let mut lines = vec![user(), started("t2")];
    lines.extend(long_output());
    tab(&app, "s", &lines, json!({}));
    let mut after = vec![user(), started("t1"), completed()];
    after.extend(lines.clone());
    tab(
        &app,
        "d",
        &after,
        json!({"lastTurn": previous("completed"), "scopeMetAt": ago(25)}),
    );
    mark(&app);
    let now = marvin_base::js::now_ms();
    let find = Find {
        include_marked: true,
        max_age_ms: 86_400_000,
        now_ms: now,
    };
    let found = find_interrupted_sessions(&app.data, PROJECT, find, &|_| false).unwrap();
    assert_eq!(found.len(), 2, "the resume list still names a marked turn");
    assert!(found.iter().all(|f| f.turn_id == "t2"));
    assert_eq!(mark(&app), 0);
    assert_eq!(app.row("s", false).await["state"], "interrupted");
    assert_eq!(app.row("d", false).await["state"], "interrupted");
}

#[tokio::test]
async fn a_confirm_that_lived_in_memory_is_gone() {
    let app = App::new();
    let asked = json!({"type": "confirm.request", "at": ago(9),
                       "payload": {"toolUseId": "u1", "toolName": "Bash"}});
    tab(&app, "s", &[user(), started("t2"), asked], json!({}));
    let row = boot(&app, "s").await;
    assert_eq!(row["state"], "interrupted");
    assert_eq!(row["pending"], json!([]));
}

#[tokio::test]
async fn what_was_persisted_still_stands() {
    let app = App::new();
    let done = [user(), started("t1"), completed()];
    let last = || json!({"lastTurn": previous("completed")});
    let mut asked = last();
    asked["attention"] = json!({"kind": "prose-question", "excerpt": "Shall I?",
                               "since": ago(25), "turnId": "t1"});
    tab(&app, "asked", &done, asked);
    let mut met = last();
    met["scopeMetAt"] = ago(25).into();
    tab(&app, "done", &done, met);
    tab(&app, "idle", &done, last());
    let error = json!({"type": "turn.error", "at": ago(25), "error": "boom"});
    tab(
        &app,
        "failed",
        &[user(), started("t1"), error],
        json!({"lastTurn": previous("error")}),
    );
    tab(&app, "waits", &done, last());
    app.followups
        .wakeups
        .schedule(
            &json!({"marvinSessionId": "waits", "projectId": PROJECT, "cwd": app.repo,
                          "model": "m", "delaySeconds": 3600, "reason": "check",
                          "prompt": "p", "schedulingDepth": 0}),
        )
        .unwrap();
    mark(&app);
    app.followups.start().await.unwrap();
    for (id, state) in [
        ("asked", "awaiting-you"),
        ("done", "done"),
        ("idle", "idle"),
        ("failed", "failed"),
        ("waits", "waiting"),
    ] {
        assert_eq!(app.row(id, false).await["state"], state, "{id}");
    }
}

#[tokio::test]
async fn a_job_that_died_with_the_engine_is_a_wait_marked_restart() {
    let app = App::new();
    tab(
        &app,
        "s",
        &[user(), started("t1"), completed()],
        json!({"lastTurn": previous("completed")}),
    );
    let ctx = json!({"marvinSessionId": "s", "projectId": PROJECT, "cwd": app.repo,
                     "model": "m", "permissionStrategy": "gated", "thinkingMode": "high",
                     "depth": 0});
    write(
        app.data.0.join("background-jobs.json"),
        &json!({"jobs": [{"id": "j1", "command": "make fast", "reason": "gate",
                          "pid": 999_999, "startedAt": ago(5), "ctx": ctx}]})
        .to_string(),
    );
    let row = boot(&app, "s").await;
    assert_eq!(row["state"], "waiting", "{row}");
    assert_eq!(row["waitingOn"]["kind"], "wakeup");
    assert_eq!(row["waitingOn"]["cause"], "restart");
}

/// The tab's first job began hours ago and turns have run since: what the user
/// reads is the wait since the last of them, before and after a restart.
#[tokio::test]
async fn the_wait_of_a_long_tab_begins_with_its_last_turns_end() {
    let app = App::new();
    let (first, ended) = (ago(283), ago(14));
    let mut last = previous("completed");
    last["endedAt"] = ended.clone().into();
    tab(
        &app,
        "s",
        &[user(), started("t1"), completed()],
        json!({"lastTurn": last, "waitStretch": {"since": first}}),
    );
    let ctx = json!({"marvinSessionId": "s", "projectId": PROJECT, "cwd": app.repo,
                     "model": "m", "permissionStrategy": "gated", "thinkingMode": "high",
                     "depth": 0});
    write(
        app.data.0.join("background-jobs.json"),
        &json!({"jobs": [{"id": "j1", "command": "make fast", "reason": "gate",
                          "pid": 999_999, "startedAt": first, "ctx": ctx}]})
        .to_string(),
    );
    let row = boot(&app, "s").await;
    assert_eq!(row["waitingOn"]["since"], json!(first), "{row}");
    assert_eq!(row["waitingOn"]["waitingSince"], json!(ended), "{row}");
}

#[tokio::test]
async fn posture_changes_without_a_turn_and_the_supervisor_only_narrows() {
    let app = App::new();
    app.meta("tab", json!({}));
    let f = &app.followups;
    f.supervisor.boot(&f.ledger).unwrap();
    let token = std::fs::read_to_string(app.data.0.join("supervisor/token")).unwrap();
    let token = Some(token.trim());
    let put = async |token: Option<&str>, session: &str, actor: &str, posture: Value| {
        let mut request = json!({"projectId": PROJECT, "marvinSessionId": session,
                                 "posture": posture});
        if !actor.is_empty() {
            request["actor"] = actor.into();
        }
        let reply = f
            .posture_put(
                token,
                Hand::Unkeyed,
                request.to_string().as_bytes(),
                &|_| None,
            )
            .await;
        (reply.status, body(&reply))
    };
    let widen = json!({"permissionStrategy": "full", "mode": "ask"});
    let narrow = json!({"mode": "ask"});

    let (status, told) = put(token, "tab", "supervisor", widen.clone()).await;
    assert_eq!(status, 409);
    assert_eq!(told["widened"], json!(["permissionStrategy"]));
    assert_eq!(put(None, "tab", "supervisor", narrow.clone()).await.0, 403);
    assert_eq!(put(token, "tab", "supervisor", narrow.clone()).await.0, 200);
    let (status, told) = put(None, "tab", "", widen).await;
    assert_eq!(status, 200, "{told}");
    assert_eq!(told["postureSource"], "user");
    assert!(
        told["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["field"] == "permissionStrategy" && c["direction"] == "widen")
    );
    assert_eq!(
        put(None, "tab", "", json!({"personality": "marvin"}))
            .await
            .0,
        400
    );
    assert_eq!(put(None, "nope", "", narrow).await.0, 404);
    assert!(f.engine().unwrap().turns.get("tab").is_none());
    assert!(
        !app.data
            .0
            .join(format!("sessions/{PROJECT}/tab.jsonl"))
            .exists()
    );
}

/// ADR-0108: with a key, a program that is not the app may narrow a tab, and
/// only the user widens it.
#[tokio::test]
async fn another_program_never_widens_a_posture() {
    let app = App::new();
    app.meta("tab", json!({}));
    let put = async |hand: Hand, posture: Value| {
        let request = json!({"projectId": PROJECT, "marvinSessionId": "tab",
                             "actor": "user", "posture": posture});
        let reply = app
            .followups
            .posture_put(None, hand, request.to_string().as_bytes(), &|_| None)
            .await;
        (reply.status, body(&reply))
    };
    let widen = json!({"permissionStrategy": "full"});
    let (status, told) = put(Hand::External, widen.clone()).await;
    assert_eq!(status, 403, "{told}");
    assert_eq!(told["widened"], json!(["permissionStrategy"]));
    let (status, told) = put(Hand::External, json!({"mode": "ask"})).await;
    assert_eq!(status, 200, "{told}");
    assert_eq!(told["postureSource"], "external");
    assert_eq!(put(Hand::User, widen).await.0, 200);
}

#[tokio::test]
async fn dismissing_attention_clears_it_and_says_so() {
    let app = App::new();
    app.meta(
        "a",
        json!({"attention": {"kind": "prose-question", "excerpt": "Shall I?",
                             "since": ago(25), "turnId": "t1"}}),
    );
    let post = |v: &str| app.followups.attention_post(v.as_bytes());
    let request = json!({"projectId": PROJECT, "marvinSessionId": "a"}).to_string();
    let cleared = post(&request);
    assert_eq!(cleared.status, 200, "{}", body(&cleared));
    assert_eq!(app.row("a", false).await["attention"], Value::Null);
    assert_eq!(post("{").status, 400);
    let unknown = json!({"projectId": PROJECT, "marvinSessionId": "nope"}).to_string();
    assert_eq!(post(&unknown).status, 404);
}

#[tokio::test]
async fn a_project_with_a_long_id_is_accepted_by_the_session_routes() {
    let app = App::new();
    let long = "p".repeat(150);
    write(
        app.data.0.join("projects.json"),
        &json!({"projects": [{"id": long, "name": "p", "workDir": app.repo}]}).to_string(),
    );
    let reply = app
        .followups
        .watch_get(&query(&format!("projectId={long}&ids=s")))
        .await;
    assert_eq!(reply.status, 200);
    assert_eq!(body(&reply)["rows"][0]["marvinSessionId"], "s");
}

#[test]
fn only_the_wakeup_and_job_tools_are_in_the_first_prompt() {
    let listed: Value = serde_json::from_str(include_str!("../src/control_tools.json")).unwrap();
    let mut loaded = Vec::new();
    let mut deferred = Vec::new();
    for tool in listed.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        if tool["_meta"]["anthropic/alwaysLoad"] == true {
            loaded.push(name);
        } else {
            deferred.push(name);
        }
    }
    loaded.sort_unstable();
    deferred.sort_unstable();
    assert_eq!(
        loaded,
        [
            "cancel_background_job",
            "list_background_jobs",
            "run_background_job",
            "schedule_wakeup"
        ]
    );
    assert_eq!(
        deferred,
        [
            "cancel_wakeup",
            "list_wakeups",
            "worktree_create",
            "worktree_list",
            "worktree_merge",
            "worktree_remove",
            "worktree_sweep"
        ]
    );
}
