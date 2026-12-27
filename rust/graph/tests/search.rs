//! `read-graph-path.test.ts`, `search-ranking.test.ts` and
//! `search-subprocess.test.ts` (the search aside from the engine's threads).

mod common;

use std::collections::BTreeMap;

use common::*;
use marvin_graph::read::{Hop, parse_file, rank, shortest_path};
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
            let aside = engine.preorient(&p.dir(), query).await.expect("search");
            let here = rank(&doc, query, marvin_graph::PREORIENT_HITS).expect("search");
            assert_eq!(aside, here, "{key} {query}");
        }
    }
}

#[tokio::test]
async fn the_search_aside_fails_on_a_broken_file_and_finds_nothing_without_one() {
    let p = project();
    assert!(
        p.engine()
            .preorient(&p.dir(), "cart")
            .await
            .expect("search")
            .is_empty()
    );
    p.write("graphify-out/graph.json", "{nope");
    assert!(p.engine().preorient(&p.dir(), "cart").await.is_err());
}
