//! A repository, its tabs and the standing merge over them. A `git` wrapper
//! records each command, and the test command is the way into the middle of a
//! pass. Every repository is thrown away.

#![allow(dead_code, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use marvin_supervisor::dispatch::Abort;
use marvin_supervisor::merge_pass::{MergeState, PassResult};
use marvin_turns::registry::{Kind, LiveTurn, NewTurn};
use serde_json::{Value, json};

use crate::engine_world::*;

pub struct Lab {
    pub w: World,
    pub shim: tempfile::TempDir,
    pub state: Arc<MergeState>,
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub struct Tab {
    pub branch: String,
    pub session: String,
    pub dir: PathBuf,
}

#[derive(Default, Clone, Copy)]
pub struct As {
    pub no_scope: bool,
    pub unreviewed: bool,
    pub open: bool,
    pub dirty: bool,
    /// The record has no `closedAt`, so the pass closes the tab itself.
    pub unclosed: bool,
}

impl Lab {
    pub fn new() -> Self {
        let shim = tempfile::tempdir().unwrap();
        let real = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v git"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let real = real.trim();
        let at = shim.path().display().to_string();
        // With a file `lose`, that worktree and branch go while they are looked
        // at, as when a spent one is reclaimed.
        // Records each call. A file `revoke.json` beside it replaces the merge
        // record when a scratch tree is removed.
        let script = format!(
            "#!/bin/sh\nprintf '%s ' \"$@\" >> '{at}/argv'\nprintf '\\n' >> '{at}/argv'\n\
             if [ \"$1 $2\" = 'worktree remove' ] && [ -f '{at}/revoke.json' ]; then\n\
             cat '{at}/revoke.json' > \"$(cat '{at}/merge-path')\"\nrm '{at}/revoke.json'\nfi\n\
             if [ \"$1 $2\" = 'worktree list' ] && [ -f '{at}/no-list' ]; then exit 1; fi\n\
             if [ -f '{at}/kill' ]; then case \"$*\" in\n\
             'worktree add'*|'worktree remove'*|merge-tree*|update-ref*|*'merge --'*) . '{at}/count';; esac; fi\n\
             if [ -f '{at}/lose' ]; then case \"$*\" in *'rev-list --count'*)\n\
             read -r tree branch < '{at}/lose'; rm '{at}/lose'\n\
             '{real}' worktree remove --force \"$tree\"; '{real}' branch -qD \"$branch\";; esac; fi\n\
             if [ -f '{at}/hang' ]; then case \"$*\" in *\"$(cat '{at}/hang')\"*)\n\
             rm '{at}/hang'; . '{at}/stubborn';; esac; fi\n\
             if [ -f '{at}/half' ] && [ \"$1 $2\" = 'worktree add' ]; then rm '{at}/half'; '{real}' \"$@\"\n\
             for d in .git/worktrees/*; do grep -q merge-scratch \"$d/gitdir\" && echo initializing > \"$d/locked\"; done\n\
             . '{at}/stubborn'; fi\n\
             if [ -f '{at}/slow' ]; then case \"$*\" in *\"$(cat '{at}/slow')\"*)\n\
             rm '{at}/slow'; echo $$ > '{at}/child'; sleep 1;; esac; fi\n\
             exec '{real}' \"$@\"\n"
        );
        let file = shim.path().join("git");
        std::fs::write(&file, script).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The n-th step does not come back: `kill` holds n. With `kill-after`
        // the command is done first.
        let count = format!(
            "n=$(cat '{at}/kill')\nif [ \"$n\" -le 1 ]; then rm '{at}/kill'\n\
             [ -f '{at}/kill-after' ] && [ $# -gt 0 ] && '{real}' \"$@\"\n\
             echo $$ > '{at}/child'; sleep 60; exit 1; fi\necho $((n-1)) > '{at}/kill'\n"
        );
        std::fs::write(shim.path().join("count"), count).unwrap();
        std::fs::write(shim.path().join("stubborn"), stubborn(shim.path())).unwrap();
        let path = format!("{at}:{}", std::env::var("PATH").unwrap());
        let w = World::with_env(scripts(json!([])), &[("PATH", &path)]);
        git(&w.repo(), &["branch", "integration"]);
        Self {
            w,
            shim,
            state: Arc::default(),
        }
    }

    pub fn repo(&self) -> PathBuf {
        self.w.repo()
    }

    pub fn tip(&self, branch: &str) -> String {
        git(
            &self.repo(),
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }

    pub async fn tab(&self, name: &str, files: &[(&str, &str)], how: As) -> Tab {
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
            (
                "unreviewed",
                how.unreviewed.then(|| json!(["security-audit"])),
            ),
            ("closedAt", (!how.open && !how.unclosed).then(at)),
        ];
        self.w.tab_with(&session, "auto", &patch);
        Tab {
            branch,
            session,
            dir,
        }
    }

    pub fn proposal(&self, extra: Value) {
        let mut p = json!({"target": "integration", "gate": "exit 0", "holds": [],
            "validForHours": 24, "timeZone": "UTC"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        self.w
            .allow("propose_merge", json!({"kind": "merge", "proposal": p}));
    }

    pub fn authorise(&self, extra: Value) {
        self.w.start_supervisor(json!({}));
        self.proposal(extra);
    }

    pub async fn run(&self) -> PassResult {
        self.w
            .supervisor
            .merge_pass(&self.state, PROJECT, &Abort::default())
            .await
    }

    pub fn merge(&self) -> Value {
        self.w.supervisor.read_merge(PROJECT)
    }

    pub fn record(&self, branch: &str) -> Value {
        self.merge()["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|b| b["branch"] == branch)
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn scratch(&self) -> Vec<String> {
        let root = self.w.supervisor.scratch_root(PROJECT).unwrap();
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    pub fn argv(&self) -> String {
        std::fs::read_to_string(self.shim.path().join("argv")).unwrap_or_default()
    }

    pub fn forget_argv(&self) {
        let _ = std::fs::remove_file(self.shim.path().join("argv"));
    }

    /// Nothing the pass may not do was asked of git by anyone.
    pub fn argv_is_safe(&self) {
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

    pub fn worktrees(&self) -> String {
        git(&self.repo(), &["worktree", "list", "--porcelain"])
    }

    pub async fn state_of(&self, branch: &str) -> Value {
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

    pub fn lines(&self, verb: &str) -> Vec<Value> {
        self.w
            .ledger()
            .into_iter()
            .filter(|l| l["verb"] == verb)
            .collect()
    }

    /// A commit on the target that no checkout sees.
    pub fn move_target(&self) -> String {
        format!(
            "git -C '{0}' update-ref refs/heads/integration \"$(git -C '{0}' -c user.name=t -c user.email=t@example.invalid commit-tree 'integration^{{tree}}' -p integration -m \"moved $$\")\"",
            self.repo().display()
        )
    }

    pub fn mark(&self, name: &str) -> String {
        self.shim.path().join(name).display().to_string()
    }

    /// Local time of day `hour`, at or after now.
    pub fn at_hour(&self, hour: i64) {
        let now = self.w.supervisor.now_ms();
        let local = marvin_base::tz::local_of_utc(now).rem_euclid(86_400_000);
        let ahead = (hour * 3_600_000 - local).rem_euclid(86_400_000);
        self.w.ahead.0.fetch_add(ahead, Ordering::SeqCst);
    }

    pub fn live(&self, session: &str) -> Arc<LiveTurn> {
        self.w.engine.turns.register(NewTurn {
            turn: format!("turn-{session}"),
            session: session.into(),
            project: PROJECT.into(),
            kind: Kind::Human,
            by_supervisor: false,
            external: false,
        })
    }

    pub async fn gate_stage(&self) {
        self.w
            .until("the gate runs", || {
                self.merge()["running"]["stage"] == "gate"
            })
            .await;
    }
}

/// A command that ignores the polite end and has a child that does too.
pub fn stubborn(dir: &Path) -> String {
    format!(
        "trap '' TERM; /bin/sh -c 'trap \"\" TERM; echo $$ > {}/child; sleep 60' & sleep 60\n",
        dir.display()
    )
}

pub fn runs(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// What a stop may not take longer than.
pub const OVER: Duration = Duration::from_secs(5);

/// A killed program is there until the system has taken it away, so this
/// waits, but not longer than a stop may take.
pub async fn gone(pid: &str, since: Instant) {
    while runs(pid) {
        assert!(since.elapsed() < OVER, "{pid} still runs");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

impl Lab {
    pub fn act(&self, body: Value) -> Result<Value, (u16, String)> {
        let mut body = body;
        body["projectId"] = PROJECT.into();
        self.w.supervisor.apply_action(&body, Some(&self.w.token))
    }

    pub fn put(&self, name: &str, text: &str) {
        std::fs::write(self.shim.path().join(name), text).unwrap();
    }

    /// Stops everything once the command of the test runs. The answer: its
    /// child, and when the stop came.
    pub async fn stop_when_it_runs(&self) -> (String, Instant) {
        let child = PathBuf::from(self.mark("child"));
        self.w.until("the command runs", || child.exists()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let at = Instant::now();
        self.act(json!({"action": "stop-all"})).unwrap();
        (std::fs::read_to_string(child).unwrap(), at)
    }

    /// The user's checkout and what it is on, down to git's own files.
    pub fn checkout(&self) -> String {
        let repo = self.repo();
        let read = |f: &str| std::fs::read_to_string(repo.join(f)).unwrap_or_default();
        format!(
            "{}\n{}\n{}\n{}\n{}",
            git(&repo, &["rev-parse", "HEAD"]),
            git(&repo, &["symbolic-ref", "HEAD"]),
            git(&repo, &["status", "--porcelain"]),
            git(&repo, &["ls-files", "-s"]),
            read("readme.txt"),
        )
    }

    /// Nothing that would keep the next pass from running.
    pub fn nothing_locked(&self, step: &str) {
        let dir = self.w.supervisor.dir(PROJECT).unwrap();
        assert!(!dir.join("merge.lock").exists(), "{step}");
        assert!(self.merge()["running"].is_null(), "{step}");
        for lock in ["index.lock", "HEAD.lock", "refs/heads/integration.lock"] {
            assert!(
                !self.repo().join(".git").join(lock).exists(),
                "{step}: {lock}"
            );
        }
    }
}

pub const WIDE: As = As {
    no_scope: false,
    unreviewed: false,
    open: false,
    dirty: false,
    unclosed: false,
};
pub const UNCLOSED: As = As {
    unclosed: true,
    ..WIDE
};
