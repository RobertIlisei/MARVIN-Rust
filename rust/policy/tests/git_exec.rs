//! `runGit` against real git in temporary folders: the original's three cases,
//! then the other ways a run can end.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::path::{Path, PathBuf};
use std::time::Duration;

use marvin_policy::exec::{RunGitError, RunGitOptions, run_git};
use marvin_policy::git_write_confirm_registry::ConfirmRegistry;
use marvin_policy::git_write_policy::GitOp;

/// A repository under a temporary folder, removed on drop. Git never sees the
/// user's home: every call passes its own environment.
struct Repo(PathBuf);

impl Repo {
    fn new(name: &str, init: bool) -> Repo {
        let dir = std::env::temp_dir().join(format!("marvin-policy-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if init {
            assert!(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .arg(&dir)
                    .env("HOME", &dir)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        Repo(dir)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn env(home: &Path, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut env = vec![
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        (
            "PATH".to_string(),
            std::env::var("PATH").unwrap_or_default(),
        ),
        ("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()),
    ];
    for name in [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ] {
        env.push((name.to_string(), "t@t".to_string()));
    }
    env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    env
}

fn options(repo: &Repo, timeout_ms: f64, extra: &[(&str, &str)]) -> RunGitOptions {
    RunGitOptions {
        timeout_ms: Some(timeout_ms),
        stdin: None,
        env: Some(env(&repo.0, extra)),
    }
}

#[tokio::test]
async fn a_late_timer_is_not_a_git_timeout() {
    let repo = Repo::new("late", true);
    let dir = repo.path().to_string();
    let opts = options(&repo, 200.0, &[]);
    let pending =
        tokio::spawn(
            async move { run_git(&dir, &["rev-parse", "--is-inside-work-tree"], opts).await },
        );
    tokio::task::yield_now().await;
    // Hold the only worker, as a synchronous call elsewhere would.
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(pending.await.unwrap().unwrap().stdout.trim(), "true");
}

#[tokio::test]
async fn a_real_hang_is_still_a_timeout() {
    let repo = Repo::new("hang", true);
    let opts = options(&repo, 300.0, &[("GIT_EDITOR", "sh -c 'sleep 5'")]);
    let err = run_git(repo.path(), &["commit", "--allow-empty"], opts)
        .await
        .unwrap_err();
    assert_eq!(err.error, RunGitError::Timeout);
    assert_eq!(
        err.detail,
        "git timed out after 300ms: commit --allow-empty"
    );
}

#[tokio::test]
async fn exit_128_is_a_non_zero_exit() {
    let repo = Repo::new("plain", false);
    let err = run_git(
        repo.path(),
        &["rev-parse", "--is-inside-work-tree"],
        options(&repo, 2000.0, &[]),
    )
    .await
    .unwrap_err();
    assert_eq!(err.error, RunGitError::NonZeroExit);
    assert_eq!(err.exit_code, Some(128));
    assert!(err.stderr.unwrap().contains("not a git repository"));
}

#[tokio::test]
async fn stdin_reaches_git_and_index_reads_work() {
    let repo = Repo::new("stdin", true);
    let mut opts = options(&repo, 5000.0, &[]);
    opts.stdin = Some("subject from stdin\n".into());
    run_git(repo.path(), &["commit", "--allow-empty", "-F", "-"], opts)
        .await
        .unwrap();
    let log = run_git(
        repo.path(),
        &["log", "--format=%s"],
        options(&repo, 5000.0, &[]),
    )
    .await
    .unwrap();
    assert_eq!(log.stdout, "subject from stdin\n");
    let status = run_git(
        repo.path(),
        &["status", "--porcelain=v2", "--branch", "-z"],
        options(&repo, 5000.0, &[]),
    )
    .await
    .unwrap();
    assert!(status.stdout.starts_with("# branch.oid "));
}

#[tokio::test]
async fn forbidden_flags_and_spawn_failures() {
    let repo = Repo::new("refused", true);
    let err = run_git(
        repo.path(),
        &["-c", "alias.x=!true", "x"],
        options(&repo, 1000.0, &[]),
    )
    .await
    .unwrap_err();
    assert_eq!(
        (err.error, err.flag),
        (RunGitError::ForbiddenFlag, Some("-c"))
    );
    assert_eq!(err.detail, "argv contains forbidden flag: -c");

    let err = run_git("/no/such/folder", &["status"], options(&repo, 1000.0, &[]))
        .await
        .unwrap_err();
    assert_eq!(
        (err.error, err.detail.as_str()),
        (
            RunGitError::SpawnFailed,
            "spawn error: Error: spawn git ENOENT"
        )
    );

    let err = run_git(repo.path(), &["log", "a\0b"], options(&repo, 1000.0, &[]))
        .await
        .unwrap_err();
    assert_eq!(err.error, RunGitError::SpawnFailed);

    // A patch that a program of the repository could make is not asked for.
    let err = run_git(repo.path(), &["diff"], options(&repo, 1000.0, &[]))
        .await
        .unwrap_err();
    assert_eq!(err.error, RunGitError::SpawnFailed);
    assert!(err.detail.contains("--no-textconv"), "{}", err.detail);
}

#[tokio::test]
async fn output_past_the_cap_is_a_buffer_overflow() {
    let repo = Repo::new("big", true);
    std::fs::write(repo.0.join("big"), "x".repeat(3 * 1024 * 1024)).unwrap();
    let out = run_git(
        repo.path(),
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-index",
            "/dev/null",
            "big",
        ],
        options(&repo, 10_000.0, &[]),
    )
    .await;
    let err = out.unwrap_err();
    assert_eq!(
        (err.error, err.detail.as_str()),
        (
            RunGitError::BufferOverflow,
            "stdout exceeded 2097152-byte cap"
        )
    );
}

#[test]
fn a_confirm_token_is_single_use_and_bound_to_its_op_folder_and_time() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    let now = Arc::new(AtomicU64::new(1000));
    let clock = now.clone();
    let registry = ConfirmRegistry::with_clock(move || clock.load(Ordering::SeqCst));
    let op = GitOp::Stage {
        paths: vec!["a".into()],
    };
    let other = GitOp::Unstage {
        paths: vec!["a".into()],
    };
    let reason = |token: Option<&str>, op: &GitOp, cwd: &str| {
        registry.consume(token, op, cwd).unwrap_err().0
    };

    assert_eq!(reason(None, &op, "/p"), "no token provided");
    assert_eq!(reason(Some(""), &op, "/p"), "no token provided");
    assert_eq!(reason(Some("nope"), &op, "/p"), "unknown or consumed token");

    let minted = registry.mint(op.clone(), "/p").unwrap();
    assert_eq!((minted.token.len(), minted.expires_in), (32, 60));
    assert!(
        minted
            .token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert_eq!(registry.consume(Some(&minted.token), &op, "/p"), Ok(()));
    assert_eq!(
        reason(Some(&minted.token), &op, "/p"),
        "unknown or consumed token"
    );

    let minted = registry.mint(op.clone(), "/p").unwrap();
    assert_eq!(reason(Some(&minted.token), &op, "/q"), "token/cwd mismatch");
    assert_eq!(
        reason(Some(&minted.token), &op, "/p"),
        "unknown or consumed token"
    );

    let minted = registry.mint(op.clone(), "/p").unwrap();
    assert_eq!(
        reason(Some(&minted.token), &other, "/p"),
        "token/op mismatch"
    );

    // Expired entries are swept before the lookup, as in the original.
    let minted = registry.mint(op.clone(), "/p").unwrap();
    now.fetch_add(60_000, Ordering::SeqCst);
    assert_eq!(
        reason(Some(&minted.token), &op, "/p"),
        "unknown or consumed token"
    );
}

#[tokio::test]
async fn git_ended_by_an_outside_signal_is_answered() {
    for signal in ["TERM", "KILL", "HUP"] {
        let repo = Repo::new(&format!("sig-{signal}"), true);
        let editor = format!("sh -c 'kill -{signal} $PPID'");
        let opts = options(&repo, 20_000.0, &[("GIT_EDITOR", &editor)]);
        let err = tokio::time::timeout(
            Duration::from_secs(4),
            run_git(repo.path(), &["commit", "--allow-empty"], opts),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.error, RunGitError::NonZeroExit);
        assert_eq!(
            err.detail,
            format!("git was ended by SIG{signal}: commit --allow-empty")
        );
    }
}

#[tokio::test]
async fn git_gone_before_it_read_its_stdin_is_answered() {
    let repo = Repo::new("gone", true);
    let mut opts = options(&repo, 20_000.0, &[]);
    opts.stdin = Some("x".repeat(1_000_000));
    let out = run_git(repo.path(), &["rev-parse", "--verify", "nothing"], opts).await;
    assert!(out.is_err());
}
