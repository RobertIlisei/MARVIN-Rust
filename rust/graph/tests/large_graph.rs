//! A graph over the limit is never parsed here: graphify's own commands and
//! the slicer answer.

mod common;

use std::fs;

use common::*;
use marvin_graph::read::{Memo, inproc_max_mb, load, too_large_mb};
use marvin_graph::terse::{IMPACT_MAX_FILES, parse_ambiguity, parse_callers};
use serde_json::{Value, json};

fn small() -> Project {
    let mut p = project();
    p.set("MARVIN_GRAPH_INPROC_MAX_MB", "8");
    p
}

fn padded(p: &Project, mb: usize) {
    let label = format!("OrdersService{}", "x".repeat(mb * 1024 * 1024));
    p.graph(&json!({"nodes": [{"id": "a", "label": label, "source_file": "a.ts", "community": 1}], "links": []}));
}

#[test]
fn the_limit_defaults_to_240_and_rejects_garbage() {
    let at = |v: &str| inproc_max_mb(&[("MARVIN_GRAPH_INPROC_MAX_MB".into(), v.into())]);
    assert_eq!(inproc_max_mb(&[]), 240);
    for bad in ["", "abc", "7", "1025", "-5", "12.5", "0x20", "1e3"] {
        assert_eq!(at(bad), 240, "{bad}");
    }
    assert_eq!((at("8"), at("1024")), (8, 1024));
}

#[tokio::test]
async fn an_oversized_graph_is_not_loaded() {
    let p = small();
    padded(&p, 9);
    assert!(too_large_mb(&p.env(), &p.graph_file()).expect("too large") >= 9);
    let memo = Memo::default();
    assert!(load(&memo, &p.env(), &p.graph_file()).is_none());
    let error = memo.read(&p.env(), &p.graph_file()).expect_err("refused");
    assert!(
        error.contains("graph too large for in-process reads"),
        "{error}"
    );
    let found = p
        .engine()
        .preorient(&p.dir(), &p.dir(), "orders")
        .await
        .expect("search");
    assert!(found.is_empty());
}

#[tokio::test]
async fn under_the_limit_it_is_read() {
    let p = small();
    padded(&p, 0);
    assert_eq!(too_large_mb(&p.env(), &p.graph_file()), None);
    let found = p
        .engine()
        .preorient(&p.dir(), &p.dir(), "orders")
        .await
        .expect("search");
    assert_eq!(found[0].id.as_deref(), Some("a"));
}

#[tokio::test]
async fn search_goes_through_the_cli_with_an_argument_list() {
    let mut p = small();
    padded(&p, 9);
    let argv = p.base().join("argv.txt");
    p.graphify(&format!(
        "printf '%s\\n' \"$@\" > '{}'\necho 'NODE OrdersService'",
        argv.display()
    ));
    let r = p
        .call("graph_search", json!({"query": "orders; touch pwned"}))
        .await;
    assert!(r.text.contains("NODE OrdersService"), "{}", r.text);
    let argv = fs::read_to_string(argv).expect("argv");
    let lines: Vec<&str> = argv.lines().collect();
    assert_eq!(&lines[..2], ["query", "orders; touch pwned"]);
    assert!(lines.contains(&p.graph_file().as_str()));
    assert!(!p.root.join("pwned").exists());
}

#[tokio::test]
async fn search_says_so_when_the_cli_fails() {
    let mut p = small();
    padded(&p, 9);
    p.graphify("echo oops >&2; exit 2");
    let r = p.call("graph_search", json!({"query": "orders"})).await;
    assert!(
        r.text.contains("graph too large for in-process reads") && r.text.contains("graphify CLI")
    );
}

#[tokio::test]
async fn the_other_reads_name_the_command_to_run() {
    let p = small();
    padded(&p, 9);
    for (name, args, command) in [
        ("graph_summary", json!({}), "show: \"hubs\""),
        (
            "graph_neighbors",
            json!({"node": "a"}),
            "graphify explain \"a\"",
        ),
        (
            "graph_path",
            json!({"from": "a", "to": "b"}),
            "graphify chain \"a\" \"b\"",
        ),
        (
            "graph_community",
            json!({"community": 1}),
            "graphify outline FILE",
        ),
    ] {
        let r = p.call(name, args).await;
        assert!(
            r.text.contains("graph too large for in-process reads"),
            "{name}: {}",
            r.text
        );
        assert!(r.text.contains(command), "{name}: {}", r.text);
    }
}

#[test]
fn reads_caller_rows_hops_and_the_cross_check() {
    let (rows, check) = parse_callers(
        "a/B.java:68  .get()\n  c/D.java:7  .run()\nrg found 2 call line(s) the graph has no edge for (graph-miss):\n  x/Y.java:1  foo();\n",
    );
    let got: Vec<(&str, &str, &str, u32)> = rows
        .iter()
        .map(|r| {
            (
                r.file.as_str(),
                r.line.as_str(),
                r.label.as_str(),
                r.hop as u32,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("a/B.java", "L68", ".get()", 1),
            ("c/D.java", "L7", ".run()", 2)
        ]
    );
    assert!(
        check
            .expect("cross-check")
            .starts_with("rg found 2 call line")
    );
}

#[test]
fn reads_the_ambiguity_listing() {
    let a = parse_ambiguity(
        "ambiguous: 'get' matches 2 definitions; disambiguate:\n  a.ts:1\n  b.ts:2\n",
    )
    .expect("listing");
    assert_eq!((a.name.as_str(), a.count as u32), ("get", 2));
    assert_eq!(a.candidates, ["a.ts:1", "b.ts:2"]);
    assert!(parse_ambiguity("not found: nope").is_none());
}

/// A stand-in that logs its arguments, the refresh flag and its folder.
fn terse(p: &mut Project, body: &str) -> std::path::PathBuf {
    let log = p.base().join("argv.log");
    p.graphify(&format!(
        "printf '%s\\n' \"$*|NOREFRESH=$GRAPHIFY_NO_AUTO_REFRESH|CWD=$(pwd -P)\" >> '{}'\n{body}",
        log.display()
    ));
    log
}

fn oversized() -> Project {
    let p = small();
    padded(&p, 9);
    p
}

#[tokio::test]
async fn affected_answers_from_the_cli_and_says_so() {
    let mut p = oversized();
    let log = terse(
        &mut p,
        "printf 'src/b.ts:68  .get()\\nsrc/b.ts:90  .get()\\n  src/c.ts:7  .run()\\nrg agrees\\n'",
    );
    let r = p
        .call(
            "graph_affected",
            json!({"symbol": "Cart.get(); touch pwned", "depth": 2}),
        )
        .await;
    assert!(!r.is_error);
    for want in [
        "Callers of 'Cart.get(); touch pwned'",
        "- .get() — src/b.ts:L68,L90",
        "- .run() — src/c.ts:L7  [depth 2]",
        "Cross-check: rg agrees",
        "graphify CLI fallback",
    ] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
    let call = fs::read_to_string(log).expect("log");
    assert!(call.contains(&format!(
        "callers Cart.get(); touch pwned --depth 2 --graph {}",
        p.graph_file()
    )));
    assert!(call.contains("NOREFRESH=1") && call.contains(&format!("CWD={}", p.dir())));
    assert!(!p.root.join("pwned").exists());
}

#[tokio::test]
async fn affected_lists_the_candidates_on_exit_3() {
    let mut p = oversized();
    terse(
        &mut p,
        "printf \"ambiguous: 'get' matches 2 definitions; disambiguate with Class.method or FILE:NAME:\\n  a/A.java:3\\n  b/B.java:9\\n\" >&2; exit 3",
    );
    let r = p.call("graph_affected", json!({"symbol": "get"})).await;
    assert!(!r.is_error);
    for want in ["'get' matches 2 definitions", "a/A.java:3", "b/B.java:9"] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
}

/// graphify names an import of the function as a second definition,
/// `(unknown)`: the one with a place is asked for by its file.
#[tokio::test]
async fn affected_takes_the_one_real_definition_and_adds_the_text() {
    let mut p = oversized();
    let log = terse(
        &mut p,
        "case \"$2\" in get) printf \"ambiguous: 'get' matches 2 definitions; disambiguate with Class.method or FILE:NAME:\\n  (unknown)\\n  src/a.rs:1  fn get() {}\\n\" >&2; exit 3;; src/a.rs:get) printf 'src/b.rs:2  one()\\n';; esac",
    );
    p.write("src/a.rs", "fn get() {}\n");
    p.write(
        "src/b.rs",
        "fn one() {\n    get();\n}\nfn two() {\n    get();\n}\n",
    );
    let engine = p.engine();
    p.git_init();
    let r = call_in(
        &engine,
        &p.dir(),
        &p.dir(),
        "graph_affected",
        json!({"symbol": "get"}),
    )
    .await;
    assert!(!r.is_error, "{}", r.text);
    for want in [
        "- one() — src/b.rs:L2",
        "Also mentioned here",
        "src/b.rs:L5",
    ] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
    assert!(!r.text.contains("dead"), "{}", r.text);
    assert_eq!(
        fs::read_to_string(log)
            .expect("log")
            .matches("callers ")
            .count(),
        2
    );
}

#[tokio::test]
async fn affected_separates_unknown_from_broken() {
    let mut p = oversized();
    terse(&mut p, "echo \"not found: no symbol matching 'x'\"; exit 4");
    let none = p.call("graph_affected", json!({"symbol": "x"})).await;
    assert!(!none.is_error && none.text.contains("No symbol matching 'x'"));
    terse(&mut p, "echo boom >&2; exit 1");
    let bad = p.call("graph_affected", json!({"symbol": "x"})).await;
    assert!(bad.is_error && bad.text.contains("graphify callers failed: boom"));
}

const IMPACT: &str = r#"
case "$1" in
  outline)
    case "$2" in
      src/a.ts) printf 'src/a.ts:1  A\nsrc/a.ts:3  .run()\nsrc/a.ts:9  .helper()\n';;
      *) echo "not found: no file matching '$2'"; exit 4;;
    esac;;
  callers)
    case "$2" in
      src/a.ts:run) printf 'src/b.ts:10  .caller()\nsrc/a.ts:9  .helper()\nrg agrees\n';;
      src/a.ts:helper) printf "ambiguous: 'helper' matches 2 definitions;\n  src/a.ts:9\n  src/z.ts:2\n"; exit 3;;
      *) echo "not found"; exit 4;;
    esac;;
  god-nodes) printf '[{"id":"src_a_a","label":"A","degree":99}]';;
esac"#;

/// The fallback of the fallback: the slicer cannot start.
async fn impact(files: Vec<Value>) -> (Said, String) {
    let mut p = oversized();
    p.set("MARVIN_SLICE_PYTHON", "/nonexistent/python3");
    let log = terse(&mut p, IMPACT);
    let r = p.call("graph_change_impact", json!({"files": files})).await;
    (r, fs::read_to_string(log).unwrap_or_default())
}

#[tokio::test]
async fn impact_outlines_traces_and_flags_god_nodes() {
    let (r, log) = impact(vec![json!("src/a.ts"), json!("docs/x.md")]).await;
    assert!(!r.is_error);
    for want in [
        "[graphify CLI fallback",
        "2 file(s), 3 code symbol(s), 1 external caller(s), 1 internal call site(s)",
        "- .caller() — src/b.ts:L10",
        "GOD NODES TOUCHED",
        "Not traced",
        "helper",
        "Changed but not in the graph (1): docs/x.md",
    ] {
        assert!(r.text.contains(want), "{want}: {}", r.text);
    }
    assert!(log.contains("outline src/a.ts --graph") && log.contains("god-nodes --top 50"));
}

#[tokio::test]
async fn impact_bounds_the_work_and_says_what_it_cut() {
    let count = IMPACT_MAX_FILES + 5;
    let (r, _) = impact((0..count).map(|i| json!(format!("src/f{i}.ts"))).collect()).await;
    let want =
        format!("[cut: 5 of {count} changed files were not outlined (cap {IMPACT_MAX_FILES})]");
    assert!(r.text.contains(&want), "{}", r.text);
}

#[test]
fn a_parse_is_shared_until_the_file_changes() {
    let p = small();
    let memo = Memo::default();
    p.graph(&json!({"nodes": [{"id": "a"}], "links": []}));
    let first = memo.read(&p.env(), &p.graph_file()).expect("read");
    let second = memo.read(&p.env(), &p.graph_file()).expect("read");
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    p.graph(&json!({"nodes": [{"id": "a"}, {"id": "b"}], "links": []}));
    assert_eq!(
        memo.read(&p.env(), &p.graph_file())
            .expect("read")
            .nodes
            .len(),
        2
    );
}
