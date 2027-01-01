//! The handlers on a real repository: the cases of `session-watch*.test.ts`
//! and of the route tests. The decisions under them are tested where they are.

#![allow(clippy::unwrap_used)]

#[path = "common/app.rs"]
mod app;

use std::sync::{Arc, Mutex};

use app::{App, PROJECT, body, git, query, write};
use marvin_followups::control::ControlCtx;
use marvin_followups::graph_usage::Counts;
use marvin_sessions::attention::ChainCapRefusal;
use marvin_sessions::context_load::Contexts;
use marvin_turns::registry::{Kind, NewTurn, Terminal};
use serde_json::{Value, json};

fn commit(dir: &str, file: &str) {
    write(format!("{dir}/{file}"), "x\n");
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", file]);
}

#[tokio::test]
async fn an_open_worktree_row_carries_its_tree() {
    let app = App::new();
    let tree = app.tab("ready-sess").await;
    commit(tree["path"].as_str().unwrap(), "work.md");
    commit(&app.repo, "main.md");

    let open = app.row("ready-sess", true).await["worktree"].clone();
    assert_eq!(open["state"], "session");
    assert_eq!(open["commits"], 1);
    assert_eq!(open["dirty"], false);
    assert_eq!(open["behind"], 1);
    assert_eq!(open["closed"], false);
    assert_eq!(open["target"], "main");
}

#[tokio::test]
async fn a_closed_ready_tab_is_still_listed() {
    let app = App::new();
    let tree = app.tab("ready-sess").await;
    commit(tree["path"].as_str().unwrap(), "work.md");

    let reply = app
        .followups
        .close_post(
            json!({"projectId": PROJECT, "marvinSessionId": "ready-sess"})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(reply.status, 200, "{}", body(&reply));
    let row = app.watch("", false).await["rows"][0].clone();
    assert_eq!(row["marvinSessionId"], "ready-sess");
    assert_eq!(row["worktree"]["state"], "ready");
    assert_eq!(row["worktree"]["closed"], true);
    assert!(std::path::Path::new(tree["path"].as_str().unwrap()).exists());
    assert_eq!(app.row("shared-x", false).await["worktree"], Value::Null);
}

#[tokio::test]
async fn fresh_derives_the_tree_now_past_a_cached_empty() {
    let app = App::new();
    let tree = app.tab("fresh-sess").await;
    assert_eq!(app.row("fresh-sess", false).await["worktree"]["commits"], 0);
    commit(tree["path"].as_str().unwrap(), "late.md");
    assert_eq!(app.row("fresh-sess", false).await["worktree"]["commits"], 0);
    assert_eq!(app.row("fresh-sess", true).await["worktree"]["commits"], 1);
}

#[tokio::test]
async fn a_row_carries_graph_usage_plan_and_skills() {
    let app = App::new();
    app.meta("u", json!({}));
    let usage = &app.followups.graph_usage;
    for counts in [(1, 1, 2), (1, 0, 0)] {
        usage.fold_turn(
            PROJECT,
            "u",
            Counts {
                graph_calls: counts.0,
                file_reads: counts.1,
                bash_reads: counts.2,
            },
        );
    }
    write(
        app.data.0.join(format!("sessions/{PROJECT}/u.plans.json")),
        &json!({"activePlanId": "p", "lastTodoAt": "2026-09-30T08:00:00.000Z",
                "plans": [{"id": "p", "seeded": true, "steps": [
                    {"status": "completed"}, {"status": "superseded"},
                    {"status": "pending"}, {"status": "in_progress"}]}]})
        .to_string(),
    );
    app.meta(
        "u",
        json!({"skills": {"required": ["ponytail", "pr-review"], "first": ["ponytail"],
                          "seededAt": "2026-11-24T08:00:00.000Z"},
               "skillsRun": ["pr-review", "ux-review"]}),
    );
    let row = app.row("u", false).await;
    assert_eq!(
        row["graphUsage"],
        json!({"graphCalls": 2, "fileReads": 1, "bashReads": 2, "ratio": 1.5})
    );
    assert_eq!(
        row["plan"],
        json!({"done": 1, "total": 4, "open": 2,
               "lastTodoAt": "2026-09-30T08:00:00.000Z", "seeded": true})
    );
    assert_eq!(
        row["skills"],
        json!({"required": ["ponytail", "pr-review"], "used": ["pr-review"],
               "missing": ["ponytail"], "first": ["ponytail"], "strict": false})
    );
    write(
        format!("{}/.marvin/skills.json", app.repo),
        r#"{"strict":true}"#,
    );
    assert_eq!(app.row("u", false).await["skills"]["strict"], true);
    let never = app.row("never", false).await;
    assert_eq!(never["graphUsage"], Value::Null);
    assert_eq!(never["skills"], Value::Null);
}

/// The bands of the status bar (`context-band` in the app's tests), from what
/// the last turn left on the record.
#[tokio::test]
async fn a_row_says_how_full_the_tabs_context_is() {
    let app = App::new();
    for (tokens, window, band) in [
        (39_999, 200_000, "healthy"),
        (40_000, 200_000, "climbing"),
        (80_000, 200_000, "high"),
        (140_000, 200_000, "critical"),
        (140_000, 1_000_000, "healthy"),
        (450_000, 1_000_000, "high"),
        (750_000, 1_000_000, "critical"),
        (150_000, 0, "critical"),
    ] {
        app.meta(
            "c",
            json!({"context": {"tokens": tokens, "window": window, "model": "m"}}),
        );
        let said = app.row("c", false).await["context"].clone();
        let window = if window == 0 { 200_000 } else { window };
        assert_eq!(
            said,
            json!({"tokens": tokens, "window": window, "band": band, "compacting": false})
        );
    }
    // A record from before the engine knew where a turn compacts.
    *app.engine.contexts.lock().unwrap() = Contexts::new(400_000);
    app.meta(
        "c",
        json!({"context": {"tokens": 170_000, "window": 1_000_000, "model": "m"}}),
    );
    let said = app.row("c", false).await["context"].clone();
    assert_eq!(
        (&said["window"], &said["band"]),
        (&json!(400_000), &json!("high"))
    );
    app.meta("none", json!({}));
    assert_eq!(app.row("none", false).await["context"], Value::Null);
}

/// The tab said it would look again and the engine may not arm it: the user is
/// told, as when the tab had asked for the wakeup itself.
#[tokio::test]
async fn a_promise_that_cannot_be_armed_at_the_limit_is_told() {
    let app = App::new();
    let told: Arc<Mutex<Vec<ChainCapRefusal>>> = Arc::default();
    let heard = told.clone();
    let ctx = |depth| ControlCtx {
        marvin_session_id: "w".into(),
        project_id: PROJECT.into(),
        cwd: app.repo.clone(),
        model: "m".into(),
        depth,
        on_chain_cap: Some(Arc::new({
            let heard = heard.clone();
            move |refusal| heard.lock().unwrap().push(refusal)
        })),
        ..ControlCtx::default()
    };
    let said = "The build runs. I'll check back in 3 minutes.";
    assert!(
        app.followups
            .arm_check_back(&ctx(7), "t", said, false, false)
    );
    assert!(told.lock().unwrap().is_empty());
    assert!(
        !app.followups
            .arm_check_back(&ctx(8), "t", said, false, false)
    );
    let told = told.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert!(!told[0].job);
    assert_eq!(told[0].label, "I'll check back in 3 minutes.");
}

#[tokio::test]
async fn a_row_that_waits_says_on_what() {
    let app = App::new();
    app.meta("w", json!({}));
    let ctx = ControlCtx {
        marvin_session_id: "w".into(),
        project_id: PROJECT.into(),
        cwd: app.repo.clone(),
        model: "m".into(),
        permission_strategy: "gated".into(),
        ..ControlCtx::default()
    };
    assert_eq!(app.row("w", false).await["waitingOn"], Value::Null);
    let said = "I'll check back in 3 minutes.";
    let followups = &app.followups;
    assert!(!followups.arm_check_back(&ctx, "t", said, true, false));
    assert!(!followups.arm_check_back(&ctx, "t", "All done.", false, false));
    assert!(followups.arm_check_back(&ctx, "t", said, false, true));
    let armed = followups.wakeups.list(Some(PROJECT), Some("w"));
    assert_eq!(armed.len(), 1);
    assert_eq!(armed[0].text("permissionStrategy"), Some("gated"));
    let row = app.row("w", false).await;
    assert_eq!(row["state"], "waiting", "{row}");
    assert!(row["waitingOn"].is_object(), "{row}");
}

/// Closed from another window, while the app still asks for the tab by its id.
#[tokio::test]
async fn a_closed_tab_waits_for_nobody() {
    let app = App::new();
    let closed_at = "2027-01-01T01:00:00.000Z";
    let question = json!({"kind": "question", "excerpt": "Which port?", "since": closed_at});
    app.meta(
        "c",
        json!({"attention": question, "closedAt": closed_at,
               "lastTurn": {"turnId": "t", "outcome": "completed"}}),
    );
    let request = json!({"marvinSessionId": "c", "projectId": PROJECT, "cwd": app.repo,
                         "delaySeconds": 600, "reason": "r", "prompt": "p",
                         "schedulingDepth": 0});
    app.followups.wakeups.schedule(&request).unwrap();

    let row = app.row("c", false).await;
    assert_eq!(row["attention"], Value::Null, "{row}");
    assert_eq!(row["waitingOn"], Value::Null);
    assert_eq!(row["supervisor"]["waitingOnOwn"], Value::Null);
    assert_eq!(row["pending"], json!([]));
    assert_eq!(
        (&row["state"], &row["closedAt"]),
        (&json!("idle"), &json!(closed_at))
    );

    // A turn that still runs in it is shown as in any other tab.
    let turn = app.engine.turns.register(NewTurn {
        turn: "t2".into(),
        session: "c".into(),
        project: PROJECT.into(),
        kind: Kind::Human,
        by_supervisor: false,
        external: false,
    });
    let row = app.row("c", false).await;
    assert_eq!(row["state"], "working");
    assert!(
        row["attention"].is_object() && row["waitingOn"].is_object(),
        "{row}"
    );
    let end = Terminal {
        name: "turn.completed",
        data: json!({}),
    };
    assert!(app.engine.turns.end(&turn, end));

    // The record keeps the question, so a reopened tab asks it again.
    app.meta("c", json!({"closedAt": null}));
    let row = app.row("c", false).await;
    assert_eq!(
        (&row["state"], &row["attention"]),
        (&json!("awaiting-you"), &question)
    );
    assert!(row["waitingOn"].is_object(), "{row}");
    assert!(row.get("closedAt").is_none(), "{row}");
}

#[tokio::test]
async fn wakeups_are_listed_and_cancelled_by_route() {
    let app = App::new();
    let request = json!({"marvinSessionId": "s", "projectId": PROJECT, "cwd": app.repo,
                         "delaySeconds": 600, "reason": "r", "prompt": "p",
                         "schedulingDepth": 0});
    let record = app.followups.wakeups.schedule(&request).unwrap();
    let q = format!("projectId={PROJECT}");
    let listed = body(&app.followups.wakeups_get(&query(&q)));
    assert_eq!(listed["wakeups"].as_array().unwrap().len(), 1);
    let id = record.text("id").unwrap();
    let gone = app
        .followups
        .wakeups_delete(&query(&format!("{q}&id={id}")));
    assert_eq!(gone.status, 200);
    let listed = body(&app.followups.wakeups_get(&query(&q)));
    assert_eq!(listed["wakeups"], json!([]));
}

#[tokio::test]
async fn notices_want_the_token_and_refuse_bad_input() {
    let app = App::new();
    let f = &app.followups;
    f.supervisor.boot(&f.ledger).unwrap();
    let token = std::fs::read_to_string(app.data.0.join("supervisor/token")).unwrap();
    let token = Some(token.trim());
    let post = |v: Value| f.notices_post(token, v.to_string().as_bytes());
    let any = json!({"projectId": PROJECT, "text": "x"}).to_string();
    assert_eq!(f.notices_post(None, any.as_bytes()).status, 403);
    assert_eq!(post(json!({"projectId": PROJECT})).status, 400);
    let posted = post(json!({"projectId": PROJECT, "text": "main moved"}));
    assert_eq!(posted.status, 200, "{}", body(&posted));
    let none = f.notices_delete(token, &query("projectId=proj"));
    assert_eq!(none.status, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merged_close_leaves_no_tree_behind() {
    let app = App::new();
    let tree = app.tab("m").await;
    let path = tree["path"].as_str().unwrap().to_string();
    commit(&path, "work.md");
    let reply = app
        .followups
        .close_post(
            json!({"projectId": PROJECT, "marvinSessionId": "m", "worktree": "merge"})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(reply.status, 200, "{}", body(&reply));
    for _ in 0..200 {
        if !std::path::Path::new(&path).exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!(
        "{:?}",
        app.trees
            .sweep(&app.repo, marvin_base::js::now_ms())
            .await
            .map(|s| s.len())
    );
}

/// The card of a supervisor passes on what it was made on (ADR-0109).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_close_for_a_card_ends_nothing_that_the_card_did_not_show() {
    use marvin_trees::seen::Purpose;
    let app = App::new();
    for (tab, action, purpose) in [
        ("m", "merge", Purpose::Integrate),
        ("d", "discard", Purpose::Discard),
    ] {
        let tree = app.tab(tab).await;
        let path = tree["path"].as_str().unwrap();
        commit(path, &format!("{tab}.md"));
        let slugs = [tree["slug"].as_str().unwrap().to_string()];
        let now = || app.trees.seen(&app.repo, Some(&slugs), purpose);
        let close = |seen: Value| {
            let ask = json!({"projectId": PROJECT, "marvinSessionId": tab, "worktree": action,
                "seen": seen});
            let app = &app;
            async move { app.followups.close_post(ask.to_string().as_bytes()).await }
        };
        let was = now().await.unwrap().value();
        commit(path, &format!("{tab}-later.md"));
        assert_eq!(close(json!({"target": 1})).await.status, 400);
        let reply = close(was).await;
        assert_eq!(reply.status, 409, "{}", body(&reply));
        assert!(
            body(&reply).to_string().contains("moved"),
            "{}",
            body(&reply)
        );
        assert!(std::path::Path::new(path).exists());
        let reply = close(now().await.unwrap().value()).await;
        assert_eq!(reply.status, 200, "{}", body(&reply));
    }
}
