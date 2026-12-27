//! `design-hooks.test.ts`: the built-in rows, the skill name rewrite, the
//! command retry and the search that would wait for input.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::json;

const READ: &str = "builtin:graphify-first";

fn gate(tier: &str, extra: serde_json::Value) -> Vec<serde_json::Value> {
    let mut all = json!({"builtin": true});
    for (k, v) in extra.as_object().unwrap() {
        all[k] = v.clone();
    }
    vec![row(READ, tier, all)]
}

#[tokio::test]
async fn a_row_decides_tier_state_and_message() {
    let p = Project::new();
    p.graph();
    // No row: the gate is what the code says.
    let mut ctx = p.ctx();
    let deny = p.read(&mut ctx, "src/a.ts").await.deny.unwrap();
    assert!(deny.contains("graphify-first"), "{deny}");

    p.rows(gate("nudge", json!({})));
    let mut ctx = p.ctx();
    let said = p.read(&mut ctx, "src/a.ts").await;
    assert_eq!(said.deny, None);
    assert!(said.context.unwrap().contains("graphify-first"));
    assert!(ctx.graphify_hook_fired);
    assert!(said.effects.contains(&Effect::RuleFired {
        id: READ.into(),
        bypass: false
    }));

    for quiet in [
        gate("deny", json!({"status": "retired"})),
        gate("prompt", json!({})),
    ] {
        p.rows(quiet);
        let mut ctx = p.ctx();
        let said = p.read(&mut ctx, "src/a.ts").await;
        assert_eq!((said.deny, said.context), (None, None));
    }
    assert!(p.rules.prompt_block("any").contains("graphify-first"));

    p.rows(gate(
        "deny",
        json!({"message": "Ask the graph first. Always."}),
    ));
    let mut ctx = p.ctx();
    let said = p.read(&mut ctx, "src/a.ts").await;
    assert_eq!(said.deny.as_deref(), Some("Ask the graph first. Always."));
}

#[tokio::test]
async fn a_project_skill_is_namespaced() {
    let p = Project::new();
    p.write(
        ".marvin/skills/server-ssh/SKILL.md",
        "# Skill: server-ssh\n",
    );
    let mut ctx = p.ctx();
    let input = json!({"skill": "server-ssh", "args": "x"});
    let said = p.pre(&mut ctx, "Skill", input).await;
    assert_eq!(
        said.output["hookSpecificOutput"]["updatedInput"],
        json!({"skill": "marvin-project-local:server-ssh", "args": "x"})
    );
    assert!(said.kinds().contains(&"skill.name.rewritten".into()));
    for (tool, input) in [
        ("Skill", json!({"skill": "marvin-project-local:server-ssh"})),
        ("Skill", json!({"skill": "pr-review"})),
        ("Bash", json!({"command": "server-ssh"})),
    ] {
        let said = p.pre(&mut ctx, tool, input.clone()).await;
        assert!(
            said.output["hookSpecificOutput"]["updatedInput"].is_null(),
            "{input}"
        );
    }
}

fn retry(said: &Said) -> bool {
    let text = said.context.as_deref().or(said.deny.as_deref());
    text.is_some_and(|t| t.starts_with("[command retry — advisory]"))
}

#[tokio::test]
async fn an_exact_re_run_of_a_failed_command_is_told_once() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let failed = |tool: &str, input| json!({"tool_name": tool, "tool_input": input});
    tool_failed(&mut ctx, &failed("Bash", json!({"command": "npm   test"})));
    tool_failed(&mut ctx, &failed("Read", json!({"file_path": "/x"})));
    let first = p.bash(&mut ctx, "npm test").await;
    assert!(retry(&first) && first.context.unwrap().contains("already failed once"));
    assert!(!retry(&p.bash(&mut ctx, "npm test").await));
    assert!(!retry(&p.bash(&mut ctx, "npm run other").await));
}

#[tokio::test]
async fn a_refusal_counts_as_a_failure() {
    let p = Project::new();
    p.repo();
    p.write(".env", "x\n");
    p.git(&["add", "-A"]);
    let mut ctx = p.ctx();
    let command = "git commit -m x";
    let first = p.bash(&mut ctx, command).await.deny.unwrap();
    let second = p.bash(&mut ctx, command).await.deny.unwrap();
    assert!(second.starts_with("[command retry — advisory]"), "{second}");
    assert!(second.ends_with(&first));
}

#[test]
fn a_search_without_a_path() {
    for (command, tool) in [
        (
            r#"rg -l "\bCustomerExportProfileRepository\b" --type java"#,
            "rg",
        ),
        (
            r#"for A in X Y; do echo "== $A <- $(rg -l "\b$A\b" --type java | rg -v "/$A\.java")"; done"#,
            "rg",
        ),
        ("rg foo | head -5", "rg"),
        ("grep -rn TODO", "grep"),
        ("rg -n -i 'transfer' -g '*.ts'", "rg"),
        ("rg -tjava -e Foo", "rg"),
        ("cd /repo && rg -c foo", "rg"),
        ("JAVA_HOME=/x rg foo", "rg"),
        ("/opt/homebrew/bin/rg foo", "rg"),
    ] {
        assert_eq!(searches_without_path(command), [tool], "{command}");
    }
    for command in [
        "rg foo .",
        "rg -l foo src/ apps/api",
        "rg -n -e Foo -g '*.ts' dir",
        "rg -tjava -e Foo .",
        "rg -A3 foo file.ts",
        "rg --type java Foo -- .",
        "echo x | rg foo",
        "cat f | grep -c x",
        "rg foo < file",
        "rg foo </dev/null",
        "rg foo <<'EOF'\nline\nEOF",
        "rg --files | head",
        "rg --version",
        "git grep foo",
        "find . -name '*.ts' | xargs grep -l foo",
        "rg 'a|b' .",
        "grep -e foo -e bar file",
        "ls",
    ] {
        assert!(searches_without_path(command).is_empty(), "{command}");
    }
}

#[tokio::test]
async fn the_waiting_search_is_refused_twice_then_let_go() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let command = "rg -l Foo --type java";
    for _ in 0..2 {
        let deny = p.bash(&mut ctx, command).await.deny.unwrap();
        assert!(
            deny.contains("search-stdin gate") && deny.contains("reads standard input"),
            "{deny}"
        );
    }
    let third = p.bash(&mut ctx, command).await;
    assert!(!third.deny.unwrap_or_default().contains("search-stdin gate"));
}
