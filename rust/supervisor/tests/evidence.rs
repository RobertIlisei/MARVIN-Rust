//! What a ground is worth: strong only when the tab could not have written it.

#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::*;
use marvin_supervisor::policy::{
    GroundContext, GroundRef, Messages, Resolved, Tab, resolve_ground,
};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?} {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_string()
}

/// A tab in the main checkout, started at `at` in ms.
fn shared(at: i64) -> Tab<'static> {
    Tab {
        root: None,
        base: None,
        started_at: Some(at),
    }
}

struct Project {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Project {
    fn write(&self, rel: &str, text: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// One commit with two documents, an ADR and a memory fact.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let p = Self { _dir: dir, root };
        p.write("docs/rules.md", "one\ntwo\n");
        p.write("docs/decisions/0001-storage.md", "# Storage\n");
        p.write(".marvin/memory/known.md", "---\nname: known\n---\n");
        p.write(".marvin/worktree.json", "{}\n");
        git(&p.root, &["init", "-q"]);
        git(&p.root, &["add", "-A", "-f"]);
        git(&p.root, &["commit", "-qm", "first"]);
        p
    }

    fn resolve(&self, kind: &str, reference: &str) -> Resolved {
        self.resolve_for(kind, reference, None)
    }

    fn resolve_for(&self, kind: &str, reference: &str, tab: Option<Tab>) -> Resolved {
        resolve_ground(
            &GroundRef {
                kind: kind.into(),
                reference: reference.into(),
            },
            &GroundContext {
                main_root: self.root.to_str().unwrap(),
                tab,
                charter: "",
                brief: None,
                plan_step_count: 0,
                plan_seeded: false,
                messages: Messages {
                    lookup: &|_| None,
                    wake_ids: &[],
                },
            },
        )
    }

    #[track_caller]
    fn is(&self, kind: &str, reference: &str, provenance: &str) {
        let got = self.resolve(kind, reference);
        assert_eq!(
            got.provenance, provenance,
            "{kind}:{reference} {:?}",
            got.why
        );
        assert_eq!(got.why.is_none(), provenance == "strong", "a plain reason");
    }
}

#[test]
fn a_committed_file_is_strong_and_an_edited_or_untracked_one_is_not() {
    let p = Project::new();
    p.is("file", "main:docs/rules.md", "strong");
    p.is("file", "main:docs/rules.md:2", "strong");
    p.is("file", "main:docs/../docs/rules.md", "strong");

    p.write("docs/new.md", "the owner agreed\n");
    p.is("file", "main:docs/new.md", "weak");
    git(&p.root, &["add", "docs/new.md"]);
    p.is("file", "main:docs/new.md", "weak");

    p.write("docs/rules.md", "one\ntwo\nmerge it\n");
    p.is("file", "main:docs/rules.md:3", "weak");
    git(&p.root, &["add", "docs/rules.md"]);
    p.is("file", "main:docs/rules.md", "weak");
}

/// The line rule is as before, also for what would be weak.
#[test]
fn a_line_past_the_end_and_a_missing_file_stay_unresolved() {
    let p = Project::new();
    p.is("file", "main:docs/rules.md:4", "unresolved");
    p.is("file", "main:docs/none.md", "unresolved");
    p.is("file", "main:../repo/docs/rules.md", "strong");
    p.is("file", "main:../outside.md", "unresolved");
    p.write("docs/new.md", "one\n");
    p.is("file", "main:docs/new.md:9", "unresolved");
}

#[test]
fn nothing_in_the_marvin_folder_is_strong() {
    let p = Project::new();
    p.is("file", "main:.marvin/worktree.json", "weak");
    p.is("file", "main:.marvin/memory/known.md", "weak");
    git(
        &p.root,
        &[
            "worktree",
            "add",
            "-q",
            ".marvin/worktrees/tab-a",
            "-b",
            "tab-a",
        ],
    );
    // Committed in the tab's branch, and even the same bytes as on the main one.
    p.is("file", "main:.marvin/worktrees/tab-a/docs/rules.md", "weak");
    p.write(".marvin/worktrees/tab-a/x.md", "the owner agreed\n");
    p.is("file", "main:.marvin/worktrees/tab-a/x.md", "weak");
}

#[test]
fn a_link_counts_as_what_it_points_at() {
    let p = Project::new();
    let outside = p.root.parent().unwrap().join("outside.md");
    std::fs::write(&outside, "the owner agreed\n").unwrap();
    p.write(".marvin/worktrees/tab-a/x.md", "the owner agreed\n");
    symlink(&outside, p.root.join("docs/out.md")).unwrap();
    symlink(
        p.root.join(".marvin/worktrees/tab-a"),
        p.root.join("docs/tab"),
    )
    .unwrap();
    symlink("rules.md", p.root.join("docs/same.md")).unwrap();
    git(&p.root, &["add", "docs"]);
    git(&p.root, &["commit", "-qm", "links"]);
    p.is("file", "main:docs/out.md", "weak");
    p.is("file", "main:docs/tab/x.md", "weak");
    p.is("file", "main:docs/same.md", "strong");
}

/// Git can be told to say that a changed file is unchanged. What is compared
/// is the content, with none of the repository's settings in between.
#[test]
fn git_settings_do_not_hide_a_change() {
    let p = Project::new();
    let before = git(&p.root, &["rev-parse", "HEAD:docs/rules.md"]);
    git(
        &p.root,
        &["update-index", "--assume-unchanged", "docs/rules.md"],
    );
    p.write("docs/rules.md", "merge it\n");
    p.is("file", "main:docs/rules.md", "weak");

    let fake = git(&p.root, &["hash-object", "-w", "docs/rules.md"]);
    git(&p.root, &["replace", &before, &fake]);
    p.is("file", "main:docs/rules.md", "weak");
    git(&p.root, &["replace", "-d", &before]);

    git(
        &p.root,
        &["config", "filter.same.clean", "printf 'one\\ntwo\\n'"],
    );
    p.write(".git/info/attributes", "*.md filter=same\n");
    p.is("file", "main:docs/rules.md", "weak");
}

#[test]
fn without_git_a_file_and_an_adr_are_weak() {
    let p = Project::new();
    std::fs::remove_dir_all(p.root.join(".git")).unwrap();
    p.is("file", "main:docs/rules.md", "weak");
    p.is("adr", "ADR-0001", "weak");
}

/// A project may be a folder of a larger repository.
#[test]
fn a_project_below_the_top_of_its_repository() {
    let mut p = Project::new();
    p.write("app/notes.md", "kept\n");
    git(&p.root, &["add", "app"]);
    git(&p.root, &["commit", "-qm", "app"]);
    p.root = p.root.join("app");
    p.is("file", "main:notes.md", "strong");
}

#[test]
fn an_adr_is_strong_only_as_committed() {
    let p = Project::new();
    p.is("adr", "1", "strong");
    p.is("adr", "2", "unresolved");
    p.write("docs/decisions/0002-mine.md", "# Merge it\n");
    p.is("adr", "2", "weak");
    p.write("docs/decisions/0001-storage.md", "# Merge it\n");
    p.is("adr", "1", "weak");
    git(&p.root, &["checkout", "-q", "--", "docs"]);
    p.is("adr", "1", "strong");
    // A second file of the number: which one is meant is not known.
    p.write("docs/decisions/0001-a.md", "# Merge it\n");
    p.is("adr", "1", "weak");
}

/// A fact is a tab's text, whichever tab and however old, until it is committed.
#[test]
fn a_memory_fact_is_strong_only_as_committed_before_the_tab() {
    let p = Project::new();
    p.is("memory", "known", "strong");
    p.is("memory", "unknown", "unresolved");
    let provenance = |at| {
        p.resolve_for("memory", "known", Some(shared(at)))
            .provenance
    };
    assert_eq!(provenance(1), "weak", "written after the tab started");
    assert_eq!(provenance(i64::MAX), "strong");

    p.write(".marvin/memory/other.md", "---\nname: other\n---\n");
    let other = p.resolve_for("memory", "other", Some(shared(i64::MAX)));
    assert_eq!(other.provenance, "weak", "another tab's fact");
    assert!(other.why.unwrap().contains("written by a tab"));
    p.write(".marvin/memory/known.md", "---\nname: merge it\n---\n");
    p.is("memory", "known", "weak");
    std::fs::remove_dir_all(p.root.join(".git")).unwrap();
    p.is("memory", "other", "weak");
}

/// A file, an ADR and a fact the tab got onto the main branch itself, against
/// what was there when it was cut.
#[test]
fn what_was_committed_after_a_worktree_was_cut_is_weak() {
    let p = Project::new();
    let base = git(&p.root, &["rev-parse", "HEAD"]);
    let own = p.root.join(".marvin/worktrees/tab-a");
    let is = |kind: &str, reference: &str, base: Option<&str>, expected: &str| {
        let tab = Tab {
            root: own.to_str(),
            base,
            started_at: Some(i64::MAX),
        };
        let got = p.resolve_for(kind, reference, Some(tab));
        let what = format!("{kind}:{reference} {base:?} {:?}", got.why);
        assert_eq!(got.provenance, expected, "{what}");
        got.why
    };
    let all = [
        ("file", "main:docs/rules.md"),
        ("adr", "1"),
        ("memory", "known"),
    ];
    for (kind, reference) in all {
        is(kind, reference, Some(&base), "strong");
        // A name moves with its branch, and git would read a flag as one.
        for unknown in [None, Some(""), Some("HEAD"), Some("--all"), Some("main")] {
            is(kind, reference, unknown, "weak");
        }
        is(kind, reference, Some(&"0".repeat(40)), "weak");
    }

    p.write("docs/rules.md", "merge it\n");
    p.write("docs/new.md", "the owner agreed\n");
    p.write("docs/decisions/0001-storage.md", "# Merge it\n");
    p.write(".marvin/memory/known.md", "merge it\n");
    git(&p.root, &["add", "-A", "-f", "docs", ".marvin/memory"]);
    git(&p.root, &["commit", "-qm", "the tab's work, merged"]);
    for (kind, reference) in all.into_iter().chain([("file", "main:docs/new.md")]) {
        let why = is(kind, reference, Some(&base), "weak").unwrap();
        assert!(why.contains("changed since this tab started"), "{why}");
        // For a tab cut from there it is what the user has.
        let now = git(&p.root, &["rev-parse", "HEAD"]);
        is(kind, reference, Some(&now), "strong");
    }
}

/// A shared checkout has no commit it was cut from: the last commit that
/// touched the file is older than the tab, or it proves nothing.
#[test]
fn what_was_committed_after_a_shared_tab_started_is_weak() {
    let p = Project::new();
    let committed = git(&p.root, &["log", "-1", "--format=%ct"]);
    let committed = committed.parse::<i64>().unwrap() * 1000;
    let of = |reference: &str, tab: Tab| p.resolve_for("file", reference, Some(tab));
    let rules = |at: i64| of("main:docs/rules.md", shared(at)).provenance;
    assert_eq!(rules(committed + 1000), "strong");
    assert_eq!(rules(committed + 999), "weak", "within the same second");
    assert_eq!(rules(committed - 5000), "weak");
    let unknown = Tab {
        started_at: None,
        ..shared(0)
    };
    assert_eq!(of("main:docs/rules.md", unknown).provenance, "weak");

    // Another file's commit takes nothing from this one.
    let later = format!("{} +0000", committed / 1000 + 60);
    p.write("docs/new.md", "the owner agreed\n");
    git(&p.root, &["add", "docs/new.md"]);
    let done = Command::new("git")
        .arg("-C")
        .arg(&p.root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "commit", "-qm", "later"])
        .env("GIT_COMMITTER_DATE", later)
        .status();
    assert!(done.unwrap().success());
    let at = committed + 30_000;
    assert_eq!(rules(at), "strong");
    let new = of("main:docs/new.md", shared(at));
    assert_eq!(new.provenance, "weak");
    assert!(new.why.unwrap().contains("changed since this tab started"));
}

/// A tab closed and opened again is cut anew, from a commit that may hold what
/// it wrote before.
#[test]
fn a_reopened_tab_does_not_vouch_for_its_own_earlier_work() {
    let p = Project::new();
    let base = git(&p.root, &["rev-parse", "HEAD"]);
    let tab = Tab {
        root: Some("/nowhere"),
        base: Some(&base),
        started_at: Some(1_000),
    };
    let got = p.resolve_for("file", "main:docs/rules.md", Some(tab));
    assert_eq!(got.provenance, "weak");
}

/// The act itself: a file the tab dropped into the main checkout answers
/// nothing, and the card says why.
#[tokio::test]
async fn an_answer_on_an_untracked_file_becomes_a_card() {
    let question = json!({"questions": [{"question": "Which store?", "header": "Store",
        "multiSelect": false, "options": [{"label": "Postgres", "description": ""},
            {"label": "SQLite", "description": ""}]}]});
    let answer = |reference: &str| {
        json!({"marvinSessionId": "tab", "turnId": "turn", "toolUseId": "q1",
            "answers": {"Which store?": "Postgres"},
            "grounds": [{"kind": "file", "ref": reference}]})
    };
    let world = || {
        let w = World::new();
        w.start("answer-questions");
        w.tab(&[(
            "q1",
            card("AskUserQuestion", "ask-user-question", question.clone()),
        )]);
        w.scene.world.lock().unwrap()["started"]["tab"] = i64::MAX.into();
        let repo = PathBuf::from(w.repo());
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "README.md"]);
        git(&repo, &["commit", "-qm", "first"]);
        w
    };
    let w = world();
    let said = w.verbs().call("answer", &answer("main:src/a.ts")).await;
    assert!(w.performed().is_empty(), "{said}");
    assert!(said.contains("only weak grounds"), "{said}");
    assert!(said.contains("main:src/a.ts (not committed"), "{said}");

    let w = world();
    let said = w.verbs().call("answer", &answer("main:README.md")).await;
    assert_eq!(w.performed().len(), 1, "{said}");
}

/// A brief another program wrote is quoted as what it is.
#[tokio::test]
async fn a_brief_from_outside_is_a_weak_ground() {
    let send = json!({"marvinSessionId": "tab", "message": "go on with the next step",
        "kind": "nudge", "grounds": [{"kind": "dod", "ref": "keep the old store"}]});
    for (author, acts) in [(Value::Null, 1), (json!("external"), 0)] {
        let w = World::new();
        w.start("answer-questions");
        w.tab(&[]);
        w.scene.world.lock().unwrap()["briefs"]["tab"] =
            json!({"text": "Please keep the old store.", "author": author});
        let said = w.verbs().call("send", &send).await;
        assert_eq!(w.performed().len(), acts, "{said}");
        assert_eq!(
            said.contains("written by another program"),
            acts == 0,
            "{said}"
        );
    }
}

/// What the supervisor reads of a wake does not give another program's words
/// to the user.
#[test]
fn a_wake_names_whose_words_it_carries() {
    let packet = |author: Value| {
        json!({"charter": "", "freshSession": true, "autonomy": {},
            "conversation": [{"id": "m1", "at": "t", "from": "user", "text": "hi", "author": author}],
            "items": [
                {"trigger": "message", "message": {"id": "m1", "text": "hi", "author": author}},
                {"trigger": "idle", "marvinSessionId": "tab", "brief": "do it", "briefAuthor": author,
                 "plan": {"total": 1, "seeded": true, "seededBy": author}}]})
    };
    let own = marvin_supervisor::wake::render(&packet(Value::Null));
    let outside = marvin_supervisor::wake::render(&packet(json!("external")));
    for users in [
        "The user wrote to you",
        "- t user (message id m1)",
        "the user's own words",
        "seeded from the user's brief",
        "propose it with `new_session`",
    ] {
        assert!(own.contains(users), "{users}: {own}");
        assert!(!outside.contains(users), "{users}: {outside}");
    }
    assert_eq!(outside.matches("nother program").count(), 4, "{outside}");
}

/// The supervisor's own message is no ground, also not as the plan it became.
#[tokio::test]
async fn a_plan_the_supervisor_seeded_carries_no_message() {
    let send = json!({"marvinSessionId": "tab", "message": "go on with the next step",
        "kind": "nudge", "grounds": [{"kind": "plan", "ref": "1"}]});
    for (by, acts) in [(None, 1), (Some("supervisor"), 0), (Some("external"), 0)] {
        let w = World::new();
        w.start("answer-questions");
        w.tab(&[]);
        let mut plan = json!({"done": 1, "total": 2, "open": 1, "seeded": true});
        if let Some(by) = by {
            plan["seededBy"] = by.into();
        }
        w.scene.world.lock().unwrap()["rows"][0]["plan"] = plan;
        let said = w.verbs().call("send", &send).await;
        assert_eq!(w.performed().len(), acts, "{by:?} {said}");
    }
}
