//! `watchdog-interval.test.ts` and `worktree-graph.test.ts`. The one case that
//! runs the real graphify has a stand-in here.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::*;
use marvin_graph::refresh::{
    Options, WORKTREE_FALLBACK_NOTE, refresh_interval_ms, resolve_graph_root, worktree_of,
};
use serde_json::{Value, json};

const MIN: i64 = 60_000;

#[test]
fn a_quick_run_keeps_the_floor() {
    assert_eq!(refresh_interval_ms(0, 10 * MIN), 10 * MIN);
    assert_eq!(refresh_interval_ms(20_000, 10 * MIN), 10 * MIN);
}

#[test]
fn a_slow_run_waits_ten_times_as_long() {
    assert_eq!(refresh_interval_ms(3 * MIN, 10 * MIN), 30 * MIN);
}

fn repo() -> (Project, PathBuf) {
    let p = project();
    p.git_init();
    p.write(".gitignore", ".marvin/worktrees/\n");
    p.write("core.ts", "export function projectSymbol() { return 1; }\n");
    p.commit_all("init");
    let tab = p.root.join(".marvin/worktrees/tab-x");
    p.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "marvin/tab/x",
        &tab.display().to_string(),
    ]);
    (p, tab)
}

fn graph_of(nodes: &[(&str, &str, &str)]) -> Value {
    let nodes: Vec<Value> = nodes
        .iter()
        .map(|(id, label, file)| json!({"id": id, "label": label, "source_file": file, "community": 0}))
        .collect();
    json!({"directed": false, "multigraph": false, "graph": {}, "nodes": nodes, "links": []})
}

fn project_graph(p: &Project) {
    p.graph(&graph_of(&[("p", "projectSymbol()", "core.ts")]));
    p.write("graphify-out/manifest.json", "{\"files\":1}");
    p.write("graphify-out/cache/ast/core.json", "{\"cached\":true}");
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

async fn seeded(p: &Project, tab: &std::path::Path) -> bool {
    p.engine()
        .seed_worktree_graph(&p.dir(), &tab.display().to_string())
        .await
        .expect("seed")
}

#[tokio::test]
async fn seeds_the_graph_the_manifest_and_the_cache() {
    let (p, tab) = repo();
    project_graph(&p);
    assert!(seeded(&p, &tab).await);
    let out = tab.join("graphify-out");
    assert!(read(out.join("graph.json")).contains("projectSymbol"));
    assert_eq!(read(out.join("manifest.json")), "{\"files\":1}");
    assert_eq!(read(out.join("cache/ast/core.json")), "{\"cached\":true}");
}

#[tokio::test]
async fn fills_a_partly_seeded_cache_without_nesting() {
    let (p, tab) = repo();
    project_graph(&p);
    write(&tab.join("graphify-out/cache/mine.json"), "keep");
    assert!(seeded(&p, &tab).await);
    let cache = tab.join("graphify-out/cache");
    assert_eq!(read(cache.join("mine.json")), "keep");
    assert_eq!(read(cache.join("ast/core.json")), "{\"cached\":true}");
    assert!(!cache.join("cache").exists());
}

#[tokio::test]
async fn leaves_a_worktree_with_its_own_graph() {
    let (p, tab) = repo();
    project_graph(&p);
    write(&tab.join("graphify-out/graph.json"), "tab-own");
    assert!(seeded(&p, &tab).await);
    assert_eq!(read(tab.join("graphify-out/graph.json")), "tab-own");
    assert!(!tab.join("graphify-out/cache").exists());
}

#[test]
fn maps_a_tabs_folder_to_its_worktree() {
    let (p, tab) = repo();
    let (root, tab) = (p.dir(), tab.display().to_string());
    assert_eq!(worktree_of(&root, Some(&tab)), Some(tab.clone()));
    assert_eq!(
        worktree_of(&root, Some(&format!("{tab}/apps/web"))),
        Some(tab.clone())
    );
    assert_eq!(worktree_of(&root, Some(&root)), None);
    assert_eq!(worktree_of(&root, None), None);
}

#[test]
fn falls_back_to_the_project_graph_with_a_note() {
    let (p, tab) = repo();
    let (root, dir) = (p.dir(), tab.display().to_string());
    let before = resolve_graph_root(&root, Some(&dir));
    assert_eq!(
        (before.root, before.note),
        (root.clone(), Some(WORKTREE_FALLBACK_NOTE))
    );
    assert_eq!(before.worktree.as_deref(), Some(dir.as_str()));
    write(&tab.join("graphify-out/graph.json"), "{}");
    let after = resolve_graph_root(&root, Some(&dir));
    assert_eq!((after.root, after.note), (dir, None));
    assert_eq!(resolve_graph_root(&root, Some(&root)).note, None);
}

async fn search(p: &Project, cwd: &str, query: &str) -> String {
    call_in(
        &p.engine(),
        &p.dir(),
        cwd,
        "graph_search",
        json!({"query": query}),
    )
    .await
    .text
}

#[tokio::test]
async fn a_tab_reads_its_own_graph() {
    let (p, tab) = repo();
    project_graph(&p);
    write(
        &tab.join("graphify-out/graph.json"),
        &graph_of(&[
            ("p", "projectSymbol()", "core.ts"),
            ("t", "tabAddedSymbol()", "feature.ts"),
        ])
        .to_string(),
    );
    let out = search(&p, &tab.display().to_string(), "tabAddedSymbol").await;
    assert!(out.contains("tabAddedSymbol()") && !out.contains(WORKTREE_FALLBACK_NOTE));
    assert!(
        search(&p, &p.dir(), "tabAddedSymbol")
            .await
            .contains("no hits")
    );
}

#[tokio::test]
async fn a_tab_without_a_graph_is_told_it_reads_the_projects() {
    let (p, tab) = repo();
    project_graph(&p);
    let out = search(&p, &tab.display().to_string(), "projectSymbol").await;
    assert!(out.contains("projectSymbol()") && out.contains(WORKTREE_FALLBACK_NOTE));
    assert!(
        !search(&p, &p.dir(), "projectSymbol")
            .await
            .contains(WORKTREE_FALLBACK_NOTE)
    );
}

fn options() -> Options<'static> {
    Options {
        force: false,
        source: Some("test"),
    }
}

#[tokio::test]
async fn does_nothing_outside_a_worktree_or_without_a_project_graph() {
    let (p, tab) = repo();
    let graph = p.engine();
    let outside = graph
        .refresh_worktree(&p.dir(), Some(&p.dir()), options())
        .await;
    assert_eq!(outside.reason, "not a worktree");
    let unseeded = graph
        .refresh_worktree(&p.dir(), Some(&tab.display().to_string()), options())
        .await;
    assert_eq!(unseeded.reason, "no project graph to seed from");
}

#[tokio::test]
async fn seeds_and_updates_the_tabs_graph() {
    let (mut p, tab) = repo();
    project_graph(&p);
    let updated = graph_of(&[("t", "tabAddedSymbol()", "feature.ts")]).to_string();
    p.graphify(&format!(
        "if [ \"$1\" = \"--version\" ]; then echo 'graphify 0.9.131'; exit 0; fi\n\
         printf '%s' '{updated}' > \"$2/graphify-out/graph.json\""
    ));
    let graph = p.engine();
    let dir = tab.display().to_string();
    let r = graph
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert!(r.triggered, "{}", r.reason);
    assert_eq!(r.seeded, Some(true));
    let file = tab.join("graphify-out/graph.json");
    for _ in 0..200 {
        if read(file.clone()).contains("tabAddedSymbol") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        search(&p, &dir, "tabAddedSymbol")
            .await
            .contains("tabAddedSymbol")
    );
    assert!(!git(&tab, &["status", "--porcelain"]).contains("graphify-out"));
    let again = graph
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert!(!again.triggered);
}
