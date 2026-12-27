//! `stale-guard.test.ts`. The refusal text is graphify 0.9.131's own.

mod common;

use std::fs;

use common::*;
use marvin_graph::gate::finished;
use marvin_graph::stale::{Refusal, Update, deleted_sources, detect_refusal};

const SHRINK: &str = "[graphify] WARNING: new graph has 6 nodes but existing graph.json has 18. Refusing to overwrite — you may be missing chunk files from a previous session. Pass --force to override.\n";

fn semantic() -> String {
    format!(
        "[graphify] WARNING: Refusing to overwrite — saved semantic node(s) are missing from the new graph: sem1.\n{SHRINK}"
    )
}

#[test]
fn recognises_the_shrink_refusal() {
    assert_eq!(detect_refusal(SHRINK), Some(Refusal::Shrink));
    assert_eq!(
        detect_refusal(&format!("noise\n{SHRINK}more")),
        Some(Refusal::Shrink)
    );
}

#[test]
fn lost_semantic_nodes_are_never_a_plain_shrink() {
    assert_eq!(detect_refusal(&semantic()), Some(Refusal::Other));
}

#[test]
fn ignores_success_and_the_unreadable_graph() {
    assert_eq!(
        detect_refusal("[graphify watch] Rebuilt: 6 nodes, 6 edges\n"),
        None
    );
    assert_eq!(
        detect_refusal(
            "error: Cannot read graph.json: x. Refusing to overwrite; delete the file and run a full rebuild."
        ),
        None
    );
}

fn repo() -> Project {
    let p = project();
    p.git_init();
    p.write("a.ts", "export const a = 1;\n");
    p.write("b.ts", "export const b = 2;\n");
    p.write("notes.md", "# n\n");
    p.commit_all("init");
    let head = p.git(&["rev-parse", "HEAD"]);
    p.write(
        "graphify-out/GRAPH_REPORT.md",
        &format!("# r\n- Built from commit: `{head}`\n"),
    );
    p
}

async fn deleted(p: &Project) -> Vec<String> {
    deleted_sources(&p.env(), &p.dir()).await
}

#[tokio::test]
async fn nothing_deleted_is_empty() {
    assert!(deleted(&repo()).await.is_empty());
}

#[tokio::test]
async fn lists_a_deleted_source_committed_or_not() {
    let p = repo();
    p.git(&["rm", "-q", "a.ts"]);
    assert_eq!(deleted(&p).await, ["a.ts"]);
    p.git(&["commit", "-qm", "rm"]);
    assert_eq!(deleted(&p).await, ["a.ts"]);
}

#[tokio::test]
async fn counts_a_rename_and_ignores_a_document() {
    let p = repo();
    p.git(&["mv", "b.ts", "c.ts"]);
    p.git(&["rm", "-q", "notes.md"]);
    assert_eq!(deleted(&p).await, ["b.ts"]);
}

/// Refuses unless `GRAPHIFY_FORCE` is set, logging each call.
fn refusing(p: &Project, always: bool) -> String {
    let log = p.base().join("calls.log");
    script(
        &p.base().join(format!("fake-{always}")),
        &format!(
            "echo \"force=${{GRAPHIFY_FORCE:-none}} args=$*\" >> '{}'\n\
             if [ -z \"${{GRAPHIFY_FORCE}}\" ] || {always}; then printf '%s' '{SHRINK}' >&2; exit 0; fi\necho rebuilt",
            log.display()
        ),
    )
}

fn calls_made(p: &Project) -> Vec<String> {
    fs::read_to_string(p.base().join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn update(p: &Project, bin: String) -> Update {
    Update {
        bin,
        work_dir: p.dir(),
        background: false,
    }
}

#[tokio::test]
async fn retries_once_with_force_after_a_deletion() {
    let p = repo();
    let graph = p.engine();
    let bin = refusing(&p, false);
    p.git(&["rm", "-q", "a.ts"]);
    graph
        .guarded_update(update(&p, bin), "test")
        .expect("started")
        .await;
    let dir = p.dir();
    assert_eq!(
        calls_made(&p),
        [
            format!("force=none args=update {dir}"),
            format!("force=1 args=update {dir}")
        ]
    );
    assert_eq!(graph.stale_note(&dir), None);
}

#[tokio::test]
async fn without_a_deletion_it_leaves_a_note() {
    let p = repo();
    let graph = p.engine();
    let bin = refusing(&p, false);
    graph
        .guarded_update(update(&p, bin), "test")
        .expect("started")
        .await;
    assert_eq!(calls_made(&p).len(), 1);
    assert!(graph.stale_note(&p.dir()).expect("note").contains("stale"));
}

#[tokio::test]
async fn a_refused_retry_keeps_the_note_until_a_clean_run() {
    let p = repo();
    let graph = p.engine();
    p.git(&["rm", "-q", "a.ts"]);
    let always = refusing(&p, true);
    graph
        .guarded_update(update(&p, always), "test")
        .expect("started")
        .await;
    assert_eq!(calls_made(&p).len(), 2);
    assert!(graph.stale_note(&p.dir()).expect("note").contains("stale"));
    let once = refusing(&p, false);
    graph
        .guarded_update(update(&p, once), "test")
        .expect("started")
        .await;
    assert_eq!(graph.stale_note(&p.dir()), None);
}

#[tokio::test]
async fn the_retry_keeps_the_refresh_slot() {
    let p = repo();
    let graph = p.engine();
    let bin = refusing(&p, false);
    p.git(&["rm", "-q", "a.ts"]);
    let (inner, run) = (graph.clone(), update(&p, bin));
    let request = graph.gate.request(
        "code:test",
        Box::new(move || inner.guarded_update(run, "test")),
    );
    assert_eq!(graph.gate.status().0, 1);
    assert!(finished(request.done).await.is_some());
    assert_eq!(calls_made(&p).len(), 2);
    assert_eq!(graph.gate.status().0, 0);
}

#[tokio::test]
async fn a_missing_program_does_not_start() {
    let p = repo();
    let gone = p.base().join("nope").display().to_string();
    assert!(
        p.engine()
            .guarded_update(update(&p, gone), "test")
            .is_none()
    );
}
