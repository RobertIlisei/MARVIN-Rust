//! `supervisor-dispatch.test.ts`: the cases of the tool gate.

#![allow(clippy::unwrap_used)]

use std::path::Path;

use marvin_supervisor::gate::{ToolDecision, hidden_deny, reads_hidden, tool_decision};
use serde_json::{Value, json};

fn allowed(
    tool: &str,
    input: &Value,
    work: &Path,
    own: &Path,
    server: Option<(&str, &str)>,
) -> bool {
    tool_decision(tool, input, &work.to_string_lossy(), own, server) == ToolDecision::Allow
}

#[test]
fn reads_stay_inside_the_project_and_off_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let own = dir.path().join("data/supervisor");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::create_dir_all(&own).unwrap();
    for (tool, input, expected) in [
        ("Read", json!({"file_path": ".env"}), false),
        ("Read", json!({"file_path": "config/.env.local"}), false),
        ("Read", json!({"file_path": "certs/server.pem"}), false),
        ("Read", json!({"file_path": ".ENV"}), false),
        ("Read", json!({"file_path": "certs/SERVER.PEM"}), false),
        ("Read", json!({"file_path": "keys/server.key"}), false),
        ("Read", json!({"file_path": "certs/ca.crt"}), false),
        ("Read", json!({"file_path": "deploy/prod.env"}), false),
        ("Grep", json!({"pattern": "k", "glob": "*.key"}), false),
        ("Read", json!({"file_path": "src/secrets.ts"}), true),
        ("Read", json!({"file_path": "src/billing.ts"}), true),
        ("Read", json!({"file_path": "/home/me/.ssh/config"}), false),
        ("Read", json!({"file_path": "../../etc/passwd"}), false),
        ("Read", json!({"file_path": own.join("token")}), false),
        ("Grep", json!({"pattern": "KEY", "path": ".env"}), false),
        ("Grep", json!({"pattern": "KEY", "glob": ".env*"}), false),
        ("Grep", json!({"pattern": "KEY", "path": "/Users"}), false),
        ("Grep", json!({"pattern": "invoice", "path": "src"}), true),
        ("Grep", json!({"pattern": "invoice"}), true),
        ("Glob", json!({"pattern": "**/.env*"}), false),
        ("Glob", json!({"pattern": "/Users/**/*.ts"}), false),
        ("Glob", json!({"pattern": "src/**/*.ts"}), true),
        ("Edit", json!({"file_path": "a.ts"}), false),
        ("Bash", json!({"command": "ls"}), false),
        ("Agent", json!({"subagent_type": "scout"}), false),
        ("AskUserQuestion", json!({"questions": []}), false),
        ("ToolSearch", json!({"query": "x"}), false),
    ] {
        assert_eq!(
            allowed(tool, &input, &work, &own, None),
            expected,
            "{tool} {input}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_followed_before_deciding() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(work.join("config")).unwrap();
    std::fs::write(work.join(".env"), "KEY=1\n").unwrap();
    std::os::unix::fs::symlink(work.join(".env"), work.join("config/current")).unwrap();
    let own = dir.path().join("own");
    assert!(!allowed(
        "Read",
        &json!({"file_path": "config/current"}),
        &work,
        &own,
        None
    ));
}

/// A tab set to "off" is not the supervisor's to look into: neither by a file
/// of its worktree nor by a search that starts in it or in MARVIN's folder.
#[test]
fn the_files_of_a_tab_that_is_off_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let tree = |name: &str| work.join(".marvin/worktrees").join(name);
    std::fs::create_dir_all(tree("tab-a/src")).unwrap();
    std::fs::create_dir_all(tree("tab-b/src")).unwrap();
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::os::unix::fs::symlink(tree("tab-a"), work.join("shortcut")).unwrap();
    let off = vec![tree("tab-a").to_string_lossy().into_owned()];
    let read = |tool: &str, input: Value| reads_hidden(tool, &input, &work.to_string_lossy(), &off);
    for (tool, input) in [
        ("Read", json!({"file_path": tree("tab-a/src/new.rs")})),
        (
            "Read",
            json!({"file_path": ".marvin/worktrees/tab-a/src/new.rs"}),
        ),
        ("Read", json!({"file_path": "shortcut"})),
        (
            "Grep",
            json!({"pattern": "x", "path": ".marvin/worktrees/tab-a"}),
        ),
        ("Grep", json!({"pattern": "x", "path": ".marvin/worktrees"})),
        (
            "Glob",
            json!({"pattern": ".marvin/worktrees/tab-*/src/*.rs"}),
        ),
    ] {
        assert!(read(tool, input.clone()), "{tool} {input}");
    }
    for (tool, input) in [
        ("Read", json!({"file_path": tree("tab-b/src/new.rs")})),
        ("Read", json!({"file_path": "src/new.rs"})),
        ("Grep", json!({"pattern": "x", "path": "src"})),
        ("Grep", json!({"pattern": "x"})),
    ] {
        assert!(!read(tool, input.clone()), "{tool} {input}");
    }
    let rules = hidden_deny(&off);
    assert_eq!(rules, [format!("Read(/{}/**)", off[0])]);
}

#[test]
fn servers_are_admitted_by_where_they_come_from() {
    let at = Path::new("/nowhere");
    let check = |tool: &str, server| allowed(tool, &json!({}), at, at, server);
    let ours = "mcp__marvin-supervise__answer";
    assert!(check(ours, Some(("marvin-supervise", "sdk"))));
    assert!(!check(ours, Some(("marvin-supervise", "stdio"))));
    assert!(!check(ours, None));
    let graph = "mcp__marvin-graph__graph_query";
    assert!(check(graph, Some(("marvin-graph", "sdk"))));
    assert!(!check(graph, Some(("marvin-graph", "stdio"))));
    for w in [
        "graph_save_result",
        "graph_reflect",
        "graph_export_callflow",
        "graph_index_schema",
    ] {
        assert!(
            !check(
                &format!("mcp__marvin-graph__{w}"),
                Some(("marvin-graph", "sdk"))
            ),
            "{w}"
        );
    }
    assert!(!check(
        "mcp__marvin-backlog__backlog_add",
        Some(("marvin-backlog", "sdk"))
    ));
}
