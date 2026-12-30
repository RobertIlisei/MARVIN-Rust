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
