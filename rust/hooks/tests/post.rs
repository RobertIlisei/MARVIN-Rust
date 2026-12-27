//! `output-governor.test.ts` and `nested-instructions.test.ts`. The sizes
//! and the cut itself are also compared with the original by `pure.run.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::{Value, json};

fn lines(n: usize, prefix: &str) -> String {
    (0..n)
        .map(|i| format!("{prefix}-{i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn head_and_tail_are_kept() {
    let short = "x".repeat(100);
    assert!(!govern_text(&short, Some("/tmp/x")).elided);
    let cut = govern_text(&lines(2000, "line"), Some("/data/out.txt"));
    assert!(cut.elided && cut.text.starts_with("line-0\n") && cut.text.ends_with("line-1999"));
    let named = format!(
        "{} lines ({} chars) elided",
        cut.elided_lines, cut.elided_chars
    );
    assert!(
        cut.text.contains(&named) && cut.text.contains("/data/out.txt"),
        "{}",
        cut.text
    );
    for line in cut.text.lines().filter(|l| l.starts_with("line")) {
        assert!(line["line-".len()..].parse::<u32>().is_ok(), "{line}");
    }
    assert!(
        govern_text(&lines(2000, "line"), None)
            .text
            .contains("could not be saved")
    );
}

fn bash(tool: &str, stdout: &str) -> Value {
    json!({"hook_event_name": "PostToolUse", "tool_name": tool, "tool_input": {"command": "make smoke"},
        "tool_response": {"stdout": stdout, "stderr": "warn", "interrupted": false, "isImage": false},
        "tool_use_id": "toolu_1"})
}

#[tokio::test]
async fn big_shell_output_is_governed() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let big = lines(3000, "log");
    for (tool, out) in [("Bash", "BUILD SUCCESS"), ("Read", big.as_str())] {
        assert_eq!(
            post_tool_use(&mut ctx, &bash(tool, out)).await.output,
            json!({})
        );
    }
    let answer = post_tool_use(&mut ctx, &bash("Bash", &big)).await;
    let updated = &answer.output["hookSpecificOutput"]["updatedToolOutput"];
    assert_eq!(
        (&updated["interrupted"], &updated["stderr"]),
        (&json!(false), &json!("warn"))
    );
    let stdout = updated["stdout"].as_str().unwrap();
    assert!(stdout.contains("MARVIN output governor") && stdout.len() < big.len() / 4);
    let saved = p.data.join("tool-output/s1/toolu_1.txt");
    assert!(
        std::fs::read_to_string(&saved)
            .unwrap()
            .contains("log-2999")
    );
    assert!(stdout.contains(saved.to_str().unwrap()), "{stdout}");
    let mut off = DesignCtx::new(TurnSetup {
        governor: false,
        ..p.setup()
    });
    assert_eq!(
        post_tool_use(&mut off, &bash("Bash", &big)).await.output,
        json!({})
    );
}

/// What a finished call adds to the context.
async fn surfaced(ctx: &mut DesignCtx, tool: &str, key: &str, path: &str) -> String {
    let event = json!({"hook_event_name": "PostToolUse", "tool_name": tool,
        "tool_input": {key: path}, "tool_response": ""});
    said(post_tool_use(ctx, &event).await)
        .context
        .unwrap_or_default()
}

async fn on_read(p: &Project, ctx: &mut DesignCtx, rel: &str) -> String {
    surfaced(ctx, "Read", "file_path", &p.path(rel)).await
}

#[tokio::test]
async fn a_subdirectory_speaks_once_until_a_compaction() {
    let p = Project::new();
    p.write("CLAUDE.md", "ROOT");
    p.write("a/CLAUDE.md", "OUTER");
    p.write("a/b/AGENTS.md", "INNER");
    let mut ctx = p.ctx();
    let first = on_read(&p, &mut ctx, "a/b/f.ts").await;
    assert!(
        !first.contains("ROOT") && first.contains("a/CLAUDE.md"),
        "{first}"
    );
    assert!(first.find("OUTER").unwrap() < first.find("INNER").unwrap());
    let again = surfaced(&mut ctx, "Edit", "file_path", &p.path("a/b/f.ts")).await;
    assert_eq!(again, "");
    p.nested_reset();
    assert!(on_read(&p, &mut ctx, "a/b/f.ts").await.contains("INNER"));
}

#[tokio::test]
async fn which_calls_reach_instructions() {
    let p = Project::new();
    p.write("node_modules/pkg/AGENTS.md", "DEP");
    p.write(".marvin/plugins-stage/p/AGENTS.md", "PLUGIN");
    p.write("x/CLAUDE.md", "X");
    p.write("nb/CLAUDE.md", "NOTEBOOK RULES");
    p.write("rel/CLAUDE.md", "REL RULES");
    let other = Project::new();
    other.write("y/CLAUDE.md", "Y");
    let mut ctx = p.ctx();
    assert_eq!(on_read(&p, &mut ctx, "node_modules/pkg/i.js").await, "");
    assert_eq!(
        on_read(&p, &mut ctx, ".marvin/plugins-stage/p/s.md").await,
        ""
    );
    assert_eq!(
        surfaced(&mut ctx, "Read", "file_path", &other.path("y/f.ts")).await,
        ""
    );
    assert_eq!(surfaced(&mut ctx, "Bash", "command", "ls x").await, "");
    let notebook = surfaced(
        &mut ctx,
        "NotebookEdit",
        "notebook_path",
        &p.path("nb/a.ipynb"),
    )
    .await;
    assert!(notebook.contains("NOTEBOOK RULES"));
    assert!(
        surfaced(&mut ctx, "Read", "file_path", "rel/f.ts")
            .await
            .contains("REL RULES")
    );
}

#[tokio::test]
async fn rules_scoped_to_paths() {
    let p = Project::new();
    let rule = |paths: &str, body: &str| format!("---\npaths:\n  - \"{paths}\"\n---\n{body}");
    p.write(".claude/rules/api.md", &rule("src/api/**/*.ts", "API RULE"));
    p.write(".claude/rules/all.md", &rule("**", "EVERYTHING"));
    p.write(".claude/rules/bad.md", "---\npaths: [x\n---\nBAD");
    let mut ctx = p.ctx();
    let web = on_read(&p, &mut ctx, "src/web/b.ts").await;
    assert!(web.contains("EVERYTHING") && !web.contains("API RULE") && !web.contains("BAD"));
    let api = on_read(&p, &mut ctx, "src/api/a.ts").await;
    assert!(
        api.contains("API RULE") && api.contains(".claude/rules/api.md"),
        "{api}"
    );
    assert_eq!(on_read(&p, &mut ctx, "src/api/a.ts").await, "");
    p.nested_reset();
    assert!(
        on_read(&p, &mut ctx, "src/api/a.ts")
            .await
            .contains("API RULE")
    );
    p.nested_reset();
    let other = Project::new();
    assert_eq!(
        surfaced(&mut ctx, "Read", "file_path", &other.path("o.ts")).await,
        ""
    );
}
