//! `design-hooks.test.ts`: the read rules, the advisor rules and the drift.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::json;

const NOVEL: u32 = 7;

#[test]
fn source_files_and_the_tree() {
    for yes in [
        "foo.ts",
        "/abs/path/to/foo.tsx",
        "a/b/c.swift",
        "a.go",
        "a.py",
    ] {
        assert!(is_source_file(yes), "{yes}");
    }
    for no in [
        "package.json",
        "README.md",
        "docker-compose.yml",
        ".env",
        "schema.sql",
        "notebook.ipynb",
    ] {
        assert!(!is_source_file(no), "{no}");
    }
    assert!(is_inside_cwd("/x/proj", "/x/proj/src/a.ts"));
    assert!(is_inside_cwd("/x/proj", "src/a.ts"));
    assert!(!is_inside_cwd("/x/proj", "/x/other/a.ts"));
    assert!(!is_inside_cwd("/x/proj", "/etc/passwd"));
}

#[test]
fn adr_triggers_and_their_exemptions() {
    let cwd = "/x/proj";
    for yes in [
        "src/auth/login.ts",
        "migrations/001_init.sql",
        ".github/workflows/ci.yml",
        "Dockerfile",
        "docker-compose.yml",
        "policy.ts",
        "permissions/check.ts",
        "db/schema.ts",
    ] {
        assert!(
            match_adr_trigger(cwd, &format!("{cwd}/{yes}")).is_some(),
            "{yes}"
        );
    }
    for no in ["src/components/Button.tsx", "lib/utils.ts", "README.md"] {
        assert!(
            match_adr_trigger(cwd, &format!("{cwd}/{no}")).is_none(),
            "{no}"
        );
    }
    for exempt in [
        "/x/auth/auth.test.ts",
        "/x/auth/auth.spec.ts",
        "/x/auth/__tests__/login.ts",
        "/x/server/spec/auth.go",
    ] {
        assert!(is_exempt_from_adr_triggers(exempt), "{exempt}");
    }
    assert!(!is_exempt_from_adr_triggers("/x/auth/login.ts"));
}

#[tokio::test]
async fn graph_first_refuses_the_first_look_at_source() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    assert!(ctx.has_graph);
    let deny = p.read(&mut ctx, "src/auth.ts").await.deny.unwrap();
    assert!(
        deny.contains("graphify-first") && deny.contains("graph_search"),
        "{deny}"
    );
    for tool in ["Grep", "Glob"] {
        let mut ctx = p.ctx();
        let input = json!({"pattern": "AuthenticationPrincipal", "path": p.cwd()});
        let deny = p.pre(&mut ctx, tool, input).await.deny.unwrap();
        assert!(
            deny.contains("graphify-first") && deny.contains(tool),
            "{deny}"
        );
    }
    let mut ctx = DesignCtx::new(TurnSetup {
        oriented_earlier: false,
        ..p.setup()
    });
    assert!(p.read(&mut ctx, "src/auth.ts").await.deny.is_some());
}

#[tokio::test]
async fn graph_first_lets_the_rest_through() {
    let p = Project::new();
    // No graph: nothing to enforce.
    let mut ctx = p.ctx();
    assert!(!ctx.has_graph);
    assert_eq!(p.read(&mut ctx, "src/auth.ts").await.deny, None);
    p.graph();
    let mut ctx = DesignCtx::new(TurnSetup {
        oriented_earlier: true,
        ..p.setup()
    });
    assert_eq!(p.read(&mut ctx, "src/auth.ts").await.deny, None);
    let mut ctx = p.ctx();
    for other in ["package.json", "README.md", "docker-compose.yml", ".env"] {
        assert_eq!(p.read(&mut ctx, other).await.deny, None, "{other}");
    }
    let outside = json!({"file_path": "/usr/local/lib/node_modules/foo.js"});
    assert_eq!(p.pre(&mut ctx, "Read", outside).await.deny, None);
    for mode in [Mode::Measure, Mode::Off] {
        let mut ctx = DesignCtx::new(TurnSetup { mode, ..p.setup() });
        assert_eq!(p.read(&mut ctx, "src/auth.ts").await.deny, None);
    }
}

#[tokio::test]
async fn a_graph_call_or_an_allowed_search_satisfies_it() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    p.allowed(
        &mut ctx,
        "mcp__marvin-graph__graph_lookup",
        json!({"kind": "def"}),
    )
    .await;
    assert_eq!(ctx.graph_call_count, 1);
    assert_eq!(p.read(&mut ctx, "src/auth.ts").await.deny, None);
    let mut ctx = p.ctx();
    p.allowed(
        &mut ctx,
        "mcp__marvin-graph__graph_search",
        json!({"query": "auth"}),
    )
    .await;
    for tool in ["Grep", "Glob"] {
        let input = json!({"pattern": "foo", "path": p.cwd()});
        assert_eq!(p.pre(&mut ctx, tool, input).await.deny, None);
    }
    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "Grep", json!({"pattern": "foo", "path": p.cwd()}))
        .await;
    assert_eq!(ctx.source_files_read, 1);
    p.allowed(&mut ctx, "Glob", json!({"pattern": p.path("**/*.ts")}))
        .await;
    assert_eq!(ctx.source_files_read, 2);
}

#[tokio::test]
async fn graph_first_has_the_brake() {
    let p = Project::new();
    p.graph();
    p.gives_way("builtin:graphify-first");
    p.rows(vec![row(
        "builtin:graphify-first",
        "deny",
        json!({"builtin": true}),
    )]);
    let mut ctx = p.ctx();
    assert!(p.read(&mut ctx, "a.ts").await.deny.is_some());
    assert!(ctx.graphify_hook_fired);
    assert!(p.read(&mut ctx, "b.ts").await.deny.is_some());
    assert_eq!(ctx.graphify_denies, 2);
    let third = p.read(&mut ctx, "c.ts").await;
    assert_eq!(third.deny, None);
    // The effects carry the bypass; the runner's `apply` writes it.
    assert!(third.effects.contains(&Effect::RuleFired {
        id: "builtin:graphify-first".into(),
        bypass: true
    }));
}

#[tokio::test]
async fn an_auth_path_wants_the_advisor() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let deny = p.edit(&mut ctx, "src/auth/login.ts").await.deny.unwrap();
    assert!(deny.contains("advisor") && deny.contains("auth"), "{deny}");
    for (tool, kind, description, counts) in [
        ("Task", "general-purpose", "advisor: redesign auth", 1),
        ("Agent", "advisor", "advisor: redesign auth", 1),
        ("Agent", "advisor", "review the internal_audit migration", 1),
        (
            "Agent",
            "general-purpose",
            "advisor: review the migration",
            1,
        ),
        ("Task", "scout", "scout: enumerate session ids", 0),
    ] {
        let mut ctx = p.ctx();
        let input = json!({"subagent_type": kind, "description": description});
        p.allowed(&mut ctx, tool, input).await;
        assert_eq!(ctx.advisor_call_count, counts, "{description}");
        let denied = p.edit(&mut ctx, "src/auth/login.ts").await.deny.is_some();
        assert_eq!(denied, counts == 0, "{description}");
    }
}

#[tokio::test]
async fn the_refusal_prescribes_the_registered_advisor() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let input = json!({"file_path": p.path("db/migrations/V1__init.sql")});
    let deny = p.pre(&mut ctx, "Write", input).await.deny.unwrap();
    assert!(deny.contains(r#"subagent_type: "advisor""#), "{deny}");
    assert!(!deny.contains(r#"subagent_type: "general-purpose""#));
    assert!(!deny.contains(r#"model:          "opus""#));
    assert!(!deny.contains("You are an advisor consulted by"));
    assert!(deny.contains("FRESH context"));
}

#[tokio::test]
async fn a_reject_refuses_once_and_a_second_consult_on_it_is_refused() {
    let p = Project::new();
    let advisor = |d: &str| json!({"subagent_type": "advisor", "description": d});
    let consulted = async |verdict: &str| {
        let mut ctx = p.ctx();
        p.allowed(&mut ctx, "Agent", advisor("advisor: the migration"))
            .await;
        ctx.advisor_verdict = Some(verdict.into());
        ctx
    };
    let mut ctx = consulted("reject").await;
    let first = p
        .edit(&mut ctx, "db/migrations/V1__init.sql")
        .await
        .deny
        .unwrap();
    assert!(
        first.contains("REJECT") && first.contains("Change the approach"),
        "{first}"
    );
    assert_eq!(
        p.edit(&mut ctx, "db/migrations/V1__init.sql").await.deny,
        None
    );
    let mut ctx = consulted("go-with-caveats").await;
    assert_eq!(
        p.edit(&mut ctx, "db/migrations/V1__init.sql").await.deny,
        None
    );
    let mut ctx = consulted("reject").await;
    assert_eq!(
        p.edit(&mut ctx, "src/components/Button.tsx").await.deny,
        None
    );
    let again = advisor("advisor: the migration, again");
    let second = p.pre(&mut ctx, "Agent", again).await.deny.unwrap();
    assert!(second.contains("One consult, one answer"), "{second}");
    let other = advisor("advisor: a different question");
    assert_eq!(p.pre(&mut ctx, "Agent", other).await.deny, None);
    let mut ctx = p.ctx();
    let first = advisor("advisor: first look");
    assert_eq!(p.pre(&mut ctx, "Agent", first).await.deny, None);
    ctx.advisor_verdict = Some("go-with-caveats".into());
    let scout = json!({"subagent_type": "scout", "description": "scout: call sites"});
    assert_eq!(p.pre(&mut ctx, "Agent", scout).await.deny, None);
}

#[tokio::test]
async fn which_edits_the_advisor_rule_refuses() {
    let p = Project::new();
    for (rel, refused) in [
        ("src/components/Button.tsx", false),
        ("lib/utils.ts", false),
        ("README.md", false),
        ("src/auth/login.test.ts", false),
        ("src/auth/login.spec.ts", false),
        ("src/auth/__tests__/login.ts", false),
        (".github/workflows/deploy.yml", true),
        ("migrations/001_users.sql", true),
    ] {
        let mut ctx = p.ctx();
        let said = p.edit(&mut ctx, rel).await;
        assert_eq!(said.deny.is_some(), refused, "{rel}");
    }
    let mut ctx = p.ctx();
    let deny = p
        .edit(&mut ctx, ".github/workflows/deploy.yml")
        .await
        .deny
        .unwrap();
    assert!(deny.contains("CI workflow"), "{deny}");
    for mode in [Mode::Measure, Mode::Off] {
        let mut ctx = DesignCtx::new(TurnSetup { mode, ..p.setup() });
        assert_eq!(p.edit(&mut ctx, "src/auth/login.ts").await.deny, None);
    }
}

#[tokio::test]
async fn the_advisor_brake_is_per_turn() {
    let p = Project::new();
    let mut ctx = p.ctx();
    for _ in 0..5 {
        assert!(p.edit(&mut ctx, "src/auth/login.ts").await.deny.is_some());
    }
    p.gives_way("builtin:advisor-on-adr");
    let mut ctx = p.ctx();
    assert!(p.edit(&mut ctx, "src/auth/login.ts").await.deny.is_some());
    assert!(p.edit(&mut ctx, "src/auth/login.ts").await.deny.is_some());
    assert_eq!(ctx.advisor_adr_denies, 2);
    assert_eq!(p.edit(&mut ctx, "src/auth/session.ts").await.deny, None);
}

async fn read_novel(p: &Project, ctx: &mut DesignCtx, from: u32, n: u32) {
    for i in from..from + n {
        let input = json!({"file_path": p.path(&format!("src/f{i}.ts"))});
        p.allowed(ctx, "Read", input).await;
    }
}

fn drift(said: &Said) -> bool {
    said.context
        .as_deref()
        .is_some_and(|c| c.contains("graphify drift"))
}

#[tokio::test]
async fn the_drift_advisory() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    read_novel(&p, &mut ctx, 0, NOVEL - 1).await;
    assert!(!drift(&p.read(&mut ctx, "src/new.ts").await));
    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    read_novel(&p, &mut ctx, 0, NOVEL).await;
    let said = p.read(&mut ctx, "src/new.ts").await;
    assert!(drift(&said));
    let text = said.context.unwrap();
    assert!(
        text.contains("LOCATING") && text.contains("mcp__marvin-graph__"),
        "{text}"
    );
    assert!(!text.to_lowercase().contains("carry on"));
    // Once per graph call.
    read_novel(&p, &mut ctx, 100, NOVEL).await;
    assert!(!drift(&p.read(&mut ctx, "src/probe.ts").await));
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_neighbors", json!({}))
        .await;
    assert_eq!(
        (ctx.novel_files_since_graph, ctx.graphify_nudge_count),
        (0, 0)
    );
    read_novel(&p, &mut ctx, 200, NOVEL).await;
    assert!(drift(&p.read(&mut ctx, "src/probe2.ts").await));
    assert_eq!(ctx.graphify_nudge_total, 2);
}

#[tokio::test]
async fn drift_spares_what_is_not_exploration() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    let file = json!({"file_path": p.path("src/a.ts")});
    for _ in 0..30 {
        p.allowed(&mut ctx, "Read", file.clone()).await;
    }
    assert_eq!(ctx.novel_files_since_graph, 1);
    read_novel(&p, &mut ctx, 0, NOVEL + 5).await;
    for tool in ["Edit", "Write", "Bash", "TodoWrite"] {
        let input = json!({"file_path": p.path("src/x.ts"), "command": "echo"});
        assert!(!drift(&p.pre(&mut ctx, tool, input).await), "{tool}");
    }
    let bare = Project::new();
    let mut ctx = bare.ctx();
    read_novel(&bare, &mut ctx, 0, NOVEL + 3).await;
    assert!(!drift(&bare.read(&mut ctx, "src/new.ts").await));
}

#[tokio::test]
async fn searches_charge_once_per_pattern_and_drift_far_is_refused() {
    let p = Project::new();
    p.graph();
    p.gives_way("builtin:graph-drift-deny");
    let mut ctx = p.ctx();
    for _ in 0..5 {
        p.allowed(
            &mut ctx,
            "Grep",
            json!({"pattern": "same", "path": p.cwd()}),
        )
        .await;
    }
    assert_eq!(ctx.novel_files_since_graph, 1);
    p.allowed(&mut ctx, "Edit", json!({"file_path": p.path("src/foo.ts")}))
        .await;
    assert_eq!((ctx.novel_files_since_graph, ctx.drift_refunds), (1, 0));
    read_novel(&p, &mut ctx, 0, 40).await;
    let search = json!({"pattern": "x", "path": p.cwd()});
    // A re-read of a file in play is never refused.
    assert_eq!(p.read(&mut ctx, "src/f0.ts").await.deny, None);
    let deny = p.pre(&mut ctx, "Grep", search.clone()).await.deny.unwrap();
    assert!(deny.contains("graph_search"), "{deny}");
    assert_eq!(p.pre(&mut ctx, "Grep", search.clone()).await.deny, None);
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_summary", json!({}))
        .await;
    assert!(!ctx.graph_drift_deny_fired);
    read_novel(&p, &mut ctx, 500, 40).await;
    assert!(p.pre(&mut ctx, "Grep", search).await.deny.is_some());
}

#[tokio::test]
async fn a_read_that_becomes_an_edit_is_refunded() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    let (a, b) = (p.path("src/a.ts"), p.path("src/b.ts"));
    p.allowed(&mut ctx, "Read", json!({"file_path": a})).await;
    p.allowed(&mut ctx, "Read", json!({"file_path": b})).await;
    assert_eq!(ctx.novel_files_since_graph, 2);
    p.allowed(&mut ctx, "Write", json!({"file_path": a})).await;
    p.allowed(&mut ctx, "NotebookEdit", json!({"notebook_path": b}))
        .await;
    assert_eq!((ctx.novel_files_since_graph, ctx.drift_refunds), (0, 2));
    for _ in 0..5 {
        p.allowed(&mut ctx, "Edit", json!({"file_path": a})).await;
    }
    p.allowed(
        &mut ctx,
        "Edit",
        json!({"file_path": p.path("src/never.ts")}),
    )
    .await;
    assert_eq!((ctx.novel_files_since_graph, ctx.drift_refunds), (0, 2));
    // A graph call forgets the charges.
    p.allowed(&mut ctx, "Read", json!({"file_path": p.path("src/c.ts")}))
        .await;
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    p.allowed(&mut ctx, "Edit", json!({"file_path": p.path("src/c.ts")}))
        .await;
    assert_eq!((ctx.novel_files_since_graph, ctx.drift_refunds), (0, 2));
    for i in 0..12 {
        let file = p.path(&format!("src/impl{i}.ts"));
        p.allowed(&mut ctx, "Read", json!({"file_path": file}))
            .await;
        p.allowed(&mut ctx, "Edit", json!({"file_path": file}))
            .await;
        assert!(!drift(&p.read(&mut ctx, "src/next.ts").await));
    }
}

#[tokio::test]
async fn the_turn_summary() {
    let p = Project::new();
    let ctx = p.ctx();
    assert!(turn_summary(&ctx).is_none());
    p.graph();
    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    read_novel(&p, &mut ctx, 0, 2).await;
    for i in 0..3 {
        let file = p.path(&format!("src/impl{i}.ts"));
        p.allowed(&mut ctx, "Read", json!({"file_path": file}))
            .await;
        p.allowed(&mut ctx, "Edit", json!({"file_path": file}))
            .await;
    }
    let s = turn_summary(&ctx).unwrap();
    assert_eq!(s["kind"], "graph.turn.summary");
    assert_eq!(s["turnId"], ctx.turn_id.as_str());
    for (key, n) in [
        ("graphCalls", 1),
        ("driftCharges", 5),
        ("implRefunds", 3),
        ("exploreOps", 2),
        ("exploreRatio", 2),
        ("nudges", 0),
    ] {
        assert_eq!(s[key], n, "{key}");
    }
}

#[tokio::test]
async fn the_edited_files_of_a_turn() {
    let p = Project::new();
    let mut ctx = p.ctx();
    for file in [
        p.path("src/a.ts"),
        p.path("src/a.ts"),
        p.path("notes.md"),
        "/etc/hosts".into(),
    ] {
        p.allowed(&mut ctx, "Edit", json!({"file_path": file}))
            .await;
    }
    assert_eq!(
        ctx.edited_files.iter().collect::<Vec<_>>(),
        [&p.path("src/a.ts")]
    );
}
