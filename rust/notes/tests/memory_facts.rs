//! ADR-0157: what a fact carries, how it is found, and when to check it.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::process::Command;

use marvin_notes::facts::{self, Fact};
use marvin_notes::tools::ToolSet as _;
use marvin_notes::tools::memory::MemoryTools;
use serde_json::{Value, json};

struct World(tempfile::TempDir);

impl World {
    fn new() -> World {
        World(tempfile::tempdir().unwrap())
    }
    fn root(&self) -> &Path {
        self.0.path()
    }
    fn write(&self, rel: &str, text: &str) {
        let path = self.root().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root().join(rel)).unwrap()
    }
    fn call(&self, tool: &str, args: Value) -> (bool, String) {
        let tools = MemoryTools {
            work_dir: self.root().to_path_buf(),
        };
        let out = tools.call(tool, &args);
        let text = out.content[0]["text"].as_str().unwrap().to_string();
        (!out.is_error, text)
    }
    fn remember(&self, args: Value) -> String {
        let (ok, text) = self.call("remember", args);
        assert!(ok, "{text}");
        text
    }
    fn recall(&self, query: &str) -> String {
        self.call("recall", json!({ "query": query })).1
    }
    fn git(&self, args: &[&str], day: &str) {
        let run = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", day)
            .env("GIT_COMMITTER_DATE", day)
            .current_dir(self.root())
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
    }
}

/// The names in the order of the answer.
fn found(answer: &str) -> Vec<&str> {
    answer
        .lines()
        .filter_map(|l| l.strip_prefix("- ")?.split(" \u{2014} ").next())
        .collect()
}

const WHAT: &str = "The pool was raised from 10 to 50 connections; the database refused new ones after a minute and every request failed.";

fn tried(name: &str) -> Value {
    json!({"name": name, "hook": "A larger pool made it worse", "body": WHAT,
        "type": "tried", "outcome": "did-not-work", "tried_for": "slow start of the service"})
}

#[test]
fn a_fact_has_a_date_and_may_have_a_source() {
    let w = World::new();
    w.write("src/pool.ts", "export const size = 10;\n");
    w.remember(
        json!({"name": "Pool size", "hook": "src/pool.ts must stay at 10",
        "source": "docs/decisions/0009-pool.md"}),
    );
    let file = w.read(".marvin/memory/pool-size.md");
    assert!(
        file.contains("\ntype: project\nsource: docs/decisions/0009-pool.md\ndate: 2"),
        "{file}"
    );
    assert!(file.contains("\nfiles: src/pool.ts\n---\n\n"), "{file}");
    let answer = w.recall("pool");
    assert!(
        answer.contains("source: docs/decisions/0009-pool.md"),
        "{answer}"
    );
    let long = "x".repeat(201);
    let (ok, why) = w.call(
        "remember",
        json!({"name": "a", "hook": "b", "source": long}),
    );
    assert!(!ok && why.contains("source is 201 chars"), "{why}");
}

#[test]
fn a_fact_without_the_new_fields_is_as_good_as_before() {
    let w = World::new();
    let old = "---\nname: Port\ndescription: The service listens on 8080\ntype: project\n---\n\nIt does.\n";
    w.write(".marvin/memory/port.md", old);
    let answer = w.recall("8080");
    assert_eq!(found(&answer), ["Port"]);
    assert!(!answer.contains("Check again"), "{answer}");
    w.remember(json!({"name": "Another", "hook": "Something else"}));
    assert_eq!(w.read(".marvin/memory/port.md"), old);
    assert!(
        w.read(".marvin/memory.md")
            .contains("- [[memory/port|Port]] \u{2014} The service listens on 8080\n")
    );
}

#[test]
fn a_tried_approach_says_how_it_ended() {
    let w = World::new();
    for missing in ["outcome", "tried_for"] {
        let mut args = tried("Larger pool");
        args.as_object_mut().unwrap().remove(missing);
        let (ok, why) = w.call("remember", args);
        assert!(!ok && why.contains("needs `outcome`"), "{why}");
    }
    let mut thin = tried("Larger pool");
    thin["body"] = "Did not help.".into();
    assert!(
        w.call("remember", thin)
            .1
            .contains("what was done and what happened")
    );
    let (ok, why) = w.call(
        "remember",
        json!({"name": "a", "hook": "b", "outcome": "worked"}),
    );
    assert!(!ok && why.contains("belong to type `tried`"), "{why}");
    w.remember(tried("Larger pool"));
    let answer = w.recall("slow start");
    assert!(
        answer.contains("tried, it did not work, for: slow start of the service"),
        "{answer}"
    );
}

#[test]
fn tried_approaches_do_not_become_a_log() {
    let w = World::new();
    for n in 0..40 {
        w.remember(tried(&format!("Way {n}")));
    }
    let (ok, why) = w.call("remember", tried("Way 40"));
    assert!(!ok && why.contains("already holds 40"), "{why}");
    // A second attempt replaces the first, and an ordinary fact is not held up.
    w.remember(tried("Way 7"));
    w.remember(json!({"name": "Fact", "hook": "An invariant"}));
    // The old refusals hold for it too.
    let mut status = tried("Way 8");
    status["body"] = format!("{WHAT} 12/12 tests passing.").into();
    assert!(w.call("remember", status).1.contains("activity/status"));
}

#[test]
fn what_is_replaced_is_kept_and_not_found() {
    let w = World::new();
    for n in 1..=8 {
        w.remember(json!({"name": "Limit", "hook": format!("The limit is number{n}")}));
    }
    // The same text again is no replacement.
    w.remember(json!({"name": "Limit", "hook": "The limit is number8"}));
    let kept = w.read(".marvin/memory/history/limit.md");
    let versions: Vec<&str> = kept.split("<!-- marvin:replaced -->").collect();
    assert_eq!(versions.len(), 5);
    assert!(
        versions[0].contains("number7") && versions[4].contains("number3"),
        "{kept}"
    );
    assert!(!w.read(".marvin/memory.md").contains("history"));
    assert_eq!(found(&w.recall("number3")), Vec::<&str>::new());
    assert!(
        w.recall("nothing-of-the-kind")
            .contains("(searched 1 fact)")
    );
}

#[test]
fn a_fact_about_a_file_that_is_gone_or_rewritten_is_marked() {
    let w = World::new();
    let lines = |from: usize| {
        (from..from + 40)
            .map(|n| format!("line {n}\n"))
            .collect::<String>()
    };
    for f in ["kept", "rewritten", "gone"] {
        w.write(&format!("src/{f}.ts"), &lines(0));
    }
    w.git(&["init", "-q"], "2026-01-01T10:00:00Z");
    w.git(&["add", "-A"], "2026-01-01T10:00:00Z");
    w.git(&["commit", "-qm", "one"], "2026-01-01T10:00:00Z");
    for f in ["kept", "rewritten", "gone"] {
        w.remember(json!({"name": f, "hook": format!("src/{f}.ts holds a rule")}));
        let path = format!(".marvin/memory/{f}.md");
        let text = w.read(&path);
        let at = text.find("date: ").unwrap();
        w.write(&path, &text.replace(&text[at..at + 16], "date: 2026-01-02"));
    }
    w.write("src/kept.ts", &format!("{}one more\n", lines(0)));
    w.write("src/rewritten.ts", &lines(100));
    fs::remove_file(w.root().join("src/gone.ts")).unwrap();
    w.git(&["add", "src"], "2026-02-01T10:00:00Z");
    w.git(&["commit", "-qm", "two"], "2026-02-01T10:00:00Z");
    let answer = w.recall("rule");
    let marked: Vec<&str> = answer
        .lines()
        .filter(|l| l.contains("Check again"))
        .collect();
    assert_eq!(marked.len(), 2, "{answer}");
    assert!(answer.contains("`src/gone.ts` is gone"), "{answer}");
    assert!(
        answer.contains("`src/rewritten.ts` has changed a lot since 2026-01-02"),
        "{answer}"
    );
    w.remember(json!({"name": "other", "hook": "Something"}));
    let index = w.read(".marvin/memory.md");
    assert_eq!(
        index
            .matches("(check again: `src/gone.ts` is gone)")
            .count(),
        1,
        "{index}"
    );
}

/// The files of a fact are read from the repository: they stay in it.
#[test]
fn a_fact_cannot_point_out_of_the_project() {
    let w = World::new();
    let fact = Fact {
        files: vec!["../outside.txt".into(), "/etc/hosts-that-is-gone".into()],
        date: Some("2026-01-01; rm".into()),
        ..Fact::default()
    };
    assert_eq!(facts::check_again(w.root(), &fact, None), None);
    let changed = facts::git_changes(w.root(), facts::GIT_PATIENCE);
    assert_eq!(changed("a", "--output=x"), None);
    assert!(facts::files_named(w.root(), &["see ../../etc/hosts and /etc/hosts"]).is_empty());
    // A link that never ends is not read.
    w.write(
        ".marvin/memory/a.md",
        "---\nname: A\ndescription: b\n---\n\nb\n",
    );
    std::os::unix::fs::symlink("/dev/zero", w.root().join(".marvin/memory/z.md")).unwrap();
    assert_eq!(facts::read(w.root()).unwrap().len(), 1);
}

// ---- search ---------------------------------------------------------------------

/// A fact file comes with the repository and can name anything any number of
/// times. Every name costs a run of git.
#[test]
fn a_fact_is_held_to_a_few_files() {
    let w = World::new();
    w.write("README.md", "one\n");
    let files = vec!["README.md"; 5000].join(", ");
    let text = format!("---\nname: a\ndate: 2026-01-02\nfiles: {files}\n---\n\nREADME.md\n");
    let asked = std::cell::Cell::new(0);
    let changed = |_: &str, _: &str| {
        asked.set(asked.get() + 1);
        Some(0)
    };
    let fact = Fact::parse("a", &text);
    assert_eq!(facts::check_again(w.root(), &fact, Some(&changed)), None);
    assert!(asked.get() <= 8, "{}", asked.get());

    // One time limit for all of them together.
    w.git(&["init", "-q"], "2026-01-01T10:00:00Z");
    w.git(&["add", "-A"], "2026-01-01T10:00:00Z");
    w.git(&["commit", "-qm", "one"], "2026-01-01T10:00:00Z");
    let ask = |patience| facts::git_changes(w.root(), patience)("README.md", "2025-01-01");
    assert_eq!(ask(facts::GIT_PATIENCE), Some(1));
    assert_eq!(ask(std::time::Duration::ZERO), None);
}

/// The repository can ship a link in place of the memory folder, of a fact, of
/// the replaced texts or of the index.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link_out_of_the_project() {
    let told =
        |body: &str| json!({"name": "a", "hook": "The queue is drained at night.", "body": body});
    for link in [
        "memory",
        "memory/history",
        "memory/history/a.md",
        "memory/a.md",
        "memory.md",
    ] {
        let (w, outside) = (World::new(), World::new());
        let fact = "---\nname: a\ndescription: old\n---\n\nold text\n";
        outside.write("kept/a.md", fact);
        let target = match link.ends_with(".md") {
            true => outside.root().join("kept/a.md"),
            false => outside.root().join("kept"),
        };
        if link != "memory" && link != "memory/a.md" {
            w.write(".marvin/memory/a.md", fact);
        }
        let at = w.root().join(".marvin").join(link);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &at).unwrap();
        let (ok, said) = w.call("remember", told("new text"));
        assert!(!ok && said.contains("link"), "{link}: {said}");
        assert_eq!(outside.read("kept/a.md"), fact, "{link}");
        let all = fs::read_dir(outside.root().join("kept")).unwrap().count();
        assert_eq!(all, 1, "{link}");
    }
    // A link that stays in the project is the user's own order.
    let w = World::new();
    fs::create_dir_all(w.root().join("notes")).unwrap();
    fs::create_dir_all(w.root().join(".marvin")).unwrap();
    std::os::unix::fs::symlink(w.root().join("notes"), w.root().join(".marvin/memory")).unwrap();
    w.remember(told("new text"));
    assert!(w.read("notes/a.md").contains("new text"));
}

fn fact(name: &str, hook: &str, body: &str) -> Fact {
    Fact {
        slug: name.to_lowercase().replace(' ', "-"),
        name: name.into(),
        hook: hook.into(),
        body: body.into(),
        ..Fact::default()
    }
}

fn names(found: Vec<&Fact>) -> Vec<&str> {
    found.into_iter().map(|f| f.name.as_str()).collect()
}

#[test]
fn a_rare_word_and_a_word_in_the_name_count_more() {
    let mut all: Vec<Fact> = (0..12)
        .map(|n| fact(&format!("Service {n}"), "The service has a queue", ""))
        .collect();
    all.push(fact(
        "Retries",
        "The service gives up",
        "after three attempts of the queue",
    ));
    all.push(fact("Attempts", "How often it tries", ""));
    assert_eq!(
        names(facts::search(&all, "service attempts"))[..2],
        ["Attempts", "Retries"]
    );
    assert_eq!(names(facts::search(&all, "elephant")), Vec::<&str>::new());
}

#[test]
fn endings_and_parts_of_names_are_found() {
    let all = [
        fact("Caching", "Pages are cached for an hour", ""),
        fact("Tokens", "refreshSessionToken runs twice", ""),
        fact("Rows", "batch_insert_rows needs a transaction", ""),
    ];
    for (query, name) in [
        ("cache", "Caching"),
        ("caches", "Caching"),
        ("session token", "Tokens"),
        ("refreshSessionToken", "Tokens"),
        ("inserting", "Rows"),
        // A piece of a word, as before.
        ("transact", "Rows"),
    ] {
        assert_eq!(
            names(facts::search(&all, query)).first(),
            Some(&name),
            "{query}"
        );
    }
}

#[test]
fn a_fact_is_about_the_files_it_names() {
    let all = [
        fact("Login", "src/auth/login.ts must not log the address", ""),
        fact("Folder", "Everything in src/auth/ is reviewed", ""),
        fact("Bare", "seedPrices.ts runs only once", ""),
        fact("Common", "Every index.ts only exports", ""),
        fact(
            "Prose",
            "The login of the auth service is slow and/or late",
            "",
        ),
    ];
    let about = |rel: &str, folders| names(facts::about_file(&all, rel, folders));
    assert_eq!(about("src/auth/login.ts", false), ["Login"]);
    assert_eq!(about("src/auth/login.ts", true), ["Login", "Folder"]);
    assert_eq!(about("tools/seedPrices.ts", false), ["Bare"]);
    assert_eq!(about("src/auth/index.ts", false), Vec::<&str>::new());
    assert_eq!(about("src/other/login.tsx", true), Vec::<&str>::new());
    assert_eq!(about("lib/src/author/a.ts", true), Vec::<&str>::new());
}

#[test]
fn a_failure_finds_the_fact_that_explains_it() {
    let all = [
        fact(
            "Containers",
            "The container daemon must run before the suite",
            "",
        ),
        fact("Seed", "seedPrices.ts needs the exchange table", ""),
        fact("Clock", "advanceClock() must be reset after a case", ""),
        fact("Style", "Use two spaces in the test files", ""),
    ];
    let about = |said: &str| names(facts::about_failure(&all, said));
    assert_eq!(
        about("make suite\nCannot connect to the container daemon at unix:///run/x.sock"),
        ["Containers"]
    );
    assert_eq!(
        about("node run\nError at /home/x/tools/seedPrices.ts:14:3"),
        ["Seed"]
    );
    assert_eq!(
        about("npm test\nTypeError: advanceClock is not a function"),
        ["Clock"]
    );
    for said in [
        "npm test\n3 tests failed, expected true, received false",
        "ls nowhere\nNo such file or directory",
        "",
    ] {
        assert_eq!(about(said), Vec::<&str>::new(), "{said}");
    }
}

/// What `change` answers while the file cannot be read; it is there as before.
fn unreadable<T>(file: &std::path::Path, change: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let allow = |mode| std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
    let before = std::fs::read(file).unwrap();
    allow(0o000).unwrap();
    let answer = change();
    allow(0o600).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before, "{}", file.display());
    answer
}

#[test]
fn a_fact_that_cannot_be_read_is_never_replaced() {
    let w = World::new();
    w.remember(json!({"name": "port", "hook": "The port is fixed.", "body": "It is 4100."}));
    let again = json!({"name": "port", "hook": "The port is free.", "body": "Any."});
    let file = w.root().join(".marvin/memory/port.md");
    let (ok, said) = unreadable(&file, || w.call("remember", again.clone()));
    assert!(!ok && said.contains("port.md cannot be read"), "{said}");
    // The texts that were replaced before are kept as well.
    w.remember(again);
    let history = w.root().join(".marvin/memory/history/port.md");
    let third = json!({"name": "port", "hook": "The port is 5.", "body": "Five."});
    let (ok, said) = unreadable(&history, || w.call("remember", third));
    assert!(!ok && said.contains("cannot be read"), "{said}");
    assert!(w.read(".marvin/memory/port.md").contains("Any."));
}
