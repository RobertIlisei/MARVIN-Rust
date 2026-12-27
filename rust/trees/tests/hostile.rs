//! Names, links and records a repository or a hurried hand could bring: no
//! delete leaves the place MARVIN owns, and nothing is read that is not a file.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::time::Duration;

use common::*;
use marvin_base::paths::DataDir;
use marvin_trees::checkpoints::Key;
use marvin_trees::rewind::Tab;
use marvin_trees::setup::{SetupConfig, read_setup_config};
use marvin_trees::worktrees::{Record, list_worktrees, text};
use serde_json::{Value, json};

/// A folder of the user's beside the project.
fn precious() -> (tempfile::TempDir, String) {
    let (root, dir) = temp();
    write(&dir, "keep/notes.txt", "mine\n");
    (root, dir)
}

fn kept(dir: &str) {
    assert_eq!(read(dir, "keep/notes.txt"), "mine\n");
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn everything(repo: &Repo) {
    repo.reconcile(&repo.dir, later()).await.unwrap();
    repo.sweep(&repo.dir, later()).await.unwrap();
    settle().await;
}

fn record(slug: &str, path: &str, branch: &str) -> Value {
    json!({"slug": slug, "path": path, "branch": branch, "base": "", "task": "t",
        "createdAt": "2000-01-01T00:00:00.000Z", "finishedAt": "2000-01-01T00:00:00.000Z"})
}

fn registry(repo: &Repo, records: Value) {
    write(
        &repo.dir,
        ".marvin/worktrees.json",
        &json!({ "worktrees": records }).to_string(),
    );
}

#[tokio::test]
async fn a_linked_worktrees_folder_is_not_swept() {
    for linked in [".marvin/worktrees", ".marvin"] {
        let repo = Repo::new();
        let (_root, outside) = precious();
        let target = if linked == ".marvin" {
            write(&outside, "worktrees/theirs/file", "x\n");
            fs::create_dir_all(repo.dir.clone()).unwrap();
            outside.clone()
        } else {
            fs::create_dir_all(repo.path(".marvin")).unwrap();
            outside.clone()
        };
        symlink(&target, repo.path(linked)).unwrap();
        everything(&repo).await;
        kept(&outside);
        if linked == ".marvin" {
            assert_eq!(read(&outside, "worktrees/theirs/file"), "x\n");
        }
    }
}

#[tokio::test]
async fn a_marker_named_with_dots_takes_nothing() {
    let repo = Repo::new();
    write(&repo.dir, ".marvin/memory.md", "facts\n");
    write(&repo.dir, ".marvin/worktrees/leftover.txt", "x\n");
    for name in [
        ".creating-...json",
        ".creating-..json",
        ".creating-.json",
        ".creating-.trash-x.json",
    ] {
        write(
            &repo.dir,
            &format!(".marvin/worktrees/{name}"),
            r#"{"pid": 999999}"#,
        );
    }
    everything(&repo).await;
    assert_eq!(read(&repo.dir, ".marvin/memory.md"), "facts\n");
    assert_eq!(read(&repo.dir, ".marvin/worktrees/leftover.txt"), "x\n");
    assert!(exists(repo.path("README.md")));
}

#[tokio::test]
async fn a_record_that_names_a_path_elsewhere_removes_nothing_there() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    let theirs = format!("{outside}/tree");
    repo.git(&["worktree", "add", "-q", "-b", "marvin/theirs", &theirs]);
    write(&theirs, "unsaved.txt", "x\n");
    repo.git(&["branch", "marvin/empty"]);
    write(&repo.dir, ".marvin/memory.md", "facts\n");
    let dots = repo.path(".marvin/worktrees/../..");
    let up = repo.path(".marvin/worktrees/..");
    registry(
        &repo,
        json!([
            record("theirs", &theirs, "marvin/theirs"),
            record("dots", &dots, "marvin/empty"),
            record("up", &up, "marvin/empty"),
            record("keep", &format!("{outside}/keep"), "marvin/empty"),
            record("root", "/", "marvin/empty"),
            record("none", "", "marvin/empty"),
            record("here", &repo.dir, "marvin/empty"),
        ]),
    );
    everything(&repo).await;
    for slug in ["theirs", "dots", "up", "keep", "root", "none", "here"] {
        let _ = repo.remove_worktree(&repo.dir, slug, true).await;
        let _ = repo.discard_worktree(&repo.dir, slug).await;
    }
    settle().await;
    kept(&outside);
    assert_eq!(read(&theirs, "unsaved.txt"), "x\n");
    assert_eq!(read(&repo.dir, ".marvin/memory.md"), "facts\n");
    assert!(exists(repo.path("README.md")) && exists(repo.path(".git/HEAD")));
}

#[tokio::test]
async fn a_link_among_the_trees_is_neither_followed_nor_emptied() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    fs::create_dir_all(repo.path(".marvin/worktrees")).unwrap();
    symlink(
        format!("{outside}/keep"),
        repo.path(".marvin/worktrees/link"),
    )
    .unwrap();
    symlink(
        format!("{outside}/keep"),
        repo.path(".marvin/worktrees/.trash-link"),
    )
    .unwrap();
    everything(&repo).await;
    kept(&outside);
}

async fn tab_with_links(repo: &Repo, outside: &str) -> Record {
    let rec = repo.tab("s1", None).await;
    symlink(
        format!("{outside}/keep"),
        format!("{}/linked", text(&rec, "path")),
    )
    .unwrap();
    rec
}

#[tokio::test]
async fn removing_a_tree_that_holds_links_leaves_what_they_point_to() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    let rec = tab_with_links(&repo, &outside).await;
    repo.close("s1");
    let (ok, message) = repo
        .discard_worktree(&repo.dir, text(&rec, "slug"))
        .await
        .unwrap();
    assert!(ok, "{message}");
    settle().await;
    assert!(!exists(text(&rec, "path")));
    kept(&outside);
}

#[tokio::test]
async fn a_tree_folder_swapped_for_a_link_is_not_removed_through() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    let rec = repo.tab("s1", None).await;
    let path = text(&rec, "path").to_string();
    fs::rename(&path, format!("{outside}/moved")).unwrap();
    symlink(format!("{outside}/keep"), &path).unwrap();
    repo.close("s1");
    let _ = repo.discard_worktree(&repo.dir, text(&rec, "slug")).await;
    everything(&repo).await;
    kept(&outside);
    assert!(exists(format!("{outside}/moved/README.md")));
}

#[tokio::test]
async fn hostile_session_ids_and_titles_stay_inside_the_worktrees_folder() {
    let repo = Repo::new();
    for (i, name) in ["..", "../../x", "a/b", ".", "-rf", "x y\nz", "é/../..", ""]
        .into_iter()
        .enumerate()
    {
        let session = format!("{name}{i}");
        let rec = repo.tab(&session, Some(name)).await;
        let path = text(&rec, "path");
        let parent = fs::canonicalize(format!("{path}/..")).unwrap();
        assert_eq!(
            parent,
            fs::canonicalize(repo.path(".marvin/worktrees")).unwrap(),
            "{name}: {path}"
        );
        assert!(text(&rec, "branch").starts_with("marvin/"), "{name}");
    }
}

#[tokio::test]
async fn a_config_or_registry_that_is_no_small_regular_file_is_not_read() {
    let repo = Repo::new();
    fs::create_dir_all(repo.path(".marvin")).unwrap();
    for name in [".marvin/worktree.json", ".marvin/worktrees.json"] {
        run_in(&repo.dir, "/usr/bin/mkfifo", &[&repo.path(name)]).unwrap();
    }
    assert_eq!(read_setup_config(&repo.dir), SetupConfig::default());
    assert!(list_worktrees(&repo.dir).is_empty());
    fs::remove_file(repo.path(".marvin/worktree.json")).unwrap();
    let huge = format!(
        r#"{{"env": {{"A": "b"}}, "pad": "{}"}}"#,
        "x".repeat(2 << 20)
    );
    write(&repo.dir, ".marvin/worktree.json", &huge);
    assert_eq!(read_setup_config(&repo.dir), SetupConfig::default());
}

#[tokio::test]
async fn setup_writes_nothing_through_a_link_out_of_the_tree() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    repo.commit(".gitignore", "secret.env\ndeps/\n");
    write(&repo.dir, "secret.env", "S=1\n");
    write(&repo.dir, "deps/x", "x\n");
    let rec = repo.tab("s1", None).await;
    let path = text(&rec, "path");
    fs::create_dir_all(format!("{path}/.marvin")).unwrap();
    symlink(
        format!("{outside}/keep/new.env"),
        format!("{path}/secret.env"),
    )
    .unwrap();
    let config = SetupConfig {
        symlink_directories: vec!["deps".into()],
        copy_ignored: vec!["secret.env".into()],
        ..SetupConfig::default()
    };
    repo.prepare_setup(&repo.dir, path, &config).await.unwrap();
    assert!(!exists(format!("{outside}/keep/new.env")));
    kept(&outside);
}

fn key() -> Key {
    Key {
        project_id: "proj".into(),
        session_id: "s".into(),
    }
}

fn recorded(repo: &Repo, cwd: &str, rel: &str, then: &str) {
    write(cwd, rel, "before\n");
    repo.record_pre_image(&key(), cwd, "t", &format!("{cwd}/{rel}"))
        .unwrap();
    write(cwd, rel, then);
}

#[test]
fn a_reject_never_writes_or_removes_through_a_link_out_of_the_checkout() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    let (_work, cwd) = temp();
    recorded(&repo, &cwd, "dir/a.txt", "after\n");
    write(&outside, "keep/a.txt", "theirs\n");
    fs::remove_dir_all(format!("{cwd}/dir")).unwrap();
    symlink(format!("{outside}/keep"), format!("{cwd}/dir")).unwrap();
    assert!(!repo.reject_file(&key(), "dir/a.txt"));
    assert_eq!(read(&outside, "keep/a.txt"), "theirs\n");
    // A new file whose folder now leads away is not unlinked there.
    repo.record_pre_image(&key(), &cwd, "t", &format!("{cwd}/dir/notes.txt"))
        .unwrap();
    repo.reject_all(&key());
    kept(&outside);
    // A file that became a link is not written through.
    recorded(&repo, &cwd, "b.txt", "after\n");
    fs::remove_file(format!("{cwd}/b.txt")).unwrap();
    symlink(format!("{outside}/keep/notes.txt"), format!("{cwd}/b.txt")).unwrap();
    assert!(!repo.reject_file(&key(), "b.txt"));
    kept(&outside);
}

#[test]
fn a_reject_without_its_baseline_leaves_the_file() {
    let repo = Repo::new();
    let (_work, cwd) = temp();
    recorded(&repo, &cwd, "a.txt", "after\n");
    let blobs = format!("{}/checkpoints/proj/s", repo.data);
    for entry in fs::read_dir(&blobs).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() != "manifest.json" {
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
    }
    assert!(!repo.reject_file(&key(), "a.txt"));
    assert_eq!(read(&cwd, "a.txt"), "after\n");
}

#[test]
fn a_manifest_that_names_a_file_outside_is_not_obeyed() {
    let repo = Repo::new();
    let (_root, outside) = precious();
    let (_work, cwd) = temp();
    recorded(&repo, &cwd, "a.txt", "after\n");
    let manifest = format!("{}/checkpoints/proj/s/manifest.json", repo.data);
    let up = format!("../{}/keep/notes.txt", outside.rsplit('/').next().unwrap());
    // Joined under the checkout, as Node joins it: it names nothing there.
    let absolute = format!("{outside}/keep/notes.txt");
    for name in [&up, &absolute] {
        let mut value: Value =
            serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        value["files"][name] = json!({"path": name, "baselineBlob": null});
        fs::write(&manifest, value.to_string()).unwrap();
        let rejected = repo.reject_file(&key(), name);
        assert!(name != &up || !rejected, "{name}");
        repo.reject_all(&key());
        kept(&outside);
        recorded(&repo, &cwd, "a.txt", "after\n");
    }
}

#[tokio::test]
async fn ids_that_are_not_one_folder_name_touch_nothing() {
    let repo = Repo::new();
    let (_work, cwd) = temp();
    write(&repo.data, "sessions/keep.txt", "x\n");
    let data = DataDir(repo.data.clone().into());
    for (project_id, session_id) in [
        ("..", "s"),
        ("p", ".."),
        ("p", "a/b"),
        ("../..", "s"),
        ("p", ""),
        ("", "s"),
    ] {
        let key = Key {
            project_id: project_id.into(),
            session_id: session_id.into(),
        };
        write(&cwd, "a.txt", "x\n");
        let _ = repo.record_pre_image(&key, &cwd, "t", &format!("{cwd}/a.txt"));
        repo.accept_all(&key);
        repo.reject_all(&key);
        let tab = Tab {
            project_id: project_id.into(),
            session_id: session_id.into(),
        };
        repo.drop_session_rewind(&tab).await;
        assert!(
            exists(data.0.join("sessions/keep.txt").to_str().unwrap()),
            "{project_id} {session_id}"
        );
        assert_eq!(read(&cwd, "a.txt"), "x\n");
    }
}

/// Tabs of one project record, list and resolve at once.
#[test]
fn captures_of_several_tabs_on_one_checkout_at_once() {
    let repo = Repo::new();
    let (_work, cwd) = temp();
    std::thread::scope(|scope| {
        for tab in 0..6 {
            let (repo, cwd) = (&repo, &cwd);
            scope.spawn(move || {
                let key = Key {
                    project_id: "proj".into(),
                    session_id: format!("s{tab}"),
                };
                for n in 0..30 {
                    let rel = format!("t{tab}/{n}.txt");
                    write(cwd, &rel, "before\n");
                    repo.record_pre_image(&key, cwd, "t", &format!("{cwd}/{rel}"))
                        .unwrap();
                    write(cwd, &rel, "after\n");
                    repo.list_changes(&key);
                }
                assert_eq!(repo.list_changes(&key).len(), 30);
                for n in 0..15 {
                    assert!(repo.accept_file(&key, &format!("t{tab}/{n}.txt")));
                }
                assert_eq!(repo.reject_all(&key), 15);
            });
        }
    });
    for tab in 0..6 {
        assert_eq!(read(&cwd, &format!("t{tab}/0.txt")), "after\n");
        assert_eq!(read(&cwd, &format!("t{tab}/29.txt")), "before\n");
    }
}

/// Preparing it would leave a directory under `.marvin/worktrees` that is no
/// checkout, where every git command of the tab would act on the main one.
#[tokio::test]
async fn setup_makes_nothing_for_a_tab_whose_folder_is_gone() {
    let repo = Repo::new();
    repo.commit(".gitignore", ".env\n");
    write(&repo.dir, ".env", "S=1\n");
    let first = repo.tab("s-1", Some("one")).await;
    let path = text(&first, "path").to_string();
    std::fs::remove_dir_all(&path).unwrap();
    let again = repo
        .trees
        .create_prepared_session_worktree(&repo.dir, "s-1", Some("one"), false)
        .await;
    assert_eq!(
        again.err(),
        Some(format!("this tab's worktree is missing: {path}"))
    );
    assert!(!std::path::Path::new(&path).exists());
}
