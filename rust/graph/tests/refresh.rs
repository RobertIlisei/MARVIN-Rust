//! `watchdog-interval.test.ts` and `worktree-graph.test.ts`. The one case that
//! runs the real graphify has a stand-in here.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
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

const BUILD: &str = "graphify-out/.graphify_build.json";

/// Without it graphify takes every document into the tab's graph.
#[tokio::test]
async fn a_tab_keeps_to_what_the_projects_graph_was_built_from() {
    let (p, tab) = repo();
    project_graph(&p);
    p.write(BUILD, "{\"code_only\": true}");
    assert!(seeded(&p, &tab).await);
    assert_eq!(read(tab.join(BUILD)), "{\"code_only\": true}");

    // A link in the repository may lead to any file of the user's.
    let (p, tab) = repo();
    project_graph(&p);
    p.write("elsewhere.json", "{\"secret\": 1}");
    symlink(p.root.join("elsewhere.json"), p.root.join(BUILD)).expect("link");
    assert!(seeded(&p, &tab).await);
    assert!(fs::symlink_metadata(tab.join(BUILD)).is_err());
}

/// A tab whose graph was seeded without it gets it before the next update, and
/// one that has its own keeps it.
#[tokio::test]
async fn an_older_tab_gets_the_build_settings_before_its_update() {
    let (mut p, tab) = repo();
    project_graph(&p);
    assert!(seeded(&p, &tab).await);
    p.write(BUILD, "{\"code_only\": true}");
    p.graphify(
        "if [ \"$1\" = \"--version\" ]; then echo 'graphify 0.9.131'; exit 0; fi\n\
         cp \"$2/graphify-out/.graphify_build.json\" \"$2/graphify-out/seen\"",
    );
    let dir = tab.display().to_string();
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert!(r.triggered, "{}", r.reason);
    assert_eq!(r.seeded, Some(false));
    let seen = tab.join("graphify-out/seen");
    for _ in 0..200 {
        if !read(seen.clone()).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(read(seen), "{\"code_only\": true}");
    write(&tab.join(BUILD), "{\"code_only\": false}");
    p.engine()
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert_eq!(read(tab.join(BUILD)), "{\"code_only\": false}");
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
        !search(&p, &p.dir(), "tabAddedSymbol")
            .await
            .contains("tabAddedSymbol()")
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

/// The tab's `graphify-out` as a link to the project's.
fn linked(p: &Project, tab: &std::path::Path) {
    p.write(".git/info/exclude", "/graphify-out\n");
    symlink(p.root.join("graphify-out"), tab.join("graphify-out")).expect("link");
}

fn links_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let kind = entry.file_type().expect("kind");
        if kind.is_symlink() {
            found.push(entry.path());
        } else if kind.is_dir() {
            found.extend(links_in(&entry.path()));
        }
    }
    found
}

#[tokio::test]
async fn a_link_to_the_projects_graph_becomes_a_copy_and_is_never_written_through() {
    let (mut p, tab) = repo();
    project_graph(&p);
    linked(&p, &tab);
    p.graphify(
        "if [ \"$1\" = \"--version\" ]; then echo 'graphify 0.9.131'; exit 0; fi\n\
         printf new > \"$2/graphify-out/cache/new.json\"\n\
         printf updated > \"$2/graphify-out/graph.json\"",
    );
    let before = read(p.root.join("graphify-out/graph.json"));
    let dir = tab.display().to_string();
    assert_eq!(
        resolve_graph_root(&p.dir(), Some(&dir)).note,
        Some(WORKTREE_FALLBACK_NOTE)
    );
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert!(r.triggered, "{}", r.reason);
    assert_eq!(r.seeded, Some(true));
    let out = tab.join("graphify-out");
    for _ in 0..200 {
        if read(out.join("graph.json")) == "updated" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(read(out.join("graph.json")), "updated");
    assert_eq!(read(out.join("cache/ast/core.json")), "{\"cached\":true}");
    assert!(!fs::symlink_metadata(&out).expect("own").is_symlink());
    assert_eq!(read(p.root.join("graphify-out/graph.json")), before);
    assert!(!p.root.join("graphify-out/cache/new.json").exists());
    assert_eq!(resolve_graph_root(&p.dir(), Some(&dir)).note, None);
}

#[tokio::test]
async fn a_link_the_repository_tracks_is_left_and_nothing_is_written() {
    let (mut p, tab) = repo();
    p.write("shared/graph.json", "{}");
    symlink(p.root.join("shared"), tab.join("graphify-out")).expect("link");
    git(&tab, &["add", "-f", "graphify-out"]);
    project_graph(&p);
    let log = p.versioned_graphify("0.9.131", "");
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&tab.display().to_string()), options())
        .await;
    assert!(!r.triggered);
    assert!(r.reason.contains("link"), "{}", r.reason);
    assert!(fs::symlink_metadata(tab.join("graphify-out")).is_ok_and(|m| m.is_symlink()));
    assert_eq!(read(p.root.join("shared/graph.json")), "{}");
    assert!(!log.exists());
}

#[tokio::test]
async fn links_inside_the_projects_graph_are_not_copied() {
    let (p, tab) = repo();
    project_graph(&p);
    let outside = p.base().join("outside");
    write(&outside.join("held.json"), "held");
    let out = p.root.join("graphify-out");
    symlink(&outside, out.join("cache/away")).expect("link");
    symlink(&out, out.join("cache/ast/loop")).expect("link");
    // One tab gets a clone, the other fills a cache that is there already.
    for part in ["", "graphify-out/cache/mine.json"] {
        let _ = fs::remove_dir_all(tab.join("graphify-out"));
        if !part.is_empty() {
            write(&tab.join(part), "keep");
        }
        assert!(seeded(&p, &tab).await);
        let own = tab.join("graphify-out");
        assert_eq!(links_in(&own), Vec::<PathBuf>::new());
        assert_eq!(read(own.join("cache/ast/core.json")), "{\"cached\":true}");
    }
    assert_eq!(read(outside.join("held.json")), "held");
}

#[tokio::test]
async fn a_link_inside_the_tabs_graph_is_replaced_too() {
    let (p, tab) = repo();
    project_graph(&p);
    let (from, own) = (p.root.join("graphify-out"), tab.join("graphify-out"));
    write(&own.join("graph.json"), "tab-own");
    symlink(from.join("cache"), own.join("cache")).expect("link");
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&tab.display().to_string()), options())
        .await;
    assert_ne!(r.seeded, Some(true));
    assert!(fs::symlink_metadata(own.join("cache")).is_err());
    assert_eq!(read(own.join("graph.json")), "tab-own");
    assert!(from.join("cache/ast/core.json").exists());
}

#[tokio::test]
async fn nothing_is_copied_below_the_disk_floor() {
    let (mut p, tab) = repo();
    project_graph(&p);
    linked(&p, &tab);
    p.set("MARVIN_WORKTREE_MIN_FREE_GB", "1000000000");
    let dir = tab.display().to_string();
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert!(!r.triggered);
    assert!(r.reason.contains("free disk space"), "{}", r.reason);
    assert!(!tab.join("graphify-out").exists());
    assert_eq!(
        resolve_graph_root(&p.dir(), Some(&dir)).note,
        Some(WORKTREE_FALLBACK_NOTE)
    );
    // Room again: the next turn seeds it.
    p.set("MARVIN_WORKTREE_MIN_FREE_GB", "0");
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&dir), options())
        .await;
    assert_eq!(r.seeded, Some(true));
}

#[tokio::test]
async fn a_link_goes_even_when_the_project_has_no_graph() {
    let (p, tab) = repo();
    p.write("graphify-out/note.txt", "kept");
    linked(&p, &tab);
    let r = p
        .engine()
        .refresh_worktree(&p.dir(), Some(&tab.display().to_string()), options())
        .await;
    assert_eq!(r.reason, "no project graph to seed from");
    assert!(fs::symlink_metadata(tab.join("graphify-out")).is_err());
    assert_eq!(read(p.root.join("graphify-out/note.txt")), "kept");
}

#[tokio::test]
async fn what_a_cut_off_copy_left_is_replaced() {
    let (p, tab) = repo();
    project_graph(&p);
    let own = tab.join("graphify-out");
    write(&own.join(".seeding/cache/half.json"), "ha");
    write(&own.join("manifest.json"), "old");
    assert!(seeded(&p, &tab).await);
    assert!(!own.join(".seeding").exists());
    assert_eq!(read(own.join("manifest.json")), "{\"files\":1}");
}

/// Asks for the document graph until the answer is `want`, and says how often
/// the builder ran.
async fn documents(
    graph: &std::sync::Arc<marvin_graph::Graph>,
    dir: &str,
    log: &std::path::Path,
    want: &str,
) -> usize {
    let mut last = String::new();
    for _ in 0..400 {
        let r = graph.refresh_knowledge(dir, Options::default()).await;
        last = r.reason;
        if last == want {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            return std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .count();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("never {want}: {last}");
}

#[tokio::test]
async fn the_document_graph_follows_the_documents_and_not_the_commits() {
    let mut p = project();
    let log = p.base().join("runs.log");
    let python = script(
        &p.base().join("bin/python3"),
        &format!("echo run >> '{}'", log.display()),
    );
    let bin = write(&p.base().join("bin/graphify"), &format!("#!{python}\n"));
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("mode");
    let builder = write(&p.base().join("build.py"), "");
    p.set("GRAPHIFY_BIN", &bin);
    p.set("MARVIN_KNOWLEDGE_GRAPH_SCRIPT", &builder);
    p.set("GRAPHIFY_REFRESH_MIN_INTERVAL_MS", "1");
    p.git_init();
    p.write("docs/a.md", "# One\n");
    p.commit_all("start");
    let (graph, dir) = (p.engine(), p.dir());

    assert_eq!(
        documents(&graph, &dir, &log, "documents unchanged").await,
        1
    );
    // A commit without a document changes nothing.
    p.write("a.rs", "fn a() {}\n");
    p.commit_all("code");
    assert_eq!(
        documents(&graph, &dir, &log, "documents unchanged").await,
        1
    );
    // A document that is not committed yet does.
    p.write("docs/deep/b.md", "# Two\n");
    assert_eq!(
        documents(&graph, &dir, &log, "documents unchanged").await,
        2
    );
    std::fs::remove_file(p.root.join("docs/a.md")).expect("remove");
    assert_eq!(
        documents(&graph, &dir, &log, "documents unchanged").await,
        3
    );
}
