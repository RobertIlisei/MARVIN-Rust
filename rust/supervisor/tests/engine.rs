//! The supervisor on a real engine: the runner, the stand-in program in place
//! of the model, and throw-away repositories. A push target is a bare
//! repository in the temp folder, and nothing pushes to it.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use engine_world::*;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_claude::PermissionResult;
use marvin_followups::clock::SystemClock;
use marvin_sessions::meta::{self};
use marvin_supervisor::Loop;
use marvin_turns::answer::Hand;
use marvin_turns::confirms::Rule;
use serde_json::{Value, json};

/// The whole road a user can send work down: a queue approved once, a tab
/// opened in a fresh worktree, its branch merged behind the user's gate, the
/// tab closed with its branch kept. Nothing leaves the machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_queue_is_opened_merged_and_never_pushed() {
    let w = World::new(scripts(json!([
        tab_script(),
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing to do."}, {"result": {}}]},
    ])));
    w.tab("seed", "auto");
    w.start_supervisor(json!({}));

    // The merge is the user's to authorise.
    let proposal = json!({"projectId": PROJECT, "action": "propose", "target": "main",
        "gate": "test -f widget.txt", "validForHours": 2});
    let reply = w
        .supervisor
        .merge_post(Some(&w.token), Hand::User, proposal.to_string().as_bytes())
        .await;
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    w.approve("queue").await;
    assert!(w.supervisor.active_authorisation(PROJECT).is_some());

    // The queue: the supervisor proposes, the user approves.
    let verbs = w.verbs();
    let said = verbs
        .call(
            "propose_queue",
            &json!({"entries": [{"id": "one", "title": "Widget", "brief": BRIEF}]}),
        )
        .await;
    assert!(
        w.metas().len() == 1,
        "nothing opens before the click: {said}"
    );
    w.state_edit(|s| s["caps"]["idleMs"] = 300.into());
    w.approve("queue").await;

    // Met its scope and idle: closing it is proposed, never done unasked.
    w.until("a card to close it", || {
        w.supervisor
            .open_inbox(PROJECT)
            .iter()
            .any(|i| i["kind"] == "scope")
    })
    .await;
    assert!(w.metas().iter().all(|m| m.get("closedAt").is_none()));
    assert!(
        !git(&w.repo(), &["log", "--format=%s", "main"]).contains("standing merge"),
        "an open tab's branch is not merged"
    );
    w.approve("scope").await;

    let main = || git(&w.repo(), &["log", "--format=%s", "main"]);
    w.until("the branch reaches main", || {
        main().contains("standing merge")
    })
    .await;
    w.until("the pass says so", || w.says("merge.merged", "merged") == 1)
        .await;

    let opened: Vec<meta::Meta> = w
        .metas()
        .into_iter()
        .filter(|m| m.get("marvinSessionId") != Some(&json!("seed")))
        .collect();
    assert_eq!(opened.len(), 1, "one entry, one tab");
    let tab = &opened[0];
    assert_eq!(tab["tree"]["mode"], "worktree", "a fresh worktree");
    assert_eq!(
        tab["posture"]["permissionStrategy"], "auto",
        "no wider than shown"
    );
    assert!(tab.get("closedAt").is_some(), "closed: {tab:?}");
    let branch = tab["tree"]["branch"].as_str().unwrap();
    assert!(
        !git(&w.repo(), &["rev-parse", branch]).is_empty(),
        "branch kept"
    );
    assert!(
        w.repo().join("widget.txt").is_file(),
        "the checkout was forwarded"
    );
    assert_eq!(
        git(&w.ground.root.join("remote.git"), &["for-each-ref"]),
        "",
        "nothing was pushed"
    );
    assert_eq!(w.says("queue.opened", ""), 1);
}

/// The merge stops at the first conflict, resolves nothing and moves nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_standing_merge_stops_at_a_conflict() {
    let w = World::new(scripts(json!([
        {"name": "told", "match": "conflicts with main", "steps": [{"say": "Noted."}, {"result": {}}]},
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    let repo = w.repo();
    for (n, name) in ["first", "second"].iter().enumerate() {
        let made = w
            .followups
            .trees
            .create_prepared_session_worktree(&repo.display().to_string(), name, None, false)
            .await
            .unwrap();
        let tree = PathBuf::from(&made.record["path"].as_str().unwrap());
        std::fs::write(tree.join("readme.txt"), format!("{name} {n}\n")).unwrap();
        git(&tree, &["commit", "-qam", name]);
        let patch = [
            (
                "tree",
                Some(json!({"mode": "worktree", "path": tree, "branch": made.record["branch"]})),
            ),
            ("scopeMetAt", Some(json!("2026-01-01T00:00:00.000Z"))),
        ];
        w.tab_with(name, "auto", &patch);
        let body = json!({"projectId": PROJECT, "marvinSessionId": name, "worktree": "keep"});
        let reply = w.supervisor.close_tab(body.to_string().as_bytes()).await;
        assert_eq!(
            reply.status,
            200,
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
    }
    std::fs::write(repo.join("readme.txt"), "main moved\n").unwrap();
    git(&repo, &["commit", "-qam", "main moved"]);
    let before = git(&repo, &["rev-parse", "main"]);
    let proposal = json!({"projectId": PROJECT, "action": "propose", "target": "main",
        "gate": "true", "validForHours": 2});
    w.supervisor
        .merge_post(Some(&w.token), Hand::User, proposal.to_string().as_bytes())
        .await;
    w.approve("queue").await;
    w.until("a conflict is reported", || {
        w.says("merge.skipped", "conflict") >= 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        git(&repo, &["rev-parse", "main"]),
        before,
        "main is untouched"
    );
    assert_eq!(w.says("merge.gate", ""), 0, "no gate run was spent");
    assert_eq!(
        git(&repo, &["status", "--porcelain", "--untracked-files=no"]),
        ""
    );
    assert_eq!(
        git(&w.ground.root.join("remote.git"), &["for-each-ref"]),
        ""
    );
}

/// A question wakes the supervisor, which answers through the verb, and the
/// tab's turn goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_question_wakes_it_and_the_answer_reaches_the_tab() {
    let w = World::new(scripts(json!([asking_tab(), answering_wake(true)])));
    delegated(&w);
    w.turn("tab", "choose the database");
    w.until("the tab goes on", || {
        w.says("answer", "") >= 1 && w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    w.until("the wake ends", || {
        w.supervisor.state(PROJECT)["lastWake"]["outcome"] == "ok"
    })
    .await;
    let log = w.log();
    let start = log
        .iter()
        .find(|e| e["verb"] == "start" && !e["wakeId"].is_null());
    assert_eq!(start.unwrap()["triggers"], json!(["question"]));
    assert_eq!(log.last().unwrap()["triggers"], Value::Null);
    let meta = &w.metas()[0];
    assert!(meta.get("supervisorTouched").is_none() || meta["supervisorTouched"] != false);
    let session = w.supervisor.state(PROJECT)["supervisorSessionId"].clone();
    assert!(
        w.metas().iter().all(|m| m["marvinSessionId"] != session),
        "its own session is never a tab"
    );
    assert!(
        w.supervisor.state(PROJECT)["spend"]["usd"]
            .as_f64()
            .unwrap()
            > 0.0
    );
}

/// A call that does not come from the in-process server is refused, and the
/// third one pauses the supervisor.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_provenance_refusals_pause_it() {
    let w = World::new(scripts(json!([asking_tab(), answering_wake(false)])));
    delegated(&w);
    w.turn("tab", "choose the database");
    w.until("it pauses", || {
        w.supervisor.state(PROJECT)["paused"] == true
    })
    .await;
    assert_eq!(w.supervisor.state(PROJECT)["pause"]["reason"], "refusals");
    assert_eq!(w.says("answer", ""), 0, "nothing was answered");
    let refused = w
        .ledger()
        .iter()
        .filter(|l| {
            l["reason"]
                .as_str()
                .is_some_and(|r| r.starts_with("provenance:"))
        })
        .count();
    assert_eq!(refused, 3);
    w.until("the card is there", || {
        w.supervisor
            .open_inbox(PROJECT)
            .iter()
            .any(|i| i["kind"] == "guardrail")
    })
    .await;
}

/// A call that does not say where its server comes from is refused as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_whose_source_is_not_said_is_refused() {
    for (server, got) in [
        (Value::Null, "no provenance"),
        (json!({"name": "marvin-supervise"}), "source \"\""),
    ] {
        let mut wake = answering_wake(false);
        for step in wake["steps"].as_array_mut().unwrap() {
            if step.get("mcp_server").is_some() {
                step["mcp_server"] = server.clone();
            }
        }
        let w = World::new(scripts(json!([asking_tab(), wake])));
        delegated(&w);
        w.turn("tab", "choose the database");
        let refused = || {
            let said = format!(
                "provenance: marvin-supervise is admitted only from the in-process server (got {got})"
            );
            w.ledger()
                .iter()
                .filter(|l| l["reason"] == said.as_str())
                .count()
        };
        w.until("the calls are refused", || refused() == 3).await;
        assert_eq!(w.says("answer", ""), 0, "nothing was answered");
    }
}

/// Off, paused, over budget or not delegated: a question wakes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_wakes_while_it_may_not() {
    for case in ["off", "paused", "budget", "not delegated"] {
        let w = World::new(scripts(json!([asking_tab(), answering_wake(true)])));
        delegated(&w);
        match case {
            "off" => w.state_edit(|s| s["mode"] = "off".into()),
            "paused" => w.state_edit(|s| s["paused"] = true.into()),
            "budget" => {
                let today = marvin_base::js::now_iso()[..10].to_string();
                w.state_edit(|s| s["spend"] = json!({"day": today, "usd": 1000.0, "tabUsd": 0}));
            }
            _ => w.state_edit(|s| s["delegation"] = json!({})),
        }
        w.turn("tab", "choose the database");
        w.until("the tab asks", || {
            w.engine
                .turns
                .live_in(PROJECT)
                .iter()
                .any(|t| !w.engine.confirms.open(&t.turn).is_empty())
        })
        .await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(w.says("answer", ""), 0, "{case}\n{}", w.dump());
        let programs = std::fs::read_dir(w.ground.root.join("log"))
            .unwrap()
            .count();
        assert_eq!(programs, 1, "{case}: only the tab's program ran");
        if case == "budget" {
            assert_eq!(w.supervisor.state(PROJECT)["paused"], true);
        }
    }
}

/// A burst of questions gives one wake at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wakes_do_not_race() {
    let slow = json!({"name": "wake", "match": "# Wake —", "steps": [
        {"sleep_ms": 500}, {"say": "Done."}, {"result": {}}]});
    let w = World::new(scripts(json!([asking_tab(), slow])));
    delegated(&w);
    w.turn("tab", "choose the database");
    w.until("the wake runs", || {
        !w.supervisor_snapshot()["currentWake"].is_null()
    })
    .await;
    for _ in 0..5 {
        w.runtime.control(PROJECT, "wakeNow");
    }
    let mut most = 0;
    for _ in 0..30 {
        most = most.max(
            w.ledger()
                .iter()
                .filter(|l| l["kind"] == "wake" && l["verb"] == "start")
                .count()
                .saturating_sub(
                    w.ledger()
                        .iter()
                        .filter(|l| l["kind"] == "wake" && l["verb"] == "end")
                        .count(),
                ),
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(most <= 1, "{}", w.dump());
}

/// `send`, `integrate` and `close_tab` against the engine: nothing happens
/// before the user's click, and each click does that one thing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_user_clicks_is_done_on_the_engine() {
    let w = World::new(scripts(json!([
        {"name": "sent", "match": "carry on with the second part", "steps": [
            // The push target is the empty bare repository beside the project.
            {"tool": "Bash", "id": "p1", "input": {"command": "git push -q origin main"}},
            {"say": "On it."}, {"result": {}}]},
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.tab("tab", "full");
    w.start_supervisor(json!({"charter": CHARTER,
        "delegations": [{"sessionId": "tab", "level": "answer-questions"}]}));
    let repo = w.repo();
    let (merged, _) = finished_tab(&w, "first").await;
    close_tab(&w, "first").await;
    let (_, open_tree) = finished_tab(&w, "second").await;
    let main = git(&repo, &["rev-parse", "main"]);
    let verbs = w.verbs();

    // send: shadow records it; only the user's category switch lets it go.
    let nudge = json!({"marvinSessionId": "tab", "message": "carry on with the second part",
        "kind": "nudge", "grounds": cited()});
    let said = verbs.call("send", &nudge).await;
    assert_eq!(
        std::fs::read_dir(w.ground.root.join("log"))
            .unwrap()
            .count(),
        0,
        "{said}"
    );
    w.state_edit(|s| s["autonomy"]["nudges"] = "autonomous".into());
    let mut again = nudge.clone();
    again["message"] = "carry on with the second part now".into();
    verbs.call("send", &again).await;
    // The turn it steered asks the user, in `full` too.
    let card = || {
        let turn = w.engine.turns.live_in(PROJECT).into_iter().next()?;
        let open = w.engine.confirms.open(&turn.turn);
        let card = open.first()?;
        Some((turn.turn.clone(), card.tool_use.clone()))
    };
    w.until("a card for the push", || card().is_some()).await;
    let (turn, tool_use) = card().unwrap();
    let rule = w.engine.confirms.raised(&turn, &tool_use).unwrap().1;
    assert_eq!(rule, Some(Rule::SupervisorTouched));
    assert!(w.engine.is_user_only_confirm(&turn, &tool_use));
    assert!(w.engine.confirms.resolve(
        &turn,
        &tool_use,
        PermissionResult::Deny {
            message: "no".into(),
            interrupt: false,
        }
    ));
    let said_in_tab = || {
        std::fs::read_to_string(w.engine.data.session_file(PROJECT, "tab").unwrap())
            .unwrap_or_default()
    };
    w.until("the tab's turn ran", || {
        said_in_tab().contains("On it.") && w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    assert!(said_in_tab().contains("\"author\":\"supervisor\""));

    // integrate
    let said = verbs
        .call("worktrees", &json!({"op": "merge-all", "grounds": cited()}))
        .await;
    assert_eq!(git(&repo, &["rev-parse", "main"]), main, "{said}");
    w.approve("integration").await;
    assert!(git(&repo, &["branch", "--contains", &merged]).contains("main"));
    assert!(
        !repo.join("second.txt").exists(),
        "an open tab's branch stays out"
    );

    // close_tab, keeping or discarding only as asked
    w.state_edit(|s| s["delegation"]["second"] = "answer-questions".into());
    let said = verbs
        .call(
            "close_session",
            &json!({"marvinSessionId": "second", "worktree": "discard", "grounds": cited()}),
        )
        .await;
    assert!(
        open_tree.join("second.txt").is_file(),
        "nothing is discarded unasked: {said}"
    );
    assert!(w.supervisor.state(PROJECT)["mode"] != "off");
    w.approve("discard").await;
    assert!(!open_tree.exists(), "the user chose to discard it");
    assert_eq!(
        git(&w.ground.root.join("remote.git"), &["for-each-ref"]),
        ""
    );
}

/// The supervisor's own turn has its verbs and the read-only graph. What the
/// model asks for beyond them is refused, and nothing happens.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn its_turn_has_no_write_tool_no_shell_and_no_subagent() {
    let trying = json!({"name": "wake", "match": "# Wake —", "steps": [
        {"tool": "Write", "id": "x1", "input": {"file_path": "$CWD/from-supervisor.txt", "content": "x"}},
        {"tool": "Bash", "id": "x2", "input": {"command": "touch from-supervisor.txt"}},
        {"tool": "Agent", "id": "x3", "input": {"subagent_type": "scout", "prompt": "look"}},
        {"tool": "TodoWrite", "id": "x4", "input": {"todos": []}},
        {"say": "Done."}, {"result": {}}]});
    let w = World::new(scripts(json!([asking_tab(), trying])));
    delegated(&w);
    w.turn("tab", "choose the database");
    w.until("the wake ends", || {
        w.supervisor.state(PROJECT)["lastWake"]["outcome"] == "ok"
    })
    .await;
    assert!(!w.repo().join("from-supervisor.txt").exists());
    // The stand-in names a log after the first script that matches.
    let log = std::fs::read_dir(w.ground.root.join("log"))
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|l| l.contains("\"marvin-supervise\""))
        .unwrap();
    assert!(!log.contains("\"ev\":\"effect\""), "{}", w.dump());
    let first: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    let argv = first["argv"].to_string();
    assert!(
        argv.contains(
            "--disallowedTools=Edit,Write,NotebookEdit,Bash,WebFetch,WebSearch,Task,Agent,TodoWrite"
        ),
        "{argv}"
    );
    // ADR-0127: a folder search names no file, so the program leaves the secret
    // ones out, and an `@path` in the packet attaches nothing.
    assert!(
        argv.contains("Read(**/.env)") && argv.contains("Read(**/*.key)"),
        "{argv}"
    );
    assert!(
        argv.contains(r#"\"crossSessionInbound\":\"refuse\""#),
        "{argv}"
    );
    assert!(
        log.contains("\\\"client_composed\\\":true") || log.contains("\"client_composed\":true"),
        "{log}"
    );
    assert!(log.contains("\"sdkMcpServers\":[\"marvin-supervise\",\"marvin-graph\"]"));
}

/// What was spent today still holds after a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_budget_holds_across_a_restart() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let today = marvin_base::js::now_iso()[..10].to_string();
    w.state_edit(|s| s["spend"] = json!({"day": today, "usd": 1000.0, "tabUsd": 0}));
    let data = DataDir(w.ground.root.join("data"));
    let next =
        marvin_followups::supervisor::state::SupervisorState::new(data, Arc::new(SystemClock));
    next.boot(&w.followups.ledger).unwrap();
    assert!(w.supervisor.over_budget(&next.get(PROJECT)));
}

/// Claude reports what its session cost so far. Each wake counts its own part
/// of it, a new session counts from nothing, and a wake that failed counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_wake_costs_its_own_part_of_the_sessions_total() {
    let wake = |errand: &str, result: Value| {
        json!({"name": errand, "match": errand, "steps": [
            supervise(errand, "reply", json!({"text": "Done."}), true),
            {"result": result},
        ]})
    };
    let cost = |total: f64| json!({"total_cost_usd": total});
    let mut failed = cost(0.375);
    failed["subtype"] = "error_during_execution".into();
    let w = World::new(scripts(json!([
        wake("the first errand", cost(0.25)),
        wake("the second errand", cost(0.75)),
        wake("the third errand", cost(0.125)),
        wake("the fourth errand", failed),
    ])));
    w.start_supervisor(json!({}));
    let ends = || -> Vec<Value> {
        w.ledger()
            .iter()
            .filter(|l| l["kind"] == "wake" && l["verb"] == "end")
            .map(|l| l["costUsd"].clone())
            .collect()
    };
    let errands = ["first", "second", "third", "fourth"];
    for (n, errand) in errands.iter().enumerate() {
        if *errand == "third" {
            // Another personality is another session.
            let body =
                json!({"projectId": PROJECT, "action": "personality", "personality": "neutral"});
            w.supervisor.apply_action(&body, Some(&w.token)).unwrap();
        }
        let body = json!({"projectId": PROJECT, "text": format!("the {errand} errand")});
        let sent =
            w.supervisor
                .message_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
        assert_eq!(sent.status, 200);
        w.until("the wake ends", || ends().len() > n).await;
    }
    assert_eq!(ends()[..4], [0.25, 0.5, 0.125, 0.25].map(Value::from));
    let spend = w.supervisor.state(PROJECT)["spend"].clone();
    assert_eq!(spend["ownUsd"].as_f64(), Some(1.125), "{spend}");
    assert_eq!(spend["conversationUsd"].as_f64(), Some(1.125), "{spend}");
}

/// An entry says it was opening, and no start is recorded for it: it is shown
/// as interrupted and is never opened a second time by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_opening_is_not_repeated() {
    let w = World::new(scripts(json!([
        {"name": "tab", "match": BRIEF, "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.tab("seed", "auto");
    w.start_supervisor(json!({}));
    let verbs = w.verbs();
    verbs
        .call(
            "propose_queue",
            &json!({"entries": [{"id": "one", "title": "Widget", "brief": BRIEF}]}),
        )
        .await;
    w.approve("queue").await;
    let entry = || w.supervisor.queue_view(PROJECT)["entries"][0].clone();
    // The approval began a pass of its own: the file is edited after it.
    w.until("the approved entry is opened and nothing runs", || {
        entry()["status"] == "opened"
            && w.runtime.running(PROJECT).is_empty()
            && w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    w.runtime.stop();
    let path = w
        .ground
        .root
        .join(format!("data/supervisor/{PROJECT}/queue.json"));
    let mut queue: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    queue["entries"][0]["status"] = "opening".into();
    queue["entries"][0]["openedSessionId"] = Value::Null;
    // Another approval, so another start: one that has no record.
    queue["entries"][0]["approvedAt"] = marvin_base::js::iso(w.supervisor.now_ms() + 1).into();
    std::fs::write(&path, queue.to_string()).unwrap();
    let before = w.metas().len();
    let pass = w.supervisor.open_queued(PROJECT);
    let opened = tokio::time::timeout(Duration::from_secs(40), pass)
        .await
        .expect("the pass ends");
    assert!(opened.is_empty(), "{opened:?}");
    assert_eq!(w.metas().len(), before);
    assert_eq!(entry()["status"], "failed", "{}", entry());
    assert_eq!(entry()["blocked"]["code"], "interrupted", "{}", entry());
}

/// m7-cards: "is retried with backoff until it is answered", "a killed wake is
/// not retried on its own".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unanswered_message_waits_for_a_retry_until_it_is_killed() {
    let w = World::new(scripts(json!([
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    let body = json!({"projectId": PROJECT, "text": "how far are the tabs?"});
    let reply = w
        .supervisor
        .message_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    w.until("a retry is scheduled", || {
        w.supervisor_snapshot()["messageRetry"]["state"] == "retrying"
    })
    .await;
    let retry = w.supervisor_snapshot()["messageRetry"].clone();
    assert_eq!(retry["attempts"], 1);
    assert!(retry["nextRetryAt"].is_string());
    let kill = json!({"projectId": PROJECT, "action": "kill"});
    w.supervisor.apply_action(&kill, Some(&w.token)).unwrap();
    assert!(w.supervisor_snapshot()["messageRetry"].is_null());
    assert_eq!(w.supervisor_snapshot()["queuedEvents"], 0);
}
