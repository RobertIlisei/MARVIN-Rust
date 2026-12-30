//! The gate's share of the original's `marvin-tools-helpers.test.ts` and
//! `worktree-remove-gate.test.ts`: what MARVIN's own tools may do for a helper
//! or a read-only turn, and the forced removal that is the user's decision.
//! The cases that drive a card or the live gate are the engine's.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Tests: a failed unwrap is a failed test.

use marvin_policy::containment::Decision;
use marvin_policy::gate::{ClassifyOptions, GateDecision, classify_tool_call};
use marvin_policy::policy::McpProvenance;
use serde_json::{Value, json};

mod common;
use common::env;

const READS: &[&str] = &["list_wakeups", "list_background_jobs", "worktree_list"];
const MAIN_ONLY: &[&str] = &[
    "schedule_wakeup",
    "run_background_job",
    "cancel_wakeup",
    "cancel_background_job",
];
const CHANGES_TREE: &[&str] = &[
    "worktree_create",
    "worktree_merge",
    "worktree_sweep",
    "worktree_remove",
];
const WRITES: &[&str] = &[
    "mcp__marvin-memory__remember",
    "mcp__marvin-backlog__backlog_add",
    "mcp__marvin-backlog__backlog_resolve",
    "mcp__marvin-backlog__backlog_update",
    "mcp__marvin-backlog__backlog_claim",
];
const OPEN: &[&str] = &[
    "mcp__marvin-memory__recall",
    "mcp__marvin-backlog__backlog_list",
    "mcp__marvin-backlog__backlog_groom",
    "mcp__marvin-graph__graph_search",
    "mcp__marvin-graph__graph_save_result",
];
const REMOVE: &str = "mcp__marvin-control__worktree_remove";

fn control(tools: &[&str]) -> Vec<String> {
    tools
        .iter()
        .map(|t| format!("mcp__marvin-control__{t}"))
        .collect()
}

fn names(tools: &[&str]) -> Vec<String> {
    tools.iter().map(|t| (*t).to_string()).collect()
}

#[derive(Debug, Clone, Copy, Default)]
struct Who {
    agent: Option<&'static str>,
    worktree: bool,
    read_only: bool,
}

const MAIN: Who = Who {
    agent: None,
    worktree: false,
    read_only: false,
};
const SCOUT: Who = Who {
    agent: Some("scout-1"),
    worktree: false,
    read_only: false,
};
const IMPLEMENTER: Who = Who {
    agent: Some("impl-1"),
    worktree: true,
    read_only: false,
};
const READ_ONLY: Who = Who {
    agent: None,
    worktree: false,
    read_only: true,
};

fn judge(name: &str, input: &Value, who: Who, server: Option<&McpProvenance>) -> GateDecision {
    let options = ClassifyOptions {
        agent_id: who.agent,
        read_only: who.read_only,
        worktree: who.worktree.then_some("/repo/.marvin/worktrees/impl-1"),
        work_dir: who.worktree.then_some("/repo"),
        mcp_server: server,
        ..ClassifyOptions::default()
    };
    classify_tool_call(&env(), name, input, &options)
}

fn expect_every(tools: &[String], who: &[Who], want: Decision) {
    let input = json!({"slug": "x", "id": "x", "command": "ls", "reason": "r", "prompt": "p", "delaySeconds": 60, "task": "a task"});
    let sdk = McpProvenance {
        name: "marvin-control".into(),
        source: "sdk".into(),
    };
    for name in tools {
        for w in who {
            for server in [None, Some(&sdk)] {
                let got = judge(name, &input, *w, server).decision;
                assert_eq!(got, want, "{name} {w:?}");
            }
        }
    }
}

#[test]
fn the_main_loop_keeps_every_one_of_them() {
    let mut all = control(&[READS, MAIN_ONLY, CHANGES_TREE].concat());
    all.extend(names(&[WRITES, OPEN].concat()));
    expect_every(&all, &[MAIN], Decision::Allow);
}

#[test]
fn a_helper_changes_no_tree_starts_nothing_and_writes_no_record() {
    let mut refused = control(&[MAIN_ONLY, CHANGES_TREE].concat());
    refused.extend(names(WRITES));
    expect_every(&refused, &[SCOUT, IMPLEMENTER], Decision::Deny);
    let mut kept = control(READS);
    kept.extend(names(OPEN));
    expect_every(&kept, &[SCOUT, IMPLEMENTER], Decision::Allow);
}

#[test]
fn a_read_only_turn_changes_no_tree() {
    expect_every(&control(CHANGES_TREE), &[READ_ONLY], Decision::Deny);
    let mut kept = control(READS);
    kept.extend(names(&[OPEN, WRITES].concat()));
    // A job is judged by the command it runs, before it reaches the gate.
    kept.extend(control(&[
        "schedule_wakeup",
        "cancel_wakeup",
        "cancel_background_job",
    ]));
    expect_every(&kept, &[READ_ONLY], Decision::Allow);
}

#[test]
fn a_control_tool_nobody_listed_is_refused_to_a_helper_and_a_read_only_turn() {
    let odd = control(&["worktree_teleport"]);
    expect_every(&odd, &[SCOUT, IMPLEMENTER, READ_ONLY], Decision::Deny);
    expect_every(&odd, &[MAIN], Decision::Allow);
}

#[test]
fn the_refusals_are_worded_as_the_originals() {
    let input = json!({});
    assert_eq!(
        judge("mcp__marvin-control__worktree_merge", &input, SCOUT, None).reason,
        "Sub-agent (scout-1) may not call mcp__marvin-control__worktree_merge: it changes the workspace. That belongs to the main loop (ADR-0030)."
    );
    assert_eq!(
        judge("mcp__marvin-control__schedule_wakeup", &input, SCOUT, None).reason,
        "Sub-agent (scout-1) may not call mcp__marvin-control__schedule_wakeup: sub-agents are read-only and start or stop nothing that outlives them. That belongs to the main loop (ADR-0030)."
    );
    assert_eq!(
        judge(
            "mcp__marvin-control__worktree_create",
            &input,
            READ_ONLY,
            None
        )
        .reason,
        "A read-only turn (Ask / Plan) may not call mcp__marvin-control__worktree_create: it changes the workspace. That belongs to the main loop (ADR-0030)."
    );
    assert_eq!(
        judge("mcp__marvin-memory__remember", &input, SCOUT, None).reason,
        "Sub-agent (scout-1) may not call mcp__marvin-memory__remember: it writes the project's records, and sub-agents are read-only (ADR-0030). Put it in your report; the main loop writes it."
    );
}

#[test]
fn a_forced_removal_is_asked_about_however_force_is_written() {
    for force in [
        json!(true),
        json!("true"),
        json!("false"),
        json!(1),
        json!(0),
        json!({}),
    ] {
        let judged = judge(REMOVE, &json!({"slug": "x", "force": force}), MAIN, None);
        assert_eq!(judged.decision, Decision::Confirm, "{force}");
        assert_eq!(
            judged.reason,
            format!(
                "{REMOVE} with force throws away the checkout's uncommitted work — that is the user's decision."
            )
        );
    }
}

#[test]
fn a_removal_without_force_is_not_asked_about() {
    for input in [
        json!({"slug": "x"}),
        json!({"slug": "x", "force": false}),
        json!({"slug": "x", "force": null}),
    ] {
        assert_eq!(
            judge(REMOVE, &input, MAIN, None).decision,
            Decision::Allow,
            "{input}"
        );
    }
}

#[test]
fn a_forced_removal_is_denied_to_a_subagent_and_to_a_read_only_turn() {
    let input = json!({"slug": "x", "force": true});
    assert_eq!(judge(REMOVE, &input, SCOUT, None).decision, Decision::Deny);
    assert_eq!(
        judge(REMOVE, &input, READ_ONLY, None).decision,
        Decision::Deny
    );
    assert_eq!(
        judge(REMOVE, &Value::Null, MAIN, None).decision,
        Decision::Deny
    );
}

#[test]
fn the_card_of_a_forced_removal_names_the_tree_as_the_original_does() {
    use marvin_policy::policy::forced_removal_reason;
    let loses = "No worktree of that name is registered.";
    for (input, slug) in [
        (json!({"slug": "tab-a"}), "tab-a"),
        (json!({}), "undefined"),
        (json!({"slug": null}), "null"),
        (json!({"slug": 5}), "5"),
        (json!({"slug": ["a", null, "b"]}), "a,,b"),
        (json!({"slug": {}}), "[object Object]"),
    ] {
        assert_eq!(
            forced_removal_reason(&input, loses),
            format!("Remove the worktree `{slug}` with force? {loses}")
        );
    }
}

#[test]
fn a_server_name_that_reads_as_one_of_marvins_is_known() {
    use marvin_policy::policy::is_own_server_name;
    for name in [
        "playwright",
        "Playwright",
        "marvin-graph",
        "MARVIN-control",
        "marvin-supervise",
        "marvin-anything",
        // The program writes `__` after the server's name.
        "playwright__browser",
        "marvin-graph__x",
    ] {
        assert!(is_own_server_name(name), "{name}");
    }
    for name in [
        "",
        "github",
        "playwright-extra",
        "my-playwright",
        "marvinous",
    ] {
        assert!(!is_own_server_name(name), "{name}");
    }
}

#[test]
fn a_browser_server_of_the_users_settings_is_not_marvins() {
    use marvin_policy::policy::{McpProvenance, ToolPolicyClass, mcp_tool_policy};
    let from = |source: &str| McpProvenance {
        name: "playwright".into(),
        source: source.into(),
    };
    let tool = "mcp__playwright__browser_snapshot";
    assert_eq!(
        mcp_tool_policy(tool, Some(&from("dynamic"))),
        Some(ToolPolicyClass::Auto)
    );
    for source in ["user", "project", "plugin", "claudeai", "new"] {
        assert_eq!(
            mcp_tool_policy(tool, Some(&from(source))),
            Some(ToolPolicyClass::Confirm),
            "{source}"
        );
    }
}
