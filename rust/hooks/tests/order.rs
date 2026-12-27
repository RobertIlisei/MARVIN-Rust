//! The order of the rules decides which text a refused call shows; the marks
//! of one checkout under many callers; the texts against the original.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::*;
use marvin_hooks::*;
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth};
use serde_json::{Value, json};

fn off(ids: &[&str]) -> Vec<Value> {
    ids.iter()
        .map(|id| {
            let message = marvin_practice::builtin_seed_message(id);
            row(
                id,
                "deny",
                json!({"builtin": true, "status": "retired", "message": message}),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_order_on_a_commit() {
    let p = Project::new();
    p.repo();
    let (tab, other) = (
        p.path(".marvin/worktrees/tab-a"),
        p.path(".marvin/worktrees/tab-b"),
    );
    p.git(&["worktree", "add", "-q", "-b", "a", &tab]);
    p.git(&["worktree", "add", "-q", "-b", "b", &other]);
    write(
        &std::path::Path::new(&other).join("docs/adr/0001-theirs.md"),
        "y",
    );
    write(
        &std::path::Path::new(&tab).join("docs/adr/0001-mine.md"),
        "x",
    );
    write(&std::path::Path::new(&tab).join("auth/login.ts"), "x");
    git(std::path::Path::new(&tab), &["add", "-A"]);
    let turn = || {
        DesignCtx::new(TurnSetup {
            session_cwd: tab.clone(),
            spine_session: Some(("proj".into(), "s1".into())),
            ..p.setup()
        })
    };
    let meta = json!({"skills": {"required": ["ponytail"], "first": ["ponytail"]}});
    let practice = row(
        "r-own",
        "deny",
        json!({"message": "the accepted rule", "trigger": {"tool": "^Bash$", "field": "command",
            "pattern": "commit", "requireSkillThisSession": ["x"]}}),
    );
    let commit = async |command: &str, retired: &[&str]| {
        let mut rows = off(retired);
        rows.push(practice.clone());
        // The table is cached by its modification time.
        std::thread::sleep(std::time::Duration::from_millis(10));
        p.rows(rows);
        p.pre_with(
            &mut turn(),
            "Bash",
            json!({"command": command}),
            Some(meta.clone()),
            &["[1] a"],
        )
        .await
        .deny
        .unwrap()
    };
    const SHIP: &str = "builtin:ship-review";
    const SPINE: &str = "builtin:plan-spine";
    const FIRST: &str = "builtin:skills-first";
    // A commit on record, so that the plan gate has something to ask about.
    let mut ctx = turn();
    p.allowed(&mut ctx, "Bash", json!({"command": "git commit -m seed"}))
        .await;

    let deny = commit("rg pattern && git commit -m x", &[]).await;
    assert!(deny.contains("stdin"), "{deny}");
    let deny = commit("git commit -m x", &[]).await;
    assert!(
        deny.contains("ship-review gate") && !deny.contains("0002"),
        "{deny}"
    );
    let deny = commit("git commit -m x", &[SHIP]).await;
    assert!(
        deny.contains("0001-theirs.md") && !deny.contains("plan-spine"),
        "{deny}"
    );
    // The same turn, so that the numbering has had its two refusals.
    let mut spent = turn();
    for _ in 0..2 {
        p.pre(&mut spent, "Bash", json!({"command": "git commit -m x"}))
            .await;
    }
    let mut next = async |retired: &[&str]| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        let mut rows = off(retired);
        rows.push(practice.clone());
        p.rows(rows);
        let input = json!({"command": "git commit -m x"});
        p.pre_with(&mut spent, "Bash", input, Some(meta.clone()), &["[1] a"])
            .await
            .deny
            .unwrap()
    };
    let deny = next(&[SHIP]).await;
    assert!(
        deny.contains("plan-spine gate") && !deny.contains("skills-first"),
        "{deny}"
    );
    let deny = next(&[SHIP, SPINE]).await;
    assert!(
        deny.contains("skills-first gate") && !deny.contains("the accepted rule"),
        "{deny}"
    );
    let deny = next(&[SHIP, SPINE, FIRST]).await;
    assert!(deny.contains("the accepted rule"), "{deny}");
}

#[tokio::test]
async fn the_order_on_a_read_and_an_edit() {
    let p = Project::new();
    p.graph();
    p.write("auth/login.ts", &"x\n".repeat(400));
    let deny = p.read(&mut p.ctx(), "auth/login.ts").await.deny.unwrap();
    assert!(deny.contains("graphify-first"), "{deny}");
    let mut ctx = DesignCtx::new(TurnSetup {
        spine_session: Some(("proj".into(), "s1".into())),
        ..p.setup()
    });
    let meta = Some(json!({"skills": {"required": ["ponytail"], "first": ["ponytail"]}}));
    let input = json!({"file_path": p.path("auth/login.ts")});
    let deny = p
        .pre_with(&mut ctx, "Edit", input.clone(), meta.clone(), &[])
        .await
        .deny
        .unwrap();
    assert!(
        deny.contains("advisor") && !deny.contains("skills-first"),
        "{deny}"
    );
    ctx.advisor_call_count = 1;
    let deny = p
        .pre_with(&mut ctx, "Edit", input, meta, &[])
        .await
        .deny
        .unwrap();
    assert!(deny.contains("skills-first gate"), "{deny}");
}

struct NoKeychain;
impl Keychain for NoKeychain {
    fn read(&self) -> Option<auth::Secret> {
        None
    }
}
struct NoHttp;
impl Http for NoHttp {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, auth::Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        Err(HttpError::Failed)
    }
}

/// One `git commit` through the hook on a thread of its own; true when let
/// through.
fn commit_on_a_thread(marks: &Marks, mut ctx: DesignCtx) -> bool {
    let (env, cache) = (HashMap::new(), Cache::default());
    let dir = std::path::PathBuf::from(&ctx.cwd);
    let settings = Ctx {
        data_dir: &dir,
        home: &dir,
        cwd: &dir,
        env: &env,
        macos: true,
        keychain: &NoKeychain,
        http: &NoHttp,
        cache: &cache,
    };
    let facts = SessionFacts {
        meta: None,
        seeded_open: vec!["[1] a".into()],
        settings: &settings,
    };
    let event = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_input": {"command": "git commit -m x"}, "tool_use_id": "tu"});
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let answer = runtime.block_on(pre_tool_use(&mut ctx, marks, &facts, &event));
    said(answer).deny.is_none()
}

#[test]
fn one_checkout_one_lock() {
    let p = Project::new();
    p.repo();
    p.write("notes.md", "x");
    p.git(&["add", "-A"]);
    let marks = Arc::new(Marks::default());
    for round in 0..20 {
        let session = format!("s{round}");
        let turns: Vec<DesignCtx> = (0..12)
            .map(|_| {
                DesignCtx::new(TurnSetup {
                    spine_session: Some(("proj".into(), session.clone())),
                    ..p.setup()
                })
            })
            .collect();
        let passed = std::thread::scope(|scope| {
            let all: Vec<_> = turns
                .into_iter()
                .map(|ctx| scope.spawn(|| commit_on_a_thread(&marks, ctx)))
                .collect();
            all.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|p| *p)
                .count()
        });
        // The first commit is free; every one after it sees that it happened.
        assert_eq!(passed, 1, "round {round}");
    }
}

#[test]
fn the_texts_are_the_originals() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if !here.join("../../sidecar").exists() {
        return;
    }
    let run = std::process::Command::new("python3")
        .arg("-I")
        .arg(here.join("gen_texts.py"))
        .arg("--check")
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
}
