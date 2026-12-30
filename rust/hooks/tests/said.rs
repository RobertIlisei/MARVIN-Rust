//! What a refusal says of itself: where the rule comes from, what lifts it,
//! and nothing about how to get past it.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::{Effect, tool_failed};
use serde_json::{Value, json};

const TEXTS: &str = include_str!("../src/texts.rs");

#[test]
fn no_refusal_advertises_its_way_around() {
    for way in [
        "MARVIN_DESIGN_HOOKS",
        "refusals in",
        "refusals the",
        "bypass logged",
        "fires ONCE",
        "fires once",
        "this will not repeat",
    ] {
        assert!(!TEXTS.contains(way), "a text says {way:?}");
    }
}

/// Figures of one machine are not figures of the project a turn runs in.
#[test]
fn no_text_claims_a_measurement_nobody_made_here() {
    for claim in ["this project's sessions", "Measured", "tier set by you"] {
        assert!(!TEXTS.contains(claim), "a text says {claim:?}");
    }
}

fn stop_rule(extra: Value) -> Value {
    let mut rule = row(
        "r-notes",
        "deny",
        json!({"message": "Say why before you push.", "brake": "twice",
               "trigger": {"tool": "^Bash$", "field": "command", "pattern": "git push"}}),
    );
    for (key, value) in extra.as_object().unwrap() {
        rule[key] = value.clone();
    }
    rule
}

async fn refusal(rule: Value) -> String {
    let p = Project::new();
    p.rows(vec![rule]);
    let said = p.bash(&mut p.ctx(), "git push origin topic").await;
    said.deny.unwrap()
}

#[tokio::test]
async fn a_rule_says_who_it_comes_from_and_what_lifts_it() {
    let own = refusal(stop_rule(json!({"form": {"when": {"on": "command"}}}))).await;
    assert!(own.starts_with("Say why before you push."), "{own}");
    assert!(own.contains("written by the user"), "{own}");
    assert!(own.contains("ask the user"), "{own}");
    let found = refusal(stop_rule(json!({}))).await;
    assert!(found.contains("accepted by the user"), "{found}");
    assert!(!found.contains("written by the user"), "{found}");
    let skill = refusal(stop_rule(json!({"brake": "always", "trigger": {
        "tool": "^Bash$", "field": "command", "pattern": "git push",
        "requireSkillThisSession": ["quill-check", "quill-test"]}})))
    .await;
    assert!(
        skill.contains("Running `quill-check` or `quill-test` lifts it."),
        "{skill}"
    );
}

/// A gate that says "then retry" must not answer the retry with "it will fail
/// the same way".
#[tokio::test]
async fn a_refusal_is_no_failed_command() {
    let p = Project::new();
    p.repo();
    p.write(".env", "x\n");
    p.git(&["add", "-A"]);
    let mut ctx = p.ctx();
    let command = "git commit -m x";
    let first = p.bash(&mut ctx, command).await.deny.unwrap();
    assert_eq!(p.bash(&mut ctx, command).await.deny.unwrap(), first);
    p.skill(&mut ctx, "pr-review", true).await;
    p.skill(&mut ctx, "security-audit", true).await;
    let said = p.bash(&mut ctx, command).await;
    assert_eq!((said.deny, said.context), (None, None));
    // One that ran and failed is.
    tool_failed(
        &mut ctx,
        &json!({"tool_name": "Bash", "tool_input": {"command": command}}),
    );
    let told = p.bash(&mut ctx, command).await.context.unwrap();
    assert!(told.starts_with("[command retry"), "{told}");
}

#[tokio::test]
async fn an_edit_counts_once_it_was_made() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let file = json!({"file_path": p.path("notes.txt"), "content": "x"});
    // Asked for, and refused by the gate that comes after the rules.
    assert_eq!(p.pre(&mut ctx, "Write", file.clone()).await.deny, None);
    p.after(&mut ctx, "Write", file.clone(), false).await;
    assert_eq!(ctx.mutation_count, 0);
    p.after(&mut ctx, "Write", file, true).await;
    assert_eq!(ctx.mutation_count, 1);
}

#[tokio::test]
async fn both_refusals_of_one_commit_are_counted() {
    let p = Project::new();
    p.repo();
    p.graph();
    for n in 0..5 {
        p.write(&format!("src/f{n}.ts"), "export const a = 1;\n");
    }
    p.git(&["add", "src"]);
    let said = p.bash(&mut p.ctx(), "git commit -m x").await;
    assert!(said.deny.unwrap().contains("graph_change_impact"));
    for id in ["builtin:ship-review", "builtin:ship-impact"] {
        let fired = said
            .effects
            .iter()
            .filter(|e| matches!(e, Effect::RuleFired { id: i, bypass: false } if i == id));
        assert_eq!(fired.count(), 1, "{id}");
    }
}

/// A name that is a place says nothing to look for.
#[tokio::test]
async fn the_first_refusal_proposes_a_search_for_what_was_asked() {
    let p = Project::new();
    p.graph();
    let deny = |tool: &'static str, input: Value| {
        let p = &p;
        async move { p.pre(&mut p.ctx(), tool, input).await.deny.unwrap() }
    };
    let folder = p.root.file_name().unwrap().to_str().unwrap().to_string();
    let query = |text: &str| text.contains(&format!("query: \"{folder}\""));

    let everywhere = deny("Grep", json!({"pattern": "retryBudget"})).await;
    assert!(
        everywhere.contains("query: \"retryBudget\""),
        "{everywhere}"
    );
    let here = deny("Grep", json!({"pattern": "retry", "path": p.cwd()})).await;
    assert!(here.contains("query: \"retry\"") && !query(&here), "{here}");
    let shell = deny("Bash", json!({"command": "rg -n retryBudget ."})).await;
    assert!(!query(&shell), "{shell}");
    let shell = deny(
        "Bash",
        json!({"command": format!("rg -n retryBudget {}", p.cwd())}),
    )
    .await;
    assert!(!query(&shell), "{shell}");
    let files = deny("Glob", json!({"pattern": "**/*.ts"})).await;
    assert!(!files.contains("query: \"*"), "{files}");
    let read = deny("Read", json!({"file_path": p.path("src/budget.ts")})).await;
    assert!(read.contains("query: \"budget\""), "{read}");
}
