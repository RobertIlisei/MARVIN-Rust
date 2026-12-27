//! `rewind-route.test.ts`, and the worktree and change routes over the same
//! plain functions. The client header is checked at the front door.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::projects::add_project;
use marvin_files::reply::Reply;
use marvin_sessions::{meta, transcript};
use marvin_trees::rewind::Tab;
use marvin_trees::rewind_git::Limits;
use marvin_trees::routes;
use serde_json::{Value, json};

fn ctx(repo: &Repo) -> (Ctx, String) {
    let ctx = Ctx {
        data_dir: DataDir(repo.data.clone().into()),
        server_dir: repo.dir.clone(),
        home: format!("{}/home", repo.root.path().display()),
        env: environment(&format!("{}/home", repo.root.path().display())),
        trash: "/usr/bin/false".into(),
    };
    let project = add_project(&ctx.data_dir, None, &repo.dir).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    (ctx, project)
}

fn body(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}

async fn call(repo: &Repo, project: &str, mut fields: Value) -> (u16, Value) {
    fields["projectId"] = project.into();
    fields["marvinSessionId"] = "tab-1".into();
    let reply = routes::post_rewind(repo, Some("token"), fields.to_string().as_bytes()).await;
    (reply.status, body(&reply))
}

/// A turn of the tab that writes `a.txt`.
async fn say(repo: &Repo, project: &str, turn: &str, text: &str) {
    let data = DataDir(repo.data.clone().into());
    let posture = json!({"model": "m", "advisorModel": null, "personality": "neutral",
        "permissionStrategy": "auto", "thinkingMode": "high"});
    let seed = meta::Seed {
        work_dir: repo.dir.clone(),
        tree: json!({"mode": "shared"}),
        posture,
    };
    meta::upsert_session_meta(&data, project, "tab-1", seed, &[], js::now_ms())
        .unwrap()
        .unwrap();
    let append = |mut line: Value| {
        line["at"] = js::now_iso().into();
        transcript::append_session_turn(&data, project, "tab-1", &line).unwrap();
    };
    append(json!({"type": "turn.user", "message": turn}));
    append(json!({"type": "turn.started", "turnId": turn}));
    let tab = Tab {
        project_id: project.into(),
        session_id: "tab-1".into(),
    };
    let capture = repo
        .begin_turn_capture(&tab, turn, &repo.dir, Limits::default())
        .await
        .unwrap();
    // As the gate does before a write.
    repo.capture_ready(capture).await;
    write(&repo.dir, "a.txt", text);
    repo.world
        .conversations
        .lock()
        .unwrap()
        .entry("sdk-1".into())
        .or_default()
        .push(format!("uuid-{turn}"));
    append(
        json!({"type": "cli.event", "event": {"type": "assistant", "uuid": format!("uuid-{turn}"),
        "session_id": "sdk-1", "parent_tool_use_id": null}}),
    );
    if let Some(closing) = repo.end_turn_capture(capture) {
        closing.await.unwrap();
    }
    append(json!({"type": "turn.completed", "sessionId": "sdk-1"}));
}

async fn two_turns() -> (Repo, String) {
    let repo = Repo::new();
    repo.commit("a.txt", "a0\n");
    let (_, project) = ctx(&repo);
    say(&repo, &project, "first", "a1\n").await;
    say(&repo, &project, "second", "a2\n").await;
    (repo, project)
}

#[tokio::test]
async fn previews_rewinds_both_and_undoes() {
    let (repo, project) = two_turns().await;
    let (status, shown) = call(
        &repo,
        &project,
        json!({"action": "preview", "turnId": "second"}),
    )
    .await;
    assert_eq!(status, 200, "{shown}");
    assert_eq!(shown["message"], "second");
    assert_eq!(
        shown["files"]["changes"],
        json!([{"path": "a.txt", "action": "restore"}])
    );
    assert_eq!(
        (
            &shown["conversation"]["available"],
            &shown["conversation"]["hiddenMessages"]
        ),
        (&true.into(), &1.into())
    );
    let apply = json!({"action": "apply", "turnId": "second", "scope": "both", "expect": shown["files"]["token"]});
    let (status, done) = call(&repo, &project, apply).await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(
        (&done["message"], &done["restored"], &done["conversation"]),
        (&"second".into(), &json!(["a.txt"]), &true.into())
    );
    assert_eq!(read(&repo.dir, "a.txt"), "a1\n");
    assert_eq!(
        *repo.world.forks.lock().unwrap(),
        [("sdk-1".to_string(), "uuid-first".to_string())]
    );
    let (status, _) = call(&repo, &project, json!({"action": "undo"})).await;
    assert_eq!(status, 200);
    assert_eq!(read(&repo.dir, "a.txt"), "a2\n");
    assert_eq!(
        call(&repo, &project, json!({"action": "undo"})).await.0,
        409
    );
}

#[tokio::test]
async fn forgets_the_snapshots_of_a_tab_closed_elsewhere() {
    let (repo, project) = two_turns().await;
    assert_ne!(repo.git(&["for-each-ref", "refs/marvin"]), "");
    assert_eq!(
        call(&repo, &project, json!({"action": "drop"})).await.0,
        200
    );
    assert_eq!(repo.git(&["for-each-ref", "refs/marvin"]), "");
}

#[tokio::test]
async fn needs_the_capability_token() {
    let (repo, project) = two_turns().await;
    let fields = json!({"action": "preview", "turnId": "first", "projectId": project, "marvinSessionId": "tab-1"});
    for token in [None, Some("other")] {
        let reply = routes::post_rewind(&repo, token, fields.to_string().as_bytes()).await;
        assert_eq!(reply.status, 403);
    }
}

#[tokio::test]
async fn answers_a_bad_request_without_touching_anything() {
    let (repo, project) = two_turns().await;
    let bad = json!({"action": "apply", "turnId": "x", "scope": "everything"});
    assert_eq!(call(&repo, &project, bad).await.0, 400);
    assert_eq!(
        call(&repo, &project, json!({"action": "preview"})).await.0,
        400
    );
    let (_, unknown) = call(
        &repo,
        &project,
        json!({"action": "preview", "turnId": "unknown"}),
    )
    .await;
    assert_eq!(unknown["code"], "no-message");
    assert_eq!(read(&repo.dir, "a.txt"), "a2\n");
}

#[tokio::test]
async fn the_worktree_routes_answer_and_refuse() {
    let repo = Repo::new();
    let (ctx, _) = ctx(&repo);
    let query = format!("cwd={}", repo.dir);
    let listed = routes::get_worktrees(&repo, &ctx, Some(&query)).await;
    assert_eq!(
        (listed.status, body(&listed)),
        (200, json!({"worktrees": [], "job": null}))
    );
    assert_eq!(
        body(&routes::get_job(&repo, &ctx, Some(&query))),
        json!({"job": null})
    );
    assert_eq!(routes::get_job(&repo, &ctx, None).status, 400);
    assert_eq!(routes::get_job(&repo, &ctx, Some("cwd=/")).status, 400);
    for (fields, status) in [
        (json!({"cwd": repo.dir, "action": "nothing"}), 400),
        (json!({"cwd": repo.dir, "action": "drop"}), 400),
        (
            json!({"cwd": repo.dir, "action": "drop", "slug": "none"}),
            404,
        ),
        (
            json!({"cwd": repo.dir, "action": "prepare-mr", "slugs": []}),
            400,
        ),
        (
            json!({"cwd": repo.dir, "action": "prepare-mr", "slugs": ["a"], "target": "-x;y"}),
            400,
        ),
        (json!({"cwd": repo.dir, "action": "sweep"}), 200),
        (json!({"action": "sweep"}), 400),
    ] {
        let reply = routes::post_worktrees(&repo, &ctx, fields.to_string().as_bytes()).await;
        assert_eq!(reply.status, status, "{fields}");
    }
    assert_eq!(routes::post_worktrees(&repo, &ctx, b"{").await.status, 400);
}

#[tokio::test]
async fn the_change_routes_refuse_names_that_lead_elsewhere() {
    let repo = Repo::new();
    let (ctx, project) = ctx(&repo);
    let good = format!("cwd={}&marvinSessionId=s&projectId={project}", repo.dir);
    let listed = routes::get_changes(&repo, &ctx, Some(&good)).await;
    assert_eq!((listed.status, body(&listed)), (200, json!({"files": []})));
    assert_eq!(routes::get_diff(&repo, &ctx, Some(&good)).status, 400);
    assert_eq!(
        routes::get_diff(&repo, &ctx, Some(&format!("{good}&path=a"))).status,
        404
    );
    for (session, project) in [
        ("..", project.as_str()),
        ("a/b", &project),
        ("s", ".."),
        ("s", "../x"),
    ] {
        let query = format!(
            "cwd={}&marvinSessionId={session}&projectId={project}",
            repo.dir
        );
        let reply = routes::get_changes(&repo, &ctx, Some(&query)).await;
        assert!(reply.status >= 400, "{session} {project} {}", reply.status);
    }
    let resolve =
        json!({"cwd": repo.dir, "marvinSessionId": "s", "projectId": project, "action": "burn"});
    assert_eq!(
        routes::post_resolve(&repo, &ctx, resolve.to_string().as_bytes()).status,
        400
    );
}
