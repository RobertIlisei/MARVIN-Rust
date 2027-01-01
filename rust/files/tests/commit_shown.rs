//! A commit takes what the panel showed, or nothing; and an open merge is named.

#![allow(clippy::unwrap_used)]

mod common;

use std::process::Command;

use common::{Env, body, folder, git, put};
use marvin_files::reply::Reply;
use marvin_files::routes::{Query, git as routes};
use marvin_policy::git_write_confirm_registry::ConfirmRegistry;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Repo {
    env: Env,
    _dir: TempDir,
    root: String,
    confirms: ConfirmRegistry,
}

fn repo() -> Repo {
    let env = Env::new();
    let (dir, root) = folder();
    env.register(&root);
    let r = Repo {
        env,
        _dir: dir,
        root,
        confirms: ConfirmRegistry::default(),
    };
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["config", "user.email", "t@x"]);
    r.git(&["config", "user.name", "t"]);
    for name in ["a.txt", "b.txt"] {
        put(&r.root, name, "one\n");
    }
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "first"]);
    r
}

impl Repo {
    fn git(&self, args: &[&str]) -> String {
        git(&self.env, &self.root, args)
    }

    /// For a git that is to stop half way, as a merge with a conflict does.
    fn git_stops(&self, at: &str, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(at)
            .env_clear()
            .envs(self.env.ctx().env)
            .output()
            .unwrap();
        assert!(!out.status.success(), "git {args:?} went through");
    }

    async fn status_at(&self, at: &str, etag: Option<&str>) -> Reply {
        let query = Query::of(Some(&format!("cwd={at}")));
        routes::status(self.env.arc(), query, etag.map(str::to_string)).await
    }

    async fn status(&self) -> Value {
        body(&self.status_at(&self.root, None).await)
    }

    async fn shown(&self) -> String {
        self.status().await["commitState"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn post(&self, op: &str, token: Option<&str>, mut sent: Value) -> (u16, Value) {
        sent["cwd"] = json!(self.root);
        let request = routes::Request {
            ctx: self.env.arc(),
            confirms: self.confirms.clone(),
            token: token.map(str::to_string),
            body: serde_json::to_vec(&sent).unwrap(),
        };
        let reply = match op {
            "confirm" => routes::confirm(request).await,
            _ => routes::commit(request).await,
        };
        (reply.status, body(&reply))
    }

    fn subjects(&self) -> String {
        self.git(&["log", "--format=%s"])
    }
}

const CHANGED: &str = "The repository changed since it was shown. Nothing was committed.";

#[tokio::test]
async fn a_commit_takes_what_was_shown() {
    let r = repo();
    put(&r.root, "a.txt", "two\n");
    r.git(&["add", "a.txt"]);
    let shown = r.shown().await;
    // Not staged, not part of the commit: these change nothing about it.
    put(&r.root, "b.txt", "two\n");
    put(&r.root, "a.txt", "three\n");
    put(&r.root, "new.txt", "n\n");
    assert_eq!(r.shown().await, shown);
    let sent = json!({ "message": "second", "expected": shown });
    let (status, said) = r.post("commit", None, sent).await;
    assert_eq!((status, &said["ok"]), (200, &json!(true)), "{said}");
    assert_eq!(r.subjects(), "second\nfirst");
}

#[tokio::test]
async fn a_commit_of_an_older_state_does_nothing() {
    type Change = fn(&Repo);
    let changes: [(&str, Change); 6] = [
        ("one more file staged", |r| {
            put(&r.root, "b.txt", "two\n");
            r.git(&["add", "b.txt"]);
        }),
        ("another content of the same file staged", |r| {
            put(&r.root, "a.txt", "three\n");
            r.git(&["add", "a.txt"]);
        }),
        ("another mode of the same file staged", |r| {
            r.git(&["update-index", "--chmod=+x", "a.txt"]);
        }),
        ("the staged file unstaged and another one staged", |r| {
            r.git(&["reset", "-q", "a.txt"]);
            put(&r.root, "b.txt", "two\n");
            r.git(&["add", "b.txt"]);
        }),
        ("a commit with the same files staged after it", |r| {
            r.git(&["stash", "-q"]);
            r.git(&["commit", "-q", "--allow-empty", "-m", "from outside"]);
            r.git(&["stash", "pop", "-q", "--index"]);
        }),
        ("another branch at the same commit", |r| {
            r.git(&["switch", "-q", "-c", "other"]);
        }),
    ];
    for (what, change) in changes {
        for amend in [false, true] {
            let r = repo();
            put(&r.root, "a.txt", "two\n");
            r.git(&["add", "a.txt"]);
            let shown = r.shown().await;
            change(&r);
            let (head, index) = (r.git(&["rev-parse", "HEAD"]), r.git(&["write-tree"]));
            let sent = json!({ "message": "second", "amend": amend, "expected": shown });
            let (status, said) = r.post("commit", None, sent).await;
            let want = json!({ "error": "state-changed", "reason": CHANGED });
            assert_eq!((status, said), (409, want), "{what}, amend {amend}");
            assert_eq!(r.git(&["rev-parse", "HEAD"]), head, "{what}");
            assert_eq!(r.git(&["write-tree"]), index, "{what}");
        }
    }
}

#[tokio::test]
async fn a_request_that_does_not_say_what_it_showed_commits_what_is_staged() {
    let r = repo();
    put(&r.root, "a.txt", "two\n");
    r.git(&["add", "a.txt"]);
    let (status, _) = r.post("commit", None, json!({ "message": "second" })).await;
    assert_eq!(status, 200);
    // What is no text was not shown by anybody.
    put(&r.root, "a.txt", "three\n");
    r.git(&["add", "a.txt"]);
    let odd = json!({ "message": "third", "expected": 7 });
    assert_eq!(r.post("commit", None, odd).await.0, 409);
}

/// A repository that stands in the middle of `what`, with its conflict solved
/// and staged.
fn half_way(what: &str) -> Repo {
    let r = repo();
    r.git(&["switch", "-q", "-c", "side"]);
    put(&r.root, "a.txt", "side\n");
    r.git(&["commit", "-qam", "side"]);
    r.git(&["switch", "-q", "main"]);
    put(&r.root, "a.txt", "main\n");
    r.git(&["commit", "-qam", "main"]);
    if what == "revert" {
        put(&r.root, "a.txt", "later\n");
        r.git(&["commit", "-qam", "later"]);
        r.git_stops(&r.root, &["revert", "--no-edit", "HEAD~1"]);
    } else {
        r.git_stops(&r.root, &[what, "side"]);
    }
    put(&r.root, "a.txt", "solved\n");
    r.git(&["add", "a.txt"]);
    r
}

#[tokio::test]
async fn an_open_operation_is_named_and_asked_about() {
    for (what, named) in [
        ("merge", "a merge is open"),
        ("rebase", "a rebase is open"),
        ("cherry-pick", "a cherry-pick is open"),
        ("revert", "a revert is open"),
    ] {
        let r = half_way(what);
        let before = r.subjects();
        let state = r.status().await;
        assert_eq!(state["operation"], json!(what), "{state}");
        let sent = json!({ "message": "through", "expected": state["commitState"] });
        let (status, asked) = r.post("commit", None, sent.clone()).await;
        assert_eq!((status, &asked["error"]), (409, &json!("needs-confirm")));
        let reason = asked["reason"].as_str().unwrap();
        assert!(reason.contains(named), "{what}: {reason}");
        assert_eq!(r.subjects(), before, "{what}: nothing before the answer");
        let (status, minted) = r.post("confirm", None, json!({ "op": asked["op"] })).await;
        assert_eq!(status, 200, "{minted}");
        assert_eq!(minted["reason"], asked["reason"]);
        let token = minted["token"].as_str().unwrap();
        let (status, said) = r.post("commit", Some(token), sent).await;
        assert_eq!(status, 200, "{what}: {said}");
        assert!(r.subjects().starts_with("through\n"), "{what}");
        if what != "rebase" {
            assert!(r.status().await.get("operation").is_none(), "{what}");
        }
    }
}

#[tokio::test]
async fn an_operation_opened_after_the_look_stops_the_commit() {
    let r = repo();
    r.git(&["switch", "-q", "-c", "side"]);
    put(&r.root, "b.txt", "side\n");
    r.git(&["commit", "-qam", "side"]);
    r.git(&["switch", "-q", "main"]);
    let shown = r.shown().await;
    r.git(&["merge", "-q", "--no-ff", "--no-commit", "side"]);
    let sent = json!({ "message": "mine", "expected": shown });
    let (status, said) = r.post("commit", None, sent).await;
    assert_eq!((status, &said["error"]), (409, &json!("state-changed")));
    assert_eq!(r.subjects(), "first");
}

#[tokio::test]
async fn an_operation_is_that_of_its_own_worktree() {
    let r = half_way("merge");
    let (_elsewhere, path) = folder();
    let tree = format!("{path}/tree");
    r.git(&["worktree", "add", "-q", "-b", "tab", &tree, "HEAD"]);
    r.env.register(&tree);
    let there = body(&r.status_at(&tree, None).await);
    assert_eq!(there["enabled"], true);
    assert!(there.get("operation").is_none(), "{there}");
    r.git_stops(&tree, &["merge", "side"]);
    let there = body(&r.status_at(&tree, None).await);
    assert_eq!(there["operation"], "merge");
}

#[tokio::test]
async fn an_unchanged_state_is_304_and_an_opened_merge_is_not() {
    let r = repo();
    r.git(&["branch", "side"]);
    let first = r.status_at(&r.root, None).await;
    let etag = |reply: &Reply| {
        let found = reply.headers.iter().find(|(name, _)| *name == "etag");
        found.unwrap().1.clone()
    };
    let seen = etag(&first);
    assert_eq!(r.status_at(&r.root, Some(&seen)).await.status, 304);
    // MERGE_HEAD alone, with no file changed, is a change too.
    let head = r.git(&["rev-parse", "HEAD"]);
    put(&r.root, ".git/MERGE_HEAD", format!("{head}\n"));
    let merging = r.status_at(&r.root, Some(&seen)).await;
    assert_eq!(merging.status, 200);
    assert_ne!(etag(&merging), seen);
}

#[tokio::test]
async fn the_graph_tells_a_remote_branch_from_a_local_one_with_a_slash() {
    let r = repo();
    r.git(&["branch", "feature/x"]);
    r.git(&["tag", "v1"]);
    r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    r.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let query = Query::of(Some(&format!("cwd={}", r.root)));
    let graph = body(&routes::graph(r.env.arc(), query).await);
    let commit = &graph["commits"][0];
    let refs: Vec<&str> = commit["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(refs[..2], ["HEAD", "main"]);
    for want in ["feature/x", "tag: v1", "origin/main"] {
        assert!(refs.contains(&want), "{want}: {refs:?}");
    }
    assert_eq!(refs.len(), 5, "{refs:?}");
    assert_eq!(commit["remoteRefs"], json!(["origin/main"]));
}
