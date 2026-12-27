//! `supervisor-merge-pass.test.ts` on real repositories in a temp folder. The
//! original injects git, the gate, the session record and the close; the port
//! has none to inject, so a `git` wrapper records the argv, the gate command
//! is the hook into the middle of a pass and the tabs are real records.
//!
//! Every repository is thrown away. Gate commands only read, write marker
//! files and move refs of that repository.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use engine_world::*;
use marvin_supervisor::Loop;
use marvin_supervisor::dispatch::Abort;
use marvin_supervisor::merge_pass::{Bounds, MergeState, PassResult, argv_violation};
use marvin_turns::registry::{Kind, LiveTurn, NewTurn, Terminal};
use serde_json::{Value, json};

struct Lab {
    w: World,
    shim: tempfile::TempDir,
    state: Arc<MergeState>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Tab {
    branch: String,
    session: String,
    dir: PathBuf,
}

#[derive(Default, Clone, Copy)]
struct As {
    no_scope: bool,
    open: bool,
    dirty: bool,
    /// The record has no `closedAt`, so the pass closes the tab itself.
    unclosed: bool,
}

impl Lab {
    fn new() -> Self {
        let shim = tempfile::tempdir().unwrap();
        let real = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let at = shim.path().display().to_string();
        // Records each call. A file `revoke.json` beside it replaces the merge
        // record when a scratch tree is removed.
        let script = format!(
            "#!/bin/sh\nprintf '%s ' \"$@\" >> '{at}/argv'\nprintf '\\n' >> '{at}/argv'\n\
             if [ \"$1 $2\" = 'worktree remove' ] && [ -f '{at}/revoke.json' ]; then\n\
             cat '{at}/revoke.json' > \"$(cat '{at}/merge-path')\"\nrm '{at}/revoke.json'\nfi\n\
             if [ \"$1 $2\" = 'worktree list' ] && [ -f '{at}/no-list' ]; then exit 1; fi\n\
             exec '{}' \"$@\"\n",
            real.trim()
        );
        let file = shim.path().join("git");
        std::fs::write(&file, script).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{at}:{}", std::env::var("PATH").unwrap());
        let w = World::with_env(scripts(json!([])), &[("PATH", &path)]);
        git(&w.repo(), &["branch", "integration"]);
        Self {
            w,
            shim,
            state: Arc::default(),
        }
    }

    fn repo(&self) -> PathBuf {
        self.w.repo()
    }

    fn tip(&self, branch: &str) -> String {
        git(
            &self.repo(),
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }

    async fn tab(&self, name: &str, files: &[(&str, &str)], how: As) -> Tab {
        let repo = self.repo().display().to_string();
        let session = format!("sess-{name}");
        let made = self
            .w
            .followups
            .trees
            .create_prepared_session_worktree(&repo, &session, Some(name), false)
            .await
            .unwrap();
        let dir = PathBuf::from(made.record["path"].as_str().unwrap());
        let branch = made.record["branch"].as_str().unwrap().to_string();
        for (file, content) in files {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), content).unwrap();
        }
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", name]);
        if how.dirty {
            std::fs::write(dir.join("uncommitted.txt"), "wip").unwrap();
        }
        if !how.open {
            self.w
                .followups
                .trees
                .mark_session_closed(&repo, &session, self.w.supervisor.now_ms())
                .unwrap();
        }
        let at = || Value::from("2026-01-01T00:00:00.000Z");
        let patch = [
            (
                "tree",
                Some(json!({"mode": "worktree", "path": dir, "branch": branch})),
            ),
            ("scopeMetAt", (!how.no_scope).then(at)),
            ("closedAt", (!how.open && !how.unclosed).then(at)),
        ];
        self.w.tab_with(&session, "auto", &patch);
        Tab {
            branch,
            session,
            dir,
        }
    }

    fn proposal(&self, extra: Value) {
        let mut p = json!({"target": "integration", "gate": "exit 0", "holds": [],
            "validForHours": 24, "timeZone": "UTC"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        self.w.supervisor.approve_merge(PROJECT, &p).unwrap();
    }

    fn authorise(&self, extra: Value) {
        self.w.start_supervisor(json!({}));
        self.proposal(extra);
    }

    async fn run(&self) -> PassResult {
        self.w
            .supervisor
            .merge_pass(&self.state, PROJECT, &Abort::default())
            .await
    }

    fn merge(&self) -> Value {
        self.w.supervisor.read_merge(PROJECT)
    }

    fn record(&self, branch: &str) -> Value {
        self.merge()["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|b| b["branch"] == branch)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn scratch(&self) -> Vec<String> {
        let root = self.w.supervisor.scratch_root(PROJECT).unwrap();
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn argv(&self) -> String {
        std::fs::read_to_string(self.shim.path().join("argv")).unwrap_or_default()
    }

    fn forget_argv(&self) {
        let _ = std::fs::remove_file(self.shim.path().join("argv"));
    }

    /// Nothing the pass may not do was asked of git by anyone.
    fn argv_is_safe(&self) {
        let argv = self.argv();
        assert!(argv.contains("merge "), "the wrapper saw no merge:\n{argv}");
        for line in argv.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            let word = match words.first() {
                Some(&"-c") => words.get(2),
                first => first,
            };
            let never = [
                "push", "tag", "fetch", "pull", "reset", "rebase", "gc", "stash",
            ];
            assert!(!word.is_some_and(|w| never.contains(w)), "{line}");
            if word == Some(&"update-ref") {
                assert_eq!(words[1], "refs/heads/integration", "{line}");
            }
        }
    }

    fn worktrees(&self) -> String {
        git(&self.repo(), &["worktree", "list", "--porcelain"])
    }

    async fn state_of(&self, branch: &str) -> Value {
        let repo = self.repo().display().to_string();
        let all = self
            .w
            .followups
            .trees
            .reconcile(&repo, self.w.supervisor.now_ms())
            .await
            .unwrap();
        all.iter()
            .find(|r| r.get("branch") == Some(&json!(branch)))
            .and_then(|r| r.get("state").cloned())
            .unwrap_or(Value::Null)
    }

    fn lines(&self, verb: &str) -> Vec<Value> {
        self.w
            .ledger()
            .into_iter()
            .filter(|l| l["verb"] == verb)
            .collect()
    }

    /// A commit on the target that no checkout sees.
    fn move_target(&self) -> String {
        format!(
            "git -C '{0}' update-ref refs/heads/integration \"$(git -C '{0}' -c user.name=t -c user.email=t@example.invalid commit-tree 'integration^{{tree}}' -p integration -m \"moved $$\")\"",
            self.repo().display()
        )
    }

    fn mark(&self, name: &str) -> String {
        self.shim.path().join(name).display().to_string()
    }

    /// Local time of day `hour`, at or after now.
    fn at_hour(&self, hour: i64) {
        let now = self.w.supervisor.now_ms();
        let local = marvin_base::tz::local_of_utc(now).rem_euclid(86_400_000);
        let ahead = (hour * 3_600_000 - local).rem_euclid(86_400_000);
        self.w.ahead.0.fetch_add(ahead, Ordering::SeqCst);
    }

    fn live(&self, session: &str) -> Arc<LiveTurn> {
        self.w.engine.turns.register(NewTurn {
            turn: format!("turn-{session}"),
            session: session.into(),
            project: PROJECT.into(),
            kind: Kind::Human,
            by_supervisor: false,
        })
    }

    async fn gate_stage(&self) {
        self.w
            .until("the gate runs", || {
                self.merge()["running"]["stage"] == "gate"
            })
            .await;
    }
}

const WIDE: As = As {
    no_scope: false,
    open: false,
    dirty: false,
    unclosed: false,
};
const UNCLOSED: As = As {
    unclosed: true,
    ..WIDE
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_no_authorisation_no_git_command_runs() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.w.start_supervisor(json!({}));
    lab.forget_argv();
    let before = lab.tip("integration");
    let r = lab.run().await;
    assert!(r.merged.is_empty());
    assert_eq!(r.lock, "none");
    assert_eq!(lab.argv(), "");
    assert_eq!(lab.tip("integration"), before);
    assert!(
        !lab.w
            .supervisor
            .dir(PROJECT)
            .unwrap()
            .join("merge.lock")
            .exists()
    );
    // The user's click (ADR-0109) still folds it into the current branch.
    let repo = lab.repo().display().to_string();
    let out = lab.w.followups.trees.merge_all(&repo).await.unwrap();
    assert_eq!(out.merged.len(), 1);
    assert_eq!(
        std::fs::read_to_string(lab.repo().join("a.txt")).unwrap(),
        "a\n"
    );
    let _ = tab;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoked_authorisation_is_none_again() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    assert!(lab.w.supervisor.revoke_merge(PROJECT));
    lab.forget_argv();
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.argv(), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clean_branch_is_gated_in_a_scratch_tree_and_fast_forwarded() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let cwd = lab.mark("cwd");
    lab.authorise(json!({"gate": format!("test -f a.txt && pwd >> '{cwd}'")}));
    let old = lab.tip("integration");
    let head = git(&lab.repo(), &["rev-parse", "HEAD"]);
    let r = lab.run().await;
    assert_eq!(r.merged, std::slice::from_ref(&tab.branch));
    let new = lab.tip("integration");
    let parents = git(&lab.repo(), &["rev-list", "--parents", "-n", "1", &new]);
    assert_eq!(parents, format!("{new} {old} {}", lab.tip(&tab.branch)));
    assert_eq!(git(&lab.repo(), &["show", &format!("{new}:a.txt")]), "a");
    let ran = std::fs::read_to_string(&cwd).unwrap();
    let root = lab.w.supervisor.scratch_root(PROJECT).unwrap();
    assert_eq!(ran.lines().count(), 1);
    assert!(Path::new(ran.trim()).starts_with(root.canonicalize().unwrap()));
    assert_eq!(
        git(&lab.repo(), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    assert_eq!(git(&lab.repo(), &["rev-parse", "HEAD"]), head);
    assert!(!lab.repo().join("a.txt").exists());
    assert!(lab.scratch().is_empty());
    assert!(!lab.worktrees().contains("merge-scratch"));
    assert_eq!(lab.state_of(&tab.branch).await, "merged");
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (
            &rec["status"],
            &rec["prediction"],
            &rec["gateExit"],
            &rec["commit"]
        ),
        (&json!("merged"), &json!("clean"), &json!(0), &json!(new))
    );
    assert!(
        !lab.w
            .supervisor
            .dir(PROJECT)
            .unwrap()
            .join("merge.lock")
            .exists()
    );
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_target_moves_and_the_oldest_goes_first() {
    let lab = Lab::new();
    // Older, and later in the alphabet: age decides.
    let z = lab.tab("zeta", &[("z.txt", "z\n")], WIDE).await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    let a = lab.tab("alpha", &[("al.txt", "a\n")], WIDE).await;
    let seen = lab.mark("seen");
    lab.authorise(json!({"gate": format!("ls z.txt al.txt 2>/dev/null | tr '\\n' ' ' >> '{seen}'; echo >> '{seen}'")}));
    let refs = || {
        git(
            &lab.repo(),
            &["for-each-ref", "--format=%(refname) %(objectname)", "refs/"],
        )
    };
    let before = refs();
    let r = lab.run().await;
    assert_eq!(r.merged, [z.branch.clone(), a.branch.clone()]);
    let changed: Vec<String> = refs()
        .lines()
        .filter(|l| !before.lines().any(|b| b == *l))
        .map(|l| l.split(' ').next().unwrap().to_string())
        .collect();
    assert_eq!(changed, ["refs/heads/integration"]);
    assert_eq!(git(&lab.repo(), &["tag", "--list"]), "");
    assert_eq!(
        git(
            &lab.repo(),
            &["rev-list", "--merges", "--count", "integration"]
        ),
        "2"
    );
    let seen = std::fs::read_to_string(&seen).unwrap();
    let seen: Vec<&str> = seen.lines().map(str::trim).collect();
    assert_eq!(seen, ["z.txt", "al.txt z.txt"]);
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_gate_moves_nothing_and_reports_the_tail() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(
        json!({"gate": "echo 'FAIL: 3 tests failed'; echo 'the tail line' 1>&2; exit 3"}),
    );
    let before = lab.tip("integration");
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.tip("integration"), before);
    assert!(lab.scratch().is_empty());
    assert!(!lab.worktrees().contains("merge-scratch"));
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (
            &rec["status"],
            &rec["code"],
            &rec["gateExit"],
            &rec["prediction"]
        ),
        (
            &json!("failed"),
            &json!("gate-failed"),
            &json!(3),
            &json!("clean")
        )
    );
    let report = rec["report"].as_str().unwrap();
    assert!(
        report.contains("the tail line") && report.contains("FAIL: 3 tests failed"),
        "{report}"
    );
    assert_eq!(lab.state_of(&tab.branch).await, "ready");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gate_past_its_timeout_is_killed() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({"gate": "sleep 90", "timeoutMs": 60_000}));
    // Shorter than a proposal may ask for.
    lab.w.supervisor.limit_gate_runs(Duration::from_secs(1));
    let before = lab.tip("integration");
    let start = Instant::now();
    lab.run().await;
    // Well under the gate's 90 seconds, with room for a busy machine.
    assert!(start.elapsed() < Duration::from_secs(60));
    assert_eq!(lab.tip("integration"), before);
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("failed"), &json!("gate-failed"))
    );
    assert!(lab.scratch().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_predicted_conflict_spends_no_gate_run() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("readme.txt", "from a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    std::fs::write(lab.repo().join("readme.txt"), "from integration\n").unwrap();
    git(&lab.repo(), &["commit", "-qam", "integration edit"]);
    git(&lab.repo(), &["checkout", "-q", "main"]);
    let ran = lab.mark("ran");
    lab.authorise(json!({"gate": format!("touch '{ran}'")}));
    let before = lab.tip("integration");
    lab.forget_argv();
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.tip("integration"), before);
    assert!(!Path::new(&ran).exists());
    assert!(!lab.argv().contains("worktree add"));
    assert!(lab.scratch().is_empty());
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (
            &rec["status"],
            &rec["code"],
            &rec["prediction"],
            &rec["reported"]
        ),
        (
            &json!("skipped"),
            &json!("conflict"),
            &json!("conflict"),
            &json!("recorded")
        )
    );
    let report = rec["report"].as_str().unwrap();
    assert!(
        report.contains("readme.txt") && report.contains("never resolves a conflict"),
        "{report}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_target_moved_under_the_gate_is_tried_again_on_the_new_tip() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let (moved, runs) = (lab.mark("moved"), lab.mark("runs"));
    let gate = format!(
        "echo >> '{runs}'; test -e '{moved}' || {{ {}; git -C '{}' rev-parse integration > '{moved}'; }}",
        lab.move_target(),
        lab.repo().display()
    );
    lab.authorise(json!({"gate": gate}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 2);
    let first_parent = git(&lab.repo(), &["rev-parse", "integration^1"]);
    assert_eq!(
        first_parent,
        std::fs::read_to_string(&moved).unwrap().trim()
    );
    assert!(
        lab.lines("merge.retry")
            .iter()
            .any(|l| l["reasonCode"] == "target-moved")
    );
    assert!(lab.scratch().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_target_that_keeps_moving_is_given_up() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let runs = lab.mark("runs");
    lab.authorise(json!({"gate": format!("echo >> '{runs}'; {}", lab.move_target())}));
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 3);
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("skipped"), &json!("target-moving"))
    );
    assert!(lab.scratch().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worktree_list_that_failed_is_not_checked_out_nowhere() {
    let lab = Lab::new();
    lab.tab("feature", &[("feature.txt", "x\n")], WIDE).await;
    lab.authorise(json!({}));
    let before = lab.tip("integration");
    std::fs::write(lab.shim.path().join("no-list"), "").unwrap();
    lab.run().await;
    assert_eq!(lab.tip("integration"), before);
    let calls = std::fs::read_to_string(lab.shim.path().join("argv")).unwrap();
    assert!(!calls.contains("update-ref"), "{calls}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dirty_checkout_of_the_target_makes_the_tested_commit_wait() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    std::fs::write(lab.repo().join("readme.txt"), "user is editing\n").unwrap();
    let runs = lab.mark("runs");
    lab.authorise(json!({"gate": format!("echo >> '{runs}'")}));
    let old = lab.tip("integration");
    let r = lab.run().await;
    assert!(r.merged.is_empty());
    assert_eq!(r.stopped.as_deref(), Some("waiting"));
    assert_eq!(lab.tip("integration"), old);
    assert_eq!(
        std::fs::read_to_string(lab.repo().join("readme.txt")).unwrap(),
        "user is editing\n"
    );
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (
            &rec["status"],
            &rec["code"],
            &rec["gateExit"],
            &rec["prediction"]
        ),
        (
            &json!("waiting"),
            &json!("checkout-busy"),
            &json!(0),
            &json!("clean")
        )
    );
    assert!(
        rec["reason"]
            .as_str()
            .unwrap()
            .contains("uncommitted changes")
    );
    assert_eq!(rec["commit"].as_str().map(str::len), Some(40));
    assert_eq!(lab.scratch().len(), 1);
    git(&lab.repo(), &["commit", "-qam", "user work"]);
    let user = lab.tip("integration");
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 2);
    assert_eq!(git(&lab.repo(), &["rev-parse", "integration^1"]), user);
    assert!(lab.scratch().is_empty());
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cleaned_checkout_takes_the_same_tested_commit() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    std::fs::write(lab.repo().join("readme.txt"), "scratch edit\n").unwrap();
    let runs = lab.mark("runs");
    lab.authorise(json!({"gate": format!("echo >> '{runs}'")}));
    lab.run().await;
    let waiting = lab.record(&tab.branch)["commit"].clone();
    git(&lab.repo(), &["checkout", "-q", "--", "readme.txt"]);
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 1);
    assert_eq!(json!(lab.tip("integration")), waiting);
    assert_eq!(json!(git(&lab.repo(), &["rev-parse", "HEAD"])), waiting);
    assert_eq!(
        std::fs::read_to_string(lab.repo().join("a.txt")).unwrap(),
        "a\n"
    );
    assert_eq!(
        git(
            &lab.repo(),
            &["status", "--porcelain", "--untracked-files=no"]
        ),
        ""
    );
    assert!(lab.argv().contains("--ff-only"));
    assert!(!lab.argv().contains("update-ref"));
    assert!(lab.scratch().is_empty());
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_turn_in_the_shared_checkout_makes_it_wait() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    lab.authorise(json!({}));
    lab.w.tab("shared-tab", "gated");
    let turn = lab.live("shared-tab");
    let old = lab.tip("integration");
    assert_eq!(lab.run().await.stopped.as_deref(), Some("waiting"));
    assert_eq!(lab.tip("integration"), old);
    assert!(
        lab.record(&tab.branch)["reason"]
            .as_str()
            .unwrap()
            .contains("shared checkout")
    );
    lab.w.engine.turns.end(
        &turn,
        Terminal {
            name: "turn.completed",
            data: json!({}),
        },
    );
    assert_eq!(lab.run().await.merged.len(), 1);
    assert_eq!(
        git(&lab.repo(), &["rev-parse", "HEAD"]),
        lab.tip("integration")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_clean_checkout_of_the_target_is_fast_forwarded_in_place() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    lab.authorise(json!({}));
    lab.forget_argv();
    assert_eq!(lab.run().await.merged.len(), 1);
    assert_eq!(
        git(&lab.repo(), &["rev-parse", "HEAD"]),
        lab.tip("integration")
    );
    assert!(lab.repo().join("a.txt").exists());
    assert!(!lab.argv().contains("update-ref"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_while_a_commit_waits_discards_it() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    std::fs::write(lab.repo().join("readme.txt"), "dirty\n").unwrap();
    lab.authorise(json!({}));
    lab.run().await;
    assert_eq!(lab.scratch().len(), 1);
    lab.w.supervisor.revoke_merge(PROJECT);
    lab.run().await;
    assert!(lab.scratch().is_empty());
}

async fn skipped_as(how: As, files: &[(&str, &str)], code: &str) {
    let lab = Lab::new();
    let tab = lab.tab("a", files, how).await;
    let ran = lab.mark("ran");
    lab.authorise(json!({"gate": format!("touch '{ran}'")}));
    let before = lab.tip("integration");
    lab.run().await;
    assert_eq!(lab.tip("integration"), before);
    assert!(!Path::new(&ran).exists());
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("skipped"), &json!(code)),
        "{rec}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_that_did_not_close_scope_met_is_skipped() {
    skipped_as(
        As {
            no_scope: true,
            ..WIDE
        },
        &[("a.txt", "a\n")],
        "scope-not-met",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dirty_worktree_is_skipped() {
    skipped_as(
        As {
            dirty: true,
            ..WIDE
        },
        &[("a.txt", "a\n")],
        "dirty",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_open_tabs_branch_is_not_touched() {
    let lab = Lab::new();
    let tab = lab
        .tab("open", &[("o.txt", "o\n")], As { open: true, ..WIDE })
        .await;
    let ran = lab.mark("ran");
    lab.authorise(json!({"gate": format!("touch '{ran}'")}));
    let before = lab.tip("integration");
    lab.run().await;
    assert_eq!(lab.tip("integration"), before);
    assert!(!Path::new(&ran).exists());
    assert_eq!(lab.record(&tab.branch), Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_with_no_record_is_skipped() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let meta = lab
        .w
        .engine
        .data
        .sessions_dir(PROJECT)
        .unwrap()
        .join(format!("{}.meta.json", tab.session));
    std::fs::remove_file(meta).unwrap();
    lab.authorise(json!({}));
    lab.run().await;
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("skipped"), &json!("no-session"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_target_may_be_the_checked_out_branch() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({"target": "main"}));
    let (main, other) = (lab.tip("main"), lab.tip("integration"));
    assert_eq!(lab.run().await.merged.len(), 1);
    assert_ne!(lab.tip("main"), main);
    assert_eq!(lab.tip("integration"), other);
}

fn guard(lab: &Lab, command: &str) {
    lab.w.supervisor.set_guard(PROJECT, command).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failing_guard_makes_the_pass_wait() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let ran = lab.mark("ran");
    lab.authorise(json!({"gate": format!("touch '{ran}'")}));
    guard(&lab, "exit 1");
    let before = lab.tip("integration");
    lab.forget_argv();
    assert_eq!(lab.run().await.stopped.as_deref(), Some("guard"));
    assert_eq!(lab.tip("integration"), before);
    assert!(!Path::new(&ran).exists());
    assert!(!lab.argv().contains("worktree add"));
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("waiting"), &json!("guard"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_passing_guard_is_asked_once_and_the_gate_runs() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    let asked = lab.mark("asked");
    guard(&lab, &format!("echo >> '{asked}'"));
    assert_eq!(lab.run().await.merged.len(), 1);
    assert_eq!(std::fs::read_to_string(&asked).unwrap().lines().count(), 1);
}

/// The argv here are only judged; none is run.
#[test]
fn the_never_list_allows_the_passs_own_commands_and_refuses_the_rest() {
    let bounds = Bounds {
        target: "integration".into(),
        scratch_root: PathBuf::from("/data/merge-scratch/proj"),
    };
    let sha = "a".repeat(40);
    let sha = sha.as_str();
    let range = format!("{sha}...{sha}");
    let judge = |words: &str| {
        let argv: Vec<&str> = words
            .split(' ')
            .map(|w| match w {
                "SHA" => sha,
                "RANGE" => range.as_str(),
                w => w,
            })
            .collect();
        argv_violation(&argv, &bounds)
    };
    for ok in [
        "rev-parse --verify --quiet refs/heads/integration^{commit}",
        "merge-tree --write-tree --name-only SHA SHA",
        "diff --name-only RANGE",
        "worktree list --porcelain",
        "worktree prune",
        "worktree add --detach /data/merge-scratch/proj/x-1 SHA",
        "worktree remove --force /data/merge-scratch/proj/x-1",
        "-c core.hooksPath=/dev/null merge --no-ff -m msg SHA",
        "-c core.hooksPath=/dev/null merge --ff-only SHA",
        "merge --abort",
        "update-ref refs/heads/integration SHA SHA",
    ] {
        assert_eq!(judge(ok), None, "{ok}");
    }
    for bad in [
        "push origin integration",
        "push --force origin integration",
        "tag v1",
        "tag -a v1 -m x",
        "fetch origin",
        "pull",
        "reset --hard origin/main",
        "reset --hard HEAD~1",
        "branch -D marvin/tab/a",
        "branch -d x",
        "branch -m integration x",
        "rebase main",
        "checkout -f main",
        "clean -fdx",
        "gc --prune=now",
        "commit --amend",
        "update-ref refs/heads/main SHA SHA",
        "update-ref refs/tags/v1 SHA SHA",
        "update-ref -d refs/heads/integration",
        "update-ref refs/heads/integration SHA",
        "merge --no-ff -m m marvin/tab/a",
        "merge main",
        "merge --squash SHA",
        "worktree remove --force /home/user/project",
        "worktree remove --force /data/merge-scratch/proj/../../x",
        "worktree remove /data/merge-scratch/proj/x",
        "worktree add --detach /home/user/other SHA",
        "worktree add -b newbranch /data/merge-scratch/proj/x SHA",
        "-c core.sshCommand=evil merge --abort",
        "-c alias.x=!rm worktree prune",
        "config core.hooksPath /x",
        "remote add o u",
        "notes add",
    ] {
        assert!(judge(bad).is_some(), "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leftovers_of_a_killed_pass_are_removed() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    let root = lab.w.supervisor.scratch_root(PROJECT).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    let left = root.join("leftover-1");
    let at = left.display().to_string();
    git(
        &lab.repo(),
        &["worktree", "add", "-q", "--detach", &at, "integration"],
    );
    std::fs::create_dir_all(root.join("half")).unwrap();
    std::fs::write(root.join("half/f"), "x").unwrap();
    lab.run().await;
    assert!(!left.exists() && !root.join("half").exists());
    assert!(!lab.worktrees().contains("leftover-1"));
    assert!(lab.repo().join("readme.txt").exists());
    assert_eq!(lab.lines("merge.cleanup").len(), 1);
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_living_holder_of_the_lock_stops_the_pass_and_a_dead_one_does_not() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    let lock = lab.w.supervisor.dir(PROJECT).unwrap().join("merge.lock");
    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    std::fs::write(&lock, json!({"pid": other.id()}).to_string()).unwrap();
    let r = lab.run().await;
    assert_eq!(r.lock, "held");
    assert!(r.merged.is_empty());
    assert!(
        lab.lines("merge.refused")
            .iter()
            .any(|l| l["reasonCode"] == "lock-held")
    );
    assert!(lab.w.supervisor.clear_stale_locks("merge.lock").is_empty());
    assert!(lock.exists());
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(lab.run().await.merged.len(), 1);
    assert!(!lock.exists());
    // At start a dead holder's lock is cleared.
    std::fs::write(&lock, json!({"pid": 2_147_483_000u32}).to_string()).unwrap();
    assert_eq!(lab.w.supervisor.clear_stale_locks("merge.lock"), [PROJECT]);
    std::fs::write(&lock, json!({"pid": 2_147_483_000u32}).to_string()).unwrap();
    lab.w.runtime.ensure();
    assert!(!lock.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoke_between_two_branches_leaves_the_second() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    lab.tab("b", &[("b.txt", "b\n")], WIDE).await;
    lab.authorise(json!({}));
    let path = lab.w.supervisor.dir(PROJECT).unwrap().join("merge.json");
    // The record as a revoke leaves it, put in place when the first branch's
    // scratch tree goes.
    let mut revoked = lab.merge();
    revoked["authorisation"] = Value::Null;
    std::fs::write(lab.shim.path().join("revoke.json"), revoked.to_string()).unwrap();
    std::fs::write(
        lab.shim.path().join("merge-path"),
        path.display().to_string(),
    )
    .unwrap();
    let r = lab.run().await;
    assert_eq!(r.merged.len(), 1);
    assert_eq!(r.stopped.as_deref(), Some("revoked"));
    assert_eq!(
        git(
            &lab.repo(),
            &["rev-list", "--merges", "--count", "integration"]
        ),
        "1"
    );
    assert_eq!(lab.lines("merge.revoked").len(), 1);
    assert!(
        !lab.w
            .supervisor
            .dir(PROJECT)
            .unwrap()
            .join("merge.lock")
            .exists()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoke_during_the_gate_kills_it() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({"gate": "sleep 60"}));
    let before = lab.tip("integration");
    let start = Instant::now();
    // The runner hears the revoke on the event stream and stops the gate.
    lab.w.runtime.ensure();
    lab.gate_stage().await;
    assert_eq!(lab.scratch().len(), 1);
    assert!(lab.w.supervisor.revoke_merge(PROJECT));
    lab.w
        .until("the scratch tree is gone", || lab.scratch().is_empty())
        .await;
    lab.w
        .until("the pass is over", || {
            !lab.w
                .supervisor
                .dir(PROJECT)
                .unwrap()
                .join("merge.lock")
                .exists()
        })
        .await;
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(lab.tip("integration"), before);
    assert!(!lab.worktrees().contains("merge-scratch"));
    assert_eq!(lab.merge()["running"], Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_past_authorisation_merges_nothing_and_ends_once() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({"validForHours": 1}));
    lab.w.ahead.0.fetch_add(2 * 3_600_000, Ordering::SeqCst);
    let before = lab.tip("integration");
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.tip("integration"), before);
    let ended = lab.merge()["ended"].clone();
    assert_eq!(
        (&ended["why"], &ended["target"]),
        (&json!("expired"), &json!("integration"))
    );
    assert_eq!(lab.lines("merge.expired").len(), 1);
    lab.run().await;
    assert_eq!(lab.lines("merge.expired").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_expiry_during_the_gate_stops_it() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({"gate": "sleep 60", "validForHours": 1}));
    // Three seconds before the end.
    lab.w.ahead.0.fetch_add(3_600_000 - 3000, Ordering::SeqCst);
    let before = lab.tip("integration");
    let start = Instant::now();
    let r = lab.run().await;
    assert!(start.elapsed() < Duration::from_secs(30));
    assert!(r.merged.is_empty());
    assert_eq!(r.stopped.as_deref(), Some("expired"));
    assert_eq!(lab.tip("integration"), before);
    assert!(lab.scratch().is_empty());
    assert_eq!(lab.record(&tab.branch)["code"], "authorisation-ended");
}

/// The runner: a tab closing starts a pass, and kicks during it run no second
/// pass beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_start_one_pass_at_a_time() {
    let lab = Lab::new();
    lab.authorise(json!({}));
    lab.w.runtime.ensure();
    let busy = lab.mark("busy");
    let overlap = lab.mark("overlap");
    lab.w
        .supervisor
        .update_merge(PROJECT, "branch", |m| {
            m["authorisation"]["gate"] =
                format!("mkdir '{busy}' || touch '{overlap}'; sleep 1; rmdir '{busy}'").into();
            Ok(())
        })
        .unwrap();
    let tab = lab.tab("a", &[("a.txt", "a\n")], UNCLOSED).await;
    // The pass's own bookkeeping starts nothing.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(lab.record(&tab.branch), Value::Null);
    lab.w.runtime.kick_merge(PROJECT);
    lab.gate_stage().await;
    lab.w.runtime.kick_merge(PROJECT);
    lab.w.runtime.kick_merge(PROJECT);
    lab.w
        .until("merged", || lab.record(&tab.branch)["status"] == "merged")
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!Path::new(&overlap).exists());
    assert!(lab.lines("merge.refused").is_empty());
    assert_eq!(lab.lines("merge.merged").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_supervisor_merges_nothing() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    lab.w
        .supervisor
        .apply_action(
            &json!({"projectId": PROJECT, "action": "pause"}),
            Some(&lab.w.token),
        )
        .unwrap();
    lab.forget_argv();
    let r = lab.run().await;
    assert!(r.merged.is_empty());
    assert_eq!(r.stopped.as_deref(), Some("paused"));
    assert_eq!(lab.argv(), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merged_tab_is_closed_with_its_branch_kept() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], UNCLOSED).await;
    lab.authorise(json!({}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    assert_eq!(lab.record(&tab.branch)["tab"], "tab closed (branch kept)");
    let meta = marvin_sessions::meta::read_session_meta(&lab.w.engine.data, PROJECT, &tab.session)
        .unwrap()
        .unwrap();
    assert!(meta.get("closedAt").is_some());
    assert!(git(&lab.repo(), &["branch", "--list", &tab.branch]).contains(&tab.branch));
    assert!(
        lab.lines("merge.merged")[0]["reason"]
            .as_str()
            .unwrap()
            .contains("tab closed (branch kept)")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_tab_is_not_closed_again() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    lab.run().await;
    assert_eq!(lab.record(&tab.branch)["tab"], "tab already closed");
}

/// What the tab is at the end of the gate decides, not what it was.
async fn left_open(change: fn(&Lab, &Tab) -> String, said: &str) {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], UNCLOSED).await;
    let gate = change(&lab, &tab);
    lab.authorise(json!({"gate": gate}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    let rec = lab.record(&tab.branch);
    assert_eq!(rec["status"], "merged");
    assert_eq!(rec["tab"], said);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_no_longer_scope_met_is_left_open() {
    left_open(
        |lab, tab| {
            let meta = lab
                .w
                .engine
                .data
                .sessions_dir(PROJECT)
                .unwrap()
                .join(format!("{}.meta.json", tab.session));
            // The gate takes the mark away, as a turn in the tab would.
            format!(
                "sed 's/scopeMetAt/was/' '{0}' > '{0}.new' && mv '{0}.new' '{0}'",
                meta.display()
            )
        },
        "tab left open: its last turn did not close its scope",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_whose_worktree_got_dirty_is_left_open() {
    left_open(
        |_, tab| format!("echo wip > '{}/wip.txt'", tab.dir.display()),
        "tab left open: its worktree has uncommitted changes",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_close_is_listed_and_the_merge_stands() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], UNCLOSED).await;
    lab.authorise(json!({}));
    lab.live(&tab.session);
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    let rec = lab.record(&tab.branch);
    assert_eq!(rec["status"], "merged");
    let said = rec["tab"].as_str().unwrap();
    assert!(said.starts_with("tab left open: "), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unmerged_branch_never_closes_its_tab() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], UNCLOSED).await;
    lab.authorise(json!({"gate": "exit 1"}));
    lab.run().await;
    let meta = marvin_sessions::meta::read_session_meta(&lab.w.engine.data, PROJECT, &tab.session)
        .unwrap()
        .unwrap();
    assert!(meta.get("closedAt").is_none());
}

const EVENING: &str = "scripts/gate/**";

fn holds() -> Value {
    json!([{"pathGlob": EVENING, "window": {"from": "21:00", "to": "07:00"}}])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_path_waits_for_its_window() {
    let lab = Lab::new();
    let gate = lab
        .tab("gate", &[("scripts/gate/run.sh", "exit 0\n")], WIDE)
        .await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    let plain = lab.tab("plain", &[("src/x.ts", "x\n")], WIDE).await;
    lab.at_hour(14);
    lab.authorise(json!({"holds": holds()}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&plain.branch));
    let held = lab.record(&gate.branch);
    assert_eq!(
        (&held["status"], &held["code"]),
        (&json!("held"), &json!("window"))
    );
    let reason = held["reason"].as_str().unwrap();
    for part in [EVENING, "21:00–07:00", "UTC"] {
        assert!(reason.contains(part), "{reason}");
    }
    assert_eq!(lab.state_of(&gate.branch).await, "ready");
    lab.at_hour(22);
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&gate.branch));
    assert_eq!(lab.record(&gate.branch)["status"], "merged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_name_git_would_quote_is_still_held() {
    let lab = Lab::new();
    let tab = lab
        .tab(
            "gate",
            &[("scripts/gate/né \"x\" run.sh", "exit 0\n")],
            WIDE,
        )
        .await;
    lab.at_hour(14);
    lab.authorise(json!({"holds": holds()}));
    assert!(lab.run().await.merged.is_empty());
    let held = lab.record(&tab.branch);
    assert_eq!(
        (&held["status"], &held["code"]),
        (&json!("held"), &json!("window"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_a_file_out_of_the_held_path_counts() {
    let lab = Lab::new();
    let repo = lab.repo();
    std::fs::create_dir_all(repo.join("scripts/gate")).unwrap();
    std::fs::write(repo.join("scripts/gate/run.sh"), "exit 0\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "gate"]);
    git(&repo, &["branch", "-q", "-f", "integration"]);
    let tab = lab.tab("mover", &[("keep.txt", "k\n")], WIDE).await;
    std::fs::create_dir_all(tab.dir.join("tools")).unwrap();
    git(&tab.dir, &["mv", "scripts/gate/run.sh", "tools/run.sh"]);
    git(&tab.dir, &["commit", "-qm", "move"]);
    lab.at_hour(14);
    lab.authorise(json!({"holds": holds()}));
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.record(&tab.branch)["code"], "window");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_wraps_midnight() {
    let lab = Lab::new();
    let tab = lab
        .tab("gate", &[("scripts/gate/run.sh", "exit 0\n")], WIDE)
        .await;
    lab.at_hour(3);
    lab.authorise(json!({"holds": holds()}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
}

async fn said(lab: &Lab, verb: &str, args: Value) -> String {
    lab.w.verbs().call(verb, &args).await
}

fn autonomous(lab: &Lab) {
    lab.w
        .state_edit(|s| s["autonomy"]["posture"] = "autonomous".into());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn in_shadow_a_hold_is_a_proposal() {
    let lab = Lab::new();
    lab.authorise(json!({}));
    let text = said(
        &lab,
        "hold_merge",
        json!({"branch": "marvin/tab/a", "reason": "wait for the schema"}),
    )
    .await;
    assert!(text.to_lowercase().contains("shadow"), "{text}");
    let holds = lab.merge()["holds"].clone();
    assert!(holds.as_array().is_none_or(Vec::is_empty), "{holds}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_branch_is_skipped_until_the_supervisor_releases_its_own_hold() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let ran = lab.mark("ran");
    lab.authorise(json!({"gate": format!("touch '{ran}'")}));
    autonomous(&lab);
    let text = said(
        &lab,
        "hold_merge",
        json!({"branch": tab.branch, "reason": "the schema it depends on is not in yet"}),
    )
    .await;
    assert!(text.to_lowercase().contains("held"), "{text}");
    let before = lab.tip("integration");
    lab.run().await;
    assert_eq!(lab.tip("integration"), before);
    assert!(!Path::new(&ran).exists());
    let rec = lab.record(&tab.branch);
    assert_eq!(
        (&rec["status"], &rec["code"]),
        (&json!("held"), &json!("supervisor-hold"))
    );
    assert!(
        lab.lines("hold_merge")
            .iter()
            .any(|l| l["decision"] == "act")
    );
    let text = said(&lab, "release_merge", json!({"branch": tab.branch})).await;
    assert!(text.to_lowercase().contains("released"), "{text}");
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn releasing_cannot_undo_a_window_or_a_failed_gate() {
    let lab = Lab::new();
    let gate = lab
        .tab("gate", &[("scripts/gate/run.sh", "exit 0\n")], WIDE)
        .await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    let bad = lab.tab("bad", &[("b.txt", "b\n")], WIDE).await;
    lab.at_hour(14);
    lab.authorise(json!({"holds": holds(), "gate": "test ! -f b.txt"}));
    autonomous(&lab);
    lab.run().await;
    assert_eq!(lab.record(&gate.branch)["status"], "held");
    assert_eq!(lab.record(&bad.branch)["status"], "failed");
    for branch in [&gate.branch, &bad.branch] {
        let text = said(&lab, "release_merge", json!({"branch": branch})).await;
        assert!(text.to_lowercase().contains("refused"), "{text}");
    }
    let before = lab.tip("integration");
    lab.run().await;
    assert_eq!(lab.tip("integration"), before);
    assert_eq!(lab.record(&gate.branch)["status"], "held");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_needs_a_reason_and_an_authorisation() {
    let lab = Lab::new();
    lab.w.start_supervisor(json!({}));
    autonomous(&lab);
    for reason in ["  ", "r"] {
        let text = said(
            &lab,
            "hold_merge",
            json!({"branch": "marvin/tab/a", "reason": reason}),
        )
        .await;
        assert!(text.to_lowercase().contains("refused"), "{text}");
    }
    let holds = lab.merge()["holds"].clone();
    assert!(holds.as_array().is_none_or(Vec::is_empty), "{holds}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_verb_merges_approves_or_revokes() {
    let lab = Lab::new();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.authorise(json!({}));
    autonomous(&lab);
    let before = (lab.tip("integration"), lab.merge()["authorisation"].clone());
    for verb in [
        "merge",
        "merge_branch",
        "approve_merge",
        "revoke_merge",
        "run_merge_pass",
        "retry_merge",
    ] {
        said(&lab, verb, json!({"branch": "integration"})).await;
    }
    assert_eq!(
        (lab.tip("integration"), lab.merge()["authorisation"].clone()),
        before
    );
}
