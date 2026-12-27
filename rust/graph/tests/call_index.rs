//! `call-index.test.ts`, case by case.

mod common;

use std::sync::Arc;

use common::*;
use marvin_graph::calls::{CallIndex, callers_of, symbol_of};
use marvin_graph::read::Resolver;
use serde_json::{Value, json};

const AMBIGUITY_THRESHOLD: usize = marvin_graph::calls::AMBIGUITY_THRESHOLD;

fn call(nid: &str, callee: &str, file: &str, location: &str) -> Value {
    json!({"caller_nid": nid, "callee": callee, "source_file": file, "source_location": location})
}

fn real_file(p: &Project, name: &str) -> String {
    p.write(&format!("src/{name}"), "// source\n")
}

fn entry(p: &Project, name: &str, calls: &[Value]) {
    p.write(
        &format!("graphify-out/cache/{name}"),
        &json!({"nodes": [], "edges": [], "raw_calls": calls}).to_string(),
    );
}

fn versioned(p: &Project, version: &str, name: &str, calls: &[Value]) {
    entry(p, &format!("ast/{version}/{name}"), calls);
}

fn build(graph: &marvin_graph::Graph, p: &Project) -> Arc<CallIndex> {
    graph
        .indexes
        .build(&graph.memo, &graph.env, &p.dir(), None)
        .expect("index")
}

fn index(p: &Project) -> Arc<CallIndex> {
    build(&p.engine(), p)
}

fn nids(index: &CallIndex, callee: &str) -> Vec<String> {
    index
        .by_callee
        .get(callee)
        .map(|sites| sites.iter().map(|s| s.caller.to_string()).collect())
        .unwrap_or_default()
}

fn labelled<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<&'a str> {
    move |nid| pairs.iter().find(|(k, _)| *k == nid).map(|(_, v)| *v)
}

#[test]
fn symbol_of_round_trips_a_label() {
    assert_eq!(symbol_of("startScheduledTurn()"), "startScheduledTurn");
    assert_eq!(symbol_of(".find()"), "find");
    assert_eq!(symbol_of("plain"), "plain");
}

#[test]
fn empty_without_a_cache() {
    let p = project();
    let idx = index(&p);
    assert_eq!((idx.files, idx.edges), (0, 0));
}

#[test]
fn indexes_call_edges_by_callee() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(
        &p,
        "a.json",
        &[
            call("route_post", "buildProjectContext", &f, "L196"),
            call("orchestrator_start", "buildProjectContext", &f, "L190"),
        ],
    );
    let idx = index(&p);
    assert_eq!(idx.edges, 2);
    assert_eq!(nids(&idx, "buildProjectContext").len(), 2);
}

#[test]
fn drops_sites_whose_file_is_gone() {
    let p = project();
    let alive = real_file(&p, "alive.ts");
    entry(
        &p,
        "a.json",
        &[
            call("live_caller", "target", &alive, "L1"),
            call("ghost_caller", "target", &p.path("src/deleted.ts"), "L2"),
        ],
    );
    let idx = index(&p);
    assert_eq!((idx.edges, idx.stale), (1, 1));
    assert_eq!(nids(&idx, "target"), ["live_caller"]);
}

#[test]
fn survives_a_truncated_entry() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(&p, "good.json", &[call("c", "target", &f, "L1")]);
    p.write("graphify-out/cache/broken.json", "{ truncated");
    assert_eq!(nids(&index(&p), "target").len(), 1);
}

#[test]
fn ignores_entries_missing_a_field() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(
        &p,
        "a.json",
        &[
            json!({"caller_nid": "c", "source_file": f}),
            json!({"callee": "target", "source_file": f}),
            call("c", "target", &f, "L9"),
        ],
    );
    assert_eq!(index(&p).edges, 1);
}

#[test]
fn rereads_when_the_cache_changes() {
    let p = project();
    let graph = p.engine();
    let f = real_file(&p, "a.ts");
    entry(&p, "a.json", &[call("c1", "target", &f, "L1")]);
    assert_eq!(build(&graph, &p).edges, 1);
    entry(&p, "b.json", &[call("c2", "target", &f, "L2")]);
    assert_eq!(build(&graph, &p).edges, 2);
}

#[test]
fn folds_in_only_new_entries() {
    let p = project();
    let graph = p.engine();
    let f = real_file(&p, "a.ts");
    entry(&p, "a.json", &[call("c1", "target", &f, "L1")]);
    build(&graph, &p);
    entry(&p, "b.json", &[call("c2", "target", &f, "L2")]);
    let idx = build(&graph, &p);
    assert_eq!((idx.edges, idx.files), (2, 2));
    assert_eq!(nids(&idx, "target").len(), 2);
}

#[test]
fn rebuilds_when_an_entry_disappears() {
    let p = project();
    let graph = p.engine();
    let f = real_file(&p, "a.ts");
    entry(&p, "a.json", &[call("c1", "gone", &f, "L1")]);
    entry(&p, "b.json", &[call("c2", "kept", &f, "L2")]);
    assert_eq!(build(&graph, &p).edges, 2);
    std::fs::remove_file(p.path("graphify-out/cache/a.json")).expect("rm");
    let idx = build(&graph, &p);
    assert_eq!(idx.edges, 1);
    assert!(!idx.by_callee.contains_key("gone"));
    assert_eq!(nids(&idx, "kept").len(), 1);
}

#[test]
fn does_not_leak_between_projects() {
    let p = project();
    let other = project();
    let graph = p.engine();
    let f = real_file(&p, "a.ts");
    entry(&p, "a.json", &[call("c", "alpha", &f, "L1")]);
    assert!(build(&graph, &p).by_callee.contains_key("alpha"));
    let b = other.write("b.ts", "// src\n");
    entry(&other, "x.json", &[call("d", "beta", &b, "L1")]);
    let second = build(&graph, &other);
    assert!(second.by_callee.contains_key("beta"));
    assert!(!second.by_callee.contains_key("alpha"));
    let back = build(&graph, &p);
    assert!(back.by_callee.contains_key("alpha"));
    assert!(!back.by_callee.contains_key("beta"));
}

fn of(calls: &[(&str, &str, &str)]) -> (Project, Arc<CallIndex>) {
    let p = project();
    let f = real_file(&p, "a.ts");
    let calls: Vec<Value> = calls.iter().map(|(n, c, l)| call(n, c, &f, l)).collect();
    entry(&p, "a.json", &calls);
    let idx = index(&p);
    (p, idx)
}

#[test]
fn merges_repeated_calls_of_one_function() {
    let (_p, idx) = of(&[
        ("route_post", "target", "L188"),
        ("route_post", "target", "L191"),
        ("route_post", "target", "L196"),
    ]);
    let r = callers_of(&idx, "target", 1, None);
    assert_eq!(r.callers.len(), 1);
    let lines: Vec<&str> = r.callers[0].lines.iter().map(|l| &**l).collect();
    assert_eq!(lines, ["L188", "L191", "L196"]);
    assert_eq!(r.direct_sites, 3);
}

#[test]
fn accepts_a_decorated_label() {
    let (_p, idx) = of(&[("c", "target", "L1")]);
    assert_eq!(callers_of(&idx, "target()", 1, None).callers.len(), 1);
}

#[test]
fn no_callers_is_empty() {
    let (_p, idx) = of(&[("c", "other", "L1")]);
    let r = callers_of(&idx, "target", 1, None);
    assert!(r.callers.is_empty());
    assert_eq!(r.direct_sites, 0);
}

fn many(prefix: &str, callee: &'static str, count: usize) -> Vec<(String, &'static str, String)> {
    (0..count)
        .map(|i| (format!("{prefix}{i}"), callee, format!("L{i}")))
        .collect()
}

fn borrowed<'a>(calls: &'a [(String, &'a str, String)]) -> Vec<(&'a str, &'a str, &'a str)> {
    calls
        .iter()
        .map(|(a, b, c)| (a.as_str(), *b, c.as_str()))
        .collect()
}

#[test]
fn flags_a_common_name_as_ambiguous() {
    let calls = many("caller_", "trim", AMBIGUITY_THRESHOLD + 5);
    let (_p, idx) = of(&borrowed(&calls));
    assert!(callers_of(&idx, "trim", 1, None).ambiguous);
}

#[test]
fn walks_a_second_hop_through_the_labels() {
    let (_p, idx) = of(&[("mid_fn", "target", "L10"), ("outer_fn", "midFn", "L20")]);
    let labels = [("mid_fn", "midFn()")];
    let label_of = labelled(&labels);
    let d1 = callers_of(&idx, "target", 1, Some(&label_of));
    assert_eq!(d1.callers.len(), 1);
    assert_eq!(&*d1.callers[0].nid, "mid_fn");
    let d2 = callers_of(&idx, "target", 2, Some(&label_of));
    let outer = d2
        .callers
        .iter()
        .find(|c| &*c.nid == "outer_fn")
        .expect("outer");
    assert_eq!((d2.callers.len(), outer.depth), (2, 2));
}

#[test]
fn does_not_widen_an_ambiguous_walk() {
    let mut calls = many("c_", "get", AMBIGUITY_THRESHOLD + 1);
    calls.push(("outer".into(), "cZero", "L99".into()));
    let (_p, idx) = of(&borrowed(&calls));
    let labels = [("c_0", "cZero()")];
    let label_of = labelled(&labels);
    let r = callers_of(&idx, "get", 3, Some(&label_of));
    assert!(r.ambiguous);
    assert!(r.callers.iter().all(|c| c.depth == 1));
}

#[test]
fn terminates_on_a_cycle() {
    let (_p, idx) = of(&[("fn_a", "fnB", "L1"), ("fn_b", "fnA", "L2")]);
    let labels = [("fn_a", "fnA()"), ("fn_b", "fnB()")];
    let label_of = labelled(&labels);
    let r = callers_of(&idx, "fnB", 3, Some(&label_of));
    let mut got: Vec<&str> = r.callers.iter().map(|c| &*c.nid).collect();
    got.sort_unstable();
    assert_eq!(got, ["fn_a", "fn_b"]);
}

#[test]
fn reads_the_versioned_directory_only() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(&p, "legacy.json", &[call("old_caller", "target", &f, "L1")]);
    versioned(
        &p,
        "v0.9.65-s4",
        "x.json",
        &[call("new_caller", "target", &f, "L2")],
    );
    assert_eq!(nids(&index(&p), "target"), ["new_caller"]);
}

#[test]
fn reads_only_the_newest_version() {
    for (old, new) in [
        ("v0.9.9-s4", "v0.9.65-s4"),
        ("v0.9.118-s53-gabc123", "v0.9.128-s65-gdef456"),
    ] {
        let p = project();
        let f = real_file(&p, "a.ts");
        versioned(&p, old, "x.json", &[call("older", "target", &f, "L1")]);
        versioned(&p, new, "y.json", &[call("newest", "target", &f, "L2")]);
        assert_eq!(nids(&index(&p), "target"), ["newest"], "{new}");
    }
}

#[test]
fn resolves_a_relative_source_file() {
    let p = project();
    real_file(&p, "rel.ts");
    versioned(
        &p,
        "v0.9.65-s4",
        "x.json",
        &[
            call("c", "target", "src/rel.ts", "L3"),
            call("ghost", "target", "src/deleted.ts", "L4"),
        ],
    );
    let idx = index(&p);
    assert_eq!((idx.edges, idx.stale), (1, 1));
    assert_eq!(&*idx.by_callee["target"][0].file, p.path("src/rel.ts"));
}

fn graph(p: &Project, nodes: &[Value], links: &[Value]) {
    p.graph(&json!({"directed": false, "nodes": nodes, "links": links}));
}

#[test]
fn takes_callers_from_the_graph_edges() {
    let p = project();
    real_file(&p, "route.ts");
    real_file(&p, "orch.ts");
    graph(
        &p,
        &[
            node("post", "POST()", "src/route.ts"),
            node("build", "buildTurnSystemPrompt()", "src/orch.ts"),
        ],
        &[
            calls("post", "build", "src/route.ts", "L287"),
            json!({"source": "post", "target": "build", "relation": "imports"}),
        ],
    );
    let idx = index(&p);
    let sites = &idx.by_callee["buildTurnSystemPrompt"];
    assert_eq!(sites.len(), 1);
    assert_eq!(&*sites[0].caller, "post");
    assert_eq!(&*sites[0].file, p.path("src/route.ts"));
    assert_eq!(&*sites[0].location, "L287");
}

#[test]
fn finds_the_caller_of_an_implementer() {
    let p = project();
    for f in ["Svc.java", "Repo.java", "RepoImpl.java"] {
        real_file(&p, f);
    }
    graph(
        &p,
        &[
            node("svc_run", ".run()", "src/Svc.java"),
            node("repo_find", ".find()", "src/Repo.java"),
            node("impl_find", ".find()", "src/RepoImpl.java"),
            node("impl_save", ".save()", "src/RepoImpl.java"),
        ],
        &[
            calls("svc_run", "repo_find", "src/Svc.java", "L12"),
            calls("svc_run", "impl_find", "src/Svc.java", "L12"),
        ],
    );
    let idx = index(&p);
    let r = callers_of(&idx, "find", 1, None);
    assert_eq!(r.callers.len(), 1);
    assert_eq!(&*r.callers[0].nid, "svc_run");
    assert_eq!(r.callers[0].lines.len(), 1);
    assert_eq!(r.direct_sites, 2);
    assert_eq!(callers_of(&idx, ".find()", 1, None).callers.len(), 1);
    assert!(callers_of(&idx, "save", 1, None).callers.is_empty());
}

#[test]
fn orients_a_reversed_edge_by_its_site() {
    let p = project();
    real_file(&p, "a.ts");
    real_file(&p, "b.ts");
    graph(
        &p,
        &[
            node("caller", "caller()", "src/a.ts"),
            node("callee", "callee()", "src/b.ts"),
        ],
        &[calls("callee", "caller", "src/a.ts", "L5")],
    );
    assert_eq!(nids(&index(&p), "callee"), ["caller"]);
}

#[test]
fn ignores_the_cache_when_the_graph_has_calls() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(&p, "legacy.json", &[call("old_caller", "callee", &f, "L1")]);
    graph(
        &p,
        &[
            node("caller", "caller()", "src/a.ts"),
            node("callee", "callee()", "src/a.ts"),
        ],
        &[calls("caller", "callee", "src/a.ts", "L9")],
    );
    assert_eq!(nids(&index(&p), "callee"), ["caller"]);
}

#[test]
fn falls_back_to_the_cache_without_located_calls() {
    let p = project();
    let f = real_file(&p, "a.ts");
    entry(&p, "a.json", &[call("cache_caller", "target", &f, "L1")]);
    graph(
        &p,
        &[node("x", "x()", "src/a.ts")],
        &[json!({"source": "x", "target": "x", "relation": "calls"})],
    );
    assert_eq!(nids(&index(&p), "target"), ["cache_caller"]);
}

#[test]
fn rebuilds_when_the_graph_changes() {
    let p = project();
    let engine = p.engine();
    real_file(&p, "a.ts");
    let nodes = ["c1", "c2", "t"].map(|n| node(n, &format!("{n}()"), "src/a.ts"));
    graph(&p, &nodes, &[calls("c1", "t", "src/a.ts", "L1")]);
    assert_eq!(nids(&build(&engine, &p), "t").len(), 1);
    graph(
        &p,
        &nodes,
        &[
            calls("c1", "t", "src/a.ts", "L1"),
            calls("c2", "t", "src/a.ts", "L2"),
        ],
    );
    assert_eq!(nids(&build(&engine, &p), "t").len(), 2);
}

fn resolver(p: &Project) -> Resolver {
    let doc = marvin_graph::read::parse_file(&p.graph_file()).expect("graph");
    Resolver::of(&doc)
}

#[test]
fn strips_the_checkout_placeholder() {
    let p = project();
    let f = real_file(&p, "Svc.java");
    versioned(
        &p,
        "v0.9.118-s53-g40cd0be4396b",
        "a.json",
        &[call("$graphify-root$_src_svc_svc_run", "target", &f, "L7")],
    );
    graph(
        &p,
        &[node("src_svc_svc_run", ".run()", "src/Svc.java")],
        &[json!({"source": "src_svc_svc_run", "target": "src_svc_svc_run", "relation": "calls"})],
    );
    let idx = index(&p);
    assert_eq!(nids(&idx, "target"), ["src_svc_svc_run"]);
    assert_eq!(resolver(&p).label("src_svc_svc_run"), Some(".run()"));
}

#[test]
fn indexes_a_compact_graph_with_salted_overloads() {
    let p = project();
    real_file(&p, "Svc.java");
    real_file(&p, "client.ts");
    p.graph(&json!({
        "directed": false,
        "multigraph": false,
        "graph": {"schema_version": 1, "graphify_version": "0.9.118"},
        "nodes": [
            {"id": "src_svc_svc_fact_fde3bc", "label": ".fact()", "source_file": "src/Svc.java", "metadata": {"arity": 5}},
            {"id": "src_svc_svc_fact_a1b2c3", "label": ".fact()", "source_file": "src/Svc.java", "metadata": {"arity": 1}},
            {"id": "src_client_getapiaccesstoken", "label": "getApiAccessToken()", "source_file": "src/client.ts"},
        ],
        "links": [
            calls("src_svc_svc_fact_fde3bc", "src_client_getapiaccesstoken", "src/Svc.java", "L12"),
            calls("src_svc_svc_fact_a1b2c3", "src_client_getapiaccesstoken", "src/Svc.java", "L30"),
        ],
        "hyperedges": [],
    }));
    let idx = index(&p);
    let mut got = nids(&idx, "getApiAccessToken");
    got.sort();
    assert_eq!(got, ["src_svc_svc_fact_a1b2c3", "src_svc_svc_fact_fde3bc"]);
    let resolve = resolver(&p);
    assert_eq!(resolve.label("src_svc_svc_fact_fde3bc"), Some(".fact()"));
    let label_of = |nid: &str| resolve.label(nid);
    assert_eq!(
        callers_of(&idx, "getApiAccessToken", 1, Some(&label_of))
            .callers
            .len(),
        2
    );
}
