//! `graph-cycles.test.ts`, `graph-lookup.test.ts`,
//! `graph-query-errors.test.ts` and `deferred-tools.test.ts`.

mod common;

use std::fs;

use common::*;
use marvin_graph::graphify::{cycles_args, format_cycles, lookup_args, lookup_version_message};
use marvin_graph::mcp::graph_server;
use serde_json::json;

const RAW: &str = "Import cycles (3 found):\n  \
    1. apps/web/src/a.ts -> apps/web/src/b.ts -> apps/web/src/a.ts (length 2)\n  \
    2. apps/web/src/a.ts -> apps/web/src/ui/index.ts -> apps/web/src/a.ts (length 2)\n  \
    3. apps/web/src/c.ts -> apps/web/src/b.ts -> apps/web/src/c.ts (length 2)";

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn logged(log: &std::path::Path) -> String {
    fs::read_to_string(log).unwrap_or_default()
}

#[test]
fn cycles_passes_top_and_the_graph() {
    for (limit, top) in [(None, "20"), (Some(5), "5"), (Some(900), "50")] {
        assert_eq!(
            cycles_args(limit, "G"),
            owned(&["cycles", "--top", top, "--graph", "G"])
        );
    }
}

#[tokio::test]
async fn cycles_are_gated_on_the_version() {
    for (version, refused) in [
        ("0.9.122", true),
        ("0.9.123", false),
        ("0.10.0", false),
        ("unreadable", false),
    ] {
        let mut p = project();
        p.versioned_graphify(version, "echo x");
        let r = p.call("graph_cycles", json!({})).await;
        assert_eq!(
            r.text.contains("needs graphify 0.9.123"),
            refused,
            "{version}: {}",
            r.text
        );
    }
}

#[test]
fn prints_the_shared_folder_once() {
    let out = format_cycles(RAW);
    assert!(out.contains("paths relative to apps/web/src/"));
    assert!(out.contains("a.ts -> b.ts -> a.ts (length 2)"));
    assert!(!out.contains("apps/web/src/b.ts"));
}

#[test]
fn bounds_a_huge_cycle_list() {
    let lines: Vec<String> = (0..900)
        .map(|i| format!("  {}. x/very/long/path/file{i}.ts -> y/other/path/file{i}.ts -> x/very/long/path/file{i}.ts (length 2)", i + 1))
        .collect();
    let out = format_cycles(&format!("Import cycles (900 found):\n{}", lines.join("\n")));
    assert!(out.len() < 6600);
    assert!(out.contains("more cycle(s) not shown"));
}

#[tokio::test]
async fn graph_cycles_runs_the_command() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.131", &format!("cat <<'EOF'\n{RAW}\nEOF"));
    let r = p.call("graph_cycles", json!({"limit": 3})).await;
    assert!(!r.is_error);
    assert!(r.text.contains("Import cycles (3 found)"));
    assert!(logged(&log).starts_with("cycles --top 3 --graph "));
    assert!(logged(&log).trim_end().ends_with("graph.json"));
}

#[tokio::test]
async fn graph_cycles_on_an_old_graphify_does_not_run() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.100", "echo should-not-run");
    let r = p.call("graph_cycles", json!({})).await;
    assert!(r.is_error && r.text.contains("needs graphify 0.9.123"));
    assert_eq!(logged(&log), "");
}

#[tokio::test]
async fn graph_cycles_is_code_only() {
    let mut p = project();
    p.versioned_graphify("0.9.131", "echo x");
    assert!(
        p.call("graph_cycles", json!({"scope": "knowledge"}))
            .await
            .is_error
    );
}

/// Kind, target, second target, depth, and the arguments before `--graph`.
type Case<'a> = (
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<i64>,
    &'a [&'a str],
);

#[test]
fn builds_lookup_arguments() {
    let cases: [Case; 8] = [
        ("def", "foo", None, None, &["def", "foo"]),
        ("callers", "foo", None, None, &["callers", "foo"]),
        (
            "callers",
            "foo",
            None,
            Some(2),
            &["callers", "foo", "--depth", "2"],
        ),
        ("callees", "Class.m", None, None, &["callees", "Class.m"]),
        ("chain", "a", Some("b"), None, &["chain", "a", "b"]),
        (
            "importers",
            "src/x.ts",
            None,
            None,
            &["importers", "src/x.ts"],
        ),
        ("tests", "foo", None, None, &["tests", "foo"]),
        ("outline", "src/x.ts", None, None, &["outline", "src/x.ts"]),
    ];
    for (kind, target, target2, depth, head) in cases {
        let mut want = owned(head);
        want.extend(owned(&["--graph", "G"]));
        assert_eq!(
            lookup_args(kind, target, target2, depth, "G").ok(),
            Some(want),
            "{kind}"
        );
    }
}

#[test]
fn refuses_a_target_that_reads_as_an_option() {
    assert!(lookup_args("def", "--graph", None, None, "G").is_err());
    assert!(lookup_args("chain", "a", Some("-x"), None, "G").is_err());
}

#[test]
fn chain_needs_a_second_target_and_depth_one_adds_no_flag() {
    assert!(lookup_args("chain", "a", None, None, "G").is_err());
    assert_eq!(
        lookup_args("callers", "a", None, Some(1), "G").ok(),
        Some(owned(&["callers", "a", "--graph", "G"]))
    );
}

#[tokio::test]
async fn lookup_is_gated_on_the_version() {
    for (version, refused) in [
        ("0.9.118", true),
        ("0.9.127", false),
        ("0.10.0", false),
        ("unreadable", false),
    ] {
        let mut p = project();
        p.versioned_graphify(version, "echo x");
        let r = p
            .call("graph_lookup", json!({"kind": "def", "target": "foo"}))
            .await;
        assert_eq!(r.text.contains("0.9.127"), refused, "{version}: {}", r.text);
    }
    assert!(lookup_version_message(Some([0, 9, 118])).contains("installed: 0.9.118"));
}

#[tokio::test]
async fn lookup_returns_stdout() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.127", "echo 'src/a.ts:12  function foo()'");
    let r = p
        .call("graph_lookup", json!({"kind": "def", "target": "foo"}))
        .await;
    assert!(!r.is_error);
    assert_eq!(r.text, "src/a.ts:12  function foo()");
    assert!(logged(&log).starts_with("def foo --graph "));
    assert!(logged(&log).trim_end().ends_with("graphify-out/graph.json"));
}

async fn looked(body: &str, args: serde_json::Value) -> Said {
    let mut p = project();
    p.versioned_graphify("0.9.129", body);
    p.call("graph_lookup", args).await
}

#[tokio::test]
async fn lookup_ignores_warnings_beside_an_answer() {
    let r = looked(
        "echo 'warning: graphify 0.9.131 is available' >&2\necho 'answer line'",
        json!({"kind": "outline", "target": "src/a.ts"}),
    )
    .await;
    assert_eq!(r.text, "answer line");
}

#[tokio::test]
async fn lookup_falls_back_to_stderr() {
    let r = looked(
        "echo 'nothing here' >&2",
        json!({"kind": "tests", "target": "foo"}),
    )
    .await;
    assert!(r.text.contains("returned no output") && r.text.contains("nothing here"));
}

#[tokio::test]
async fn lookup_keeps_the_candidates_on_exit_3() {
    let r = looked(
        "echo \"ambiguous: 'foo' matches 2 definitions\" >&2\necho '    id: a_foo' >&2\nexit 3",
        json!({"kind": "def", "target": "foo"}),
    )
    .await;
    assert!(r.is_error && r.text.contains("id: a_foo"));
}

#[tokio::test]
async fn lookup_shows_the_no_match_hint() {
    let r = looked(
        "echo \"not found: no symbol matching 'zz'\" >&2\nexit 4",
        json!({"kind": "def", "target": "zz"}),
    )
    .await;
    assert!(r.is_error && r.text.contains("not found: no symbol matching 'zz'"));
}

#[tokio::test]
async fn lookup_on_an_old_graphify_is_one_line() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.118", "echo should-not-run");
    let r = p
        .call("graph_lookup", json!({"kind": "def", "target": "foo"}))
        .await;
    assert!(r.is_error);
    assert_eq!(r.text, lookup_version_message(Some([0, 9, 118])));
    assert!(!r.text.contains('\n'));
    assert_eq!(logged(&log), "");
}

#[tokio::test]
async fn lookup_names_the_version_on_an_unknown_command() {
    let mut p = project();
    p.graphify("echo \"error: unknown command 'def'\" >&2\nexit 1");
    let r = p
        .call("graph_lookup", json!({"kind": "def", "target": "foo"}))
        .await;
    assert!(r.text.contains("0.9.127"));
}

#[tokio::test]
async fn lookup_refuses_chain_without_a_second_target() {
    let r = looked("echo x", json!({"kind": "chain", "target": "a"})).await;
    assert!(r.is_error && r.text.contains("target2"));
}

#[tokio::test]
async fn query_passes_each_seed() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.127", "echo ok");
    p.call(
        "graph_query",
        json!({"question": "who", "seed": ["fooFn", "src/a.ts"]}),
    )
    .await;
    assert!(logged(&log).contains("--seed fooFn --seed src/a.ts"));
    fs::remove_file(&log).expect("rm");
    p.call("graph_query", json!({"question": "who"})).await;
    assert!(!logged(&log).contains("--seed"));
}

#[tokio::test]
async fn query_keeps_the_candidates_on_exit_3() {
    let mut p = project();
    p.graphify("echo \"Ambiguous: 'fact' matches 2 nodes in different files.\"\necho '    id: apps_api_order_fact'\necho 'Retry with the full node id.'\nexit 3");
    let r = p.call("graph_query", json!({"question": "fact"})).await;
    for want in [
        "graphify query failed",
        "id: apps_api_order_fact",
        "Retry with the full node id.",
    ] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
}

#[tokio::test]
async fn query_names_the_missing_extra() {
    let mut p = project();
    p.graphify("echo \"ModuleNotFoundError: No module named 'anyio'\" >&2\nexit 1");
    let r = p
        .call("graph_query", json!({"question": "how does x work"}))
        .await;
    assert!(r.text.contains(marvin_graph::graphify::EXTRAS_HINT));
}

const ALWAYS: [&str; 6] = [
    "graph_affected",
    "graph_change_impact",
    "graph_lookup",
    "graph_neighbors",
    "graph_query",
    "graph_search",
];

#[test]
fn offers_eighteen_tools_and_defers_all_but_six() {
    let p = project();
    let server = graph_server(p.engine(), p.root.clone(), p.root.clone());
    assert_eq!(
        (server.name.as_str(), server.tools.len()),
        ("marvin-graph", 18)
    );
    assert!(server.always_load);
    // `Tool` keeps its fields to itself: the listing the server is built from
    // says which are deferred.
    let listed: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../src/tools.json")).expect("listing");
    let mut loaded: Vec<&str> = listed
        .iter()
        .filter(|t| t["_meta"]["anthropic/alwaysLoad"] == json!(true))
        .filter_map(|t| t["name"].as_str())
        .collect();
    loaded.sort_unstable();
    assert_eq!(listed.len(), 18);
    assert_eq!(loaded, ALWAYS);
}
