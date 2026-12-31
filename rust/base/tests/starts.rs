//! Programs started at the same moment. A test binary of its own: a start
//! elsewhere in it that goes past `Start` would show here.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::process::Stdio;

use marvin_base::spawn::{self, Start as _, StartAsync as _};

/// The files a program was given, by its own account.
fn given(out: std::io::Result<std::process::Output>) -> String {
    String::from_utf8(out.unwrap().stdout).unwrap()
}

fn list() -> std::process::Command {
    let mut list = spawn::command("/bin/ls", None);
    list.arg("/dev/fd").stdin(Stdio::null());
    list
}

async fn listed_async(times: usize) -> Vec<String> {
    let mut seen = Vec::new();
    for _ in 0..times {
        let mut list = tokio::process::Command::from(list());
        seen.push(given(list.start_output().await));
    }
    seen
}

fn listed(times: usize) -> Vec<String> {
    let one = |_| {
        let mut list = list();
        list.stdout(Stdio::piped()).stderr(Stdio::piped());
        given(list.start().and_then(|child| child.wait_with_output()))
    };
    let mut seen: Vec<String> = (0..times).map(one).collect();
    seen.extend((0..times).map(|_| given(list().start_output())));
    seen
}

/// With another program's pipe in hand, a program that runs on keeps that
/// pipe's reader waiting for as long as it lives.
#[test]
fn no_program_is_given_another_ones_pipe() {
    let alone = given(list().start_output());
    // The engine makes its runtime before it starts a program. One that is made
    // meanwhile opens files of its own in two steps, outside of `Start`.
    let ready = std::sync::Barrier::new(8);
    let one_thread = || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(listed_async(1));
        ready.wait();
        runtime
    };
    let seen: Vec<String> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..4)
            .flat_map(|_| {
                [
                    scope.spawn(|| {
                        ready.wait();
                        listed(75)
                    }),
                    scope.spawn(|| one_thread().block_on(listed_async(150))),
                ]
            })
            .collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let strangers: Vec<&String> = seen.iter().filter(|s| **s != alone).collect();
    assert_eq!(seen.len(), 1200);
    assert!(strangers.is_empty(), "{strangers:?}, not {alone:?}");
}

/// Before a git starts, others are started to ask what its repository names.
#[test]
fn a_git_that_is_looked_through_first_starts_too() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let git = move |args: &[&str]| {
        let mut git = spawn::command("git", None);
        git.args(args)
            .current_dir(&home)
            .env("HOME", &home)
            .env("GIT_CONFIG_NOSYSTEM", "1");
        git
    };
    assert!(git(&["init", "-q"]).start_status().unwrap().success());
    let named = ["config", "filter.theirs.clean", "false"];
    assert!(git(&named).start_status().unwrap().success());
    let asked = marvin_base::repo_programs::filters_left_out(&git(&["status"])).unwrap();
    assert!(asked.contains("theirs"), "git is asked: {asked:?}");

    let (done, all) = std::sync::mpsc::channel();
    for _ in 0..16 {
        let (git, done) = (git.clone(), done.clone());
        std::thread::spawn(move || {
            for _ in 0..3 {
                let out = git(&["status", "--porcelain"]).start_output().unwrap();
                done.send(out.status.success()).unwrap();
            }
        });
    }
    for n in 0..48 {
        let ended = all.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(ended, Ok(true), "start {n}");
    }
}
