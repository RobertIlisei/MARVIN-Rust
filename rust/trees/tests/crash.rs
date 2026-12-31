//! A process killed at every step of a creation: after the next sweep the tree
//! is whole and recorded, or nothing of it is left, and nothing else moved.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

use common::*;
use marvin_base::paths::DataDir;
use marvin_trees::worktrees::{SessionInput, list_worktrees, text};

const CHILD: &str = "MARVIN_TREES_CRASH";

struct Setup {
    repo: Repo,
    _outside: tempfile::TempDir,
    theirs: String,
    dirty: String,
}

/// A project with things of the user's that no creation may touch.
async fn project(clone: bool) -> Setup {
    let repo = Repo::new();
    repo.commit("src/a.ts", "a\n");
    repo.commit("docs/design/one.png", "1\n");
    if !clone {
        repo.git(&["config", "core.autocrlf", "input"]);
    }
    let (_outside, parent) = temp();
    let theirs = format!("{parent}/theirs");
    repo.git(&["worktree", "add", "-q", "-b", "precious", &theirs]);
    write(&theirs, "unsaved.txt", "the user's\n");
    let other = repo.tab("other", Some("other")).await;
    let dirty = text(&other, "path").to_string();
    write(&dirty, "work.txt", "unsaved\n");
    Setup {
        repo,
        _outside,
        theirs,
        dirty,
    }
}

/// The half of the test that dies: it runs in a process of its own.
#[tokio::test]
async fn child() {
    let Ok(said) = std::env::var(CHILD) else {
        return;
    };
    let mut parts = said.split('\n');
    let mut next = || parts.next().unwrap().to_string();
    let (step, kind, dir, data) = (next(), next(), next(), next());
    let world = std::sync::Arc::new(Fake::default());
    *world.die_at.lock().unwrap() = Some(step.clone());
    let home = format!("{data}/../home");
    let trees = marvin_trees::Trees::new(
        DataDir(data.into()),
        environment(&home),
        world,
        Default::default(),
    );
    let failing: Option<marvin_trees::worktrees::Prepare<'_>> = (step == "rollback").then(|| {
        Box::new(|_| -> marvin_trees::BoxFuture<'_, Result<(), String>> {
            Box::pin(async { Err("no".to_string()) })
        }) as _
    });
    let made = if kind == "again" {
        let tree = marvin_trees::worktrees::list_worktrees(&dir)
            .into_iter()
            .find(|w| text(w, "sessionId") == "again")
            .unwrap();
        let tree = serde_json::Value::Object(tree);
        trees
            .check_out_prepared_again(&dir, "again", &tree)
            .await
            .map(|made| made.record)
    } else if kind == "implementer" {
        trees.create_worktree(&dir, "new one").await
    } else {
        let input = SessionInput {
            session_id: "new",
            title: Some("new one"),
            sparse_exclude: if kind == "sparse" {
                vec!["docs/design".into()]
            } else {
                Vec::new()
            },
            prepare: failing,
            ..SessionInput::default()
        };
        trees.create_session_worktree(&dir, input).await
    };
    panic!("the creation ended: {made:?}");
}

fn die(setup: &Setup, step: &str, kind: &str) {
    let said = [step, kind, &setup.repo.dir, &setup.repo.data].join("\n");
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture"])
        .env(CHILD, said)
        .output()
        .unwrap();
    let died = std::os::unix::process::ExitStatusExt::signal(&out.status);
    assert_eq!(
        died,
        Some(6),
        "{step} {kind}: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

async fn check(setup: &Setup, step: &str, kind: &str) {
    let repo = &setup.repo;
    repo.reconcile(&repo.dir, later()).await.unwrap();
    repo.sweep(&repo.dir, js_now()).await.unwrap();
    let name = if kind == "implementer" {
        "new-one"
    } else {
        "tab-new-one"
    };
    let tree = repo.path(&format!(".marvin/worktrees/{name}"));
    let branch = if kind == "implementer" {
        "marvin/new-one"
    } else {
        "marvin/tab/new-one"
    };
    let at = format!("{step} {kind}");
    let recorded = list_worktrees(&repo.dir)
        .iter()
        .any(|w| text(w, "slug") == "new-one");
    // A record of a session is written last: after it, the tree is whole.
    let kept = step == "after-record" && kind != "implementer";
    assert_eq!(recorded, kept, "{at}");
    assert_eq!(exists(&tree), kept, "{at}");
    assert_eq!(
        !repo.git(&["branch", "--list", branch]).is_empty(),
        kept,
        "{at}"
    );
    assert_eq!(
        repo.git(&["worktree", "list", "--porcelain"])
            .contains(&format!("/{name}\n")),
        kept,
        "{at}"
    );
    if kept {
        assert_eq!(git_in(&tree, &["status", "--porcelain"]), "", "{at}");
        assert!(exists(format!("{tree}/src/a.ts")), "{at}");
    }
    let left: Vec<String> = fs::read_dir(repo.path(".marvin/worktrees"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".creating-"))
        .collect();
    assert!(left.is_empty(), "{at} {left:?}");
    assert_eq!(read(&setup.theirs, "unsaved.txt"), "the user's\n", "{at}");
    assert_eq!(read(&setup.dirty, "work.txt"), "unsaved\n", "{at}");
    assert!(
        !repo.git(&["branch", "--list", "precious"]).is_empty(),
        "{at}"
    );
    assert!(
        !repo
            .git(&["branch", "--list", "marvin/tab/other"])
            .is_empty(),
        "{at}"
    );
    assert!(Path::new(&repo.path("src/a.ts")).exists(), "{at}");
    // The name is free again.
    if !kept {
        let again = repo
            .create_session_worktree(
                &repo.dir,
                SessionInput {
                    session_id: "new",
                    title: Some("new one"),
                    ..SessionInput::default()
                },
            )
            .await
            .unwrap();
        assert!(exists(format!("{}/src/a.ts", text(&again, "path"))), "{at}");
    }
}

fn js_now() -> i64 {
    marvin_base::js::now_ms()
}

async fn run(kind: &str, clone: bool, steps: &[&str]) {
    for step in steps {
        let setup = project(clone).await;
        die(&setup, step, kind);
        check(&setup, step, kind).await;
    }
}

#[tokio::test]
async fn a_cloned_tab() {
    let populate = if cfg!(target_os = "macos") {
        "after-populate"
    } else {
        "after-add"
    };
    run(
        "tab",
        true,
        &[
            "before-marker",
            "after-marker",
            "after-add",
            populate,
            "after-checkout",
            "after-prepare",
            "before-record",
            "after-record",
            "rollback",
        ],
    )
    .await;
}

#[tokio::test]
async fn a_tab_git_checks_out() {
    run(
        "tab",
        false,
        &["after-add", "after-checkout", "before-record"],
    )
    .await;
}

#[tokio::test]
async fn a_sparse_tab() {
    run(
        "sparse",
        false,
        &[
            "after-add",
            "after-sparse",
            "after-checkout",
            "before-record",
        ],
    )
    .await;
}

#[tokio::test]
async fn an_implementers_tree() {
    run(
        "implementer",
        true,
        &["after-marker", "after-add", "before-record", "after-record"],
    )
    .await;
}

/// A closed tab whose folder went, and an engine that died while it checked
/// the tab's branch out again.
async fn cut_off(step: &str) -> (Setup, String) {
    let setup = project(true).await;
    let repo = &setup.repo;
    repo.commit(".gitignore", "*.local\n.marvin/\n");
    let rec = repo.tab("again", Some("again")).await;
    let path = text(&rec, "path").to_string();
    commit_in(&path, "work.ts", "mine\n");
    repo.close("again");
    fs::remove_dir_all(&path).unwrap();
    die(&setup, step, "again");
    assert!(marked(repo) && exists(&path));
    (setup, path)
}

fn marked(repo: &Repo) -> bool {
    let names = fs::read_dir(repo.path(".marvin/worktrees")).unwrap();
    let mut names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
    names.any(|n| n.starts_with(".creating-"))
}

/// What the folder of a closed tab holds after it was checked out again is the
/// user's, also when the engine died before it said that the checkout is done.
#[tokio::test]
async fn work_in_a_tab_that_was_checked_out_again_stays() {
    type Work = (&'static str, fn(&Repo, &str));
    let all: [Work; 8] = [
        ("an open tab", |repo, _| {
            repo.reopen_session_record(&repo.dir, "again").unwrap();
        }),
        ("a new file", |_, path| write(path, "draft.ts", "new\n")),
        ("a changed file", |_, path| write(path, "work.ts", "more\n")),
        ("a deleted file", |_, path| {
            fs::remove_file(format!("{path}/work.ts")).unwrap();
        }),
        ("an ignored file", |_, path| {
            write(path, "db.local", "rows\n")
        }),
        ("a commit on no branch", |_, path| {
            git_in(path, &["checkout", "-q", "--detach"]);
            commit_in(path, "loose.ts", "loose\n");
        }),
        ("a git that cannot say", |_, path| {
            let git = read(path, ".git").replace("gitdir: ", "");
            fs::write(format!("{}/index", git.trim()), "no index").unwrap();
        }),
        ("a file in a half-made checkout", |_, path| {
            half_made(path);
            write(path, "draft.ts", "new\n");
        }),
    ];
    for (what, work) in all {
        let (setup, path) = cut_off("after-record").await;
        let repo = &setup.repo;
        work(repo, &path);
        let before = seen_in(&path);
        repo.sweep(&repo.dir, js_now()).await.unwrap();
        assert!(exists(&path), "{what}");
        assert_eq!(seen_in(&path), before, "{what}");
        assert!(!marked(repo), "{what}");
    }
}

fn seen_in(path: &str) -> Vec<(String, String)> {
    let files = fs::read_dir(path).unwrap().map(|e| e.unwrap().path());
    let files = files.filter(|p| p.is_file());
    let mut all: Vec<_> = files
        .map(|p| {
            let text = fs::read_to_string(&p).unwrap();
            (p.display().to_string(), text)
        })
        .collect();
    all.sort();
    all
}

/// As git leaves it when it is killed while it writes the files: no index, its
/// own lock on the tree, and not every file.
fn half_made(path: &str) {
    let admin = read(path, ".git").replace("gitdir: ", "");
    let admin = admin.trim();
    fs::rename(format!("{admin}/index"), format!("{admin}/index.lock")).unwrap();
    fs::write(format!("{admin}/locked"), "initializing").unwrap();
    fs::remove_file(format!("{path}/work.ts")).unwrap();
}

/// One that nobody worked in goes, and the tab can be opened again.
#[tokio::test]
async fn a_half_made_checkout_nobody_used_goes() {
    for bare in [false, true] {
        let (setup, path) = cut_off("after-record").await;
        let repo = &setup.repo;
        half_made(&path);
        if bare {
            for entry in fs::read_dir(&path).unwrap() {
                let file = entry.unwrap().path();
                if file.is_dir() {
                    fs::remove_dir_all(file).unwrap();
                } else if !file.ends_with(".git") {
                    fs::remove_file(file).unwrap();
                }
            }
        }
        repo.sweep(&repo.dir, js_now()).await.unwrap();
        assert!(!exists(&path) && !marked(repo), "{bare}");
        assert!(!repo.git(&["worktree", "list"]).contains(&path), "{bare}");
        let rec = list_worktrees(&repo.dir);
        let rec = rec.iter().find(|w| text(w, "path") == path).unwrap();
        let tree = serde_json::Value::Object(rec.clone());
        repo.check_out_prepared_again(&repo.dir, "again", &tree)
            .await
            .unwrap();
        assert_eq!(read(&path, "work.ts"), "mine\n", "{bare}");
    }
}

/// A half-made checkout would be taken for the tab's own: it goes, and the
/// branch with the tab's work stays.
#[tokio::test]
async fn a_closed_tabs_own_branch() {
    for step in ["after-marker", "after-add", "before-record", "after-record"] {
        let setup = project(true).await;
        let repo = &setup.repo;
        let rec = repo.tab("again", Some("again")).await;
        let (path, branch) = (text(&rec, "path").to_string(), text(&rec, "branch"));
        commit_in(&path, "work.ts", "mine\n");
        repo.close("again");
        std::fs::remove_dir_all(&path).unwrap();
        let tip = repo.git(&["rev-parse", branch]);
        die(&setup, step, "again");
        repo.recover_interrupted(&repo.dir).await;
        assert!(!exists(&path), "{step}");
        assert_eq!(repo.git(&["rev-parse", branch]), tip, "{step}");
        assert_eq!(repo.state_of(&rec).await, "ready", "{step}");
        let left: Vec<_> = std::fs::read_dir(repo.path(".marvin/worktrees"))
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|n| n.starts_with(".creating-"))
            .collect();
        assert!(left.is_empty(), "{step}: {left:?}");
        repo.check_out_prepared_again(&repo.dir, "again", &serde_json::Value::Object(rec.clone()))
            .await
            .unwrap();
        assert_eq!(read(&path, "work.ts"), "mine\n", "{step}");
    }
}
