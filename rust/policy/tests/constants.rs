//! The original tests that read a constant instead of calling a function, so
//! the replay cannot carry them. One `#[test]` per original case.

use std::collections::HashSet;

use marvin_policy::fs_constants::{
    HARD_DENY_DIR_SEGMENTS, IGNORE_DIR_NAMES, SECRET_FILE_PATTERN_COUNT, SECRET_READ_GLOBS,
    is_marvin_scratch_dir, is_secret_file_name, is_secret_read_name, secret_read_deny,
};
use marvin_policy::gate::{
    HARMLESS_BUILTIN_TOOLS, MAIN_DISALLOWED_TOOLS, OUTWARD_BUILTIN_TOOLS, SHELL_BUILTIN_TOOLS,
};
use marvin_policy::policy::{KNOWN_TOOL_NAMES, marvin_tool_refusal};

#[test]
fn ignore_dir_names_includes_core_build_and_cache_dirs() {
    for name in ["node_modules", ".git", ".next", ".turbo", "dist", "build"] {
        assert!(IGNORE_DIR_NAMES.contains(&name), "{name}");
    }
}

#[test]
fn ignore_dir_names_includes_python_venv_and_cache_dirs() {
    for name in [".venv", "venv", "__pycache__"] {
        assert!(IGNORE_DIR_NAMES.contains(&name), "{name}");
    }
}

#[test]
fn hard_deny_is_ignore_minus_ds_store_plus_graphify_out() {
    for seg in HARD_DENY_DIR_SEGMENTS
        .iter()
        .filter(|s| **s != "graphify-out")
    {
        assert!(IGNORE_DIR_NAMES.contains(seg), "{seg}");
    }
    assert!(!HARD_DENY_DIR_SEGMENTS.contains(&".DS_Store"));
    // And nothing else is missing.
    assert_eq!(HARD_DENY_DIR_SEGMENTS.len(), IGNORE_DIR_NAMES.len());
}

#[test]
fn hard_deny_denies_git_and_node_modules() {
    assert!(HARD_DENY_DIR_SEGMENTS.contains(&".git"));
    assert!(HARD_DENY_DIR_SEGMENTS.contains(&"node_modules"));
}

#[test]
fn secret_file_patterns_do_not_silently_become_empty() {
    const { assert!(SECRET_FILE_PATTERN_COUNT > 0) };
}

#[test]
fn graphify_out_remains_hard_denied_for_user_writes() {
    assert!(HARD_DENY_DIR_SEGMENTS.contains(&"graphify-out"));
    assert!(!is_marvin_scratch_dir("src", "graphify-out"));
}

#[test]
fn known_tool_names_contains_every_tool_with_a_policy_entry() {
    for name in [
        "Bash",
        "Edit",
        "Write",
        "Read",
        "Grep",
        "Glob",
        "WebFetch",
        "WebSearch",
        "Task",
        "Agent",
        "NotebookEdit",
    ] {
        assert!(KNOWN_TOOL_NAMES.contains(&name), "{name}");
    }
}

#[test]
fn known_tool_names_holds_no_stray_name() {
    assert!(!KNOWN_TOOL_NAMES.contains(&"Spawn"));
    assert!(!KNOWN_TOOL_NAMES.contains(&"NotebookRead"));
}

fn classified() -> HashSet<&'static str> {
    [
        KNOWN_TOOL_NAMES,
        SHELL_BUILTIN_TOOLS,
        OUTWARD_BUILTIN_TOOLS,
        HARMLESS_BUILTIN_TOOLS,
        MAIN_DISALLOWED_TOOLS,
    ]
    .into_iter()
    .flatten()
    .copied()
    .collect()
}

/// `BUILTIN_TOOL_NAMES` of Agent SDK 0.3.354. A newer SDK is the executor's to
/// check: this crate does not depend on it.
const SDK_BUILTIN_TOOL_NAMES: &[&str] = &[
    "Agent",
    "Artifact",
    "AskUserQuestion",
    "Bash",
    "ClaudeDesign",
    "CronCreate",
    "CronDelete",
    "CronList",
    "Edit",
    "EndConversation",
    "EnterPlanMode",
    "EnterWorktree",
    "ExitPlanMode",
    "ExitWorktree",
    "Glob",
    "Grep",
    "ListAgents",
    "ListMcpResourcesTool",
    "LSP",
    "Monitor",
    "NotebookEdit",
    "OfferChromeSetup",
    "PowerShell",
    "Projects",
    "propose_skills",
    "PushNotification",
    "Read",
    "ReadMcpResourceDirTool",
    "ReadMcpResourceTool",
    "ReadNotifications",
    "RemoteTrigger",
    "ReportFindings",
    "ScheduleWakeup",
    "SendFeedback",
    "SendMessage",
    "SendUserFile",
    "SendUserMessage",
    "SetGoal",
    "ShareOnboardingGuide",
    "ShowOnboardingRolePicker",
    "Skill",
    "SubagentHandback",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskStop",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "WaitForMcpServers",
    "WebFetch",
    "WebSearch",
    "Workflow",
    "Write",
];

#[test]
fn every_builtin_the_sdk_ships_is_classified() {
    let classified = classified();
    let unclassified: Vec<_> = SDK_BUILTIN_TOOL_NAMES
        .iter()
        .filter(|t| !classified.contains(*t))
        .collect();
    assert!(unclassified.is_empty(), "{unclassified:?}");
}

#[test]
fn no_legacy_alias_maps_onto_an_unknown_tool() {
    // `LEGACY_TOOL_NAME_ALIASES` targets of the same SDK.
    let targets = [
        "Agent",
        "TaskStop",
        "ListAgents",
        "SendUserMessage",
        "ListMcpResourcesTool",
        "ReadMcpResourceTool",
        "ReadMcpResourceDirTool",
        "SetGoal",
    ];
    let classified = classified();
    for target in targets {
        assert!(classified.contains(target), "{target}");
    }
}

#[test]
fn a_runtime_dispatched_reader_never_opens_keys_or_env_files_in_any_case() {
    for name in [
        ".env",
        ".ENV.local",
        "prod.env",
        "a.PEM",
        "server.key",
        "ca.crt",
        "b.p12",
        "app.keystore",
        "id_rsa",
        "id_ecdsa.pub",
        ".npmrc",
        "credentials",
        "secrets.yml",
        "secrets.yaml",
    ] {
        assert!(is_secret_read_name(name), "{name}");
    }
    for name in [
        "env.ts",
        "secrets.ts",
        "credentials.md",
        "monkey",
        "key.json",
        "envfile",
        "a.pem.txt",
    ] {
        assert!(!is_secret_read_name(name), "{name}");
    }
}

#[test]
fn the_readers_list_covers_the_write_policys_and_is_one_rule_per_name() {
    for name in [
        ".env",
        ".env.x",
        "a.pem",
        "id_rsa.pub",
        "id_ed25519",
        "a.p12",
        "a.pfx",
    ] {
        assert!(
            is_secret_file_name(name) && is_secret_read_name(name),
            "{name}"
        );
    }
    let deny = secret_read_deny();
    assert_eq!(deny.len(), SECRET_READ_GLOBS.len());
    assert!(deny.contains(&"Read(**/*.key)".to_string()));
}

/// Tools the program can offer that its SDK's list leaves out.
#[test]
fn a_builtin_outside_the_list_is_never_allowed_by_default() {
    use marvin_policy::PolicyEnv;
    use marvin_policy::containment::Decision;
    use marvin_policy::gate::{ClassifyOptions, classify_tool_call};
    let env = PolicyEnv::from_process();
    let input = serde_json::json!({});
    let ask =
        |name: &str, options: &ClassifyOptions| classify_tool_call(&env, name, &input, options);
    let main = ClassifyOptions::default();
    for name in ["CodeHost", "McpEvents"] {
        assert_eq!(ask(name, &main).decision, Decision::Confirm, "{name}");
    }
    let unknown = ask("REPL", &main);
    assert_eq!(unknown.decision, Decision::Confirm);
    assert_eq!(unknown.telemetry[0]["kind"], "gate.unknown_tool");
    assert_eq!(unknown.telemetry[0]["tool"], "REPL");
    let sub = ClassifyOptions {
        agent_id: Some("a-1"),
        ..ClassifyOptions::default()
    };
    assert_eq!(ask("REPL", &sub).decision, Decision::Deny);
    let read_only = ClassifyOptions {
        read_only: true,
        ..ClassifyOptions::default()
    };
    assert_eq!(ask("REPL", &read_only).decision, Decision::Deny);
    for name in HARMLESS_BUILTIN_TOOLS {
        assert_eq!(ask(name, &main).decision, Decision::Allow, "{name}");
        assert!(ask(name, &main).telemetry.is_empty(), "{name}");
    }
    for name in MAIN_DISALLOWED_TOOLS {
        for (options, agent) in [(&main, false), (&read_only, false), (&sub, true)] {
            let refused = ask(name, options);
            assert_eq!(refused.decision, Decision::Deny, "{name}");
            assert!(refused.telemetry.is_empty(), "{name}: told as unknown");
            let reason = refused.reason;
            assert!(reason.contains("not offered in MARVIN, so it was not run. "));
            // What it names instead is something this caller may use.
            for own in ["schedule_wakeup", "run_background_job", "worktree_create"] {
                let own = format!("mcp__marvin-control__{own}");
                let usable = marvin_tool_refusal(&own, options.agent_id, options.read_only);
                assert!(
                    !reason.contains(&own) || usable.is_none(),
                    "{name}: {reason}"
                );
            }
            if ["Yield", "ScheduleWakeup"].contains(name) {
                assert_eq!(reason.contains("schedule_wakeup"), !agent, "{reason}");
                assert_eq!(reason.contains("your report"), agent, "{reason}");
            }
        }
    }
}
