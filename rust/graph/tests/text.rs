//! What the text search takes for code, and what it calls a call.

mod common;

use common::*;
use marvin_graph::text::{How, search};

/// The lines of `text` where `name` stands as code, and how.
fn found(file: &str, text: &str, name: &str) -> (Vec<(u32, How)>, usize) {
    let p = project();
    p.write(file, text);
    let scan = search(&p.dir(), &[file.to_string()], &[name], None);
    let named = scan.names.get(name).cloned().unwrap_or_default();
    let hits = named.hits.iter().map(|h| (h.line, h.how)).collect();
    (hits, named.quiet)
}

fn check(file: &str, text: &str, want: &[(u32, How)], quiet: usize) {
    assert_eq!(
        found(file, text, "go"),
        (want.to_vec(), quiet),
        "{file}:\n{text}"
    );
}

use How::{Call, Declared, Imported, Named};

#[test]
fn rust() {
    let text = r##"use a::{b, go};
// go()
/* go /* go */ go */
fn go<'a>(x: &'a str, c: char) {}
let q = '"'; go(1);
let s = "go()"; a::go(2);
let r = r#"go " go"#; b.go::<u8>(3);
go!(4);
map(go);
gone(); forgo();
"##;
    let want = [
        (1, Imported),
        (4, Declared),
        (5, Call),
        (6, Call),
        (7, Call),
        (8, Call),
        (9, Named),
    ];
    check("a.rs", text, &want, 7);
}

#[test]
fn swift() {
    let text = "// go\nfunc go() {}\nlet s = \"go \\(go(1)) go\"\nlet t = \"\"\"\n go \"go\"\n\"\"\"\nview.go { x }\nobj.go = 1\n";
    check(
        "a.swift",
        text,
        &[(2, Declared), (3, Call), (7, Call), (8, Named)],
        5,
    );
}

/// `#"…"#` takes values as `\#(…)`, with strings of its own in them.
#[test]
fn raw_strings_of_swift() {
    let text = r###"let a = #"go "go" \(go(1)) \#(go(2)) go"#; go(3)
let b = #"{"a":\#(on ? "[]" : #"["go"]"#),"b":\#(go(4))}"#; go(5)
let c = #"""
 "#go" \#(go(6))
"""#
go(7)
let d = on ? #""go""# : #""go""#; go(8)
"###;
    let want = [(1, Call), (2, Call), (4, Call), (6, Call), (7, Call)];
    check("a.swift", text, &want, 8);
}

#[test]
fn typescript() {
    let text = "import {\n  go,\n} from \"x\";\nconst s = `go ${go(1)} go`;\nconst r = /go['\"]/; go(2);\nconst d = a / b; go(3); // go\nclass X { x = new go(); }\nfunction go() {}\nconst t = 'it''s'; go<string>(4);\n";
    let want = [
        (2, Imported),
        (4, Call),
        (5, Call),
        (6, Call),
        (7, Call),
        (8, Declared),
        (9, Call),
    ];
    check("a.ts", text, &want, 4);
}

#[test]
fn python() {
    let text = "from a import go\n# go\ndef go():\n    \"\"\"go\n    go\"\"\"\n    return f\"go {go(1)} {{go}}\" + \"go {go}\"\n";
    check("a.py", text, &[(1, Imported), (3, Declared), (6, Call)], 7);
}

#[test]
fn shell_and_others() {
    check(
        "a.sh",
        "go() { :; }\nn=$#; go # go\nx='go'\n",
        &[(1, Declared), (2, Call)],
        2,
    );
    check(
        "a.php",
        "<?php\n#[Attr]\n# go\nnew go();\n",
        &[(4, Call)],
        1,
    );
    check("a.go", "// go\ns := `go`\nx.go(1)\n", &[(3, Call)], 2);
    check("A.kt", "val s = \"go ${go(1)}\"\n", &[(1, Call)], 1);
}

#[test]
fn a_string_left_open_ends_with_its_line() {
    check("a.ts", "const s = \"go\ngo(1);\n", &[(2, Call)], 1);
}

#[test]
fn only_one_family_is_read_when_asked() {
    let p = project();
    p.write("a.rs", "go();\n");
    p.write("a.ts", "go();\n");
    let files = ["a.rs", "a.ts", "gone.rs"].map(String::from);
    let scan = search(&p.dir(), &files, &["go"], Some("Rust"));
    assert_eq!((scan.files, scan.skipped), (1, 0));
    assert_eq!(scan.names["go"].hits.len(), 1);
}
