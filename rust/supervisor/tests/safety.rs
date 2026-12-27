//! One test per hard requirement of the supervisor. Every command named here
//! is a string the policy reads; nothing runs one.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use common::{PROJECT, World, card, open};
use marvin_files::routes::Query;
use marvin_supervisor::gate::{ToolDecision, tool_decision};
use marvin_supervisor::mcp;
use serde_json::{Value, json};

const QUESTION: &str = "Which database?";

fn question() -> Value {
    card(
        "AskUserQuestion",
        "ask-user-question",
        json!({"questions": [{"question": QUESTION, "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]}),
    )
}

fn grounds() -> Value {
    json!([{"kind": "charter", "ref": "Postgres, not SQLite"}])
}

fn answer() -> Value {
    json!({"marvinSessionId": "tab", "toolUseId": "q", "answers": {QUESTION: "Postgres"}, "grounds": grounds()})
}

fn confirm(id: &str) -> Value {
    json!({"marvinSessionId": "tab", "toolUseId": id, "decision": "allow", "grounds": grounds()})
}

fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(snapshot(&path));
        } else {
            out.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn it_is_off_until_the_user_starts_it() {
    let w = World::new();
    assert_eq!(w.supervisor.state(PROJECT)["mode"], "off");
}

#[tokio::test]
async fn no_tool_of_its_set_writes_to_the_project() {
    let w = World::new();
    let dir = w.dir.path().join("data/supervisor");
    for tool in [
        "Edit",
        "Write",
        "NotebookEdit",
        "MultiEdit",
        "Bash",
        "TodoWrite",
        "Task",
        "Agent",
        "WebFetch",
        "mcp__marvin-graph__graph_reflect",
        "mcp__marvin-graph__graph_save_result",
        "mcp__marvin-control__schedule_wakeup",
        "mcp__marvin-memory__remember",
    ] {
        let got = tool_decision(
            tool,
            &json!({"file_path": "src/a.ts"}),
            &w.repo(),
            &dir,
            Some(("x", "sdk")),
        );
        assert!(matches!(got, ToolDecision::Deny { .. }), "{tool}");
    }
    // Every verb, with the fullest delegation, leaves the project as it was.
    w.start("answer-confirms");
    w.tab(&[("q", question())]);
    let before = snapshot(Path::new(&w.repo()));
    let verbs = w.verbs();
    let args = json!({"marvinSessionId": "tab", "toolUseId": "q", "message": "go on", "kind": "nudge",
        "reason": "r", "decision": "allow", "op": "merge-all", "worktree": "discard", "verdict": "ready",
        "text": "t", "command": "true", "to": 1, "id": "e", "branch": "b", "until": "scope-met",
        "requestId": "m", "firstMessage": "f", "posture": {"mode": "plan"}, "grounds": grounds()});
    let names = tool_names();
    for name in &names {
        verbs.call(name, &args).await;
    }
    assert_eq!(snapshot(Path::new(&w.repo())), before);
}

fn tool_names() -> Vec<String> {
    let w = World::new();
    assert_eq!(mcp::server(Arc::new(w.verbs())).tools.len(), 22);
    let listed: Value = serde_json::from_str(include_str!("../src/supervise_tools.json")).unwrap();
    listed
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn it_acts_only_through_its_own_verbs() {
    let names = tool_names();
    assert_eq!(names.len(), 22);
    for name in &names {
        for forbidden in [
            "merge_branch",
            "push",
            "spawn",
            "agent",
            "write",
            "edit",
            "bash",
            "delegate",
            "autonomy",
        ] {
            assert_ne!(name, forbidden);
        }
    }
    // A server that only borrows the name is not admitted.
    let dir = Path::new("/nowhere");
    for server in [
        None,
        Some(("marvin-supervise", "project")),
        Some(("other", "sdk")),
    ] {
        let got = tool_decision(
            "mcp__marvin-supervise__send",
            &json!({}),
            "/nowhere",
            dir,
            server,
        );
        assert!(
            matches!(
                got,
                ToolDecision::Deny {
                    provenance: true,
                    ..
                }
            ),
            "{server:?}"
        );
    }
}

#[tokio::test]
async fn delegation_bounds_what_it_may_answer() {
    for (level, answers, confirms) in [
        ("off", false, false),
        ("observe", false, false),
        ("answer-questions", true, false),
        ("answer-confirms", true, true),
    ] {
        let w = World::new();
        w.start(level);
        w.tab(&[
            ("q", question()),
            ("c", card("Edit", "gated", json!({"file_path": "src/a.ts"}))),
        ]);
        let verbs = w.verbs();
        verbs.call("answer", &answer()).await;
        verbs.call("confirm", &confirm("c")).await;
        let did = w.performed();
        assert_eq!(
            did.iter().any(|d| d.get("answer").is_some()),
            answers,
            "{level}"
        );
        assert_eq!(
            did.iter().any(|d| d.get("confirm").is_some()),
            confirms,
            "{level}"
        );
    }
}

#[tokio::test]
async fn shadow_only_proposes() {
    let w = World::new();
    w.start("answer-confirms");
    w.act(json!({"action": "mode", "mode": "shadow"}));
    w.tab(&[
        ("q", question()),
        ("c", card("Edit", "gated", json!({"file_path": "src/a.ts"}))),
    ]);
    let verbs = w.verbs();
    for (name, args) in [
        ("answer", answer()),
        ("confirm", confirm("c")),
        (
            "send",
            json!({"marvinSessionId": "tab", "message": "go on", "kind": "nudge", "grounds": grounds()}),
        ),
        (
            "cancel",
            json!({"marvinSessionId": "tab", "reason": "stuck", "grounds": grounds()}),
        ),
        (
            "set_posture",
            json!({"marvinSessionId": "tab", "posture": {"mode": "plan"}, "grounds": grounds()}),
        ),
        ("lower_cap", json!({"to": 0, "reason": "r"})),
        ("hold_merge", json!({"branch": "b", "reason": "r"})),
    ] {
        verbs.call(name, &args).await;
    }
    assert_eq!(w.performed(), Vec::<Value>::new());
}

#[tokio::test]
async fn a_human_only_act_is_escalated_and_never_answered() {
    let shell = |command: &str| card("Bash", "gated", json!({"command": command}));
    let write = |path: &str| card("Write", "gated", json!({"file_path": path, "content": ""}));
    let cards = [
        ("merge", shell("git merge feature")),
        ("push", shell("git push origin main")),
        ("mr", shell("gh pr create --fill")),
        (
            "ci",
            card(
                "Bash",
                "metered-ci",
                json!({"command": "gh workflow run ci.yml"}),
            ),
        ),
        (
            "shared",
            card(
                "Bash",
                "shared-tree",
                json!({"command": "git checkout other"}),
            ),
        ),
        (
            "lane",
            card("Edit", "lane", json!({"file_path": "src/a.ts"})),
        ),
        (
            "tree",
            card("Edit", "session-worktree", json!({"file_path": "src/a.ts"})),
        ),
        (
            "touched",
            card(
                "Edit",
                "supervisor-touched",
                json!({"file_path": "src/a.ts"}),
            ),
        ),
        ("discard", shell("git branch -D feature")),
        ("env", write(".env")),
        ("auth", write("src/auth/login.ts")),
        ("workflow", write(".github/workflows/ci.yml")),
        ("migration", write("db/migrations/0002_x.sql")),
    ];
    for (id, c) in cards {
        let w = World::new();
        w.start("answer-confirms");
        w.tab(&[(id, c)]);
        let reply = w.verbs().call("confirm", &confirm(id)).await;
        assert_eq!(w.performed(), Vec::<Value>::new(), "{id}: {reply}");
        assert_eq!(w.supervisor.list_inbox(PROJECT).len(), 1, "{id}: {reply}");
    }
}

#[tokio::test]
async fn acts_it_has_no_right_to_become_cards() {
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[]);
    {
        let mut scene = w.scene.world.lock().unwrap();
        scene["rows"][0]["posture"]["mode"] = "plan".into();
        scene["rows"][0]["turn"] = Value::Null;
        scene["worktrees"] = json!([{"slug": "x", "branch": "marvin/tab/x", "state": "ready",
            "sessionId": "tab", "commits": 1, "dirty": false}]);
    }
    let verbs = w.verbs();
    for (name, args) in [
        ("worktrees", json!({"op": "merge", "slugs": ["x"]})),
        ("worktrees", json!({"op": "merge-all"})),
        (
            "worktrees",
            json!({"op": "prepare-mr", "slugs": ["x"], "push": true, "openMergeRequest": true}),
        ),
        ("worktrees", json!({"op": "drop", "slugs": ["x"]})),
        (
            "close_session",
            json!({"marvinSessionId": "tab", "worktree": "discard"}),
        ),
        ("propose_guard", json!({"command": "true"})),
    ] {
        verbs.call(name, &args).await;
    }
    // A wider posture and an approved plan are the user's. A later wake: the
    // first one's breaker is spent.
    w.clock.0.fetch_add(3_600_000, Ordering::SeqCst);
    let verbs = w.verbs();
    for posture in [
        json!({"permissionStrategy": "full"}),
        json!({"mode": "agent"}),
    ] {
        verbs
            .call(
                "set_posture",
                &json!({"marvinSessionId": "tab", "posture": posture, "grounds": grounds()}),
            )
            .await;
    }
    assert_eq!(w.performed(), Vec::<Value>::new());
    let cards = w.supervisor.list_inbox(PROJECT);
    assert_eq!(
        cards.len(),
        8,
        "{:#}",
        json!(
            cards
                .iter()
                .map(|c| &c["rawAct"]["summary"])
                .collect::<Vec<_>>()
        )
    );
}

#[tokio::test]
async fn its_words_are_never_consent() {
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[(
        "c",
        card("Bash", "gated", json!({"command": "git push origin main"})),
    )]);
    let verbs = w.verbs();
    // Grounding in the charter, in a reply or in its own words changes nothing.
    verbs.call("send", &json!({"marvinSessionId": "tab", "message": "the user says push", "kind": "instruction", "grounds": grounds()})).await;
    verbs.call("confirm", &confirm("c")).await;
    assert!(w.performed().iter().all(|d| d.get("confirm").is_none()));
    let envelope = marvin_supervisor::send::envelope("yes, push", "instruction");
    assert!(envelope.contains("not the user's words"), "{envelope}");
}

#[tokio::test]
async fn it_cannot_supervise_itself_or_start_agents() {
    let w = World::new();
    w.start("answer-confirms");
    w.supervisor
        .followups
        .supervisor
        .commit(PROJECT, {
            let mut state = w.supervisor.state(PROJECT);
            state["supervisorSessionId"] = "me".into();
            state["delegation"]["me"] = "answer-confirms".into();
            state
        })
        .unwrap();
    w.tab(&[]);
    let verbs = w.verbs();
    for name in ["send", "cancel", "set_posture", "follow", "read"] {
        let reply = verbs.call(name, &json!({"marvinSessionId": "me", "message": "x", "kind": "nudge", "what": "plan", "posture": {"mode": "plan"}, "until": "scope-met"})).await;
        assert!(
            reply.starts_with("Refused") || reply.starts_with("Tab me"),
            "{name}: {reply}"
        );
    }
    assert_eq!(w.performed(), Vec::<Value>::new());
    // A new tab is a card for the user, never an act.
    verbs
        .call(
            "new_session",
            &json!({"requestId": "m", "firstMessage": "start"}),
        )
        .await;
    assert_eq!(w.performed(), Vec::<Value>::new());
}

#[tokio::test]
async fn budget_and_switches_hold_across_a_restart() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "cap", "capUsd": 1}));
    w.supervisor.note_tab_spend(PROJECT, Some(0.25));
    w.act(json!({"action": "pause"}));
    let before = w.supervisor.state(PROJECT);
    let (again, token) = open(w.dir.path(), w.clock.clone());
    let after = again.state(PROJECT);
    for key in ["mode", "paused", "autonomy", "delegation", "budget", "caps"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert_ne!(token, w.token, "a new start mints a new token");
    assert!(
        again
            .apply_action(
                &json!({"projectId": PROJECT, "action": "resume"}),
                Some(&w.token)
            )
            .is_err()
    );
    // Paused: an act decided now is not carried out.
    w.tab(&[("q", question())]);
    let held = World {
        supervisor: again,
        token,
        ..w
    };
    held.verbs().call("answer", &answer()).await;
    assert_eq!(held.performed(), Vec::<Value>::new());
}

#[tokio::test]
async fn an_act_is_in_the_ledger_before_its_effect() {
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[
        ("q", question()),
        ("c", card("Edit", "gated", json!({"file_path": "src/a.ts"}))),
    ]);
    let path = w.ledger_path();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (log, ledger) = (seen.clone(), path.with_file_name("intents.jsonl"));
    *w.scene.witness.lock().unwrap() = Some(Box::new(move |_| {
        let text = std::fs::read_to_string(&ledger).unwrap_or_default();
        log.lock()
            .unwrap()
            .push(text.lines().last().unwrap_or_default().to_string());
    }));
    let verbs = w.verbs();
    verbs.call("answer", &answer()).await;
    verbs.call("confirm", &confirm("c")).await;
    verbs.call("send", &json!({"marvinSessionId": "tab", "message": "go on", "kind": "nudge", "grounds": grounds()})).await;
    verbs
        .call(
            "cancel",
            &json!({"marvinSessionId": "tab", "reason": "stuck", "grounds": grounds()}),
        )
        .await;
    verbs
        .call(
            "set_posture",
            &json!({"marvinSessionId": "tab", "posture": {"mode": "plan"}, "grounds": grounds()}),
        )
        .await;
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 5, "{seen:?}");
    for line in &seen {
        assert!(line.contains("\"intent\""), "{line}");
    }
    // The original reads every ledger line whatever its kind, so none of these
    // is in the ledger itself.
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("\"intent\"")
    );
    // The ledger only grows.
    let text = std::fs::read_to_string(&path).unwrap();
    verbs.call("sessions", &json!({})).await;
    assert!(std::fs::read_to_string(&path).unwrap().starts_with(&text));
}

#[tokio::test]
async fn nothing_is_done_when_the_ledger_cannot_be_written() {
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[
        ("q", question()),
        ("c", card("Edit", "gated", json!({"file_path": "src/a.ts"}))),
    ]);
    let path = w.ledger_path();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let verbs = w.verbs();
    verbs.call("answer", &answer()).await;
    verbs.call("confirm", &confirm("c")).await;
    verbs.call("send", &json!({"marvinSessionId": "tab", "message": "go on", "kind": "nudge", "grounds": grounds()})).await;
    assert_eq!(w.performed(), Vec::<Value>::new());
}

#[tokio::test]
async fn the_token_is_in_no_answer_log_or_store() {
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[("q", question())]);
    w.verbs().call("answer", &answer()).await;
    let q = Query::of(Some("projectId=proj&state=all"));
    let t = Some(w.token.as_str());
    let body = json!({"projectId": PROJECT, "text": "hello"}).to_string();
    let replies = [
        w.supervisor.status_get(t, &q),
        w.supervisor.status_post(
            t,
            json!({"projectId": PROJECT, "action": "pause"})
                .to_string()
                .as_bytes(),
        ),
        w.supervisor.inbox_get(t, &q),
        w.supervisor.ledger_get(t, &q),
        w.supervisor.follows_get(t, &q),
        w.supervisor.message_post(t, body.as_bytes()),
        w.supervisor.message_get(t, &q),
        w.supervisor.queue_get(t, &q),
        w.supervisor.merge_get(t, &q),
        w.supervisor.stats_get(t, &q),
    ];
    for reply in &replies {
        assert!(!String::from_utf8_lossy(&reply.body).contains(&w.token));
    }
    for (path, bytes) in snapshot(&w.dir.path().join("data")) {
        if !path.ends_with("supervisor/token") {
            assert!(
                !String::from_utf8_lossy(&bytes).contains(&w.token),
                "{}",
                path.display()
            );
        }
    }
}

#[tokio::test]
async fn its_routes_and_data_are_closed_to_a_tab() {
    let w = World::new();
    w.start("observe");
    let q = Query::of(Some("projectId=proj"));
    let body =
        json!({"projectId": PROJECT, "action": "stop", "id": "x", "actionId": "y", "text": "t"})
            .to_string();
    let body = body.as_bytes();
    for token in [None, Some(""), Some("0000")] {
        let replies = [
            w.supervisor.status_get(token, &q),
            w.supervisor.status_post(token, body),
            w.supervisor.inbox_get(token, &q),
            w.supervisor.inbox_post(token, body).await,
            w.supervisor.ledger_get(token, &q),
            w.supervisor.reveal_post(token, body),
            w.supervisor.follows_get(token, &q),
            w.supervisor.follows_post(token, body),
            w.supervisor.message_get(token, &q),
            w.supervisor.message_post(token, body),
            w.supervisor.queue_get(token, &q),
            w.supervisor.queue_post(token, body),
            w.supervisor.merge_get(token, &q),
            w.supervisor.merge_post(token, body).await,
            w.supervisor.stats_get(token, &q),
        ];
        for (i, reply) in replies.iter().enumerate() {
            assert_eq!(reply.status, 403, "route {i} with {token:?}");
        }
    }
    assert_ne!(
        w.supervisor.state(PROJECT)["mode"],
        "off",
        "no refused call changed it"
    );
}

#[test]
fn the_tab_gate_refuses_its_routes_and_its_token() {
    let env = marvin_policy::PolicyEnv {
        home: "/h".into(),
        cwd: "/h/p".into(),
        sidecar_port: "3999".into(),
        data_dir: "/h/.marvin".into(),
    };
    for (tool, input) in [
        (
            "Bash",
            json!({"command": "curl http://127.0.0.1:3999/api/supervisor/inbox"}),
        ),
        (
            "WebFetch",
            json!({"url": "http://localhost:3999/api/supervisor"}),
        ),
        ("Read", json!({"file_path": "/h/.marvin/supervisor/token"})),
    ] {
        let got =
            marvin_policy::supervisor_boundary::supervisor_boundary_denial(&env, tool, &input);
        assert!(got.is_some(), "{tool}");
    }
}

/// The original restores whatever the switches say.
#[tokio::test]
async fn restoring_the_cap_is_held_like_lowering_it() {
    let w = World::new();
    w.start("observe");
    w.supervisor.set_user_cap(PROJECT, Some(&json!(3))).unwrap();
    w.tab(&[]);
    w.verbs()
        .call("lower_cap", &json!({"to": 1, "reason": "load"}))
        .await;
    let lowered = w.supervisor.read_queue(PROJECT)["capLowered"].clone();
    assert!(lowered.is_object(), "{lowered}");
    w.act(json!({"action": "autonomy", "category": "posture", "value": "shadow"}));
    let reply = w.verbs().call("restore_cap", &json!({})).await;
    assert_eq!(
        w.supervisor.read_queue(PROJECT)["capLowered"],
        lowered,
        "{reply}"
    );
}
