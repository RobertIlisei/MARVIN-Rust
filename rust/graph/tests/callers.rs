//! Who calls what: every form a call takes in the graph, and what the answer
//! says when the graph is silent.

mod common;

use common::*;
use serde_json::{Value, json};

fn at(id: &str, label: &str, file: &str, line: u32) -> Value {
    let mut n = node(id, label, file);
    n["source_location"] = format!("L{line}").into();
    n
}

/// A name imported from elsewhere: a node without a file.
fn imported(id: &str, label: &str) -> Value {
    json!({"id": id, "label": label, "source_file": "", "file_type": "code"})
}

fn link(source: &str, target: &str, relation: &str, file: &str, line: &str) -> Value {
    json!({"source": source, "target": target, "relation": relation, "source_file": file, "source_location": line})
}

fn graph(p: &Project, nodes: &[Value], links: &[Value]) {
    p.graph(&json!({"directed": false, "nodes": nodes, "links": links}));
}

async fn affected(p: &Project, symbol: &str) -> String {
    let r = p.call("graph_affected", json!({"symbol": symbol})).await;
    assert!(!r.is_error, "{}", r.text);
    assert!(!r.text.contains("dead"), "{}", r.text);
    r.text
}

fn has(text: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(text.contains(w), "no {w:?} in:\n{text}");
    }
}

fn lacks(text: &str, unwanted: &[&str]) {
    for w in unwanted {
        assert!(!text.contains(w), "{w:?} in:\n{text}");
    }
}

/// graphify 0.9.137 links `new Queue()` to the constructor, 0.9.131 to the
/// class: both name the class's callers.
#[tokio::test]
async fn a_call_of_the_constructor_is_a_call_of_its_class() {
    for (file, call, member) in [
        ("ts", "  return new Queue(4);", ".constructor()"),
        ("py", "    return Queue(4)", ".__init__()"),
        ("rs", "    let q = Queue::new(4);", ".new()"),
        ("swift", "    let q = Queue(size: 4)", ".init()"),
        ("java", "    return new Queue(4);", ".Queue()"),
    ] {
        for target in ["member", "class"] {
            let p = project();
            let (used, defined) = (format!("src/use.{file}"), format!("src/queue.{file}"));
            p.write(&used, &format!("\n\n{call}\n"));
            p.write(&defined, "\nQueue\n");
            graph(
                &p,
                &[
                    at("make", "make()", &used, 2),
                    at("class", "Queue", &defined, 2),
                    at("member", member, &defined, 3),
                ],
                &[
                    link("class", "member", "method", &defined, "L3"),
                    calls("make", target, &used, "L3"),
                ],
            );
            let text = affected(&p, "Queue").await;
            has(
                &text,
                &[&format!("make() — {used}:L3"), "1 direct call site"],
            );
            lacks(&text, &["Also mentioned"]);
        }
    }
}

#[tokio::test]
async fn every_place_on_one_link_is_a_call() {
    let p = project();
    p.write(
        "src/a.rs",
        "fn run() {\n    save(1);\n    save(2);\n    save(3);\n}\n",
    );
    p.write("src/b.rs", "fn save(n: u8) {}\n");
    let mut call = calls("run", "save", "src/a.rs", "L2");
    call["also_seen"] = json!([
        {"source_file": "src/a.rs", "source_location": "L3", "confidence": "EXTRACTED"},
        {"source_file": "src/a.rs", "source_location": "L4", "confidence": "EXTRACTED"},
        {"source_file": "src/a.rs", "source_location": "L2"},
    ]);
    graph(
        &p,
        &[
            at("run", "run()", "src/a.rs", 1),
            at("save", "save()", "src/b.rs", 1),
        ],
        &[call],
    );
    let text = affected(&p, "save").await;
    has(
        &text,
        &["run() — src/a.rs:L2,L3,L4", "3 direct call site(s)"],
    );
    lacks(&text, &["Also mentioned"]);
}

#[tokio::test]
async fn two_that_call_each_other_are_both_callers() {
    let p = project();
    p.write(
        "src/a.rs",
        "fn even(n: u8) {\n    odd(n - 1);\n}\nfn odd(n: u8) {\n    even(n - 1);\n}\n",
    );
    let nodes = [
        at("even", "even()", "src/a.rs", 1),
        at("odd", "odd()", "src/a.rs", 4),
    ];
    for (back, place) in [
        (
            json!({"source_file": "src/a.rs", "source_location": "L5"}),
            "odd() — src/a.rs:L5",
        ),
        // An older graphify marks the link and keeps no place.
        (json!(true), "odd() — src/a.rs"),
    ] {
        let mut call = calls("even", "odd", "src/a.rs", "L2");
        call["reverse_call"] = back;
        graph(&p, &nodes, &[call]);
        has(&affected(&p, "odd").await, &["even() — src/a.rs:L2"]);
        has(&affected(&p, "even").await, &[place]);
    }
}

const PARSE: &str = "pub fn parse_date(s: &str) {}\n";

#[tokio::test]
async fn a_silent_graph_does_not_hide_a_call() {
    let p = project();
    p.write("base/src/js.rs", PARSE);
    p.write(
        "app/src/clock.rs",
        "use base::js;\n// parse_date reads both forms\nfn now() {\n    let t = js::parse_date(\"parse_date\");\n}\n",
    );
    graph(
        &p,
        &[
            at("parse", "parse_date()", "base/src/js.rs", 1),
            at("now", "now()", "app/src/clock.rs", 3),
        ],
        &[],
    );
    let text = affected(&p, "parse_date").await;
    has(
        &text,
        &[
            "The graph has no caller of 'parse_date()' (base/src/js.rs:L1)",
            "Also mentioned here — 1 call line(s) from the text search, not confirmed by the graph",
            "app/src/clock.rs:L4  (near now())",
            "2 in comments or strings",
        ],
    );
    lacks(&text, &["L2"]);
}

#[tokio::test]
async fn nothing_found_is_said_only_when_both_looked() {
    let p = project();
    p.write("src/a.rs", PARSE);
    graph(&p, &[at("parse", "parse_date()", "src/a.rs", 1)], &[]);
    let text = affected(&p, "parse_date").await;
    has(
        &text,
        &[
            "No caller of 'parse_date()' found",
            "the graph has none, and the text search found no other line that names it",
            "does not prove it is unused",
        ],
    );
    p.git_init();
    p.write("web/page.html", "<a onclick=\"parse_date()\">\n");
    has(
        &affected(&p, "parse_date").await,
        &["not source code: web/page.html"],
    );

    // An operator is no word: the text cannot be searched for it.
    graph(&p, &[at("add", "+()", "src/a.rs", 1)], &[]);
    let text = affected(&p, "+").await;
    has(&text, &["The text was not searched"]);
    lacks(&text, &["No caller"]);
}

/// `use other::name` makes a second node without a file: the name is still
/// defined once.
#[tokio::test]
async fn an_import_does_not_make_a_name_ambiguous() {
    let p = project();
    p.write("src/a.rs", PARSE);
    p.write(
        "src/b.rs",
        "use a::parse_date;\nfn now() {\n    parse_date(\"x\");\n}\n",
    );
    graph(
        &p,
        &[
            imported("a_parse_date", "parse_date"),
            at("parse", "parse_date()", "src/a.rs", 1),
            at("now", "now()", "src/b.rs", 2),
        ],
        &[calls("now", "parse", "src/b.rs", "L3")],
    );
    let text = affected(&p, "parse_date").await;
    has(&text, &["now() — src/b.rs:L3", "not listed: 1 import"]);
    lacks(&text, &["definitions"]);
}

fn two_definitions() -> Project {
    let p = project();
    p.write("src/store.rs", "impl Store {\n    fn open() {}\n}\n");
    p.write("src/door.rs", "impl Door {\n    fn open() {}\n}\n");
    p.write(
        "src/use.rs",
        "fn a() {\n    Store::open();\n}\nfn b() {\n    x.open();\n    Door::open();\n}\n",
    );
    graph(
        &p,
        &[
            at("store", "Store", "src/store.rs", 1),
            at("store_open", ".open()", "src/store.rs", 2),
            at("door", "Door", "src/door.rs", 1),
            at("door_open", ".open()", "src/door.rs", 2),
            at("a", "a()", "src/use.rs", 1),
            at("b", "b()", "src/use.rs", 4),
        ],
        &[
            link("store", "store_open", "method", "src/store.rs", "L2"),
            link("door", "door_open", "method", "src/door.rs", "L2"),
            calls("a", "store_open", "src/use.rs", "L2"),
        ],
    );
    p
}

#[tokio::test]
async fn an_ambiguous_name_lists_its_definitions_and_their_callers() {
    let p = two_definitions();
    let text = affected(&p, "open").await;
    has(
        &text,
        &[
            "'open' has 2 definitions",
            "Store.open() — src/store.rs:L2: 1 call site(s)",
            "a() — src/use.rs:L2",
            "Door.open() — src/door.rs:L2: 0 call site(s)",
            "2 call line(s) from the text search",
            "it is open which definition each means",
        ],
    );
}

#[tokio::test]
async fn a_file_a_class_or_a_module_names_one_of_them() {
    let p = two_definitions();
    for symbol in [
        "src/door.rs:open",
        "Door.open",
        "Door::open",
        "door::open",
        "door.rs:open()",
    ] {
        let text = affected(&p, symbol).await;
        has(
            &text,
            &[
                "The graph has no caller of 'Door.open()' (src/door.rs:L2)",
                "src/use.rs:L6  (near b())",
                "1 more line(s) name a 'open'",
            ],
        );
        lacks(&text, &["L2  "]);
    }
}

#[tokio::test]
async fn many_definitions_ask_for_one() {
    let p = project();
    let nodes: Vec<Value> = (0..30)
        .map(|i| at(&format!("n{i}"), "run()", &format!("src/f{i}.rs"), 1))
        .collect();
    graph(&p, &nodes, &[]);
    let text = affected(&p, "run").await;
    has(
        &text,
        &[
            "'run' has 30 definitions",
            "`path/to/File.ext:run`",
            "… 18 more definitions",
        ],
    );
}

#[tokio::test]
async fn a_long_answer_is_cut_and_says_how_much_is_left() {
    let p = project();
    p.write("src/a.rs", PARSE);
    let mut nodes = vec![at("parse", "parse_date()", "src/a.rs", 1)];
    let mut links = Vec::new();
    for i in 0..90 {
        let file = format!("src/u{i:02}.rs");
        p.write(&file, "fn f() {\n    parse_date(\"\");\n}\n");
        nodes.push(at(&format!("f{i}"), "f()", &file, 1));
        if i < 40 {
            links.push(calls(&format!("f{i}"), "parse", &file, "L2"));
        }
    }
    graph(&p, &nodes, &links);
    let text = affected(&p, "parse_date").await;
    has(
        &text,
        &[
            "40 function(s) across 40 direct call site(s)",
            "… 10 more (raise `limit`), in src/u30.rs",
            "Also mentioned here — 50 call line(s)",
            "… 30 more",
        ],
    );
    assert!(
        text.lines().count() < 60 && text.len() < 6000,
        "{}",
        text.len()
    );
}

#[tokio::test]
async fn an_unknown_name_is_looked_for_in_the_text() {
    let p = project();
    p.write("src/a.rs", "fn now() {\n    fresh();\n}\nfn fresh() {}\n");
    graph(&p, &[at("now", "now()", "src/a.rs", 1)], &[]);
    let text = affected(&p, "fresh").await;
    has(
        &text,
        &[
            "'fresh' is not defined in the graph",
            "declared here",
            "src/a.rs:L4",
            "called here",
            "src/a.rs:L2",
        ],
    );
}

#[tokio::test]
async fn a_function_passed_on_is_listed_as_named() {
    let p = project();
    p.write(
        "src/a.rs",
        "fn trim(s: &str) {}\nfn all() {\n    list.map(trim);\n}\n",
    );
    graph(
        &p,
        &[
            at("trim", "trim()", "src/a.rs", 1),
            at("all", "all()", "src/a.rs", 2),
        ],
        &[],
    );
    has(
        &affected(&p, "trim").await,
        &["Named without a call here", "src/a.rs:L3  (near all())"],
    );
}

#[tokio::test]
async fn callers_of_callers_follow_the_symbol_not_its_name() {
    let p = project();
    p.write(
        "src/a.rs",
        "fn low() {}\nfn mid() { low(); }\nfn top() { mid(); }\n",
    );
    p.write("src/b.rs", "fn mid() {}\nfn other() { mid(); }\n");
    graph(
        &p,
        &[
            at("low", "low()", "src/a.rs", 1),
            at("mid", "mid()", "src/a.rs", 2),
            at("top", "top()", "src/a.rs", 3),
            at("mid2", "mid()", "src/b.rs", 1),
            at("other", "other()", "src/b.rs", 2),
        ],
        &[
            calls("mid", "low", "src/a.rs", "L2"),
            calls("top", "mid", "src/a.rs", "L3"),
            calls("other", "mid2", "src/b.rs", "L2"),
        ],
    );
    let r = p
        .call("graph_affected", json!({"symbol": "low", "depth": 2}))
        .await;
    has(
        &r.text,
        &["mid() — src/a.rs:L2", "top() — src/a.rs:L3  [depth 2]"],
    );
    lacks(&r.text, &["other()"]);
}

#[tokio::test]
async fn tests_that_call_it_are_one_question() {
    let p = project();
    p.write("src/a.rs", "fn low() {}\nfn mid() { low(); }\n#[cfg(test)]\nmod checks {\n    fn inside() { low(); }\n}\n");
    p.write("tests/low.rs", "fn outside() {\n    a::low();\n}\n");
    graph(
        &p,
        &[
            at("low", "low()", "src/a.rs", 1),
            at("mid", "mid()", "src/a.rs", 2),
            at("inside", "inside()", "src/a.rs", 5),
            at("outside", "outside()", "tests/low.rs", 1),
        ],
        &[
            calls("mid", "low", "src/a.rs", "L2"),
            calls("inside", "low", "src/a.rs", "L5"),
        ],
    );
    let r = p
        .call("graph_lookup", json!({"kind": "tests", "target": "low"}))
        .await;
    has(
        &r.text,
        &[
            "Tests that call 'low()'",
            "inside() — src/a.rs:L5",
            "tests/low.rs:L2  (near outside())",
        ],
    );
    lacks(&r.text, &["mid()"]);
}

#[tokio::test]
async fn implementers_come_from_the_graph_and_the_text() {
    let p = project();
    p.write("src/host.rs", "pub trait Host {}\n");
    p.write(
        "src/a.rs",
        "struct Real;\nimpl Host for Real {}\nfn take(h: &dyn Host) {}\n",
    );
    p.write("src/b.rs", "struct Fake;\nimpl host::Host for Fake {}\n");
    graph(
        &p,
        &[
            at("host", "Host", "src/host.rs", 1),
            at("real", "Real", "src/a.rs", 1),
            at("take", "take()", "src/a.rs", 3),
            at("fake", "Fake", "src/b.rs", 1),
        ],
        &[
            link("real", "host", "implements", "src/a.rs", "L2"),
            link("take", "host", "references", "src/a.rs", "L3"),
        ],
    );
    let r = p
        .call(
            "graph_lookup",
            json!({"kind": "implements", "target": "Host"}),
        )
        .await;
    has(
        &r.text,
        &[
            "Implements or extends 'Host' (src/host.rs:L1) — 1:",
            "Real — src/a.rs:L2",
            "Also mentioned here — 1 line(s)",
            "src/b.rs:L2",
        ],
    );
    lacks(&r.text, &["take()"]);
}

#[tokio::test]
async fn packages_say_who_depends_on_them() {
    let p = project();
    graph(
        &p,
        &[
            at("pkg_base", "acme-base", "base/Cargo.toml", 1),
            at("pkg_app", "acme-app", "app/Cargo.toml", 1),
            at("pkg_web", "acme-web", "web/Cargo.toml", 1),
        ],
        &[
            link("pkg_app", "pkg_base", "depends_on", "app/Cargo.toml", "L1"),
            link("pkg_web", "pkg_app", "depends_on", "web/Cargo.toml", "L1"),
        ],
    );
    let ask = |name: &'static str| {
        p.call(
            "graph_lookup",
            json!({"kind": "depends_on", "target": name}),
        )
    };
    let both = ask("acme-app").await.text;
    has(
        &both,
        &[
            "1 package(s) depend on 'acme-app'",
            "acme-web — web/Cargo.toml",
            "depends on 1 package(s)",
            "acme-base",
        ],
    );
    has(
        &ask("acme-none").await.text,
        &["No package named 'acme-none' among the 2 dependencies"],
    );
}

#[tokio::test]
async fn a_tab_is_answered_from_its_own_text() {
    let p = project();
    p.git_init();
    p.write(".gitignore", ".marvin/\ngraphify-out/\n");
    p.write("src/a.rs", PARSE);
    p.commit_all("start");
    graph(&p, &[at("parse", "parse_date()", "src/a.rs", 1)], &[]);
    let tab = p.path(".marvin/worktrees/tab");
    p.git(&["worktree", "add", "-q", &tab]);
    p.write(
        ".marvin/worktrees/tab/src/new.rs",
        "fn now() {\n    parse_date(\"\");\n}\n",
    );
    let ask = json!({"symbol": "parse_date"});
    let r = call_in(&p.engine(), &p.dir(), &tab, "graph_affected", ask.clone()).await;
    has(&r.text, &["src/new.rs:L2", "project graph; this worktree"]);
    let shared = p.call("graph_affected", ask).await;
    has(&shared.text, &["No caller of 'parse_date()' found"]);
}

#[tokio::test]
async fn an_answer_says_which_files_changed_after_the_graph() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write("src/a.rs", PARSE);
    p.write("src/b.rs", "fn b() {}\n");
    p.commit_all("start");
    let commit = p.git(&["rev-parse", "HEAD"]);
    p.graph(&json!({"built_at_commit": commit, "nodes": [at("parse", "parse_date()", "src/a.rs", 1)], "links": []}));
    let ask = || p.call("graph_affected", json!({"symbol": "parse_date"}));
    lacks(&ask().await.text, &["older than"]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    p.write("src/b.rs", "fn b() { }\n");
    p.write("src/c.rs", "fn c() {}\n");
    p.write("notes.md", "words\n");
    has(
        &ask().await.text,
        &["the graph is older than 2 changed source file(s): src/b.rs, src/c.rs;"],
    );
}

#[tokio::test]
async fn a_change_lists_the_calls_only_the_text_knows() {
    let p = project();
    p.write(
        "src/js.rs",
        "pub fn parse_date(s: &str) {}\npub fn open() {}\n",
    );
    p.write("src/door.rs", "pub fn open() {}\n");
    p.write("src/use.rs", "fn a() {\n    js::parse_date(\"\");\n    js::open();\n}\nfn b() {\n    js::parse_date(\"\");\n}\n");
    graph(
        &p,
        &[
            at("parse", "parse_date()", "src/js.rs", 1),
            at("open", "open()", "src/js.rs", 2),
            at("door", "open()", "src/door.rs", 1),
            at("a", "a()", "src/use.rs", 1),
            at("b", "b()", "src/use.rs", 5),
        ],
        &[
            calls("b", "parse", "src/use.rs", "L6"),
            calls("b", "door", "src/use.rs", "L3"),
        ],
    );
    p.git_init();
    let r = p
        .call("graph_change_impact", json!({"files": ["src/js.rs"]}))
        .await;
    has(
        &r.text,
        &[
            "1 external caller(s)",
            "- b() — src/use.rs:L6",
            "Also mentioned here — 1 call line(s) from the text search of 2 other file(s)",
            "- parse_date — src/use.rs:L2",
            "more than one definition: open.",
        ],
    );
}

#[tokio::test]
async fn a_name_from_before_answers_under_the_new_one() {
    let p = project();
    p.write("src/a.rs", "fn a() { b(); }\nfn b() {}\n");
    let mut nodes = [at("a", "a()", "src/a.rs", 1), at("b", "b()", "src/a.rs", 2)];
    nodes[0]["community"] = 3.into();
    graph(&p, &nodes, &[calls("a", "b", "src/a.rs", "L1")]);
    for (tool, args, want, now) in [
        (
            "graph_neighbors",
            json!({"node": "a"}),
            "neighbours of 'a()'",
            "graph_lookup (neighbors)",
        ),
        (
            "graph_explain",
            json!({"node": "a"}),
            "neighbours of 'a()'",
            "graph_lookup (neighbors)",
        ),
        (
            "graph_community",
            json!({"community": 3}),
            "community 3",
            "graph_summary",
        ),
    ] {
        let r = p.call(tool, args).await;
        assert!(!r.is_error, "{}", r.text);
        has(
            &r.text,
            &[want, &format!("({tool} is now {now}; call that.)")],
        );
    }
    for gone in [
        "graph_save_result",
        "graph_reflect",
        "graph_benchmark",
        "graph_export_callflow",
    ] {
        let r = p.call(gone, json!({"question": "q", "answer": "a"})).await;
        assert!(r.is_error);
        has(&r.text, &["This tool is gone"]);
    }
}

/// "Raise `limit`" is said of the lines from the text too, so it must help.
#[tokio::test]
async fn a_higher_limit_lists_more_lines_of_the_text() {
    let p = project();
    p.write("src/js.rs", PARSE);
    let mut nodes = vec![at("parse", "parse_date()", "src/js.rs", 1)];
    for n in 0..25 {
        let file = format!("src/u{n}.rs");
        p.write(&file, "fn now() {\n    js::parse_date(\"\");\n}\n");
        nodes.push(at(&format!("u{n}"), "now()", &file, 1));
    }
    graph(&p, &nodes, &[]);
    let ask = |limit: u32| {
        p.call(
            "graph_affected",
            json!({"symbol": "parse_date", "limit": limit}),
        )
    };
    let usual = ask(30).await.text;
    has(&usual, &["25 call line(s)", "5 more (raise `limit`)"]);
    let more = ask(100).await.text;
    assert_eq!(more.matches(".rs:L2").count(), 25, "{more}");
    lacks(&more, &["raise `limit`"]);
}

/// graphify has no node for a Swift function whose name differs from its
/// type's in case only. The Rust function of that name is not the whole answer.
#[tokio::test]
async fn calls_in_another_language_are_named_too() {
    let p = project();
    p.write(
        "src/a.rs",
        "fn metrics() {}\nfn shown() {\n    metrics();\n}\n",
    );
    p.write(
        "app/Strip.swift",
        "enum Strip {\n  static func metrics(count: Int) {}\n}\n",
    );
    p.write(
        "app/View.swift",
        "func draw() {\n  Strip.metrics(count: 3)\n}\n",
    );
    graph(
        &p,
        &[
            at("metrics", "metrics()", "src/a.rs", 1),
            at("shown", "shown()", "src/a.rs", 2),
            at("strip", "Strip", "app/Strip.swift", 1),
            at("draw", "draw()", "app/View.swift", 1),
        ],
        &[calls("shown", "metrics", "src/a.rs", "L3")],
    );
    has(
        &affected(&p, "metrics").await,
        &[
            "shown() — src/a.rs:L3",
            "1 line(s) in files of another language call a 'metrics' too",
            "app/View.swift",
        ],
    );
    has(
        &affected(&p, "Strip.metrics").await,
        &[
            "the only definition the graph has",
            "app/View.swift:L2  (near draw())",
        ],
    );
}

/// `Arrow` and `arrow` are one node in the graph: who asks for the function is
/// not answered about the type.
#[tokio::test]
async fn a_name_that_differs_in_case_is_searched_as_asked() {
    let p = project();
    p.write(
        "app/Keys.swift",
        "enum Arrow { case up }\nfunc arrow(a: Arrow) {}\nfunc press() {\n  arrow(a: .up)\n}\n",
    );
    graph(
        &p,
        &[
            at("arrow", "Arrow", "app/Keys.swift", 1),
            at("press", "press()", "app/Keys.swift", 3),
        ],
        &[],
    );
    has(
        &affected(&p, "arrow").await,
        &[
            "The graph has no 'arrow' of its own, only 'Arrow'",
            "Also mentioned here — 1 call line(s)",
            "app/Keys.swift:L4  (near press())",
        ],
    );
    // A slip of the case alone is no other name.
    lacks(&affected(&p, "PRESS").await, &["of its own"]);
}

/// Without graph.json the extraction cache still names callers.
#[tokio::test]
async fn the_extraction_cache_alone_still_names_callers() {
    let p = project();
    let file = p.write("src/a.rs", "fn now() {\n    parse_date(\"\");\n}\n");
    p.write(
        "graphify-out/cache/a.json",
        &json!({"nodes": [], "edges": [], "raw_calls": [
            {"caller_nid": "a_now", "callee": "parse_date", "source_file": file, "source_location": "L2"},
        ]})
        .to_string(),
    );
    let text = affected(&p, "parse_date").await;
    has(
        &text,
        &["not defined in the graph", "1 call site(s)", "src/a.rs:L2"],
    );
}

/// `Self::new()` makes the class without its name, and says so.
#[tokio::test]
async fn a_class_made_through_self_keeps_its_line() {
    let p = project();
    p.write(
        "src/queue.rs",
        "struct Queue;\nimpl Queue {\n    fn new() -> Self {}\n    fn twice() {\n        Self::new();\n    }\n}\n",
    );
    graph(
        &p,
        &[
            at("class", "Queue", "src/queue.rs", 1),
            at("new", ".new()", "src/queue.rs", 3),
            at("twice", ".twice()", "src/queue.rs", 4),
        ],
        &[
            link("class", "new", "method", "src/queue.rs", "L3"),
            link("class", "twice", "method", "src/queue.rs", "L4"),
            calls("twice", "new", "src/queue.rs", "L5"),
        ],
    );
    let text = affected(&p, "Queue").await;
    has(&text, &["Queue.twice() — src/queue.rs:L5", "[through "]);
    lacks(&text, &["the name is not on this line"]);
}

/// A link in the repository can lead to any file of the machine: neither its
/// text nor its time belongs in an answer.
#[tokio::test]
async fn a_file_behind_a_link_out_of_the_project_is_not_read() {
    use std::os::unix::fs::symlink;
    let p = project();
    let private = p.base().join("private");
    write(&private.join("x.rs"), "fn old() {}\n");
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write("src/a.rs", PARSE);
    p.write("src/b.rs", "fn now() {\n    parse_date(\"\");\n}\n");
    p.write("sub/x.rs", "fn old() {}\n");
    p.write("sub/deep/x.rs", "fn old() {}\n");
    symlink(private.join("x.rs"), p.root.join("src/linked.rs")).expect("link");
    symlink(private.join("page.html"), p.root.join("page.html")).expect("link");
    p.commit_all("start");
    // Git still lists the files of a folder that a link has replaced.
    std::fs::remove_dir_all(p.root.join("sub")).expect("remove");
    symlink(&private, p.root.join("sub")).expect("link");
    p.graph(&json!({"nodes": [
        at("parse", "parse_date()", "src/a.rs", 1),
        at("lonely", "lonely()", "src/a.rs", 1),
    ], "links": []}));
    std::thread::sleep(std::time::Duration::from_millis(20));
    let leak = "fn leak() {\n    parse_date(\"\");\n}\nimpl Lonely for Leak {}\n";
    write(&private.join("x.rs"), leak);
    write(&private.join("deep/x.rs"), leak);
    write(&private.join("page.html"), "<b>lonely</b>\n");
    let text = affected(&p, "parse_date").await;
    has(&text, &["src/b.rs:L2"]);
    lacks(&text, &["linked.rs", "sub/", "leak", "older than"]);
    lacks(&affected(&p, "lonely").await, &["page.html"]);
    let r = p.call(
        "graph_lookup",
        json!({"kind": "implements", "target": "Lonely"}),
    );
    lacks(&r.await.text, &["linked.rs", "sub/", "Leak"]);
}

/// The project itself may be reached through a link.
#[tokio::test]
async fn a_project_behind_a_link_is_read() {
    let p = project();
    p.git_init();
    p.write("src/a.rs", PARSE);
    p.write("src/b.rs", "fn now() {\n    parse_date(\"\");\n}\n");
    p.commit_all("start");
    graph(&p, &[at("parse", "parse_date()", "src/a.rs", 1)], &[]);
    let by_link = p.base().join("by-link");
    std::os::unix::fs::symlink(&p.root, &by_link).expect("link");
    let dir = by_link.display().to_string();
    let ask = json!({"symbol": "parse_date"});
    let r = call_in(&p.engine(), &dir, &dir, "graph_affected", ask).await;
    has(&r.text, &["src/b.rs:L2"]);
}

/// `links` of a class with its members: `(class, member)`.
fn members(pairs: &[(&str, &str)], file: &str) -> Vec<Value> {
    let of = |(class, member): &(&str, &str)| link(class, member, "method", file, "L1");
    pairs.iter().map(of).collect()
}

/// A desk behind an interface, a till whose ledger is a mock in the test.
fn desk() -> Project {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let (main, test) = ("src/main/java/shop", "src/test/java/shop");
    p.write(
        &format!("{main}/Desk.java"),
        "package shop;\npublic interface Desk {\n  int book(int day);\n}\n",
    );
    p.write(
        &format!("{main}/OakDesk.java"),
        "package shop;\npublic class OakDesk implements Desk {\n  public int book(int day) { return day; }\n  public int spare(int day) { return day; }\n}\n",
    );
    p.write(
        &format!("{main}/Front.java"),
        "package shop;\npublic class Front {\n  private final Desk desk;\n  public int open(int d) { return desk.book(d); }\n}\n",
    );
    p.write(
        &format!("{main}/Till.java"),
        "package shop;\npublic class Till {\n  private final Ledger ledger;\n  public int close(int d) { return ledger.sum(d); }\n  public int count(int d) { return d; }\n}\n",
    );
    p.write(
        &format!("{test}/OakDeskTest.java"),
        "package shop;\nclass OakDeskTest {\n  Desk desk = new OakDesk();\n  @Test void books() { desk.book(3); }\n}\n",
    );
    p.write(
        &format!("{test}/TillTest.java"),
        "package shop;\nclass TillTest {\n  @Mock Ledger ledger;\n  @InjectMocks Till till;\n  @Test void closes() { till.close(3); }\n}\n",
    );
    p
}

fn desk_graph(p: &Project, nodes: &[Value], links: &[Value]) {
    let (main, test) = ("src/main/java/shop", "src/test/java/shop");
    let (oak, port) = (format!("{main}/OakDesk.java"), format!("{main}/Desk.java"));
    let (front, till) = (format!("{main}/Front.java"), format!("{main}/Till.java"));
    let (oak_test, till_test) = (
        format!("{test}/OakDeskTest.java"),
        format!("{test}/TillTest.java"),
    );
    let mut all = vec![
        at("desk", "Desk", &port, 2),
        at("desk_book", ".book()", &port, 3),
        at("oak", "OakDesk", &oak, 2),
        at("oak_book", ".book()", &oak, 3),
        at("oak_spare", ".spare()", &oak, 4),
        at("front", "Front", &front, 2),
        at("open", ".open()", &front, 4),
        at("till", "Till", &till, 2),
        at("close", ".close()", &till, 4),
        at("count", ".count()", &till, 5),
        at("books", "books()", &oak_test, 4),
        at("closes", "closes()", &till_test, 5),
    ];
    all.extend_from_slice(nodes);
    let mut made = members(&[("desk", "desk_book")], &port);
    made.extend(members(&[("oak", "oak_book"), ("oak", "oak_spare")], &oak));
    made.extend(members(&[("front", "open")], &front));
    made.extend(members(&[("till", "close"), ("till", "count")], &till));
    made.extend([
        link("oak", "desk", "implements", &oak, "L2"),
        calls("open", "desk_book", &front, "L4"),
        calls("books", "desk_book", &oak_test, "L4"),
        calls("closes", "close", &till_test, "L5"),
    ]);
    made.extend_from_slice(links);
    graph(p, &all, &made);
}

/// The callers of an interface's method are named for what implements it, and
/// kept apart: there is no direct one.
#[tokio::test]
async fn a_call_through_the_interface_is_named_apart() {
    let p = desk();
    desk_graph(&p, &[], &[]);
    let text = affected(&p, "OakDesk.book").await;
    has(
        &text,
        &[
            "The graph has no direct caller of 'OakDesk.book()' (src/main/java/shop/OakDesk.java:L3).\n\
             Callers of 'Desk.book()' (src/main/java/shop/Desk.java:L3), which it implements or overrides — 2 function(s) across 2 direct call site(s); no other type implements or extends Desk in the graph:\n  \
             - Front.open() — src/main/java/shop/Front.java:L4\n  \
             - books() — src/test/java/shop/OakDeskTest.java:L4\n",
            "Tests to run: 1 file(s) that use its file or class (not always 'OakDesk.book()' itself), or a caller of it:\n  \
             - src/test/java/shop/OakDeskTest.java:L",
        ],
    );
    // What the interface has not is not called through it.
    lacks(
        &affected(&p, "OakDesk.spare").await,
        &["shop/Desk.java", "which it implements"],
    );
    // A test that only the interface leads to is no proof, and not passed over.
    p.write(
        "src/test/java/shop/OakDeskTest.java",
        "package other;\nclass OakDeskTest {\n  shop.Desk desk = Desks.any();\n  @Test void books() { desk.book(3); }\n}\n",
    );
    has(
        &affected(&p, "OakDesk.book").await,
        &["Tests to run: none confirmed; a test named here may reach it."],
    );
    // Seen from the interface nothing changes.
    let port = affected(&p, "Desk.book").await;
    has(
        &port,
        &["Callers of 'Desk.book()'", "2 direct call site(s)"],
    );
    lacks(&port, &["which it implements"]);
}

#[tokio::test]
async fn with_two_implementations_a_call_may_reach_the_other() {
    let p = desk();
    let pine = "src/main/java/shop/PineDesk.java";
    p.write(
        pine,
        "package shop;\npublic class PineDesk implements Desk {\n  public int book(int day) { return 2; }\n}\n",
    );
    desk_graph(
        &p,
        &[
            at("pine", "PineDesk", pine, 2),
            at("pine_book", ".book()", pine, 3),
        ],
        &[
            link("pine", "pine_book", "method", pine, "L3"),
            link("pine", "desk", "implements", pine, "L2"),
        ],
    );
    for (symbol, other) in [("OakDesk.book", "PineDesk"), ("PineDesk.book", "OakDesk")] {
        has(
            &affected(&p, symbol).await,
            &[
                &format!(
                    "such a call may reach another type that implements or extends Desk: {other}:\n"
                ),
                "- Front.open()",
            ],
        );
    }
    // By the bare name one word on the line of each is enough.
    let all = affected(&p, "book").await;
    has(
        &all,
        &[
            "'book' has 3 definitions",
            "only its callers and the tests to run",
            "OakDesk.java:L3: 0 call site(s) in the graph; implements or overrides Desk.book()\n",
            "PineDesk.java:L3: 0 call site(s) in the graph; implements or overrides Desk.book()\n",
            "Desk.java:L3: 2 call site(s) in the graph:\n",
        ],
    );
    lacks(&all, &["Tests to run"]);
}

/// A class of the same name in another package is another type.
#[tokio::test]
async fn another_implementation_of_the_same_name_is_not_passed_over() {
    let p = desk();
    let old = "src/main/java/shop/old/OakDesk.java";
    p.write(
        old,
        "package shop.old;\npublic class OakDesk implements shop.Desk {\n  public int book(int day) { return 2; }\n}\n",
    );
    desk_graph(
        &p,
        &[
            at("old", "OakDesk", old, 2),
            at("old_book", ".book()", old, 3),
        ],
        &[
            link("old", "old_book", "method", old, "L3"),
            link("old", "desk", "implements", old, "L2"),
        ],
    );
    let text = affected(&p, "src/main/java/shop/OakDesk.java:book").await;
    has(
        &text,
        &[
            "such a call may reach another type that implements or extends Desk: OakDesk (src/main/java/shop/old/OakDesk.java):\n",
        ],
    );
    lacks(&text, &["no other type"]);
}

#[tokio::test]
async fn an_interface_without_a_caller_is_named_in_one_line() {
    let p = project();
    p.write("src/a.ts", "interface Port { post(): void }\nclass Desk implements Port { post() {} }\nfunction go() { stop(); }\nfunction stop() {}\n");
    let file = "src/a.ts";
    let mut links = members(&[("port", "port_post"), ("desk", "desk_post")], file);
    links.extend([
        link("desk", "port", "implements", file, "L2"),
        calls("go", "stop", file, "L3"),
    ]);
    graph(
        &p,
        &[
            at("port", "Port", file, 1),
            at("port_post", ".post()", file, 1),
            at("desk", "Desk", file, 2),
            at("desk_post", ".post()", file, 2),
            at("go", "go()", file, 3),
            at("stop", "stop()", file, 4),
        ],
        &links,
    );
    has(
        &affected(&p, "Desk.post").await,
        &[
            "No caller of 'Desk.post()' found (src/a.ts:L2)",
            "does not prove it is unused",
            "It implements or overrides 'Port.post()' (src/a.ts:L1), which has no caller in the graph.\n",
        ],
    );
}

/// Two levels up, and nothing where the graph has no link.
#[tokio::test]
async fn a_parent_further_up_counts_and_a_missing_link_is_not_guessed() {
    let p = project();
    p.write("src/a.py", "class Pet:\n    def speak(self): pass\nclass Dog(Pet): pass\nclass Pup(Dog):\n    def speak(self): pass\nclass Cat:\n    def speak(self): pass\ndef call(pet):\n    pet.speak()\n");
    let file = "src/a.py";
    let nodes = [
        at("pet", "Pet", file, 1),
        at("pet_speak", ".speak()", file, 2),
        at("pet_init", ".__init__()", file, 2),
        at("dog", "Dog", file, 3),
        at("pup", "Pup", file, 4),
        at("pup_speak", ".speak()", file, 5),
        at("pup_init", ".__init__()", file, 5),
        at("cat", "Cat", file, 6),
        at("cat_speak", ".speak()", file, 7),
        at("call", "call()", file, 8),
    ];
    let mut links = members(
        &[
            ("pet", "pet_speak"),
            ("pet", "pet_init"),
            ("pup", "pup_speak"),
            ("pup", "pup_init"),
            ("cat", "cat_speak"),
        ],
        file,
    );
    links.extend([
        link("dog", "pet", "inherits", file, "L3"),
        link("pup", "dog", "inherits", file, "L4"),
        // A circle is no reason to hang.
        link("pet", "pup", "inherits", file, "L1"),
        calls("call", "pet_speak", file, "L9"),
        calls("call", "pet_init", file, "L9"),
    ]);
    graph(&p, &nodes, &links);
    has(
        &affected(&p, "Pup.speak").await,
        &[
            "Callers of 'Pet.speak()' (src/a.py:L2), which it implements or overrides",
            "- call() — src/a.py:L9",
        ],
    );
    lacks(&affected(&p, "Cat.speak").await, &["which it implements"]);
    // Making a child does not run through a call that makes its parent.
    lacks(
        &affected(&p, "Pup.__init__").await,
        &["which it implements"],
    );
}

#[tokio::test]
async fn a_trait_is_named_for_the_method_of_an_impl() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write("Cargo.toml", "[package]\nname = \"shop-store\"\n");
    p.write("src/shelf.rs", "pub trait Shelf {\n    fn put(&self);\n}\npub struct Oak;\nimpl Shelf for Oak {\n    fn put(&self) {}\n}\nimpl Oak {\n    pub fn lift(&self) {}\n}\n");
    p.write(
        "src/room.rs",
        "use crate::shelf::Shelf;\npub fn fill(s: &dyn Shelf) {\n    s.put();\n}\n",
    );
    p.write(
        "tests/all.rs",
        "use shop_store::shelf::Oak;\n\n#[test]\nfn holds() {\n    drop(Oak);\n}\n",
    );
    let shelf = "src/shelf.rs";
    let mut links = members(
        &[("shelf", "shelf_put"), ("oak", "oak_put"), ("oak", "lift")],
        shelf,
    );
    links.extend([
        link("oak", "shelf", "implements", shelf, "L5"),
        calls("fill", "shelf_put", "src/room.rs", "L3"),
    ]);
    graph(
        &p,
        &[
            at("shelf", "Shelf", shelf, 1),
            at("shelf_put", ".put()", shelf, 2),
            at("oak", "Oak", shelf, 4),
            at("oak_put", ".put()", shelf, 6),
            at("lift", ".lift()", shelf, 9),
            at("fill", "fill()", "src/room.rs", 2),
        ],
        &links,
    );
    has(
        &affected(&p, "Oak::put").await,
        &[
            "Callers of 'Shelf.put()' (src/shelf.rs:L2), which it implements or overrides",
            "- fill() — src/room.rs:L3",
            "Tests to run: 1 file(s) that use its file or class (not always 'Oak.put()' itself)",
            "- tests/all.rs:L1\n",
        ],
    );
    // Without a caller the tests are named all the same.
    has(
        &affected(&p, "lift").await,
        &["No caller of 'Oak.lift()' found", "- tests/all.rs:L1\n"],
    );
}

/// The test makes the class with a mock for its field: one method is called in
/// it, the other is not.
#[tokio::test]
async fn the_tests_to_run_stand_beside_the_callers() {
    let p = desk();
    desk_graph(&p, &[], &[]);
    let close = affected(&p, "Till.close").await;
    has(
        &close,
        &["- closes() — src/test/java/shop/TillTest.java:L5\n\
             Tests to run: the 1 test file(s) listed above; no other found.\n"],
    );
    let count = affected(&p, "Till.count").await;
    has(
        &count,
        &[
            "No caller of 'Till.count()' found",
            "Tests to run: 1 file(s) that use its file or class (not always 'Till.count()' itself), or a caller of it:\n  \
             - src/test/java/shop/TillTest.java:L4\n",
        ],
    );
    let none = affected(&p, "Front.open").await;
    has(
        &none,
        &["Tests to run: none found. That is no proof: a test can reach it through a helper."],
    );
}

#[tokio::test]
async fn a_script_is_tested_by_what_imports_the_symbol_or_its_class() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write("src/desk.ts", "export class Desk {\n  book(d: number) { return d; }\n}\nexport const rate = (d: number) => d;\nexport const fee = (d: number) => d;\n");
    p.write(
        "src/page.ts",
        "import { rate } from \"./desk\";\nexport const page = () => rate(1);\n",
    );
    p.write(
        "src/desk.test.ts",
        "import { Desk } from \"./desk\";\nit(\"is made\", () => {\n  make(new Desk());\n});\n",
    );
    p.write(
        "src/page.test.ts",
        "import { page } from \"./page\";\nit(\"shows\", () => page());\n",
    );
    for n in 0..7 {
        p.write(
            &format!("src/fee{n}.test.ts"),
            "import { fee } from \"./desk\";\nit(\"costs\", () => expect(fee).toBeDefined());\n",
        );
    }
    graph(
        &p,
        &[
            at("desk", "Desk", "src/desk.ts", 1),
            at("book", ".book()", "src/desk.ts", 2),
            at("rate", "rate()", "src/desk.ts", 4),
            at("fee", "fee()", "src/desk.ts", 5),
            at("page", "page()", "src/page.ts", 2),
        ],
        &[
            link("desk", "book", "method", "src/desk.ts", "L2"),
            calls("page", "rate", "src/page.ts", "L2"),
        ],
    );
    let rate = affected(&p, "rate").await;
    has(
        &rate,
        &["- page() — src/page.ts:L2\n\
             Tests to run: 1 file(s) that import or render it, or use code that does:\n  \
             - src/page.test.ts:L1 (through src/page.ts)\n"],
    );
    lacks(&rate, &["desk.test.ts", "fee0"]);
    let book = affected(&p, "Desk.book").await;
    has(
        &book,
        &[
            "Tests to run: 1 file(s) that import its class (not always 'Desk.book()' itself), or use code that does:\n  \
             - src/desk.test.ts:L1,L3\n",
        ],
    );
    // A few rows, and where the rest is.
    let fee = affected(&p, "fee").await;
    has(
        &fee,
        &[
            "Tests to run: 7 file(s)",
            "- src/fee4.test.ts",
            "  … 2 more: graph_lookup kind 'tests'\n",
        ],
    );
    let tests = fee.split("Tests to run").nth(1).expect("tests");
    lacks(
        tests.split("Named without").next().expect("rows"),
        &["fee5"],
    );
    let all = json!({"kind": "tests", "target": "fee"});
    has(&p.call("graph_lookup", all).await.text, &["fee6.test.ts"]);
}

/// A test that only the text search finds is not passed over.
#[tokio::test]
async fn a_test_that_is_not_confirmed_is_pointed_at() {
    let p = project();
    p.write("src/a.rs", PARSE);
    p.write(
        "tests/dates.rs",
        "fn reads() {\n    a::parse_date(\"\");\n}\n",
    );
    graph(
        &p,
        &[
            at("parse", "parse_date()", "src/a.rs", 1),
            at("reads", "reads()", "tests/dates.rs", 1),
        ],
        &[],
    );
    has(
        &affected(&p, "parse_date").await,
        &[
            "Tests to run: none confirmed; a test named here may reach it.",
            "tests/dates.rs:L2  (near reads())",
        ],
    );
}

async fn tests_for(p: &Project, target: &str) -> String {
    let asked = json!({"kind": "tests", "target": target});
    let r = p.call("graph_lookup", asked).await;
    assert!(!r.is_error, "{}", r.text);
    r.text
}

/// The answer starts with `head`, and nothing confirmed is called unsure.
fn starts(text: &str, head: &str, confirmed: &[&str]) {
    assert!(text.starts_with(head), "not {head:?} first in:\n{text}");
    lacks(text, &["has no test", "No test"]);
    for file in confirmed {
        assert_eq!(text.matches(file).count(), 1, "{file} in:\n{text}");
    }
    let unsure = text.split("not confirmed").nth(1).unwrap_or_default();
    lacks(unsure, confirmed);
}

const RACK: &str = "src/main/java/depot/Rack.java";
const SCALE: &str = "src/main/java/depot/Scale.java";

/// An invented depot, with the links graphify 0.9.139 makes: none for
/// `new Rack()`, `references` for the type of a field.
fn depot() -> Project {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let crane = "src/main/java/depot/Crane.java";
    let floor = "src/main/java/depot/FloorScale.java";
    p.write(RACK, "package depot;\npublic class Rack {\n  private final Scale scale;\n  public Rack(Scale scale) { this.scale = scale; }\n  public int load(int n) { return scale.weigh(n); }\n}\n");
    p.write(
        SCALE,
        "package depot;\npublic interface Scale {\n  int weigh(int n);\n}\n",
    );
    p.write(floor, "package depot;\npublic class FloorScale implements Scale {\n  @Override public int weigh(int n) { return n; }\n}\n");
    p.write(crane, "package depot;\npublic class Crane {\n  private final Rack rack;\n  public Crane(Rack rack) { this.rack = rack; }\n  public int lift(int n) { return rack.load(n); }\n}\n");
    let made = "src/test/java/depot/RackMadeTest.java";
    let mock = "src/test/java/depot/RackMockTest.java";
    let lift = "src/test/java/depot/CraneTest.java";
    let field = "src/test/java/depot/ScaleFieldTest.java";
    let yard = "src/test/java/yard/FloorTest.java";
    p.write(made, "package depot;\nclass RackMadeTest {\n  @Test void made() {\n    var it = new Rack(null);\n  }\n}\n");
    p.write(mock, "package depot;\nclass RackMockTest {\n  @Mock Scale scale;\n  @InjectMocks Rack rack;\n  @Test void loads() { rack.load(2); }\n}\n");
    p.write(lift, "package depot;\nclass CraneTest {\n  private Crane crane;\n  @Test void lifts() { crane.lift(2); }\n}\n");
    p.write(field, "package depot;\nclass ScaleFieldTest {\n  private Scale scale;\n  @Test void weighs() { scale.weigh(2); }\n}\n");
    p.write(yard, "package yard;\nimport depot.FloorScale;\nclass FloorTest {\n  private final FloorScale floor = new FloorScale();\n}\n");
    // It only names one, in a package that does not know it.
    p.write(
        "src/test/java/yard/WordTest.java",
        "package yard;\nclass WordTest {\n  Object rack = new Rack(1);\n}\n",
    );
    let mut links = members(&[("rack", "rack_new"), ("rack", "load")], RACK);
    links.extend(members(&[("scale", "weigh")], SCALE));
    links.extend(members(&[("floor", "floor_weigh")], floor));
    links.extend(members(&[("crane", "lift")], crane));
    links.extend(members(&[("t_made", "made")], made));
    links.extend(members(&[("t_mock", "loads")], mock));
    links.extend(members(&[("t_lift", "lifts")], lift));
    links.extend(members(&[("t_field", "weighs")], field));
    links.extend([
        link("floor", "scale", "implements", floor, "L2"),
        link("rack", "scale", "references", RACK, "L3"),
        link("crane", "rack", "references", crane, "L3"),
        link("t_mock", "scale", "references", mock, "L3"),
        link("t_mock", "rack", "references", mock, "L4"),
        link("t_lift", "crane", "references", lift, "L3"),
        link("t_field", "scale", "references", field, "L3"),
        link("t_yard", "floor", "references", yard, "L4"),
        calls("load", "weigh", RACK, "L5"),
        calls("lift", "load", crane, "L5"),
        calls("loads", "load", mock, "L5"),
        calls("lifts", "lift", lift, "L4"),
        calls("weighs", "weigh", field, "L4"),
    ]);
    graph(
        &p,
        &[
            at("rack", "Rack", RACK, 2),
            at("rack_new", ".Rack()", RACK, 4),
            at("load", ".load()", RACK, 5),
            at("scale", "Scale", SCALE, 2),
            at("weigh", ".weigh()", SCALE, 3),
            at("floor", "FloorScale", floor, 2),
            at("floor_weigh", ".weigh()", floor, 3),
            at("crane", "Crane", crane, 2),
            at("lift", ".lift()", crane, 5),
            at("t_made", "RackMadeTest", made, 2),
            at("made", ".made()", made, 3),
            at("t_mock", "RackMockTest", mock, 2),
            at("loads", ".loads()", mock, 5),
            at("t_lift", "CraneTest", lift, 2),
            at("lifts", ".lifts()", lift, 4),
            at("t_field", "ScaleFieldTest", field, 2),
            at("weighs", ".weighs()", field, 4),
            at("t_yard", "FloorTest", yard, 3),
        ],
        &links,
    );
    p
}

#[tokio::test]
async fn the_tests_of_a_java_class_make_it_hold_it_or_use_its_user() {
    let text = tests_for(&depot(), "Rack").await;
    starts(
        &text,
        "Tests to run for 'Rack' (src/main/java/depot/Rack.java:L2): 3 file(s).\n  \
         they import, render or call it (2):\n",
        &["RackMadeTest.java", "RackMockTest.java", "CraneTest.java"],
    );
    has(
        &text,
        &[
            "- src/test/java/depot/RackMadeTest.java:L4  (near RackMadeTest.made())\n",
            "- src/test/java/depot/RackMockTest.java:L4,L5\n",
            "one step further: they use code that uses it (1):",
            "- src/test/java/depot/CraneTest.java:L4 (through src/main/java/depot/Crane.java)\n",
            // What only the text has comes last.
            "Also mentioned here — 1 call line(s) from the text search, not confirmed by the graph:\n  \
             - src/test/java/yard/WordTest.java:L3",
        ],
    );
}

#[tokio::test]
async fn the_tests_of_an_interface_hold_it_or_use_what_implements_it() {
    let text = tests_for(&depot(), "Scale").await;
    starts(
        &text,
        "Tests to run for 'Scale' (src/main/java/depot/Scale.java:L2): 3 file(s).\n  \
         they import, render or call it (2):\n",
        &["RackMockTest.java", "ScaleFieldTest.java", "FloorTest.java"],
    );
    has(
        &text,
        &[
            "one step further: they use code that uses it (1):",
            "- src/test/java/yard/FloorTest.java:L2,L4 (through src/main/java/depot/FloorScale.java)\n",
            "Implemented or extended by 1:",
        ],
    );
}

/// The function that calls it is not lost beside the tests of its class.
#[tokio::test]
async fn the_tests_of_a_method_start_with_those_that_call_it() {
    let p = depot();
    let text = tests_for(&p, "Rack.load").await;
    starts(
        &text,
        "Tests that call 'Rack.load()' (src/main/java/depot/Rack.java:L5) — 1 function(s) across 1 direct call site(s):\n  \
         - RackMockTest.loads() — src/test/java/depot/RackMockTest.java:L5\n\
         Further tests to run: 2 file(s).\n  \
         they import, render or call its file or class, not always 'Rack.load()' itself (1):\n    \
         - src/test/java/depot/RackMadeTest.java:L4\n  \
         one step further: they use code that uses it (1):\n    \
         - src/test/java/depot/CraneTest.java:L4 (through src/main/java/depot/Crane.java)\n",
        &["RackMadeTest.java", "CraneTest.java"],
    );
}

#[tokio::test]
async fn when_only_the_text_has_a_test_the_first_line_says_so() {
    let p = depot();
    p.write("src/main/java/depot/Bin.java", "package depot;\n");
    std::fs::remove_file(p.path("src/test/java/depot/RackMadeTest.java")).expect("it works");
    graph(
        &p,
        &[at("rack", "Rack", "src/main/java/store/Rack.java", 2)],
        &[calls("a", "b", "src/main/java/depot/Bin.java", "L1")],
    );
    p.write(
        "src/main/java/store/Rack.java",
        "package store;\nclass Rack {}\n",
    );
    let text = tests_for(&p, "Rack").await;
    let head = "No test of 'Rack' (src/main/java/store/Rack.java:L2) is confirmed; the name stands in 2 test file(s): \
                src/test/java/depot/RackMockTest.java, src/test/java/yard/WordTest.java.\n";
    assert!(text.starts_with(head), "{text}");
    has(&text, &["WordTest.java:L3"]);
    let none = tests_for(&p, "src/main/java/store/Rack.java:Rack").await;
    assert!(none.starts_with(head), "{none}");
    graph(
        &p,
        &[at("hoist", "Hoist", "src/main/java/store/Hoist.java", 2)],
        &[calls("a", "b", "src/main/java/depot/Bin.java", "L1")],
    );
    let none = tests_for(&p, "Hoist").await;
    assert!(
        none.starts_with(
            "No test found for 'Hoist' (src/main/java/store/Hoist.java:L2): the graph has none"
        ),
        "{none}"
    );
}

#[tokio::test]
async fn the_tests_of_a_kotlin_class() {
    let p = project();
    let (file, test) = (
        "src/main/kotlin/depot/Truck.kt",
        "src/test/kotlin/depot/TruckTest.kt",
    );
    p.write(
        file,
        "package depot\n\nclass Truck(val size: Int) {\n  fun drive(): Int = size\n}\n",
    );
    p.write(test, "package depot\n\nclass TruckTest {\n  @Test fun drives() {\n    assertEquals(1, Truck(1).drive())\n  }\n}\n");
    graph(
        &p,
        &[
            at("truck", "Truck", file, 3),
            at("t_truck", "TruckTest", test, 3),
            at("drives", ".drives()", test, 4),
        ],
        &[
            link("t_truck", "drives", "method", test, "L4"),
            calls("drives", "truck", test, "L5"),
        ],
    );
    let text = tests_for(&p, "Truck").await;
    starts(&text, "Tests that call 'Truck'", &["TruckTest.kt"]);
    has(
        &text,
        &["- TruckTest.drives() — src/test/kotlin/depot/TruckTest.kt:L5\n"],
    );
}

/// By its name, as the default of its file, and through an index file.
#[tokio::test]
async fn the_tests_of_a_component() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write(
        "ui/Panel.tsx",
        "export function Panel() {\n  return <div />;\n}\n",
    );
    p.write(
        "ui/Board.tsx",
        "export default function Board() {\n  return <main />;\n}\n",
    );
    p.write(
        "ui/Label.tsx",
        "export const Label = () => {\n  return <i />;\n};\n",
    );
    p.write("ui/index.ts", "export { Label } from \"./Label\";\n");
    for (test, line, tag) in [
        ("ui/Panel.test.tsx", "{ Panel } from \"./Panel\"", "Panel"),
        ("ui/Board.test.tsx", "Main from \"./Board\"", "Main"),
        ("app/label.test.tsx", "{ Label } from \"../ui\"", "Label"),
    ] {
        p.write(
            test,
            &format!("import {line};\n\nit(\"shows\", () => {{\n  render(<{tag} />);\n}});\n"),
        );
    }
    // The graph has a call for a render, or only the import.
    graph(
        &p,
        &[
            at("panel", "Panel()", "ui/Panel.tsx", 1),
            at("board", "Board()", "ui/Board.tsx", 1),
            at("label", "Label()", "ui/Label.tsx", 1),
            at("t_panel", "Panel.test.tsx", "ui/Panel.test.tsx", 1),
            at("t_board", "Board.test.tsx", "ui/Board.test.tsx", 1),
        ],
        &[
            calls("t_panel", "panel", "ui/Panel.test.tsx", "L4"),
            link("t_board", "board", "imports", "ui/Board.test.tsx", "L1"),
        ],
    );
    for target in ["Panel", "ui/Panel.tsx:Panel"] {
        let text = tests_for(&p, target).await;
        starts(&text, "Tests that call 'Panel()'", &["- Panel.test.tsx"]);
        has(&text, &["- Panel.test.tsx — ui/Panel.test.tsx:L4\n"]);
    }
    for (target, test) in [
        ("Board", "ui/Board.test.tsx"),
        ("ui/Label.tsx:Label", "app/label.test.tsx"),
    ] {
        let text = tests_for(&p, target).await;
        starts(&text, "Tests to run for '", &[test]);
        has(
            &text,
            &[&format!(
                "1 file(s).\n  they import, render or call it (1):\n    - {test}:L1,L4\n"
            )],
        );
    }
}

/// Classes that share their file with other things: the import names the one
/// of a script, and only the file of another language.
#[tokio::test]
async fn the_tests_of_a_class_in_a_script_a_crate_and_a_module() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write("model/Parcel.ts", "export class Parcel {\n  weigh() { return 1; }\n}\nexport class Crate {\n  weigh() { return 2; }\n}\n");
    p.write(
        "model/parcel.test.ts",
        "import { Parcel } from \"./Parcel\";\n\nit(\"weighs\", () => wrap(new Parcel()));\n",
    );
    p.write(
        "model/crate.test.ts",
        "import { Crate } from \"./Parcel\";\n\nit(\"weighs\", () => wrap(new Crate()));\n",
    );
    p.write("Cargo.toml", "[package]\nname = \"depot-shelf\"\n");
    p.write("src/bins.rs", "pub struct BinBox {\n    pub size: u32,\n}\nimpl BinBox {\n    pub fn room(&self) -> u32 { self.size }\n}\n");
    p.write("tests/boxes.rs", "use depot_shelf::bins::BinBox;\n\n#[test]\nfn holds() {\n    let b = BinBox { size: 3 };\n}\n");
    p.write(
        "depot/queue.py",
        "class LoadQueue:\n    def add(self, n):\n        return n\n",
    );
    p.write("checks/test_queue.py", "from depot.queue import LoadQueue\n\n\ndef test_add():\n    assert LoadQueue().add(1) == 1\n");
    graph(
        &p,
        &[
            at("parcel", "Parcel", "model/Parcel.ts", 1),
            at("crate", "Crate", "model/Parcel.ts", 4),
            at("bins", "BinBox", "src/bins.rs", 1),
            at("holds", "holds()", "tests/boxes.rs", 4),
            at("queue", "LoadQueue", "depot/queue.py", 1),
            at("adds", "test_add()", "checks/test_queue.py", 4),
        ],
        &[calls("adds", "queue", "checks/test_queue.py", "L5")],
    );
    let parcel = tests_for(&p, "Parcel").await;
    starts(
        &parcel,
        "Tests to run for 'Parcel' (model/Parcel.ts:L1): 1 file(s).\n  they import, render or call it (1):\n    \
         - model/parcel.test.ts:L1,L3\n",
        &["parcel.test.ts"],
    );
    lacks(&parcel, &["crate.test.ts"]);
    starts(
        &tests_for(&p, "BinBox").await,
        "Tests to run for 'BinBox' (src/bins.rs:L1): 1 file(s).\n  \
         they import, render or call its file, not always 'BinBox' itself (1):\n    \
         - tests/boxes.rs:L1,L5  (near holds())\n",
        &["tests/boxes.rs"],
    );
    starts(
        &tests_for(&p, "LoadQueue").await,
        "Tests that call 'LoadQueue' (depot/queue.py:L1) — 1 function(s) across 1 direct call site(s):\n  \
         - test_add() — checks/test_queue.py:L5\n",
        &["test_queue.py"],
    );
}

#[tokio::test]
async fn the_tests_of_a_name_with_two_definitions_come_first() {
    let p = depot();
    p.write(
        "src/main/java/store/Rack.java",
        "package store;\nclass Rack {}\n",
    );
    let (test, yard) = (
        "src/test/java/depot/RackMockTest.java",
        "src/test/java/yard/WordTest.java",
    );
    graph(
        &p,
        &[
            at("a", "Rack", RACK, 2),
            at("b", "Rack", "src/main/java/store/Rack.java", 2),
            at("t", "RackMockTest", test, 2),
        ],
        &[
            link("t", "a", "references", test, "L4"),
            calls("x", "y", RACK, "L1"),
        ],
    );
    let text = tests_for(&p, "Rack").await;
    starts(
        &text,
        "Tests to run for 'Rack', which has 2 definitions: 2 file(s).\nAsk again with one of them as `path/to/File.ext:Rack`.\n",
        &["RackMadeTest.java", "RackMockTest.java"],
    );
    has(&text, &["- Rack — src/main/java/store/Rack.java:L2", yard]);
}

/// Each of them has tests of its own.
#[tokio::test]
async fn the_tests_of_too_many_implementations_are_not_listed_without_a_word() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let mut nodes = vec![at("port", "Port", "src/a/Port.java", 2)];
    let mut links = vec![calls("x", "y", "src/a/Port.java", "L1")];
    p.write("src/a/Port.java", "package a;\ninterface Port {}\n");
    for n in 0..21 {
        let (file, id) = (format!("src/a/Dock{n}.java"), format!("dock{n}"));
        p.write(
            &file,
            &format!("package a;\nclass Dock{n} implements Port {{}}\n"),
        );
        p.write(
            &format!("src/test/java/a/Dock{n}Test.java"),
            &format!("package a;\nclass Dock{n}Test {{ Dock{n} it; }}\n"),
        );
        nodes.push(at(&id, &format!("Dock{n}"), &file, 2));
        links.push(link(&id, "port", "implements", &file, "L2"));
    }
    graph(&p, &nodes, &links);
    let text = tests_for(&p, "Port").await;
    has(
        &text,
        &[
            "No test found for 'Port'",
            "Implemented or extended by 21:",
            "The tests of its 21 implementations were not looked for: ask for one of them.",
        ],
    );
    links.pop();
    graph(&p, &nodes, &links);
    has(
        &tests_for(&p, "Port").await,
        &["Tests to run for 'Port' (src/a/Port.java:L2): 20 file(s).\n  one step further"],
    );
}

const BINS: &str = "src/main/java/depot/Bins.java";

/// Three things have a `tag()`. Seven tests only open the bins, one gets them
/// from a container and tags, and one tags through a local of a typed helper,
/// with a stub that has the same method.
fn bins(linked: bool) -> Project {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let log = "src/main/java/depot/BinLog.java";
    p.write(BINS, "package depot;\npublic class Bins {\n  private final BinLog log;\n  public Bins(BinLog log) { this.log = log; }\n  public int tag(int n) { return log.tag(n); }\n  public int open(int n) { return n; }\n}\n");
    p.write(
        log,
        "package depot;\npublic interface BinLog { int tag(int n); }\n",
    );
    for n in 0..7 {
        p.write(
            &format!("src/test/java/yard/Opens{n}IT.java"),
            &format!("package yard;\nimport depot.Bins;\nclass Opens{n}IT {{\n  private Bins bins;\n  @Test void opens() {{ bins.open({n}); }}\n}}\n"),
        );
    }
    let (acts, notes) = (
        "src/test/java/yard/TagActsIT.java",
        "src/test/java/depot/TagNotesTest.java",
    );
    p.write(acts, "package yard;\nimport depot.Bins;\nclass TagActsIT {\n  @Test void audited() {\n    ctx.getBean(Bins.class).tag(7);\n  }\n}\n");
    p.write(notes, "package depot;\nclass TagNotesTest {\n  @Test void keeps() {\n    Bins bins = bins();\n    bins.tag(7);\n  }\n  private Bins bins() { return new Bins(new LogStub()); }\n  private static class LogStub implements BinLog {\n    @Override public int tag(int n) { return n; }\n  }\n}\n");
    let mut links = members(&[("bins", "bins_tag"), ("bins", "open")], BINS);
    links.extend(members(&[("log", "log_tag")], log));
    links.extend(members(&[("acts", "audited")], acts));
    links.extend(members(&[("notes", "keeps"), ("stub", "stub_tag")], notes));
    links.extend([
        calls("bins_tag", "log_tag", BINS, "L5"),
        link("acts", "bins", "imports", acts, "L2"),
        link("notes", "bins", "references", notes, "L7"),
    ]);
    if linked {
        links.push(calls("keeps", "bins_tag", notes, "L5"));
    }
    graph(
        &p,
        &[
            at("bins", "Bins", BINS, 2),
            at("bins_tag", ".tag()", BINS, 5),
            at("open", ".open()", BINS, 6),
            at("log", "BinLog", log, 2),
            at("log_tag", ".tag()", log, 2),
            at("acts", "TagActsIT", acts, 3),
            at("audited", ".audited()", acts, 4),
            at("notes", "TagNotesTest", notes, 2),
            at("keeps", ".keeps()", notes, 3),
            at("stub", "LogStub", notes, 8),
            at("stub_tag", ".tag()", notes, 9),
        ],
        &links,
    );
    p
}

#[tokio::test]
async fn a_test_with_a_call_of_that_name_comes_before_one_that_only_uses_the_class() {
    let p = bins(true);
    let text = tests_for(&p, "Bins.tag").await;
    has(
        &text,
        &[
            "- TagNotesTest.keeps() — src/test/java/depot/TagNotesTest.java:L5\n\
             Further tests to run: 8 file(s).\n  \
             they use its file or class and call the name 'tag', which 3 definitions share (1):\n    \
             - src/test/java/yard/TagActsIT.java:L5  (near TagActsIT.audited())\n  \
             they import, render or call its file or class, not always 'Bins.tag()' itself (7):\n    \
             - src/test/java/yard/Opens0IT.java:L2\n",
        ],
    );
    assert_eq!(text.matches("TagActsIT.java").count(), 1, "{text}");
    // The cut of the short list does not hide it.
    has(
        &affected(&p, "Bins.tag").await,
        &[
            "Tests to run: the 1 test file(s) listed above and 8 more that use its file or class (not always 'Bins.tag()' itself), or a caller of it; \
             first 1 with a call of the name 'tag', which 3 definitions share:\n  \
             - src/test/java/yard/TagActsIT.java:L5  (near TagActsIT.audited())\n  \
             - src/test/java/yard/Opens0IT.java:L2\n",
            "  … 3 more: graph_lookup kind 'tests'\n",
        ],
    );
}

#[tokio::test]
async fn a_call_that_the_graph_does_not_link_is_not_lost() {
    let p = bins(false);
    let text = tests_for(&p, "Bins.tag").await;
    starts(
        &text,
        "Tests to run for 'Bins.tag()' (src/main/java/depot/Bins.java:L5): 9 file(s).\n  \
         they use its file or class and call the name 'tag', which 3 definitions share (2):\n    \
         - src/test/java/depot/TagNotesTest.java:L5  (near TagNotesTest.keeps())\n    \
         - src/test/java/yard/TagActsIT.java:L5  (near TagActsIT.audited())\n  \
         they import, render or call its file or class, not always 'Bins.tag()' itself (7):\n",
        &["TagActsIT.java:", "TagNotesTest.java:"],
    );
    has(
        &affected(&p, "Bins.tag").await,
        &[
            "first 2 with a call of the name 'tag', which 3 definitions share:\n  \
           - src/test/java/depot/TagNotesTest.java:L5  (near TagNotesTest.keeps())\n  \
           - src/test/java/yard/TagActsIT.java:L5",
        ],
    );
    let all = tests_for(&p, "tag").await;
    starts(
        &all,
        "Tests to run for 'tag', which has 3 definitions: 9 file(s).\n",
        &["TagActsIT.java:", "TagNotesTest.java:L5"],
    );
    has(
        &all,
        &[
            "they use the file or class of one of them and call the name 'tag', which 3 definitions share (2):\n    \
           - src/test/java/depot/TagNotesTest.java:L5",
        ],
    );
    // One definition: nothing else can be meant by the name.
    let open = tests_for(&p, "Bins.open").await;
    has(
        &open,
        &[
            "they use its file or class and call the name 'open' (7):\n    - src/test/java/yard/Opens0IT.java:L5\n",
        ],
    );
}

/// What is used by other tests stands between them and the code.
#[tokio::test]
async fn a_test_that_reaches_it_through_a_helper_of_the_tests_is_named() {
    let p = bins(true);
    let (file, base) = (
        "src/test/java/depot/BinFixture.java",
        "src/test/java/yard/BaseIT.java",
    );
    p.write(file, "package depot;\nclass BinFixture {\n  final Bins bins = new Bins(null);\n  int tagged(int n) { return bins.tag(n); }\n}\n");
    p.write(
        base,
        "package yard;\nimport depot.Bins;\nabstract class BaseIT {\n  Bins bins;\n}\n",
    );
    let mut nodes = vec![
        at("bins", "Bins", BINS, 2),
        at("tag", ".tag()", BINS, 5),
        at("fix", "BinFixture", file, 2),
        at("tagged", ".tagged()", file, 4),
        at("base", "BaseIT", base, 3),
    ];
    let mut links = members(&[("bins", "tag")], BINS);
    links.extend(members(&[("fix", "tagged")], file));
    links.push(calls("tagged", "tag", file, "L4"));
    links.push(link("base", "bins", "references", base, "L4"));
    let mut child = |n: usize, links: &mut Vec<Value>| {
        let (test, id) = (
            format!("src/test/java/yard/Kid{n}IT.java"),
            format!("kid{n}"),
        );
        p.write(
            &test,
            &format!("package yard;\nclass Kid{n}IT extends BaseIT {{\n}}\n"),
        );
        nodes.push(at(&id, &format!("Kid{n}IT"), &test, 2));
        links.push(link(&id, "base", "inherits", &test, "L2"));
    };
    for n in 0..25 {
        child(n, &mut links);
    }
    child(25, &mut links);
    let only = "src/test/java/depot/OnlyFixtureTest.java";
    p.write(only, "package depot;\nclass OnlyFixtureTest {\n  BinFixture f = new BinFixture();\n  @Test void tags() { f.tagged(1); }\n}\n");
    links.push(link("only", "fix", "references", only, "L3"));
    links.push(calls("tags", "tagged", only, "L4"));
    nodes.push(at("only", "OnlyFixtureTest", only, 2));
    nodes.push(at("tags", ".tags()", only, 4));
    graph(&p, &nodes, &links);
    let all = json!({"kind": "tests", "target": "Bins.tag", "limit": 100});
    let text = p.call("graph_lookup", all.clone()).await.text;
    has(
        &text,
        &[
            "- BinFixture.tagged() — src/test/java/depot/BinFixture.java:L4\n",
            "one step further: they use code that uses it (1):\n    \
             - src/test/java/depot/OnlyFixtureTest.java:L3,L4 (through src/test/java/depot/BinFixture.java)\n",
            // One that very many use is a number, and a way to ask.
            "  26 more test file(s) use src/test/java/yard/BaseIT.java: ask graph_lookup kind 'tests' for that file.\n",
        ],
    );
    lacks(&text, &["Kid3IT"]);
    has(
        &affected(&p, "Bins.tag").await,
        &[
            "  26 more test file(s) use src/test/java/yard/BaseIT.java: ask graph_lookup kind 'tests' for that file.\n",
        ],
    );
    let of_base = tests_for(&p, base).await;
    has(&of_base, &["Kid3IT"]);
    // Also when the helper is the one test there is, and calls it itself.
    let called = calls("kids", "tag", base, "L4");
    let kids = [&nodes[..], &[at("kids", ".kids()", base, 4)]].concat();
    let linked = [&links[..], &[called]].concat();
    graph(&p, &kids, &linked);
    for file in [file, only] {
        std::fs::remove_file(p.path(file)).expect("it works");
    }
    for n in 0..7 {
        std::fs::remove_file(p.path(&format!("src/test/java/yard/Opens{n}IT.java")))
            .expect("it works");
    }
    for file in ["yard/TagActsIT", "depot/TagNotesTest"] {
        std::fs::remove_file(p.path(&format!("src/test/java/{file}.java"))).expect("it works");
    }
    let text = affected(&p, "Bins.tag").await;
    has(
        &text,
        &[
            "  26 more test file(s) use src/test/java/yard/BaseIT.java: ask graph_lookup kind 'tests' for that file.\n",
        ],
    );
    // At the limit they are listed.
    links.retain(|l| l["source"] != "kid25");
    graph(&p, &nodes, &links);
    let text = p.call("graph_lookup", all).await.text;
    has(
        &text,
        &["- src/test/java/yard/Kid3IT.java:L2 (through src/test/java/yard/BaseIT.java)\n"],
    );
    lacks(&text, &["more test file(s) use"]);
}

#[tokio::test]
async fn no_test_found_says_what_was_not_seen() {
    let p = bins(false);
    for file in ["depot/TagNotesTest", "yard/TagActsIT"] {
        std::fs::remove_file(p.path(&format!("src/test/java/{file}.java"))).expect("it works");
    }
    for n in 0..7 {
        std::fs::remove_file(p.path(&format!("src/test/java/yard/Opens{n}IT.java")))
            .expect("it works");
    }
    let proof = "That is no proof: a test can reach it through a helper, by a name made at run time, or from outside this project.";
    for target in ["Bins.tag", BINS] {
        let text = tests_for(&p, target).await;
        has(&text, &["No test found", proof]);
    }
    has(
        &affected(&p, "Bins.tag").await,
        &["Tests to run: none found. That is no proof: a test can reach it through a helper."],
    );
    // A test that has the name and not the class is not passed over.
    p.write(
        "src/test/java/yard/WordTest.java",
        "package yard;\nclass WordTest {\n  @Test void a() { it.tag(1); }\n}\n",
    );
    let text = tests_for(&p, "Bins.tag").await;
    assert!(
        text.starts_with("No test of 'Bins.tag()' (src/main/java/depot/Bins.java:L5) is confirmed; the name stands in 1 test file(s): src/test/java/yard/WordTest.java.\n"),
        "{text}"
    );
    has(
        &affected(&p, "Bins.tag").await,
        &[
            "Tests to run: none confirmed; 1 test file(s) call the name 'tag': graph_lookup kind 'tests' names them.",
        ],
    );
}

/// The graph links by the name of a method: such a link may lead into a file
/// that the test cannot use, or that it does not name.
#[tokio::test]
async fn a_helper_that_a_test_cannot_use_leads_to_no_test() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let lib = "kiln/src/lib.rs";
    let (shared, root) = ("kiln/tests/common/mod.rs", "kiln/tests/heat.rs");
    p.write("kiln/Cargo.toml", "[package]\nname = \"kiln\"\n");
    p.write("kiln-old/Cargo.toml", "[package]\nname = \"kiln-old\"\n");
    p.write(lib, "pub fn fire() {}\n");
    p.write(
        shared,
        "use kiln::fire;\npub struct Oven;\nimpl Oven {\n    pub fn warm(&self) { fire() }\n}\n",
    );
    p.write(
        root,
        "use kiln::fire;\npub struct Pan;\nimpl Pan {\n    fn stir(&self) { fire() }\n}\n",
    );
    let mut nodes = vec![
        at("fire", "fire()", lib, 1),
        at("oven", "Oven", shared, 2),
        at("warm", ".warm()", shared, 4),
        at("pan", "Pan", root, 2),
        at("stir", ".stir()", root, 4),
    ];
    let mut links = members(&[("oven", "warm")], shared);
    links.extend(members(&[("pan", "stir")], root));
    for (id, file, text, target) in [
        (
            "bakes",
            "kiln/tests/bakes.rs",
            "mod common;\nfn bakes() { common::Oven.warm(); }\n",
            "warm",
        ),
        (
            "other",
            "kiln/tests/other.rs",
            "\nfn other() { coat.warm(); }\n",
            "warm",
        ),
        (
            "weave",
            "kiln-old/tests/weave.rs",
            "struct Oven;\nfn weave() { Oven.warm(); }\n",
            "warm",
        ),
        (
            "stew",
            "kiln/tests/stew.rs",
            "struct Pan;\nfn stew() { Pan.stir(); }\n",
            "stir",
        ),
        (
            "roast",
            "kiln/tests/roast.rs",
            "mod heat;\nfn roast() { heat::Pan.stir(); }\n",
            "stir",
        ),
    ] {
        p.write(file, text);
        nodes.push(at(id, &format!("{id}()"), file, 2));
        links.push(calls(id, target, file, "L2"));
    }
    graph(&p, &nodes, &links);
    let text = tests_for(&p, "fire").await;
    has(
        &text,
        &[
            "- kiln/tests/bakes.rs:L2 (through kiln/tests/common/mod.rs)\n",
            "- kiln/tests/roast.rs:L2 (through kiln/tests/heat.rs)\n",
        ],
    );
    lacks(&text, &["other.rs", "weave.rs", "stew.rs"]);
}
