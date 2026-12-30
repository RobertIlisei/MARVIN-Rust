//! `change-impact.test.ts`, `changed-files.test.ts` and
//! `change-impact-large.test.ts`.

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::*;
use marvin_graph::Graph;
use marvin_graph::impact::{Change, Impact, change_impact, changed_files_on_branch, render};
use marvin_graph::read::{Resolver, god_nodes, parse_file};
use serde_json::{Value, json};

fn call(nid: &str, callee: &str, file: &str, location: &str) -> Value {
    json!({"caller_nid": nid, "callee": callee, "source_file": file, "source_location": location})
}

fn member(id: &str, label: &str, file: &str, community: u64, name: &str) -> Value {
    json!({"id": id, "label": label, "file_type": "code", "source_file": file, "community": community, "community_name": name})
}

fn seed() -> Project {
    let p = project();
    let billing = p.write("src/billing.ts", "// source\n");
    let api = p.write("src/api.ts", "// source\n");
    let jobs = p.write("src/jobs.ts", "// source\n");
    p.graph(&json!({"directed": false, "nodes": [
        {"id": "n_billing_file", "label": "billing.ts", "file_type": "code", "source_file": billing, "community": 1},
        member("n_charge", "charge()", &billing, 1, "Billing"),
        member("n_refund", "refund()", &billing, 1, "Billing"),
        member("n_route", "POST()", &api, 2, "HTTP routes"),
        member("n_nightly", "nightlyReconcile()", &jobs, 3, "Community 3"),
        {"id": "n_doc", "label": "BILLING.md", "file_type": "document", "source_file": p.path("docs/BILLING.md")},
    ], "links": []}));
    p.write(
        "graphify-out/cache/calls.json",
        &json!({"nodes": [], "edges": [], "raw_calls": [
            call("n_route", "charge", &api, "L12"),
            call("n_nightly", "charge", &jobs, "L40"),
            call("n_nightly", "refund", &jobs, "L41"),
            call("n_refund", "charge", &billing, "L7"),
        ]})
        .to_string(),
    );
    p
}

fn impact(p: &Project, files: &[&str]) -> Impact {
    let graph = p.engine();
    let index = graph
        .indexes
        .build(&graph.memo, &graph.env, &p.dir(), None)
        .expect("index");
    let doc = parse_file(&p.graph_file()).expect("graph");
    let god_ids: HashSet<String> = god_nodes(&doc)
        .expect("gods")
        .into_iter()
        .map(|g| g.id)
        .collect();
    let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
    change_impact(Change {
        work_dir: &p.dir(),
        nodes: doc.nodes().expect("nodes"),
        resolver: &Resolver::of(&doc),
        index: &index,
        files: &files,
        god_ids: &god_ids,
        text_root: &p.dir(),
        text_files: &[],
        defined: None,
    })
}

#[test]
fn reports_callers_outside_the_branch() {
    let p = seed();
    let r = impact(&p, &["src/billing.ts"]);
    assert_eq!(r.changed_symbols, 2);
    let got: Vec<String> = r
        .external
        .iter()
        .map(|c| format!("{}<-{}@{}", c.callee, c.label, c.file))
        .collect();
    assert_eq!(
        got,
        [
            "charge<-POST()@src/api.ts",
            "charge<-nightlyReconcile()@src/jobs.ts",
            "refund<-nightlyReconcile()@src/jobs.ts",
        ]
    );
    assert_eq!(r.internal_sites, 1);
    assert_eq!(r.communities.len(), 1);
    let c = &r.communities[0];
    assert_eq!(
        (c.id, c.name.as_deref(), c.symbols),
        (1.0, Some("Billing"), 2)
    );
    assert!(r.unindexed.is_empty());
}

#[test]
fn names_files_the_graph_does_not_know() {
    let p = seed();
    let r = impact(&p, &["src/billing.ts", "docs/BILLING.md", "README.md"]);
    assert_eq!(r.unindexed, ["README.md", "docs/BILLING.md"]);
    assert_eq!(r.changed_symbols, 2);
}

#[test]
fn a_placeholder_community_name_is_unnamed() {
    let p = seed();
    let r = impact(&p, &["src/jobs.ts"]);
    let c = &r.communities[0];
    assert_eq!((c.id, c.name.clone(), c.symbols), (3.0, None, 1));
}

#[test]
fn renders_callers_grouped_by_callee() {
    let p = seed();
    let text = render(&impact(&p, &["src/billing.ts"]), Some("origin/main"), 30);
    assert!(text.contains(
        "Branch vs origin/main: 1 file(s), 2 code symbol(s), 3 external caller(s), 1 internal call site(s)."
    ));
    assert!(text.contains(
        "  charge:\n    - POST() — src/api.ts:L12\n    - nightlyReconcile() — src/jobs.ts:L40"
    ));
    assert!(text.contains("  - Billing — 2 symbol(s)"));
}

#[test]
fn a_cache_id_resolves_by_suffix_and_a_tie_does_not() {
    let p = project();
    p.graph(&json!({"nodes": [
        {"id": "apps_api_export_orderexportservice_orderexportservice_cancelorder", "label": "cancelOrder()"},
        {"id": "apps_api_export_orderexportservice_orderexportservice_archive", "label": "archive()"},
        {"id": "apps_web_routes_detail_detail_archive", "label": "archive() [web]"},
        {"id": "exact_id", "label": "Exact"},
    ], "links": []}));
    let resolver = Resolver::of(&parse_file(&p.graph_file()).expect("graph"));
    assert_eq!(resolver.label("exact_id"), Some("Exact"));
    assert_eq!(
        resolver.label("orderexportservice_orderexportservice_cancelorder"),
        Some("cancelOrder()")
    );
    assert_eq!(
        resolver.label("orderexportservice_orderexportservice_archive"),
        Some("archive()")
    );
    assert_eq!(resolver.label("archive"), None);
    assert_eq!(resolver.label("never_seen"), None);
}

fn repo() -> Project {
    let p = project();
    p.git_init();
    p.write("a.ts", "x");
    p.commit_all("init");
    p
}

fn many_files(p: &Project, count: usize) {
    let deep = format!("src/{}", "d".repeat(200));
    for i in 0..count {
        p.write(&format!("{deep}/{}{i}.ts", "f".repeat(200)), "");
    }
}

async fn changed(
    p: &Project,
    dir: &str,
    base: Option<&str>,
    max: usize,
) -> marvin_graph::impact::Branch {
    changed_files_on_branch(&p.env(), dir, base, max)
        .await
        .expect("diff")
}

const MAX: usize = marvin_graph::impact::MAX_FILES;

#[tokio::test]
async fn answers_when_the_list_is_over_a_megabyte() {
    let p = repo();
    many_files(&p, 3000);
    let r = changed(&p, &p.dir(), Some("main"), MAX).await;
    assert_eq!(r.files.len(), 3000);
    assert_eq!(r.note, None);
}

#[tokio::test]
async fn never_lists_tool_and_dependency_folders() {
    let p = repo();
    for d in [".marvin/backlog", "graphify-out", "node_modules/x"] {
        p.write(&format!("{d}/n.ts"), "");
    }
    p.write("b.ts", "");
    assert_eq!(
        changed(&p, &p.dir(), Some("main"), MAX).await.files,
        ["b.ts"]
    );
}

#[tokio::test]
async fn caps_the_list_and_says_so() {
    let p = repo();
    many_files(&p, 30);
    let r = changed(&p, &p.dir(), Some("main"), 10).await;
    assert_eq!(r.files.len(), 10);
    assert!(r.note.expect("note").contains("first 10 of 30"));
}

#[tokio::test]
async fn a_tab_worktree_is_diffed_against_its_working_line() {
    let p = repo();
    p.git(&["checkout", "-q", "-b", "dev"]);
    p.write("line.ts", "1");
    p.commit_all("line work");
    let tab = p.base().join("tab");
    p.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "tab/x",
        &tab.display().to_string(),
    ]);
    write(&tab.join("tab.ts"), "2");
    git(&tab, &["add", "-A"]);
    git(&tab, &["commit", "-qm", "tab work"]);
    let r = changed(&p, &tab.display().to_string(), None, MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("dev", vec!["tab.ts".to_string()])
    );
}

#[tokio::test]
async fn on_the_trunk_the_working_tree_is_reported() {
    let p = repo();
    p.write("wip.ts", "x");
    let r = changed(&p, &p.dir(), None, MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("main", vec!["wip.ts".to_string()])
    );
}

#[tokio::test]
async fn an_explicit_base_is_honoured() {
    let p = repo();
    p.git(&["checkout", "-q", "-b", "dev"]);
    p.write("line.ts", "1");
    p.commit_all("line work");
    let r = changed(&p, &p.dir(), Some("main"), MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("main", vec!["line.ts".to_string()])
    );
}

fn big() -> Project {
    let mut p = project();
    p.set("MARVIN_GRAPH_INPROC_MAX_MB", "8");
    for f in ["billing.ts", "api.ts", "jobs.ts"] {
        p.write(&format!("src/{f}"), "//\n");
    }
    let f = |n: &str| p.path(&format!("src/{n}"));
    let mut nodes = vec![
        member("billing", "billing.ts", &f("billing.ts"), 1, "Billing"),
        member("charge", "charge()", &f("billing.ts"), 1, "Billing"),
        member("route", "POST()", &f("api.ts"), 2, "HTTP routes"),
        member("nightly", "nightly()", &f("jobs.ts"), 3, "Jobs"),
    ];
    let pad = "x".repeat(2000);
    for i in 0..5000 {
        nodes.push(json!({"id": format!("pad{i}"), "label": format!("pad{i}()"), "file_type": "code", "source_file": f("jobs.ts"), "blob": pad}));
    }
    let links = [
        calls("route", "charge", &f("api.ts"), "L12"),
        calls("nightly", "charge", &f("jobs.ts"), "L40"),
    ];
    p.graph(&json!({"directed": false, "nodes": nodes, "links": links}));
    p
}

async fn traced(graph: &Arc<Graph>, p: &Project) -> Said {
    call_in(
        graph,
        &p.dir(),
        &p.dir(),
        "graph_change_impact",
        json!({"files": ["src/billing.ts"]}),
    )
    .await
}

#[tokio::test]
async fn an_oversized_graph_is_sliced_in_a_subprocess() {
    let p = big();
    let res = traced(&p.engine(), &p).await;
    assert!(!res.is_error, "{}", res.text);
    assert!(!res.text.contains("too large"));
    for want in [
        "1 code symbol(s), 2 external caller(s)",
        "charge:",
        "src/api.ts:L12",
        "Billing",
    ] {
        assert!(res.text.contains(want), "{want}: {}", res.text);
    }
}

fn sliced(p: &Project, free: f64, wait_ms: u64) -> Arc<Graph> {
    let deps = marvin_graph::gate::Deps {
        free_pct: Arc::new(move || Box::pin(async move { Some(free) })),
        ..Default::default()
    };
    let home = p.base().join("home").display().to_string();
    let mut graph = Graph::with_deps(p.env(), home, p.dir(), deps);
    graph.slice_wait = std::time::Duration::from_millis(wait_ms);
    Arc::new(graph)
}

#[tokio::test]
async fn the_slicer_refuses_when_memory_is_short() {
    let mut p = big();
    p.set("MARVIN_GRAPH_REFRESH_MIN_FREE_PCT", "30");
    let res = traced(&sliced(&p, 12.0, 1000), &p).await;
    assert!(res.is_error);
    assert!(
        res.text
            .contains("available memory is 12 %, below the 30 % floor"),
        "{}",
        res.text
    );
}

/// The original's gate is configured to one slot; the port has two, so three
/// calls find it full.
#[tokio::test]
async fn a_slice_that_waits_too_long_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let mut p = big();
    // The slicer holds its slot until the refused call lets it go, so a busy
    // machine cannot free one before the third call asks.
    let go = p.base().join("go");
    let python = p.base().join("held-python");
    let script = format!(
        "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.02; done\nexec python3 \"$@\"\n",
        go.display()
    );
    std::fs::write(&python, script).expect("stand-in");
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).expect("mode");
    p.set("MARVIN_SLICE_PYTHON", &python.display().to_string());
    let graph = sliced(&p, 90.0, 1);
    let call = || async {
        let res = traced(&graph, &p).await;
        if res.is_error {
            std::fs::write(&go, "").expect("release");
        }
        res
    };
    let (a, b, c) = tokio::join!(call(), call(), call());
    let all = [a, b, c];
    assert_eq!(all.iter().filter(|r| !r.is_error).count(), 2);
    let refused = all.iter().find(|r| r.is_error).expect("one refused");
    assert!(
        refused.text.contains("slices are already running"),
        "{}",
        refused.text
    );
}

#[tokio::test]
async fn a_slice_queues_when_a_slot_frees_in_time() {
    let p = big();
    let graph = sliced(&p, 90.0, 30_000);
    let (a, b, c) = tokio::join!(traced(&graph, &p), traced(&graph, &p), traced(&graph, &p));
    assert!(!a.is_error && !b.is_error && !c.is_error);
}
