//! Which tests a change can break: `graph_change_impact` and `graph_lookup`
//! kind `tests`, over an invented shop.

mod common;

use common::*;
use serde_json::{Value, json};

const DIALOG: &str = "src/features/profile/ProfileDialog.tsx";

/// A dialog that tests of other folders render, and the graph as graphify
/// 0.9.139 builds it for an import through an index file: no call.
fn shop() -> Project {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    p.write(
        "tsconfig.json",
        "{ // the alias\n \"compilerOptions\": {\"baseUrl\": \".\", \"paths\": {\"@/*\": [\"src/*\"],}}}",
    );
    p.write(
        DIALOG,
        "export function ProfileDialog(p: { open: boolean }) {\n  return p.open ? <div /> : null;\n}\n",
    );
    p.write(
        "src/features/profile/index.ts",
        "export { ProfileDialog } from \"./ProfileDialog\";\nexport * from \"./badge\";\n",
    );
    p.write(
        "src/features/profile/badge.tsx",
        "export const Badge = () => <i />;\n",
    );
    p.write(
        "src/features/profile/badge.test.tsx",
        "import { Badge } from \".\";\ntest(\"badge\", () => { render(<Badge />); });\n",
    );
    p.write(
        "src/features/account/flows.test.tsx",
        "import { ProfileDialog } from \"../profile\";\n\nit(\"shows it\", () => {\n  wrap(<ProfileDialog open />);\n});\n",
    );
    p.write(
        "src/features/account/renamed.test.tsx",
        "import {\n  ProfileDialog as Dialog,\n} from \"@/features/profile\";\nit(\"renamed\", () => {\n  render(<Dialog open />);\n});\n",
    );
    p.write(
        "src/features/account/mocked.test.tsx",
        "vi.mock(\"../profile/ProfileDialog\", () => ({ ProfileDialog: () => null }));\n",
    );
    p.write(
        "src/features/account/lazy.test.tsx",
        "it(\"late\", async () => {\n  await import(\"../profile/ProfileDialog\");\n});\n",
    );
    p.write(
        "src/features/account/words.test.tsx",
        "it(\"names it only\", () => {\n  expect(ProfileDialog(1)).toBe(1);\n});\n",
    );
    p.write(
        "src/pages/ProfilePage.tsx",
        "import { ProfileDialog } from \"../features/profile/ProfileDialog\";\nexport default function ProfilePage() {\n  return <ProfileDialog open />;\n}\n",
    );
    p.write(
        "src/pages/ProfilePage.test.tsx",
        "import Page from \"./ProfilePage\";\ntest(\"the page\", () => { render(<Page />); });\n",
    );
    p.graph(&json!({
        "nodes": [
            node("dialog", "ProfileDialog()", DIALOG),
            node("page", "ProfilePage()", "src/pages/ProfilePage.tsx"),
        ],
        "links": [calls("page", "dialog", "src/pages/ProfilePage.tsx", "L3")],
    }));
    p
}

fn holds(text: &str, rows: &[&str]) {
    for row in rows {
        assert!(text.contains(row), "no {row:?} in:\n{text}");
    }
}

fn at(text: &str, what: &str) -> usize {
    text.find(what)
        .unwrap_or_else(|| panic!("no {what:?} in:\n{text}"))
}

#[tokio::test]
async fn the_impact_names_every_test_that_imports_or_renders_it() {
    let p = shop();
    let r = p
        .call("graph_change_impact", json!({"files": [DIALOG]}))
        .await;
    holds(
        &r.text,
        &[
            "Tests to run: 6 file(s).",
            "they import, render or call it (4):",
            "- src/features/account/flows.test.tsx:L1,L4\n",
            "- src/features/account/renamed.test.tsx:L1,L5\n",
            "- src/features/account/mocked.test.tsx:L1\n",
            "- src/features/account/lazy.test.tsx:L2\n",
            "one step further: they use code that uses it (1):",
            "- src/pages/ProfilePage.test.tsx:L1 (through src/pages/ProfilePage.tsx)",
            "not confirmed: only the name stands there (1):",
            "- src/features/account/words.test.tsx:L2 (ProfileDialog)",
        ],
    );
    assert!(!r.text.contains("badge.test.tsx"), "{}", r.text);
    assert!(at(&r.text, "Tests to run") < at(&r.text, "External callers"));
    // A render is a use, like a call.
    holds(
        &r.text,
        &["ProfileDialog — src/features/account/flows.test.tsx:L4"],
    );
}

#[tokio::test]
async fn nothing_is_cut_without_a_word() {
    let p = shop();
    let asked = json!({"files": [DIALOG], "limit": 1});
    let r = p.call("graph_change_impact", asked).await;
    holds(
        &r.text,
        &["(4):", "… 3 more of 4: ask again with `limit`: 4"],
    );
}

#[tokio::test]
async fn a_lookup_of_tests_takes_a_symbol_or_a_file() {
    let p = shop();
    let ask = |target: &str| json!({"kind": "tests", "target": target});
    for target in ["ProfileDialog", DIALOG] {
        let r = p.call("graph_lookup", ask(target)).await;
        holds(
            &r.text,
            &[
                "src/features/account/flows.test.tsx",
                "src/features/account/renamed.test.tsx:L1,L5",
                "src/features/account/mocked.test.tsx",
                "src/pages/ProfilePage.test.tsx:L1 (through src/pages/ProfilePage.tsx)",
            ],
        );
        assert!(!r.text.contains("badge.test.tsx"), "{}", r.text);
    }
    // A default export has another name where it is imported.
    let page = p.call("graph_lookup", ask("ProfilePage")).await;
    holds(&page.text, &["src/pages/ProfilePage.test.tsx:L1,L2"]);
    let none = p.call("graph_lookup", ask("tsconfig.json")).await;
    holds(&none.text, &["No test found", "no proof"]);
}

#[tokio::test]
async fn a_deleted_file_still_has_its_tests() {
    let p = shop();
    p.commit_all("one");
    std::fs::remove_file(p.path(DIALOG)).expect("it works");
    let r = p
        .call("graph_change_impact", json!({"files": [DIALOG]}))
        .await;
    holds(&r.text, &["- src/features/account/flows.test.tsx:L1"]);
}

/// Each: the changed file, a test that uses it, one that does not.
#[tokio::test]
async fn other_languages_by_their_imports_and_packages() {
    let p = project();
    p.git_init();
    let cases: [(&str, &str, &str, &str, &str, &str); 7] = [
        (
            "server/src/main/java/shop/orders/OrderDesk.java",
            "package shop.orders;\npublic class OrderDesk {}\n",
            "server/src/test/java/shop/orders/DeskTest.java",
            "package shop.orders;\nclass DeskTest {\n  Object d = new OrderDesk();\n}\n",
            "server/src/test/java/shop/other/TillTest.java",
            "package shop.other;\nclass TillTest {\n  String OrderDesk;\n}\n",
        ),
        (
            "kt/src/main/kotlin/shop/Till.kt",
            "package shop\nclass Till\n",
            "kt/src/test/kotlin/app/TillUse.kt",
            "package app\nimport shop.Till\nval t = Till()\n",
            "kt/src/test/kotlin/app/Other.kt",
            "package app\nimport store.Till\n",
        ),
        (
            "tools/rates.py",
            "def rate(n):\n    return n\n",
            "tools/tests/test_rates.py",
            "from ..rates import rate\n\n\ndef test_rate():\n    assert rate(1)\n",
            "tools/tests/test_other.py",
            "from tools.prices import rate\n",
        ),
        (
            "ledger/book.go",
            "package ledger\n\nfunc Book() int { return 1 }\n",
            "ledger/book_test.go",
            "package ledger\n\nfunc TestBook(t *testing.T) {\n\tBook()\n}\n",
            "other/other_test.go",
            "package other\n\nfunc TestBook(t *testing.T) { Book() }\n",
        ),
        (
            "crates/store/src/shelf.rs",
            "pub fn put() {}\n",
            "crates/store/tests/all.rs",
            "use shop_store::shelf::put;\n\n#[test]\nfn puts() { put(); }\n",
            "crates/till/tests/all.rs",
            "use shop_till::shelf::put;\n",
        ),
        (
            "native/lamp.c",
            "int lamp(void) { return 1; }\n",
            "native/tests/lamp_test.c",
            "#include <stdio.h>\n#include \"../lamp.h\"\n",
            "native/tests/door_test.c",
            "#include \"door.h\"\n",
        ),
        (
            "mac/Sources/Desk.swift",
            "struct DeskPanel {}\n",
            "mac/Tests/DeskTests.swift",
            "final class DeskTests: XCTestCase {\n  let p = DeskPanel()\n}\n",
            "mac/Tests/DoorTests.swift",
            "final class DoorTests: XCTestCase {}\n",
        ),
    ];
    p.write(
        "crates/store/Cargo.toml",
        "[package]\nname = \"shop-store\"\n",
    );
    p.write(
        "crates/till/Cargo.toml",
        "[package]\nname = \"shop-till\"\n",
    );
    for (source, text, test, in_test, other, in_other) in &cases {
        p.write(source, text);
        p.write(test, in_test);
        p.write(other, in_other);
    }
    p.graph(&json!({
        "nodes": [node("panel", "DeskPanel", "mac/Sources/Desk.swift"), node("x", "x()", "x.py")],
        "links": [calls("x", "panel", "x.py", "L1")],
    }));
    for (source, _, test, _, other, _) in &cases {
        let r = p
            .call("graph_change_impact", json!({"files": [source]}))
            .await;
        holds(&r.text, &["Tests to run", &format!("- {test}:L")]);
        assert!(!r.text.contains(&format!("- {other}")), "{}", r.text);
        // Swift sees its whole module: only the name can tell.
        let unsure = r.text.contains("not confirmed");
        assert_eq!(unsure, source.ends_with(".swift"), "{}", r.text);
    }
}

#[tokio::test]
async fn the_impact_names_import_circles_of_the_change_only() {
    let p = project();
    let link = |a: &str, b: &str| -> Value {
        json!({"source": a, "target": b, "relation": "imports_from", "source_file": a})
    };
    let names = ["a.ts", "b.ts", "c.ts", "d.ts"];
    p.graph(&json!({
        "nodes": (names.map(|n| node(n, n, n))),
        "links": [link("a.ts", "b.ts"), link("b.ts", "a.ts"), link("c.ts", "d.ts"), link("d.ts", "c.ts"),
            calls("a.ts", "b.ts", "a.ts", "L1")],
    }));
    let r = p
        .call("graph_change_impact", json!({"files": ["a.ts"]}))
        .await;
    holds(
        &r.text,
        &["Import circles with a changed file:\n  - a.ts -> b.ts -> a.ts"],
    );
    assert!(!r.text.contains("c.ts ->"), "{}", r.text);
}

#[tokio::test]
async fn one_section_of_a_document_is_read_as_it_is_now() {
    let p = project();
    p.write(
        "docs/guide.md",
        "# Guide\n\n## Set up\n\nfirst\n\n```\n## Not one\n```\n\n## Run\n\ntext\n\n## Set up\n\nsecond\n",
    );
    p.write("../secret.md", "# Secret\n");
    let outline = p
        .call(
            "graph_lookup",
            json!({"kind": "outline", "target": "docs/guide.md"}),
        )
        .await;
    holds(
        &outline.text,
        &[
            "4 heading(s)",
            "L1-17 # Guide",
            "L3-10 ## Set up (",
            "L11-14 ## Run (",
        ],
    );
    let section =
        |target: &str, what: &str| json!({"kind": "section", "target": target, "target2": what});
    let run = p
        .call("graph_lookup", section("docs/guide.md", "Run"))
        .await;
    assert_eq!(run.text, "docs/guide.md:L11-14\n## Run\n\ntext");
    let two = p
        .call("graph_lookup", section("docs/guide.md", "set up"))
        .await;
    holds(
        &two.text,
        &["2 headings", "L3-10 ## Set up", "L15-17 ## Set up"],
    );
    let line = p
        .call("graph_lookup", section("docs/guide.md", "L17"))
        .await;
    holds(&line.text, &["second"]);
    for (target, what) in [
        ("docs/guide.md", "Not one"),
        ("../secret.md", "Secret"),
        ("docs/none.md", "Guide"),
        ("src/a.ts", "a"),
        ("docs/guide.md", " "),
    ] {
        let no = p.call("graph_lookup", section(target, what)).await;
        assert!(no.is_error, "{target} {what}: {}", no.text);
    }
}

/// Two files that much of the project uses, and some that only one test does.
fn wide_change() -> (Project, Vec<String>) {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let uses = |p: &Project, test: &str, from: &str| {
        p.write(
            test,
            &format!("import {{ it_is }} from \"{from}\";\ntest(\"x\", () => it_is());\n"),
        )
    };
    let mut files = vec![
        "src/shared/format.ts".to_string(),
        "src/shared/api.ts".into(),
    ];
    files.extend((0..4).map(|n| format!("src/part{n}.ts")));
    for file in &files {
        p.write(file, "export const it_is = () => 1;\n");
    }
    for n in 0..50 {
        uses(&p, &format!("src/a/f{n:02}.test.ts"), "../shared/format");
    }
    for n in 0..20 {
        uses(&p, &format!("src/a/h{n:02}.test.ts"), "../shared/api");
    }
    // One of them uses a shared file as well.
    p.write(
        "src/z0.test.ts",
        "import { it_is } from \"./part0\";\nimport { it_is as f } from \"./shared/format\";\ntest(\"x\", () => it_is());\n",
    );
    uses(&p, "src/z1.test.ts", "./part1");
    uses(&p, "src/z3.test.ts", "./part0");
    uses(&p, "src/z2.test.ts", "./part2");
    p.write(
        "src/page.ts",
        "import { it_is } from \"./shared/api\";\nexport const page = () => it_is();\n",
    );
    for n in 0..9 {
        p.write(
            &format!("src/page{n}.test.ts"),
            "import { page } from \"./page\";\ntest(\"x\", () => page());\n",
        );
    }
    p.graph(&json!({
        "nodes": [node("page", "page()", "src/page.ts")],
        "links": [calls("page", "page", "src/page.ts", "L2")],
    }));
    (p, files)
}

#[tokio::test]
async fn a_change_with_many_tests_starts_with_the_telling_ones() {
    let (p, files) = wide_change();
    let asked = json!({"files": files});
    let r = p.call("graph_change_impact", asked).await;
    holds(
        &r.text,
        &[
            "Tests to run: 74 file(s) that use what changed, 9 one step further.\n  \
             most come through: src/shared/format.ts (51), src/shared/api.ts (20)\n  \
             through the other changed files: src/part0.ts (2); one test each through 2 other changed file(s); no test uses 1 of the changed files\n  \
             not listed are the 9 one step further, which use code that uses it: ask with one of the files, `files: [\"path/to/File.ext\"]`\n  \
             they import, render or call it, those of little used files first (74):\n    \
             - src/z1.test.ts:L1,L2\n    \
             - src/z2.test.ts:L1,L2\n    \
             - src/z0.test.ts:L1,L2,L3\n    \
             - src/z3.test.ts:L1,L2\n    \
             - src/a/h00.test.ts:L1,L2\n",
            " more of 74: ask again with `limit`: 74",
        ],
    );
    assert!(
        at(&r.text, "src/a/h19") < at(&r.text, "src/a/f00"),
        "{}",
        r.text
    );
    assert!(!r.text.contains("page3.test.ts"), "{}", r.text);
    // Every one that is counted can be had.
    let asked = json!({"files": files, "limit": 200});
    let all = p.call("graph_change_impact", asked).await;
    for n in 0..50 {
        holds(&all.text, &[&format!("- src/a/f{n:02}.test.ts")]);
    }
    let asked = json!({"files": ["src/shared/api.ts"]});
    let one = p.call("graph_change_impact", asked).await;
    holds(
        &one.text,
        &[
            "Tests to run: 29 file(s).\n  they import, render or call it (20):",
            "one step further: they use code that uses it (9):",
            "- src/page8.test.ts:L1 (through src/page.ts)",
        ],
    );
}

/// A single file is the last thing to ask with: nothing is left to a next one.
#[tokio::test]
async fn one_file_with_many_tests_lists_them_all() {
    let (p, _) = wide_change();
    for n in 9..55 {
        p.write(
            &format!("src/page{n}.test.ts"),
            "import { page } from \"./page\";\ntest(\"x\", () => page());\n",
        );
    }
    let asked = json!({"files": ["src/shared/api.ts"], "limit": 200});
    let r = p.call("graph_change_impact", asked).await;
    holds(
        &r.text,
        &[
            "Tests to run: 20 file(s) that use what changed, 55 one step further.\n  they import, render or call it (20):",
            "one step further: they use code that uses it (55):",
            "- src/page54.test.ts:L1 (through src/page.ts)",
        ],
    );
}

/// Few use the change itself, and no file is called widely used.
#[tokio::test]
async fn many_tests_one_step_further_do_not_make_a_file_widely_used() {
    let (p, _) = wide_change();
    for n in 9..70 {
        p.write(
            &format!("src/page{n}.test.ts"),
            "import { page } from \"./page\";\ntest(\"x\", () => page());\n",
        );
    }
    let asked = json!({"files": ["src/page.ts", "src/part0.ts", "src/part1.ts", "src/part3.ts"]});
    let r = p.call("graph_change_impact", asked).await;
    holds(
        &r.text,
        &[
            "Tests to run: 73 file(s) that use what changed, 0 one step further.\n  most come through: src/page.ts (70)\n",
        ],
    );
    p.write("src/shared/few.ts", "export const it_is = () => 1;\n");
    p.write(
        "src/page.ts",
        "import { it_is } from \"./shared/few\";\nexport const page = () => it_is();\n",
    );
    let asked =
        json!({"files": ["src/shared/few.ts", "src/part0.ts", "src/part1.ts", "src/part3.ts"]});
    let r = p.call("graph_change_impact", asked).await;
    holds(
        &r.text,
        &[
            "Tests to run: 3 file(s) that use what changed, 70 one step further.\n  \
             through the changed files: src/part0.ts (2); one test each through 1 changed file(s); no test uses 2 of the changed files\n  \
             not listed are the 70 one step further",
        ],
    );
}

/// The same for a language whose tests say their package, not a file.
#[tokio::test]
async fn which_file_brings_a_test_is_known_in_java_too() {
    let p = project();
    p.git_init();
    p.write(".gitignore", "graphify-out/\n");
    let files = ["Money", "Rare"].map(|n| format!("src/main/java/shop/{n}.java"));
    for (file, name) in files.iter().zip(["Money", "Rare"]) {
        p.write(file, &format!("package shop;\nclass {name} {{}}\n"));
    }
    for n in 0..61 {
        p.write(
            &format!("src/test/java/shop/A{n:02}Test.java"),
            &format!("package shop;\nclass A{n:02}Test {{\n  Money m;\n}}\n"),
        );
    }
    p.write(
        "src/test/java/shop/RareTest.java",
        "package shop;\nclass RareTest {\n  Rare r;\n  Money m;\n}\n",
    );
    p.graph(&json!({
        "nodes": [node("money", "Money", &files[0]), node("rare", "Rare", &files[1])],
        "links": [calls("rare", "money", &files[1], "L2")],
    }));
    let r = p.call("graph_change_impact", json!({"files": files})).await;
    holds(
        &r.text,
        &[
            "Tests to run: 62 file(s) that use what changed, 0 one step further.\n  \
             most come through: src/main/java/shop/Money.java (62)\n  \
             one test each through 1 other changed file(s)\n  \
             they import, render or call it, those of little used files first (62):\n    \
             - src/test/java/shop/RareTest.java:L3,L4\n    - src/test/java/shop/A00Test.java:L3\n",
        ],
    );
}
