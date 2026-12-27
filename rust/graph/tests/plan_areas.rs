//! `plan-areas.test.ts`: layers are discovered, never assumed.

mod common;

use std::sync::Arc;

use common::*;
use marvin_graph::areas::{Areas, areas_of_title, discover, tokens_of};
use serde_json::{Value, json};

fn found(files: &[(&str, &[&str])]) -> Option<Arc<Areas>> {
    let p = project();
    let nodes: Vec<Value> = files
        .iter()
        .flat_map(|(file, labels)| {
            labels
                .iter()
                .map(move |label| node(&format!("{file}:{label}"), label, &format!("/repo/{file}")))
        })
        .collect();
    p.graph(&json!({"nodes": nodes, "links": []}));
    let graph = p.engine();
    discover(&graph.areas, &graph.memo, &graph.env, &p.graph_file())
}

const MONOREPO: &[(&str, &[&str])] = &[
    (
        "apps/api/src/orders/OrdersController.ts",
        &["OrdersController", "createOrder"],
    ),
    (
        "apps/api/src/orders/OrdersRepository.ts",
        &["OrdersRepository", "findAll"],
    ),
    (
        "apps/api/src/invoices/InvoicesController.ts",
        &["InvoicesController"],
    ),
    ("apps/api/src/db/migrations/V1__orders.sql", &["V1__orders"]),
    (
        "apps/api/src/db/migrations/V2__invoices.sql",
        &["V2__invoices"],
    ),
    ("apps/web/src/pages/OrdersPage.tsx", &["OrdersPage"]),
    ("apps/web/src/pages/InvoicesPage.tsx", &["InvoicesPage"]),
    ("apps/web/src/hooks/useOrders.ts", &["useOrders"]),
    ("apps/web/src/hooks/useInvoices.ts", &["useInvoices"]),
    ("apps/web/src/components/OrderRow.tsx", &["OrderRow"]),
    ("apps/web/src/components/InvoiceRow.tsx", &["InvoiceRow"]),
    ("infrastructure/compose/base.yml", &["base"]),
    ("infrastructure/compose/prod.yml", &["prod"]),
    ("infrastructure/grafana/alerts.yml", &["alerts"]),
];

fn names(areas: &Areas) -> Vec<&str> {
    areas.areas.iter().map(|a| a.name.as_str()).collect()
}

#[test]
fn splits_a_monorepo_into_its_apps() {
    let areas = found(MONOREPO).expect("areas");
    assert_eq!(names(&areas), ["apps/api", "apps/web", "infrastructure"]);
    assert_eq!(areas.file_count, 14);
}

#[test]
fn descends_through_a_lone_folder() {
    let areas = found(&[
        ("src/components/Button.tsx", &["Button"]),
        ("src/components/Modal.tsx", &["Modal"]),
        ("src/components/Table.tsx", &["Table"]),
        ("src/server/routes.ts", &["routes"]),
        ("src/server/handlers.ts", &["handlers"]),
        ("src/server/db.ts", &["db"]),
    ])
    .expect("areas");
    assert_eq!(names(&areas), ["components", "server"]);
}

#[test]
fn folds_test_and_dot_folders_into_their_parent() {
    let mut files = MONOREPO.to_vec();
    let extra: [(&str, &[&str]); 6] = [
        ("apps/web/tests/orders.spec.ts", &["orders"]),
        ("apps/web/tests/invoices.spec.ts", &["invoices"]),
        ("apps/web/tests/login.spec.ts", &["login"]),
        (".marvin/backlog/a.md", &["a"]),
        (".marvin/backlog/b.md", &["b"]),
        (".marvin/backlog/c.md", &["c"]),
    ];
    files.extend(extra);
    assert_eq!(
        names(&found(&files).expect("areas")),
        ["apps/api", "apps/web", "infrastructure"]
    );
}

#[test]
fn a_flat_tree_or_no_graph_gives_nothing() {
    assert!(found(&[("a.ts", &["a"]), ("b.ts", &["b"]), ("c.ts", &["c"])]).is_none());
    let p = project();
    let graph = p.engine();
    assert!(
        discover(
            &graph.areas,
            &graph.memo,
            &graph.env,
            &p.path("nope/graph.json")
        )
        .is_none()
    );
}

#[test]
fn a_word_belongs_to_an_area_only_when_distinctive() {
    let areas = found(MONOREPO).expect("areas");
    let area = |name: &str| areas.areas.iter().find(|a| a.name == name).expect("area");
    let (api, web) = (area("apps/api"), area("apps/web"));
    let has = |words: &[String], want: &str| words.iter().any(|w| w == want);
    for a in [api, web] {
        assert!(!has(&a.vocab, "order") && !has(&a.vocab, "app"));
    }
    assert!(
        ["api", "controller", "migration"]
            .iter()
            .all(|w| has(&api.vocab, w))
    );
    assert!(["web", "page"].iter().all(|w| has(&web.vocab, w)));
    assert!(!has(&web.vocab, "controller"));
    assert!(["api", "migration"].iter().all(|w| has(&api.structural, w)));
    assert!(!has(&api.structural, "controller"));
    assert!(
        ["web", "page", "hook", "component"]
            .iter()
            .all(|w| has(&web.structural, w))
    );
}

#[test]
fn maps_a_milestone_title_to_areas() {
    let areas = found(MONOREPO).expect("areas");
    let of = |title: &str, structural: bool| areas_of_title(&areas, title, structural);
    assert_eq!(
        of("Flyway migration for the orders table", false),
        ["apps/api"]
    );
    assert_eq!(of("Orders page renders one row", false), ["apps/web"]);
    assert_eq!(
        of("Thin slice: migration + endpoint + Orders page", false),
        ["apps/api", "apps/web"]
    );
    assert_eq!(
        of("Tune the alert thresholds in infrastructure/grafana", false),
        ["infrastructure"]
    );
    assert!(of("Update the README", false).is_empty());
    assert!(of("Orders controller", true).is_empty());
    assert_eq!(of("Orders migration", true), ["apps/api"]);
}

#[test]
fn splits_camel_case_and_folds_plurals() {
    assert_eq!(
        tokens_of("OrdersRepository.findByTenant"),
        ["order", "repository", "find", "tenant"]
    );
    assert_eq!(
        tokens_of("db/migrations V2__invoices"),
        ["migration", "invoice"]
    );
}
