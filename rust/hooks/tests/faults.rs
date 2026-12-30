//! Faults of the original found while porting. Where safety was at stake the
//! port does the safe thing; elsewhere it does what the original does, and the
//! case is pinned here so that a fix in the original is carried over on purpose.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::json;

/// The original reads git with a 1 MB buffer and names every changed file on
/// one command line. Past either limit git "cannot say", and the review is not
/// asked for. Neither is kept.
#[tokio::test]
async fn a_large_commit_is_still_reviewed() {
    let p = Project::new();
    p.repo();
    let long = "n".repeat(200);
    for i in 0..6000 {
        p.write(&format!("bulk/{long}{i}.ts"), "x\n");
    }
    p.write("auth/login.ts", "x\n");
    p.git(&["add", "-A"]);
    let deny = p.bash(&mut p.ctx(), "git commit -m x").await.deny.unwrap();
    assert!(deny.contains("ship-review gate"), "{deny}");
}

/// The original reads an untracked link to a device without end. Only plain
/// files are counted here.
#[tokio::test]
async fn a_link_to_a_device_is_not_read() {
    let p = Project::new();
    p.repo();
    std::os::unix::fs::symlink("/dev/zero", p.root.join("endless")).unwrap();
    // Without the guard this does not return.
    p.bash(&mut p.ctx(), "git add -A && git commit -m x").await;
}

/// Kept: a name that starts with two dots counts as outside the project.
#[test]
fn a_dotted_name_counts_as_outside() {
    assert!(!is_inside_cwd("/p", "/p/..hidden.ts"));
}

/// Fixed in the original: a failed background job is remembered too.
#[tokio::test]
async fn a_failed_job_is_remembered() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let input = json!({"command": "make smoke"});
    tool_failed(
        &mut ctx,
        &json!({"tool_name": BACKGROUND_JOB_TOOL, "tool_input": input}),
    );
    assert!(p.bash(&mut ctx, "make smoke").await.context.is_some());
}

/// Fixed in the original: whether a numbered file is new is asked of the tab's
/// own HEAD, so a later edit of its committed file is let through.
#[tokio::test]
async fn an_edit_on_the_tab_branch_is_not_new() {
    let p = Project::new();
    p.repo();
    let (a, b) = (
        p.path(".marvin/worktrees/tab-a"),
        p.path(".marvin/worktrees/tab-b"),
    );
    p.git(&["worktree", "add", "-q", "-b", "a", &a]);
    p.git(&["worktree", "add", "-q", "-b", "b", &b]);
    let tree = std::path::Path::new(&a);
    write(&tree.join("docs/adr/0001-mine.md"), "one\n");
    git(tree, &["add", "-A"]);
    git(tree, &["commit", "-qm", "mine"]);
    write(
        &std::path::Path::new(&b).join("docs/adr/0001-theirs.md"),
        "y\n",
    );
    write(&tree.join("docs/adr/0001-mine.md"), "two\n");
    git(tree, &["add", "-A"]);
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: a.clone(),
        ..p.setup()
    });
    assert_eq!(p.bash(&mut ctx, "git commit -m x").await.deny, None);
    write(&tree.join("docs/adr/0001-second.md"), "new\n");
    git(tree, &["add", "-A"]);
    let deny = p.bash(&mut ctx, "git commit -m x").await.deny.unwrap();
    assert!(deny.contains("0001-second.md"), "{deny}");
}

/// A slow git: it waits at a pipe in the place of a file it reads.
fn slow_git(p: &Project, seconds: u64) {
    p.write("auth/login.ts", "x\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "login"]);
    p.write("auth/login.ts", "y\n");
    let pipe = p.path(".git/info/attributes");
    let _ = std::fs::remove_file(&pipe);
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        let both = std::fs::File::options().read(true).write(true).open(&pipe);
        let _ = std::fs::remove_file(&pipe);
        drop(both);
    });
}

/// One deadline for the whole check: past it the commit passes, and says so.
#[tokio::test]
async fn past_the_deadline_the_check_is_skipped_and_logged() {
    let p = Project::new();
    p.repo();
    slow_git(&p, 3);
    let mut ctx = p.ctx();
    ctx.commit_deadline = std::time::Duration::from_millis(400);
    let started = std::time::Instant::now();
    let answer = p.bash(&mut ctx, "git add -A && git commit -m x").await;
    assert!(started.elapsed().as_millis() < 2500);
    assert_eq!(answer.deny, None);
    let logged = format!("{:?}", answer.effects);
    assert!(logged.contains("commit.check.skipped"), "{logged}");
    assert!(logged.contains("deadline of 400 ms passed"), "{logged}");
}

/// Another tab on the same checkout does not wait while a commit is read.
#[tokio::test]
async fn a_slow_commit_read_does_not_hold_the_checkout() {
    let p = Project::new();
    p.repo();
    slow_git(&p, 2);
    let (mut a, mut b) = (p.ctx(), p.ctx());
    let started = std::time::Instant::now();
    let slow = async {
        p.bash(&mut a, "git add -A && git commit -m x").await;
    };
    let quick = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        p.bash(&mut b, "ls").await;
        started.elapsed().as_millis()
    };
    let (_, took) = tokio::join!(slow, quick);
    assert!(took < 1500, "{took} ms");
}

/// A relative pathspec below the root names files, not paths from `/`.
#[tokio::test]
async fn a_pathspec_below_the_root_finds_its_files() {
    let p = Project::new();
    p.repo();
    p.write("sub/a.sh", "x\n");
    p.write("auth/login.ts", "x\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "files"]);
    p.write("sub/a.sh", "y\n");
    p.write("auth/login.ts", "y\n");
    for command in [
        "git commit -m x sub/a.sh",
        "cd sub && git commit -m x a.sh",
        "cd sub && git commit -m x ../sub/./a.sh",
        "cd sub && git commit -m x :/",
        "git commit -m x :/sub",
    ] {
        let mut ctx = p.ctx();
        let deny = p.bash(&mut ctx, command).await.deny.unwrap_or_default();
        assert!(deny.contains("sub/a.sh"), "{command}: {deny}");
    }
}

/// Calls go in the order they arrived, whichever task runs first, and one that
/// is given up does not let the next pass an earlier one.
#[tokio::test]
async fn calls_go_in_the_order_they_arrived() {
    let mut line = Arrivals::default();
    let (first, second, third) = (line.arrive(), line.arrive(), line.arrive());
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let call = |mut place: Place, name: u32| {
        let order = order.clone();
        tokio::spawn(async move {
            place.turn().await;
            tokio::task::yield_now().await;
            order.lock().unwrap().push(name);
        })
    };
    let last = call(third, 3);
    drop(second);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(order.lock().unwrap().is_empty());
    call(first, 1).await.unwrap();
    last.await.unwrap();
    assert_eq!(*order.lock().unwrap(), [1, 3]);
}
