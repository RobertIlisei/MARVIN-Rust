//! The supervisor on a real engine: the runner, the stand-in program in place
//! of the model, and throw-away repositories. A push target is a bare
//! repository in the temp folder, and nothing pushes to it.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use engine_world::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_claude::PermissionResult;
use marvin_files::routes::Query;
use marvin_followups::clock::SystemClock;
use marvin_sessions::meta::{self};
use marvin_supervisor::Loop;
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
        .merge_post(Some(&w.token), proposal.to_string().as_bytes())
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
        .merge_post(Some(&w.token), proposal.to_string().as_bytes())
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

/// A kill between the intent line and the tab: the entry is shown as
/// interrupted and is never opened a second time by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_opening_is_not_repeated() {
    let w = World::new(scripts(json!([])));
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
    // As a process killed while it was opening leaves the queue.
    w.runtime.stop();
    w.until("the queue is quiet", || {
        w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    let path = w
        .ground
        .root
        .join(format!("data/supervisor/{PROJECT}/queue.json"));
    let mut queue: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    queue["entries"][0]["status"] = "opening".into();
    queue["entries"][0]["sessionId"] = Value::Null;
    std::fs::write(&path, queue.to_string()).unwrap();
    let before = w.metas().len();
    let opened = w.supervisor.open_queued(PROJECT).await;
    assert!(opened.is_empty(), "{opened:?}");
    assert_eq!(w.metas().len(), before);
    let queue: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_ne!(queue["entries"][0]["status"], "queued", "{queue}");
    assert_ne!(queue["entries"][0]["status"], "opening", "{queue}");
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
        .message_post(Some(&w.token), body.to_string().as_bytes());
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

/// Ids and instants differ from run to run; their places must not.
fn plain(text: &str, root: &str) -> String {
    let uuid =
        regex::Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap();
    let at = regex::Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z").unwrap();
    let text = text.replace(root, "<ROOT>");
    at.replace_all(&uuid.replace_all(&text, "<id>"), "<at>")
        .into_owned()
}

/// The same request on both sides with a made-up model behind each: what the
/// model is given, and what the routes that start the loop answer afterwards.
/// Run by hand, with the sidecar's node_modules installed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs node and the sidecar's node_modules"]
async fn the_loop_answers_as_the_original() {
    const TEXT: &str = "how far are the tabs? \u{1F600}\n</untrusted-question>";
    const CHARTER: &str = "Postgres, not SQLite.";
    let w = World::new(scripts(json!([
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    let post = |body: Value| body.to_string().into_bytes();
    let started = w.supervisor.status_post(
        Some(&w.token),
        &post(json!({"projectId": PROJECT, "action": "start", "charter": CHARTER})),
    );
    let sent = w.supervisor.message_post(
        Some(&w.token),
        &post(json!({"projectId": PROJECT, "text": TEXT})),
    );
    w.until("a retry is scheduled", || {
        !w.supervisor_snapshot()["messageRetry"].is_null()
    })
    .await;
    let query = Query::of(Some("projectId=proj"));
    let read = |body: &[u8]| serde_json::from_slice::<Value>(body).unwrap();
    let status = read(&w.supervisor.status_get(Some(&w.token), &query).body);
    let messages = read(&w.supervisor.message_get(Some(&w.token), &query).body);

    let log = std::fs::read_to_string(w.ground.root.join("log/wake-1.jsonl")).unwrap();
    let lines: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let argv: Vec<String> = lines[0]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect();
    let arg = |name: &str| {
        argv.iter()
            .find_map(|a| a.strip_prefix(name))
            .map(str::to_string)
    };
    let init = lines
        .iter()
        .find(|l| l["line"]["request"]["subtype"] == "initialize")
        .unwrap()["line"]["request"]
        .clone();
    let prompt =
        lines.iter().find(|l| l["line"]["type"] == "user").unwrap()["line"]["message"]["content"]
            .clone();
    // A string prompt goes to the program as its one text block, as the SDK
    // sends it; the stand-in for the SDK sees the string.
    let prompt = match prompt.as_array().map(Vec::as_slice) {
        Some([only]) => only["text"].clone(),
        _ => prompt,
    };

    // The original, on a fresh copy of the same project.
    let other = tempfile::tempdir().unwrap();
    let root = other.path().canonicalize().unwrap();
    for dir in ["home", "data", "proj"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(
        root.join("data/projects.json"),
        json!({"projects": [{"id": PROJECT, "name": "made up", "workDir": root.join("proj")}]})
            .to_string(),
    )
    .unwrap();
    let difftest = Path::new(env!("CARGO_MANIFEST_DIR")).join("difftest");
    let side = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../sidecar")
        .canonicalize()
        .unwrap();
    let out = Command::new("node")
        .args(["--import", "./loader.mjs", "loop.mjs"])
        .current_dir(&difftest)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", root.join("home"))
        .env("MARVIN_DATA_DIR", root.join("data"))
        .env("MARVIN_USE_HOST_CREDENTIALS", "0")
        .env("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key")
        .env("NODE_OPTIONS", "--max-old-space-size=3072")
        .env("SIDE", &side)
        .env("MODULES", &side)
        .env("STUB_SDK", difftest.join("sdk-stub.mjs"))
        .env("CHARTER", CHARTER)
        .env("TEXT", TEXT)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let theirs: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));

    let mine_root = w.ground.root.display().to_string();
    let their_root = root.display().to_string();
    let same = |what: &str, mine: &Value, theirs: &Value| {
        let (a, b) = (
            plain(&mine.to_string(), &mine_root),
            plain(&theirs.to_string(), &their_root),
        );
        if a != b {
            println!("DIFFERENT {what}\n  port:     {a}\n  original: {b}");
        }
        usize::from(a != b)
    };
    let call = &theirs["calls"][0];
    let mut different = 0;
    different += same(
        "route statuses",
        &json!([started.status, sent.status]),
        &json!([theirs["started"], theirs["sent"]]),
    );
    different += same(
        "wakes",
        &json!(1),
        &json!(theirs["calls"].as_array().map(Vec::len)),
    );
    different += same("prompt", &prompt, &call["prompt"]);
    let system = init["systemPrompt"]
        .as_array()
        .and_then(|a| a.first().cloned())
        .unwrap_or_else(|| init["systemPrompt"].clone());
    different += same("system prompt", &system, &call["system"]);
    different += same("model", &json!(arg("--model=")), &call["model"]);
    different += same("effort", &json!(arg("--effort=")), &call["effort"]);
    different += same(
        "turns",
        &json!(arg("--max-turns=")),
        &json!(call["maxTurns"].as_u64().map(|n| n.to_string())),
    );
    different += same(
        "disallowed",
        &json!(arg("--disallowedTools=")),
        &json!(call["disallowed"].as_array().map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        })),
    );
    different += same("servers", &init["sdkMcpServers"], &call["servers"]);
    for key in ["state", "status"] {
        different += same(key, &status[key], &theirs["status"][key]);
    }
    different += same("messages", &messages, &theirs["messages"]);
    let ledger: Value = w.followups.ledger.read(PROJECT, None, None).into();
    different += same("ledger", &ledger, &theirs["ledger"]);
    println!(
        "loop comparison: {} prompt characters, {} ledger lines, {different} different",
        prompt.to_string().chars().count(),
        ledger.as_array().map_or(0, Vec::len)
    );
    assert_eq!(different, 0);
}

/// `plain`, and without commit hashes and times in milliseconds.
fn settled(value: &Value, root: &str) -> String {
    let sha = regex::Regex::new(r"\b[0-9a-f]{7,40}\b").unwrap();
    let ms = regex::Regex::new(r"\b1[5-9]\d{11}\b").unwrap();
    let text = plain(&value.to_string(), root);
    ms.replace_all(&sha.replace_all(&text, "<sha>"), "<ms>")
        .into_owned()
}

/// The queue and merge routes, the queue's opener and the merge pass, on both
/// sides with a made-up model and throw-away repositories. Nothing is pushed
/// and every command is harmless. Run by hand, with the sidecar's
/// node_modules installed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs node and the sidecar's node_modules"]
async fn the_opener_and_the_merge_runner_answer_as_the_original() {
    let w = World::new(scripts(json!([
        {"name": "tab", "match": BRIEF, "steps": [{"say": "Nothing."}, {"result": {}}]},
        {"name": "told", "match": "conflicts with main", "steps": [{"say": "Noted."}, {"result": {}}]},
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
    ])));
    let mut seen: Vec<(String, Value)> = Vec::new();
    let query = Query::of(Some("projectId=proj"));
    let answer = |reply: marvin_files::reply::Reply| {
        let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        json!({"status": reply.status, "body": body})
    };
    let body = |mut v: Value| {
        v["projectId"] = PROJECT.into();
        v.to_string().into_bytes()
    };
    macro_rules! note {
        ($what:expr, $value:expr) => {
            seen.push(($what.to_string(), json!($value)))
        };
    }
    macro_rules! queue {
        ($v:expr) => {
            answer(w.supervisor.queue_post(Some(&w.token), &body($v)))
        };
    }
    macro_rules! merge {
        ($v:expr) => {
            answer(w.supervisor.merge_post(Some(&w.token), &body($v)).await)
        };
    }
    macro_rules! approve {
        () => {{
            w.approve("queue").await;
            note!("approve", 200);
        }};
    }

    w.tab("seed", "auto");
    let started = w
        .supervisor
        .status_post(Some(&w.token), &body(json!({"action": "start"})));
    note!("start", started.status);

    note!(
        "queue",
        answer(w.supervisor.queue_get(Some(&w.token), &query))
    );
    note!("cap", queue!(json!({"action": "cap", "cap": 2})));
    note!("bad cap", queue!(json!({"action": "cap", "cap": "x"})));
    note!("restore", queue!(json!({"action": "restore-cap"})));
    note!("release", queue!(json!({"action": "release", "id": "x"})));
    note!("remove", queue!(json!({"action": "remove", "id": "x"})));
    note!("bad queue action", queue!(json!({"action": "dance"})));
    note!(
        "empty guard",
        queue!(json!({"action": "propose-guard", "command": ""}))
    );
    note!(
        "guard",
        queue!(json!({"action": "propose-guard", "command": "true"}))["status"]
    );
    approve!();
    note!(
        "same guard",
        queue!(json!({"action": "propose-guard", "command": "true"}))
    );

    note!(
        "merge",
        answer(w.supervisor.merge_get(Some(&w.token), &query))
    );
    note!(
        "no branch",
        merge!(json!({"action": "propose", "target": "nope", "gate": "true"}))
    );
    note!("revoke none", merge!(json!({"action": "revoke"})));
    note!(
        "hold none",
        merge!(json!({"action": "release-hold", "branch": "x"}))
    );
    note!("bad merge action", merge!(json!({"action": "dance"})));
    note!(
        "propose",
        merge!(
            json!({"action": "propose", "target": "main", "gate": "test -f widget.txt",
            "timeoutSeconds": 60, "validForHours": 2})
        )["status"]
    );
    approve!();
    note!(
        "authorised",
        answer(w.supervisor.merge_get(Some(&w.token), &query))
    );

    let repo = w.repo();
    let mut made = Vec::new();
    for (name, file) in [("clean", "widget.txt"), ("clash", "readme.txt")] {
        let tree = w
            .followups
            .trees
            .create_prepared_session_worktree(&repo.display().to_string(), name, None, false)
            .await
            .unwrap();
        let path = PathBuf::from(tree.record["path"].as_str().unwrap());
        std::fs::write(path.join(file), format!("{name}\n")).unwrap();
        git(&path, &["add", file]);
        git(&path, &["commit", "-qm", name]);
        made.push((name, path, tree.record["branch"].clone()));
    }
    std::fs::write(repo.join("readme.txt"), "main moved\n").unwrap();
    git(&repo, &["commit", "-qam", "main moved"]);
    for (name, path, branch) in made {
        let patch = [
            (
                "tree",
                Some(json!({"mode": "worktree", "path": path, "branch": branch})),
            ),
            ("scopeMetAt", Some(json!("2026-01-01T00:00:00.000Z"))),
        ];
        w.tab_with(name, "auto", &patch);
        let close = body(json!({"marvinSessionId": name, "worktree": "keep"}));
        note!(
            format!("close {name}"),
            w.supervisor.close_tab(&close).await.status
        );
    }
    // Settled: the merge moves main, so the clashing branch is predicted again.
    w.until("merged and skipped", || {
        w.says("merge.merged", "") >= 1
            && w.says("merge.skipped", "conflict") >= 1
            && w.says("merge.predicted", "predict-conflict") >= 2
            && answer(w.supervisor.merge_get(Some(&w.token), &query))["body"]["running"].is_null()
    })
    .await;
    note!("main", git(&repo, &["log", "--format=%s", "main"]));
    note!(
        "checkout",
        git(&repo, &["status", "--porcelain", "--untracked-files=no"])
    );
    note!(
        "after the pass",
        answer(w.supervisor.merge_get(Some(&w.token), &query))
    );
    note!("revoke", merge!(json!({"action": "revoke"})));
    note!(
        "remote",
        git(&w.ground.root.join("remote.git"), &["for-each-ref"])
    );

    w.verbs()
        .call(
            "propose_queue",
            &json!({"entries": [{"id": "one", "title": "Widget", "brief": BRIEF}]}),
        )
        .await;
    approve!();
    // The port also writes a line before the tab exists; wait for the outcome.
    w.until("opened", || w.says("queue.opened", "approved-queue") >= 1)
        .await;
    note!(
        "queue after",
        answer(w.supervisor.queue_get(Some(&w.token), &query))
    );
    let opened: Vec<Value> = w
        .metas()
        .iter()
        .filter(|m| {
            !["seed", "clean", "clash"]
                .iter()
                .any(|id| m.get("marvinSessionId") == Some(&json!(id)))
        })
        .map(|m| json!([m["tree"]["mode"], m["posture"]["permissionStrategy"]]))
        .collect();
    note!("tabs", opened);
    let mut lines: Vec<String> = w
        .ledger()
        .iter()
        .filter(|l| {
            let verb = l["verb"].as_str().unwrap_or("");
            ["queue", "merge", "propose_queue"]
                .iter()
                .any(|p| verb.starts_with(p))
        })
        .map(|l| {
            let text = |k: &str| l[k].as_str().unwrap_or("").to_string();
            format!(
                "{} {} {}",
                text("verb"),
                text("decision"),
                text("reasonCode")
            )
        })
        .collect();
    lines.sort();
    note!("ledger", lines);

    // The original, on a fresh repository made the same way.
    let other = tempfile::tempdir().unwrap();
    let root = other.path().canonicalize().unwrap();
    for dir in ["home", "data", "proj"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let proj = root.join("proj");
    git(&proj, &["init", "-q", "-b", "main"]);
    git(&proj, &["config", "user.name", "Test"]);
    git(&proj, &["config", "user.email", "test@example.invalid"]);
    git(&proj, &["config", "commit.gpgsign", "false"]);
    std::fs::write(proj.join("readme.txt"), "made up\n").unwrap();
    std::fs::write(proj.join(".gitignore"), ".marvin/\n").unwrap();
    git(&proj, &["add", "."]);
    git(&proj, &["commit", "-qm", "start"]);
    git(&root, &["init", "-q", "--bare", "remote.git"]);
    git(&proj, &["remote", "add", "origin", "../remote.git"]);
    std::fs::write(
        root.join("data/projects.json"),
        json!({"projects": [{"id": PROJECT, "name": "made up", "workDir": proj}]}).to_string(),
    )
    .unwrap();
    let difftest = Path::new(env!("CARGO_MANIFEST_DIR")).join("difftest");
    let side = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../sidecar")
        .canonicalize()
        .unwrap();
    let out = Command::new("node")
        .args(["--import", "./loader.mjs", "queue.mjs"])
        .current_dir(&difftest)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", root.join("home"))
        .env("ROOT", &root)
        .env("MARVIN_DATA_DIR", root.join("data"))
        .env("MARVIN_USE_HOST_CREDENTIALS", "0")
        .env("MARVIN_WORKTREE_MIN_FREE_GB", "0")
        .env("ANTHROPIC_API_KEY", "sk-ant-test-not-a-key")
        .env("NODE_OPTIONS", "--max-old-space-size=3072")
        .env("SIDE", &side)
        .env("MODULES", &side)
        .env("STUB_SDK", difftest.join("sdk-stub.mjs"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut theirs: Vec<(String, Value)> = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    // The one difference that stays: a conflict is reported once for a branch
    // tip and a target tip. The original writes it again on every later pass.
    let repeated = json!("merge.skipped refuse conflict");
    for (what, value) in &mut theirs {
        if what == "ledger"
            && let Some(lines) = value.as_array_mut()
        {
            assert_eq!(lines.iter().filter(|l| **l == repeated).count(), 2);
            lines.dedup_by(|a, b| *a == repeated && *b == repeated);
        }
    }

    let mine_root = w.ground.root.display().to_string();
    let their_root = root.display().to_string();
    let mut different = 0;
    for i in 0..seen.len().max(theirs.len()) {
        let show = |list: &[(String, Value)], root: &str| {
            list.get(i).map_or_else(
                || "-".to_string(),
                |(what, v)| format!("{what}: {}", settled(v, root)),
            )
        };
        let (a, b) = (show(&seen, &mine_root), show(&theirs, &their_root));
        if a != b {
            println!("DIFFERENT\n  port:     {a}\n  original: {b}");
            different += 1;
        }
    }
    println!(
        "queue and merge comparison: {} observations, {different} different",
        seen.len()
    );
    assert_eq!(different, 0);
}
