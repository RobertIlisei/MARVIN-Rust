//! What the graph tools pass to graphify, what they make of its answers, and
//! which tools there are.

mod common;

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use marvin_graph::Graph;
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
        let r = p.call("graph_summary", json!({"show": "cycles"})).await;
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
    let r = p
        .call("graph_summary", json!({"show": "cycles", "limit": 3}))
        .await;
    assert!(!r.is_error);
    assert!(r.text.contains("Import cycles (3 found)"));
    assert!(logged(&log).starts_with("cycles --top 3 --graph "));
    assert!(logged(&log).trim_end().ends_with("graph.json"));
}

#[tokio::test]
async fn graph_cycles_on_an_old_graphify_does_not_run() {
    let mut p = project();
    let log = p.versioned_graphify("0.9.100", "echo should-not-run");
    let r = p.call("graph_summary", json!({"show": "cycles"})).await;
    assert!(r.is_error && r.text.contains("needs graphify 0.9.123"));
    assert_eq!(logged(&log), "");
}

#[tokio::test]
async fn graph_cycles_is_code_only() {
    let mut p = project();
    p.versioned_graphify("0.9.131", "echo x");
    assert!(
        p.call(
            "graph_summary",
            json!({"show": "cycles", "scope": "knowledge"})
        )
        .await
        .is_error
    );
}

#[test]
fn builds_lookup_arguments() {
    for (kind, target, target2, head) in [
        ("def", "foo", None, vec!["def", "foo"]),
        ("callees", "Class.m", None, vec!["callees", "Class.m"]),
        ("chain", "a", Some("b"), vec!["chain", "a", "b"]),
        ("importers", "src/x.ts", None, vec!["importers", "src/x.ts"]),
        ("outline", "src/x.ts", None, vec!["outline", "src/x.ts"]),
    ] {
        let mut want = owned(&head);
        want.extend(owned(&["--graph", "G"]));
        assert_eq!(
            lookup_args(kind, target, target2, "G").ok(),
            Some(want),
            "{kind}"
        );
    }
}

#[test]
fn refuses_a_target_that_reads_as_an_option() {
    assert!(lookup_args("def", "--graph", None, "G").is_err());
    assert!(lookup_args("chain", "a", Some("-x"), "G").is_err());
}

#[test]
fn chain_needs_a_second_target() {
    assert!(lookup_args("chain", "a", None, "G").is_err());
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
        json!({"kind": "importers", "target": "foo"}),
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

/// The graph has no link for many calls: its silence is no proof.
#[tokio::test]
async fn a_chain_that_is_not_there_says_what_the_graph_misses() {
    let ask = json!({"kind": "chain", "target": "start", "target2": " Store.save "});
    let r = looked("echo \"no call path from 'start' to 'save'\"", ask.clone()).await;
    assert!(!r.is_error);
    for want in [
        "no call path from 'start' to 'save' in the graph",
        "The graph misses calls",
        "no proof",
        "graph_affected on 'Store.save'",
    ] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
    let found = "a.rs:3  start() -> save()  save(1)";
    let r = looked(&format!("echo '{found}'"), ask).await;
    assert_eq!(r.text, found);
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

const ALWAYS: [&str; 5] = [
    "graph_affected",
    "graph_change_impact",
    "graph_lookup",
    "graph_query",
    "graph_search",
];

fn listing() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!("../src/tools.json")).expect("listing")
}

#[tokio::test]
async fn offers_eight_tools_and_defers_all_but_five() {
    let listed = listing();
    let mut loaded: Vec<&str> = listed
        .iter()
        .filter(|t| t["_meta"]["anthropic/alwaysLoad"] == json!(true))
        .filter_map(|t| t["name"].as_str())
        .collect();
    loaded.sort_unstable();
    assert_eq!(listed.len(), 8);
    assert_eq!(loaded, ALWAYS);
    let p = project();
    let server = graph_server(p.engine(), p.root.clone(), p.root.clone());
    assert_eq!(server.name, "marvin-graph");
    assert!(server.always_load);
    let ask = |method: &str, params: serde_json::Value| {
        let server = server.clone();
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        async move { server.handle(&message).await }
    };
    let offered = ask("tools/list", json!({})).await;
    let names = |list: &[serde_json::Value]| -> Vec<String> {
        list.iter()
            .filter_map(|t| t["name"].as_str().map(str::to_string))
            .collect()
    };
    let tools = offered["result"]["tools"].as_array().expect("tools");
    assert_eq!(names(tools), names(&listed));
    // Not offered, and still answered.
    let old = ask(
        "tools/call",
        json!({"name": "graph_save_result", "arguments": {}}),
    )
    .await;
    assert!(old.to_string().contains("This tool is gone"), "{old}");
}

/// Every turn carries these texts.
#[test]
fn the_tool_texts_stay_short_and_promise_nothing_the_graph_cannot_hold() {
    let listed = listing();
    let size = |always: bool| -> usize {
        listed
            .iter()
            .filter(|t| t["_meta"]["anthropic/alwaysLoad"] == json!(always))
            .map(|t| t.to_string().len())
            .sum()
    };
    assert!(size(true) < 7200, "{}", size(true));
    assert!(size(false) < 3600, "{}", size(false));
    let all = include_str!("../src/tools.json");
    for word in [
        "dead code",
        "36",
        "MUST",
        "graph_neighbors",
        "graph_save_result",
    ] {
        assert!(!all.contains(word), "{word}");
    }
}

#[tokio::test]
async fn a_third_branch_check_waits_and_then_runs_beside_the_others() {
    let p = project();
    p.git_init();
    p.write("src/Gate.java", "class Gate { void open() {} }\n");
    p.graph(&json!({
        "nodes": [node("a", "open", "src/Gate.java"), node("b", "shut", "src/Gate.java")],
        "links": [calls("b", "a", "src/Gate.java", "L1")],
    }));
    p.commit_all("one");
    p.write("src/Gate.java", "class Gate { void open() { int a; } }\n");
    let home = p.base().join("home").display().to_string();
    let mut graph = Graph::new(p.env(), home, p.dir());
    graph.branch_wait = Duration::from_millis(300);
    let graph = Arc::new(graph);
    let dir = p.dir();
    let ask = || call_in(&graph, &dir, &dir, "graph_change_impact", json!({}));
    let alone = ask().await;
    assert!(
        alone.text.contains("Branch vs main: 1 file(s)"),
        "{}",
        alone.text
    );

    let others = graph.branch_checks.acquire_many(2).await.expect("turns");
    let started = std::time::Instant::now();
    assert_eq!(ask().await.text, alone.text);
    assert!(started.elapsed() >= Duration::from_millis(300));
    drop(others);
    assert_eq!(graph.branch_checks.available_permits(), 2);
}

/// The log is read by others than the project's owner.
#[tokio::test]
async fn a_slow_call_is_logged_with_its_steps_and_no_name_of_the_project() {
    let p = project();
    p.git_init();
    p.write("src/Secret.java", "class Secret { void hidden() {} }\n");
    p.write(
        "src/Other.java",
        "class Other { void other() { hidden(); } }\n",
    );
    p.graph(&json!({
        "nodes": [node("a", "hidden", "src/Secret.java"), node("b", "other", "src/Other.java")],
        "links": [calls("b", "a", "src/Other.java", "L1")],
    }));
    p.commit_all("one");
    p.write(
        "src/Secret.java",
        "class Secret { void hidden() { int a; } }\n",
    );
    let logged = Arc::new(Mutex::new(Vec::new()));
    let engine = |slow_after| {
        let home = p.base().join("home").display().to_string();
        let mut graph = Graph::new(p.env(), home, p.dir());
        let lines = logged.clone();
        graph.slow_after = slow_after;
        graph.slow_log = Arc::new(move |line| lines.lock().expect("lines").push(line.to_string()));
        Arc::new(graph)
    };
    let quick = engine(Duration::from_secs(600));
    call_in(&quick, &p.dir(), &p.dir(), "graph_summary", json!({})).await;
    assert!(logged.lock().expect("lines").is_empty());

    let slow = engine(Duration::ZERO);
    call_in(&slow, &p.dir(), &p.dir(), "graph_change_impact", json!({})).await;
    call_in(&slow, &p.dir(), &p.dir(), "Secret_tool", json!({})).await;
    let lines = logged.lock().expect("lines").clone();
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].starts_with("tool=graph_change_impact total="),
        "{lines:?}"
    );
    for step in ["git-diff=", "report=", "search-text=", "files=1"] {
        assert!(lines[0].contains(step), "{step} {lines:?}");
    }
    assert!(lines[1].starts_with("tool=unknown total="), "{lines:?}");
    let all = lines.concat();
    assert!(!all.contains("ecret") && !all.contains("hidden"));
}
