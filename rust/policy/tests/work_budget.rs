//! The original's `work-budget.test.ts`: how much one classification may do.
//! Work is counted, not time, so every machine says the same.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Tests: a failed unwrap is a failed test.

use std::time::{Duration, Instant};

use marvin_policy::containment::{
    Decision, SessionTree, implementer_worktree_policy, local_only_integration_policy,
    session_worktree_policy,
};
use marvin_policy::gate::{ClassifyOptions, classify_tool_call};
use marvin_policy::metered_ci::{MeteredCiRisk, classify_metered_ci_risk};
use marvin_policy::paths::{PathAt, expand_word};
use marvin_policy::policy::{ToolPolicyClass, ToolPolicyDecision, tool_policy};
use marvin_policy::read_only_shell::{ReadScope, unproven_part};
use marvin_policy::shared_tree::classify_shared_tree_risk;
use marvin_policy::shell_commands::read_shell;
use marvin_policy::work::{
    MAX_LOOKUPS, MAX_STEPS, TOO_MUCH_TO_READ, Work, charge, classifying, work_done,
};
use serde_json::json;

mod common;
use common::env;

const PROJECT: &str = "/repo/proj";
const TREE: &str = "/repo/proj/.marvin/worktrees/tab-a";
const SIZE: usize = 100_000;

fn long(piece: &str) -> String {
    piece.repeat(SIZE.div_ceil(piece.len()))
}

fn bash(command: &str) -> ToolPolicyDecision {
    tool_policy(&env(), "Bash", &json!({ "command": command }), None)
}

/// The work one `tool_policy` call did.
fn counted(command: &str) -> (ToolPolicyDecision, Work) {
    classifying(|| (bash(command), work_done()))
}

fn too_much() -> ToolPolicyDecision {
    ToolPolicyDecision {
        class: ToolPolicyClass::Deny,
        reason: TOO_MUCH_TO_READ.into(),
    }
}

fn nested() -> String {
    long("find . -exec ")
}

fn many() -> String {
    let paths: Vec<String> = (0..MAX_LOOKUPS + 100)
        .map(|i| format!("/nowhere/d{i}/f"))
        .collect();
    format!("rm {}", paths.join(" "))
}

#[test]
fn a_long_pipeline_shares_each_commands_earlier_ones() {
    let shell = read_shell(
        "cat a | cat b | cat c | xargs rm",
        PathAt::new("/h", Some(".")),
    )
    .unwrap();
    for (i, c) in shell.commands.iter().enumerate() {
        let before: Vec<&str> = shell.before(c).map(|b| b.stage.as_str()).collect();
        let want: Vec<&str> = shell.commands[..i]
            .iter()
            .rev()
            .map(|b| b.stage.as_str())
            .collect();
        assert_eq!(before, want);
    }
}

#[test]
fn hostile_characters_are_read_within_the_budget() {
    let pieces = [
        "cat y | ",
        "rm x | ",
        "git push ",
        "git push --x ",
        "<<<",
        "<<a ",
        "sh -c ",
        "1",
        "\"\\",
        "\n",
        "# ",
        "kill $(",
        "pgrep x | ",
        "command -p ",
        "{",
        ")",
    ];
    for piece in pieces {
        for command in [long(piece), format!("git push {} x", long(piece))] {
            let start = Instant::now();
            let (decision, work) = counted(&command);
            assert_ne!(decision.class, ToolPolicyClass::Auto, "{piece:?}");
            assert!(work.steps <= MAX_STEPS, "{piece:?}: {work:?}");
            assert!(start.elapsed() < Duration::from_secs(10), "{piece:?}");
        }
    }
}

#[test]
fn a_word_of_braces_is_read_without_backtracking() {
    let at = PathAt::new("/h", Some("/w"));
    assert!(expand_word(&format!("{}/x", long("{")), at).is_some());
    assert!(expand_word("a/{b/c}", at).is_none());
}

#[test]
fn commands_nested_past_reading_are_refused() {
    for command in [nested(), long("git submodule foreach ")] {
        let (decision, work) = counted(&command);
        assert_eq!(decision, too_much());
        // It stopped at the limit rather than after the whole text.
        assert!(work.steps < MAX_STEPS + 4 * SIZE, "{work:?}");
    }
}

#[test]
fn tens_of_thousands_of_substitutions_are_not_read() {
    let (decision, work) = counted(&long("`"));
    assert_eq!(decision, too_much());
    assert!(work.steps < 4 * SIZE, "{work:?}");
}

#[test]
fn a_fixed_number_of_files_is_asked_about() {
    let (decision, work) = counted(&many());
    assert!(work.lookups <= MAX_LOOKUPS + 10, "{work:?}");
    assert_eq!(decision.class, ToolPolicyClass::Deny);
}

#[test]
fn each_gate_has_its_own_answer_for_a_command_not_read_to_the_end() {
    let env = env();
    for command in [nested(), many()] {
        let input = json!({ "command": command });
        let gate = classify_tool_call(&env, "Bash", &input, &ClassifyOptions::default());
        assert_eq!(gate.decision, Decision::Deny);
        let session = session_worktree_policy(&env, "Bash", &input, TREE, PROJECT).unwrap();
        assert_eq!(session.decision, Decision::Confirm);
        let implementer = implementer_worktree_policy(&env, "Bash", &input, TREE, PROJECT).unwrap();
        assert_eq!(implementer.decision, Decision::Deny);
        let scope = ReadScope::new(PROJECT, PROJECT, &env.home, &env.data_dir);
        assert!(unproven_part(&command, scope).unwrap().is_some());
    }
}

#[test]
fn the_same_answers_once_the_budget_is_gone_whatever_spent_it() {
    classifying(|| {
        charge(MAX_STEPS + 1);
        let risk = classify_metered_ci_risk("ls").unwrap().unwrap().risk;
        assert_eq!(risk, MeteredCiRisk::Unclear);
        assert!(classify_shared_tree_risk("ls").is_some());
        let input = json!({ "command": "ls" });
        let local =
            local_only_integration_policy("Bash", &input, Some(&SessionTree::Shared), None, None);
        assert_eq!(local.unwrap().decision, Decision::Deny);
        assert_eq!(bash("ls"), too_much());
    });
    assert_eq!(bash("ls").class, ToolPolicyClass::Auto);
}

#[test]
fn a_panic_leaves_no_budget_behind() {
    let spent = std::panic::catch_unwind(|| {
        classifying(|| {
            charge(MAX_STEPS + 1);
            panic!("inside");
        })
    });
    assert!(spent.is_err());
    assert!(charge(usize::MAX));
    assert_eq!(bash("ls").class, ToolPolicyClass::Auto);
}

#[test]
fn what_was_found_is_still_named() {
    for tail in [nested(), many()] {
        let decision = bash(&format!("rm -rf /etc; {tail}"));
        assert_eq!(decision.class, ToolPolicyClass::Deny);
        assert!(
            decision.reason.contains("rm -rf /etc"),
            "{}",
            decision.reason
        );
    }
}

#[test]
fn the_same_the_second_time_from_what_was_kept_or_not() {
    for command in [nested(), many(), long("cat y | ")] {
        let first = counted(&command);
        let second = counted(&command);
        assert_eq!(second.0, first.0);
        assert_eq!(second.1.steps, first.1.steps);
    }
}

/// The original walks `command -p command -p …` in a loop, however long it is.
#[test]
fn any_number_of_wrappers_are_walked() {
    let command = format!("{}rm -rf /x", "command -p ".repeat(5_000));
    let e = env();
    let read = read_shell(&command, PathAt::new(&e.home, None)).unwrap();
    assert!(read.commands.iter().any(|c| c.tool == "rm"));
}

/// Where the original answers, so does the port: no lower bound of its own.
#[test]
fn a_long_directory_or_deep_grouping_is_still_read() {
    let e = env();
    let dir = format!("/{}", vec!["d".repeat(99); 10].join("/"));
    let carried = format!("cd {dir}; cd {dir}; {}", "a;".repeat(40_000));
    let grouped = format!("{} ls", "(".repeat(250_000));
    for command in [carried, grouped] {
        assert!(read_shell(&command, PathAt::new(&e.home, None)).is_ok());
    }
}
