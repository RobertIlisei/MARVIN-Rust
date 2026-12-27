//! One case per fault of the original that the port does not repeat, each with
//! the input that shows it.

mod common;

use common::*;
use marvin_graph::cross::cross_layer_references;
use marvin_graph::impact::{MAX_FILES, changed_files_on_branch};
use marvin_graph::stale::deleted_sources;
use serde_json::json;

/// `mcp-server.ts`: `graph_summary` answered `isError` for any text holding
/// "absent".
#[tokio::test]
async fn a_node_named_absent_is_not_an_error() {
    let p = project();
    p.graph(&json!({
        "nodes": [node("a", "markAbsent()", "a.ts"), node("b", "absent", "a.ts")],
        "links": [{"source": "a", "target": "b"}],
    }));
    let r = p.call("graph_summary", json!({})).await;
    assert!(r.text.contains("absent"));
    assert!(!r.is_error, "{}", r.text);
}

fn repo() -> Project {
    let p = project();
    p.git_init();
    p.write("a.ts", "x\n");
    p.commit_all("init");
    p
}

/// `change-impact.ts`: without `-z`, git quotes `né.ts` as `"n\303\251.ts"`.
#[tokio::test]
async fn a_changed_file_with_an_accent_keeps_its_name() {
    let p = repo();
    p.git(&["config", "core.quotePath", "true"]);
    p.write("né.ts", "y\n");
    let r = changed_files_on_branch(&p.env(), &p.dir(), Some("main"), MAX_FILES)
        .await
        .expect("diff");
    assert_eq!(r.files, ["né.ts"]);
}

/// `cross-layer-refs.ts`: a hit in a file with CRLF line ends was dropped.
#[tokio::test]
async fn a_reference_in_a_crlf_file_is_found() {
    let p = project();
    p.git_init();
    p.write("infra/storage.toml", "a = 1\n");
    p.write(
        "scripts/restore.sh",
        "cp infra/storage.toml /tmp/g.toml\r\n",
    );
    p.commit_all("init");
    p.write("infra/storage.toml", "a = 2\n");
    let r = cross_layer_references(
        &p.env(),
        &p.dir(),
        "HEAD",
        &["infra/storage.toml".to_string()],
    )
    .await;
    let found = r
        .refs
        .iter()
        .find(|x| x.token == "storage.toml")
        .expect("ref");
    assert_eq!(found.locations, ["scripts/restore.sh:1"]);
}

/// `stale-guard.ts`: a deleted `né.ts` came quoted, so it had no source
/// extension and no forced retry followed.
#[tokio::test]
async fn a_deleted_file_with_an_accent_is_a_source() {
    let p = project();
    p.git_init();
    p.git(&["config", "core.quotePath", "true"]);
    p.write("né.ts", "x\n");
    p.commit_all("init");
    let head = p.git(&["rev-parse", "HEAD"]);
    p.write(
        "graphify-out/GRAPH_REPORT.md",
        &format!("- Built from commit: `{head}`\n"),
    );
    p.git(&["rm", "-q", "né.ts"]);
    assert_eq!(deleted_sources(&p.env(), &p.dir()).await, ["né.ts"]);
}

/// `call-index.ts`: a cache entry holding only `null` made `graph_affected`
/// and `graph_change_impact` fail.
#[tokio::test]
async fn a_cache_entry_of_null_is_skipped() {
    let p = project();
    let file = p.write("a.ts", "x\n");
    p.write("graphify-out/cache/00.json", "null");
    p.write(
        "graphify-out/cache/01.json",
        &json!({"raw_calls": [{"caller_nid": "c", "callee": "target", "source_file": file, "source_location": "L1"}]}).to_string(),
    );
    let r = p.call("graph_affected", json!({"symbol": "target"})).await;
    assert!(!r.is_error, "{}", r.text);
    assert!(r.text.contains("a.ts:L1"), "{}", r.text);
}
