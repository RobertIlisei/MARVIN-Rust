//! Paths between symbols, the search over names, and the search the engine
//! makes itself before a turn.

mod common;

use std::collections::BTreeMap;

use common::*;
use marvin_graph::read::{Hop, parse_file, rank, shortest_path};
use marvin_graph::search::{asked, search, words_of};
use serde_json::{Value, json};

fn path_graph() -> Project {
    let p = project();
    let link = |s: &str, t: &str, r: &str| json!({"source": s, "target": t, "relation": r, "confidence": "EXTRACTED"});
    p.graph(&json!({
        "nodes": [
            node("OrdersPage", "OrdersPage", "web/src/pages/OrdersPage.tsx"),
            node("useOrders", "useOrders", "web/src/hooks/useOrders.ts"),
            node("ordersApi", "ordersApi", "web/src/api/orders.ts"),
            node("OrdersRepo", "OrdersRepo", "api/src/orders/OrdersRepo.ts"),
            node("Billing", "Billing", "api/src/billing/Billing.ts"),
        ],
        "links": [
            link("OrdersPage", "useOrders", "calls"),
            link("useOrders", "ordersApi", "imports"),
            link("ordersApi", "OrdersRepo", "calls"),
            link("OrdersPage", "OrdersRepo", "references"),
        ],
    }));
    p
}

fn path(p: &Project, from: &str, to: &str, relations: &[&str]) -> Option<Vec<Hop>> {
    let doc = parse_file(&p.graph_file()).expect("graph");
    let relations: Vec<String> = relations.iter().map(|r| r.to_string()).collect();
    shortest_path(&doc, from, to, &relations).expect("path")
}

fn labels(hops: &[Hop]) -> Vec<&str> {
    hops.iter().map(|h| h.label.as_str()).collect()
}

fn relations(hops: &[Hop]) -> Vec<Option<&str>> {
    hops.iter().map(|h| h.relation.as_deref()).collect()
}

#[test]
fn unfiltered_takes_the_shortcut() {
    let hops = path(&path_graph(), "OrdersPage", "OrdersRepo", &[]).expect("path");
    assert_eq!(labels(&hops), ["OrdersPage", "OrdersRepo"]);
    assert_eq!(relations(&hops), [Some("references"), None]);
}

#[test]
fn structural_relations_walk_the_route_code_takes() {
    let hops = path(
        &path_graph(),
        "OrdersPage",
        "OrdersRepo",
        &["calls", "imports"],
    )
    .expect("path");
    assert_eq!(
        labels(&hops),
        ["OrdersPage", "useOrders", "ordersApi", "OrdersRepo"]
    );
    assert_eq!(
        relations(&hops),
        [Some("calls"), Some("imports"), Some("calls"), None]
    );
}

#[test]
fn every_hop_carries_its_file() {
    let p = path_graph();
    let hops = path(&p, "OrdersPage", "OrdersRepo", &["calls", "imports"]).expect("path");
    let files: Vec<Option<&str>> = hops.iter().map(|h| h.source_file.as_deref()).collect();
    assert_eq!(
        files,
        [
            Some("web/src/pages/OrdersPage.tsx"),
            Some("web/src/hooks/useOrders.ts"),
            Some("web/src/api/orders.ts"),
            Some("api/src/orders/OrdersRepo.ts"),
        ]
    );
    let own = path(&p, "OrdersPage", "OrdersPage", &[]).expect("path");
    assert_eq!(
        own[0].source_file.as_deref(),
        Some("web/src/pages/OrdersPage.tsx")
    );
}

#[test]
fn excluded_relations_and_islands_have_no_path() {
    let p = path_graph();
    assert!(path(&p, "OrdersPage", "OrdersRepo", &["imports"]).is_none());
    assert!(path(&p, "OrdersPage", "Billing", &[]).is_none());
    assert_eq!(
        path(&p, "OrdersPage", "OrdersRepo", &[]).map(|h| h.len()),
        Some(2)
    );
}

fn ranked(
    labels: &[(&str, &str)],
    degrees: &[(&str, usize)],
    query: &str,
    limit: f64,
) -> Vec<String> {
    let p = project();
    let nodes: Vec<Value> = labels
        .iter()
        .map(|(id, l)| node(id, l, &format!("{id}.ts")))
        .collect();
    let links: Vec<Value> = degrees
        .iter()
        .flat_map(|(id, n)| {
            (0..*n).map(move |i| json!({"source": id, "target": format!("leaf-{id}-{i}")}))
        })
        .collect();
    p.graph(&json!({"nodes": nodes, "links": links}));
    let doc = parse_file(&p.graph_file()).expect("graph");
    rank(&doc, query, limit)
        .expect("search")
        .into_iter()
        .filter_map(|h| h.id)
        .collect()
}

#[test]
fn more_matched_terms_beat_more_edges() {
    let got = ranked(
        &[("hub", "OrderStatus"), ("target", "OrderInvoiceExport")],
        &[("hub", 50), ("target", 1)],
        "order invoice export",
        8.0,
    );
    assert_eq!(got, ["target", "hub"]);
}

#[test]
fn keeps_the_best_match_under_a_small_limit() {
    let got = ranked(
        &[
            ("a", "OrderA"),
            ("b", "OrderB"),
            ("c", "OrderC"),
            ("target", "OrderInvoice"),
        ],
        &[("a", 30), ("b", 20), ("c", 10), ("target", 1)],
        "order invoice",
        2.0,
    );
    assert_eq!(got, ["target", "a"]);
}

#[test]
fn equal_matches_order_by_degree() {
    let got = ranked(
        &[("small", "OrderRow"), ("big", "OrderService")],
        &[("small", 1), ("big", 9)],
        "order",
        8.0,
    );
    assert_eq!(got, ["big", "small"]);
}

#[test]
fn a_repeated_term_counts_once() {
    let got = ranked(
        &[("hub", "OrderStatus"), ("target", "InvoiceExport")],
        &[("hub", 1), ("target", 5)],
        "order order invoice",
        8.0,
    );
    assert_eq!(got, ["target", "hub"]);
}

fn words() -> (Vec<Value>, Vec<Value>) {
    let words = [
        "order",
        "cart",
        "basket",
        "report",
        "export",
        "Wizard",
        "café",
        "user-story",
    ];
    let nodes = (0..300)
        .map(|i| {
            let mut n = BTreeMap::from([("id", json!(format!("n{i}")))]);
            if i % 11 != 0 {
                n.insert(
                    "label",
                    json!(format!("{} {} {i}", words[i % 8], words[(i * 7) % 5])),
                );
            }
            if i % 3 != 0 {
                n.insert("source_file", json!(format!("src/{i}.ts")));
                n.insert("community", json!(i % 4));
            }
            json!(n)
        })
        .collect();
    let links = (0..900)
        .map(|i| json!({"source": format!("n{}", (i * 13) % 300), "target": format!("n{}", (i * i) % 97)}))
        .collect();
    (nodes, links)
}

#[tokio::test]
async fn the_search_aside_answers_what_the_search_does() {
    let (nodes, links) = words();
    for key in ["links", "edges"] {
        let p = project();
        let mut graph = json!({"nodes": nodes});
        graph[key] = json!(links);
        p.graph(&graph);
        let doc = parse_file(&p.graph_file()).expect("graph");
        let engine = p.engine();
        for query in [
            "cart basket",
            "  ORDER order export ",
            "café",
            "-export --report",
            "n1",
            "nothing-matches",
            "   ",
        ] {
            let aside = engine
                .preorient(&p.dir(), &p.dir(), query)
                .await
                .expect("search");
            let here = search(&doc, query, marvin_graph::PREORIENT_HITS).expect("search");
            assert_eq!(aside, here, "{key} {query}");
        }
    }
}

#[tokio::test]
async fn the_search_aside_fails_on_a_broken_file_and_finds_nothing_without_one() {
    let p = project();
    assert!(
        p.engine()
            .preorient(&p.dir(), &p.dir(), "cart")
            .await
            .expect("search")
            .is_empty()
    );
    p.write("graphify-out/graph.json", "{nope");
    assert!(
        p.engine()
            .preorient(&p.dir(), &p.dir(), "cart")
            .await
            .is_err()
    );
}

#[test]
fn a_name_is_split_where_a_reader_splits_it() {
    for (name, want) in [
        ("parse_diff_hunk()", vec!["pars", "diff", "hunk"]),
        ("parseDiffHunk", vec!["pars", "diff", "hunk"]),
        (".HTTPServer2Config()", vec!["http", "server", "config"]),
        ("running", vec!["run"]),
        ("runs", vec!["run"]),
        ("stories", vec!["story"]),
        ("x", vec![]),
    ] {
        assert_eq!(words_of(name), want, "{name}");
    }
}

#[test]
fn a_message_keeps_the_names_it_writes_as_code() {
    let a = asked(
        "please fix `open` and parseDiff in the user_store, see https://x.dev/some_page @/tmp/a.png 12:30",
    );
    assert_eq!(a.names, ["open", "parseDiff", "user_store"]);
    assert_eq!(a.words, ["open", "parseDiff", "user_store"]);
    assert_eq!(asked("continue, please"), Default::default());
}

/// Nodes as (name, file); each answer as `name file`.
fn hits(nodes: &[(&str, &str)], text: &str) -> Vec<String> {
    let p = project();
    let nodes: Vec<Value> = nodes
        .iter()
        .enumerate()
        .map(|(i, (label, file))| {
            let mut n = node(&format!("n{i}"), label, file);
            n["source_location"] = format!("L{}", i + 1).into();
            n
        })
        .collect();
    p.graph(&json!({"nodes": nodes, "links": []}));
    search(&parse_file(&p.graph_file()).expect("graph"), text, 8)
        .expect("search")
        .iter()
        .map(|h| format!("{} {}", h.label, h.place().unwrap_or_default()))
        .collect()
}

#[test]
fn a_name_in_backticks_comes_first() {
    let nodes = [
        ("retry_failed_upload()", "src/upload_retry.rs"),
        ("open()", "src/door.rs"),
        ("failed_upload()", "src/upload.rs"),
    ];
    let got = hits(&nodes, "retry the failed upload when `open` is slow");
    assert_eq!(got[0], "open() src/door.rs:L2");
    assert_eq!(got[1], "retry_failed_upload() src/upload_retry.rs:L1");
}

#[test]
fn a_rare_word_says_more_than_a_common_one() {
    let files: Vec<String> = (0..20).map(|i| format!("src/s{i}.rs")).collect();
    let mut nodes: Vec<(&str, &str)> = files
        .iter()
        .map(|f| ("session_state()", f.as_str()))
        .collect();
    nodes.push(("invoice()", "src/money.rs"));
    assert_eq!(
        hits(&nodes, "the session state of an invoice")[0],
        "invoice() src/money.rs:L21"
    );
}

#[test]
fn a_test_named_like_the_question_comes_after_the_code() {
    let got = hits(
        &[
            (
                "the_worktree_is_removed_when_the_tab_closes()",
                "app/tests/worktree.rs",
            ),
            ("remove_worktree()", "app/src/worktree.rs"),
        ],
        "why is the worktree removed",
    );
    assert_eq!(got[0], "remove_worktree() app/src/worktree.rs:L2");
}

#[test]
fn one_file_gives_at_most_two_hits() {
    let got = hits(
        &[
            ("order_cart()", "src/order.rs"),
            ("order_basket()", "src/order.rs"),
            ("order_invoice()", "src/order.rs"),
            ("cart()", "src/cart.rs"),
        ],
        "order cart basket invoice",
    );
    assert_eq!(got.iter().filter(|h| h.contains("src/order.rs")).count(), 2);
    assert_eq!(got.len(), 3);
}

#[tokio::test]
async fn a_part_of_a_word_is_still_found_and_a_heading_has_its_line() {
    let p = project();
    p.graph(&json!({"nodes": [node("a", "preorientation()", "src/a.rs")], "links": []}));
    p.write(
        "graphify-out/knowledge/graph.json",
        &json!({"nodes": [{"id": "h", "label": "Why sessions are kept", "kind": "heading", "source_file": "docs/a.md", "source_location": "L7"}], "links": []}).to_string(),
    );
    let part = p.call("graph_search", json!({"query": "orienta"})).await;
    assert!(part.text.contains("preorientation()"), "{}", part.text);
    let doc = p
        .call(
            "graph_search",
            json!({"query": "kept sessions", "scope": "knowledge"}),
        )
        .await;
    assert!(doc.text.contains("docs/a.md:L7"), "{}", doc.text);
}

#[tokio::test]
async fn the_search_before_a_turn_reads_the_tab_s_own_graph() {
    let p = project();
    p.git_init();
    p.write(".gitignore", ".marvin/\ngraphify-out/\n");
    p.commit_all("start");
    p.graph(&json!({"nodes": [node("a", "cart_total()", "src/a.rs")], "links": []}));
    let tab = p.path(".marvin/worktrees/tab");
    p.git(&["worktree", "add", "-q", &tab]);
    p.write(
        ".marvin/worktrees/tab/graphify-out/graph.json",
        &json!({"nodes": [node("b", "cart_total()", "src/b.rs")], "links": []}).to_string(),
    );
    let found = p
        .engine()
        .preorient(&p.dir(), &tab, "the cart total is wrong")
        .await
        .expect("search");
    assert_eq!(found[0].source_file.as_deref(), Some("src/b.rs"));
}
