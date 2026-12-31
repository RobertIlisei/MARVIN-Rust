//! A tab's tree is taken back only when nothing in it can be lost.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use common::*;
use marvin_trees::Trees;
use marvin_trees::worktrees::text;

/// An engine with a git in front of the real one. Between its two looks at a
/// tree somebody saves a file, and the second look waits for `go`.
fn slow_second_look(repo: &Repo, path: &str) -> Trees {
    let real = run_in(&repo.dir, "/bin/sh", &["-c", "command -v git"]).unwrap();
    let root = repo.root.path();
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let shim = bin.join("git");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *status*) if [ -e '{0}/looked' ]; then : > '{0}/second'; while [ ! -e '{0}/go' ]; do sleep 0.05; done; exec '{real}' \"$@\"; fi; '{real}' \"$@\"; rc=$?; : > '{0}/looked'; echo saved > '{path}/draft.txt'; exit $rc;; esac\nexec '{real}' \"$@\"\n",
        root.display()
    );
    fs::write(&shim, script).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = environment(&repo.dir);
    for (name, value) in &mut env {
        if name == "PATH" {
            *value = format!("{}:{value}", bin.display());
        }
    }
    repo.restarted(env)
}

async fn there(file: &Path) {
    for _ in 0..600 {
        if file.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never came", file.display());
}

/// Another tab's close sweeps during the second look, or the engine dies there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_saved_between_the_two_looks_is_not_lost() {
    for dies in [false, true] {
        let repo = Repo::new();
        let made = repo.tab("empty", None).await;
        let path = text(&made, "path").to_string();
        let trees = slow_second_look(&repo, &path);
        let (dir, record) = (repo.dir.clone(), made.clone());
        let look = tokio::spawn(async move { trees.take_back_unused(&dir, &record).await });
        there(&repo.root.path().join("second")).await;
        if dies {
            look.abort();
            assert!(look.await.is_err());
            fs::write(repo.root.path().join("go"), "").unwrap();
            repo.sweep(&repo.dir, js_now()).await.unwrap();
        } else {
            repo.sweep(&repo.dir, js_now()).await.unwrap();
            // What the sweep deletes goes in the background.
            tokio::time::sleep(Duration::from_millis(500)).await;
            fs::write(repo.root.path().join("go"), "").unwrap();
            let why = look.await.unwrap().unwrap_err();
            assert!(why.contains("draft.txt"), "{why}");
        }
        assert_eq!(read(&path, "draft.txt"), "saved\n", "{dies}");
        assert_eq!(git_in(&path, &["status", "--porcelain"]), "?? draft.txt");
        let names = fs::read_dir(repo.path(".marvin/worktrees")).unwrap();
        assert_eq!(names.count(), 1, "{dies}");
        let why = repo.take_back_unused(&repo.dir, &made).await.unwrap_err();
        assert!(why.contains("draft.txt"), "{why}");
    }
}

fn js_now() -> i64 {
    marvin_base::js::now_ms()
}

/// Git's status says nothing of what a submodule ignores, nor of commits that
/// only its own folder has.
#[tokio::test]
async fn a_submodule_that_is_set_up_keeps_the_tree() {
    for case in [
        "commit, then taken down",
        "commit",
        "ignored file",
        "not set up",
    ] {
        let repo = Repo::new();
        let (_keep, lib) = temp();
        init(&lib);
        commit_in(&lib, ".gitignore", "*.local\n");
        repo.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &lib,
            "lib",
        ]);
        repo.git(&["commit", "-qm", "a submodule"]);
        let made = repo.tab("sub", None).await;
        let path = text(&made, "path").to_string();
        let sub = format!("{path}/lib");
        if case != "not set up" {
            git_in(
                &path,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "update",
                    "-q",
                    "--init",
                ],
            );
            git_in(&sub, &["config", "user.email", "t@x"]);
            git_in(&sub, &["config", "user.name", "t"]);
        }
        match case {
            "ignored file" => write(&sub, "db.local", "rows\n"),
            // On a branch of its own, and back where the project has it.
            "commit" | "commit, then taken down" => {
                let at = git_in(&sub, &["rev-parse", "HEAD"]);
                git_in(&sub, &["checkout", "-q", "-b", "mine"]);
                commit_in(&sub, "mine.ts", "mine\n");
                git_in(&sub, &["checkout", "-q", "--detach", &at]);
                if case != "commit" {
                    git_in(&path, &["submodule", "deinit", "-q", "-f", "lib"]);
                }
            }
            _ => {}
        }
        let taken = repo.take_back_unused(&repo.dir, &made).await;
        if case == "not set up" {
            assert_eq!(taken, Ok(()));
            assert!(!exists(&path));
            continue;
        }
        let why = taken.expect_err(case);
        assert!(why.contains("submodule"), "{case}: {why}");
        assert!(exists(format!("{path}/README.md")), "{case}");
        assert_eq!(exists(format!("{sub}/README.md")), !case.contains("down"));
    }
}
