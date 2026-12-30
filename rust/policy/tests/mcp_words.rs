//! What a card says about a tool of an MCP server.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use marvin_policy::mcp_words::{from_own_server, main_argument, mcp_tool_words};
use marvin_policy::policy::McpProvenance;
use serde_json::{Value, json};

const ELSEWHERE: &str = "(a server MARVIN did not register)";

fn own(tool: &str, input: Value) -> String {
    mcp_tool_words(tool, &input, false)
}

#[test]
fn an_own_tool_says_what_it_does_with_its_main_argument() {
    for (tool, input, said) in [
        (
            "mcp__marvin-control__worktree_merge",
            json!({"slug": "retry-backoff"}),
            "Merge the worktree retry-backoff",
        ),
        (
            "mcp__marvin-control__worktree_remove",
            json!({"slug": "retry-backoff"}),
            "Remove the worktree retry-backoff",
        ),
        (
            "mcp__marvin-control__worktree_remove",
            json!({"slug": "retry-backoff", "force": true}),
            "Remove the worktree retry-backoff and throw away its uncommitted work",
        ),
        (
            "mcp__marvin-control__run_background_job",
            json!({"command": "npm test", "reason": "r"}),
            "Run in the background: npm test",
        ),
        (
            "mcp__marvin-control__worktree_sweep",
            json!({}),
            "Remove every worktree that holds no work of its own",
        ),
        (
            "mcp__marvin-memory__remember",
            json!({"name": "a", "hook": "The queue is first in, first out"}),
            "Write down for later sessions: The queue is first in, first out",
        ),
        (
            "mcp__marvin-backlog__backlog_add",
            json!({"title": "Retry with backoff"}),
            "Add to the backlog: Retry with backoff",
        ),
        (
            "mcp__marvin-obsidian__obsidian_init",
            json!({}),
            "Set this project up as an Obsidian vault",
        ),
    ] {
        assert_eq!(own(tool, input), said);
    }
}

#[test]
fn an_own_tool_without_words_or_argument_says_its_name() {
    for (tool, input) in [
        ("mcp__marvin-graph__graph_query", json!({"question": "q"})),
        ("mcp__marvin-control__something_new", json!({"slug": "x"})),
        ("mcp__marvin-control__worktree_merge", json!({})),
        ("mcp__marvin-control__worktree_merge", json!({"slug": "  "})),
        (
            "mcp__marvin-control__worktree_merge",
            json!({"slug": ["x"]}),
        ),
        ("mcp__marvin-control__worktree_merge", Value::Null),
    ] {
        assert_eq!(own(tool, input), tool);
    }
}

#[test]
fn every_other_server_is_named_as_one() {
    let input = json!({"slug": "x"});
    for tool in [
        "mcp__plugin_docs_docs__search",
        "mcp__marvin-controls__worktree_merge",
        "mcp__Marvin-Control__worktree_merge",
    ] {
        assert_eq!(own(tool, input.clone()), format!("{tool} {ELSEWHERE}"));
    }
    // A server from elsewhere that borrowed one of MARVIN's names.
    let tool = "mcp__marvin-control__worktree_merge";
    assert_eq!(
        mcp_tool_words(tool, &input, true),
        format!("{tool} {ELSEWHERE}")
    );
}

#[test]
fn a_long_argument_is_cut_and_says_so() {
    let tool = "mcp__marvin-control__run_background_job";
    let long = "x".repeat(200);
    let said = own(tool, json!({ "command": long }));
    assert_eq!(said, format!("Run in the background: {}…", "x".repeat(119)));
    let said = own(tool, json!({"command": "make\nmake test\nmake lint"}));
    assert_eq!(said, "Run in the background: make (+2 more lines)");
    assert_eq!(
        main_argument(tool, &json!({"command": " make "})),
        Some(("command", "make"))
    );
}

#[test]
fn the_source_says_whose_a_server_is() {
    let memory = "mcp__marvin-memory__recall";
    let browser = "mcp__playwright__browser_click";
    for (tool, source, own) in [
        (memory, Some("sdk"), true),
        (memory, Some("dynamic"), false),
        (memory, Some("user"), false),
        (memory, Some("unreadable"), false),
        (memory, None, false),
        (browser, Some("dynamic"), true),
        (browser, Some("project"), false),
        (browser, None, false),
        ("mcp__playwrights__browser_click", Some("dynamic"), false),
        ("mcp__other__do", Some("sdk"), false),
        ("Bash", Some("sdk"), false),
    ] {
        let server = source.map(|s| McpProvenance {
            name: "n".into(),
            source: s.into(),
        });
        assert_eq!(
            from_own_server(tool, server.as_ref()),
            own,
            "{tool} {source:?}"
        );
    }
}

/// MARVIN starts the browser's server, though it is not one of its own.
#[test]
fn the_browsers_tools_say_their_name() {
    let tool = "mcp__playwright__browser_click";
    let input = json!({"element": "Buy"});
    assert_eq!(own(tool, input.clone()), tool);
    assert_eq!(
        mcp_tool_words(tool, &input, true),
        format!("{tool} {ELSEWHERE}")
    );
}
