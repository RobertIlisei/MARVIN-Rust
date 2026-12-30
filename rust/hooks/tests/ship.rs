//! `design-hooks.test.ts`: the Bash searches and the ship-review gate.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::json;

const COMMIT: &str = "git commit -m x";

/// Files with `lines` lines each, staged.
fn stage(p: &Project, files: &[&str], lines: usize) {
    for f in files {
        p.write(f, &"x\n".repeat(lines));
    }
    p.git(&["add", "-A"]);
}

fn repo(files: &[&str], lines: usize) -> Project {
    let p = Project::new();
    p.repo();
    stage(&p, files, lines);
    p
}

async fn ran(p: &Project, ctx: &mut DesignCtx, skill: &str) {
    p.skill(ctx, skill, true).await;
}

#[tokio::test]
async fn a_search_through_bash_is_a_search() {
    let p = Project::new();
    p.graph();
    let (root, src) = (p.cwd(), p.path("src"));
    for (command, refused) in [
        (format!(r#"rg -n "validateProjectCwd" {src}"#), true),
        (format!(r#"grep -rn "foo" {src}"#), true),
        (format!(r#"find {src} -name "*.ts""#), true),
        (format!(r#"cd {root} && rg -n "pattern""#), true),
        (
            format!(r#"cd {root} && make smoke 2>&1 | grep -i "FAIL""#),
            false,
        ),
        ("ps -Ao pid,command | grep java".into(), false),
        (r#"rg -n "x" /etc"#.into(), false),
        (format!("cd {root} && git status --short"), false),
        (format!("cd {root} && make fast"), false),
    ] {
        let mut ctx = p.ctx();
        let said = p.bash(&mut ctx, &command).await;
        assert_eq!(said.deny.is_some(), refused, "{command}");
        // Without a path `rg` would wait for input: another rule refuses it.
        if refused && !command.ends_with("\"pattern\"") {
            assert!(said.deny.unwrap().contains("graphify-first"), "{command}");
        }
    }
    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    assert_eq!(
        p.bash(&mut ctx, &format!("rg -n auth {src}")).await.deny,
        None
    );

    let target = |command: &str| bash_search_target(&json!({"command": command}), &root);
    assert!(target(&format!("rg x {root}")).is_some());
    assert!(target("cat foo.txt | rg x").is_none());
    assert!(target("").is_none());
    assert!(bash_search_target(&json!({}), &root).is_none());

    let mut ctx = p.ctx();
    p.allowed(&mut ctx, "mcp__marvin-graph__graph_search", json!({}))
        .await;
    let search = json!({"command": format!("rg -n alpha {src}")});
    p.allowed(&mut ctx, "Bash", search.clone()).await;
    p.allowed(&mut ctx, "Bash", search).await;
    let make = json!({"command": format!("cd {root} && make fast")});
    p.allowed(&mut ctx, "Bash", make).await;
    assert_eq!(ctx.novel_files_since_graph, 1);
}

async fn diff_of(p: &Project, command: &str) -> Option<ShipDiff> {
    let parsed = parse_commit_command(command).unwrap();
    collect_commit_diff(&p.marks, &p.cwd(), &parsed).await
}

fn diff(files: &[&str], changed_lines: u64, moved_from: &[&str]) -> ShipDiff {
    let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
    ShipDiff {
        files: own(files),
        changed_lines,
        moved_from: own(moved_from),
    }
}

fn skills(d: &ShipDiff) -> Vec<&'static str> {
    classify_ship_diff(d)
        .iter()
        .map(|n| match n.skill {
            Review::PrReview => "pr-review",
            Review::SecurityAudit => "security-audit",
        })
        .collect()
}

#[tokio::test]
async fn names_outside_ascii_are_read_as_they_are() {
    let p = Project::new();
    p.git(&["init", "-q"]);
    p.git(&["config", "core.quotePath", "true"]);
    p.git(&["commit", "-qm", "init", "--allow-empty"]);
    stage(&p, &["né.sh"], 1);
    assert_eq!(diff_of(&p, COMMIT).await.unwrap().files, ["né.sh"]);

    let p = Project::new();
    p.repo();
    p.write("old name.sh", "a body long enough to be seen as a rename\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "old"]);
    p.git(&["mv", "old name.sh", "na\"me.sh"]);
    p.write("né x.sh", "echo\n");
    p.write("a[1].sh", "echo\necho\n");
    assert_eq!(diff_of(&p, COMMIT).await.unwrap().files, ["na\"me.sh"]);
    let mut all = diff_of(&p, "git add -A && git commit -m x")
        .await
        .unwrap()
        .files;
    all.sort();
    assert_eq!(all, ["a[1].sh", "na\"me.sh", "né x.sh"]);
}

#[tokio::test]
async fn the_first_commit_is_reviewed() {
    for format in ["sha1", "sha256"] {
        let p = Project::new();
        p.git(&["init", "-q", &format!("--object-format={format}")]);
        stage(&p, &["run.sh"], 2);
        let read = diff_of(&p, COMMIT).await;
        assert_eq!(read, Some(diff(&["run.sh"], 2, &[])), "{format}");
    }
}

#[tokio::test]
async fn a_file_moved_off_a_boundary_path_keeps_its_reviews() {
    let p = Project::new();
    p.repo();
    p.write("auth/login.ts", "a\nb\nc\n");
    p.write("deploy.sh", "d\ne\nf\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "two"]);
    p.git(&["mv", "auth/login.ts", "greeting.ts"]);
    let staged = diff_of(&p, COMMIT).await.unwrap();
    assert_eq!(staged, diff(&["greeting.ts"], 3, &["auth/login.ts"]));
    let both = ["security-audit", "pr-review"];
    assert_eq!(skills(&staged), both);
    assert_eq!(
        skills(&diff_of(&p, "git commit -am x").await.unwrap()),
        both
    );
    p.git(&["commit", "-qm", "moved"]);
    p.git(&["mv", "deploy.sh", "notes.md"]);
    assert_eq!(skills(&diff_of(&p, COMMIT).await.unwrap()), both);
    p.git(&["reset", "-q", "--hard"]);
    std::fs::rename(p.root.join("deploy.sh"), p.root.join("notes.md")).unwrap();
    let added = diff_of(&p, "git add -A && git commit -m x").await.unwrap();
    assert_eq!(skills(&added), both);
    assert!(skills(&diff(&["docs/b.md"], 80, &["a.md"])).is_empty());
}

#[tokio::test]
async fn no_git_no_refusal() {
    let p = Project::new();
    assert_eq!(diff_of(&p, COMMIT).await, None);
    let mut ctx = p.ctx();
    assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None);
    let p = repo(&[".env"], 1);
    let mut ctx = p.ctx();
    assert_eq!(p.bash(&mut ctx, "git push origin main").await.deny, None);
    let env = json!({"file_path": p.path("notes.txt")});
    assert_eq!(p.pre(&mut ctx, "Edit", env).await.deny, None);
}

#[test]
fn commit_commands() {
    let parsed = |command| parse_commit_command(command);
    let is = |command, dir: Option<&str>, add_all, add_paths: &[&str], commit_all| {
        let got = parsed(command).unwrap();
        assert_eq!(
            (got.dir.as_deref(), got.add_all, got.commit_all),
            (dir, add_all, commit_all),
            "{command}"
        );
        assert_eq!(got.add_paths, add_paths, "{command}");
    };
    assert_eq!(parsed("git status"), None);
    is(COMMIT, None, false, &[], false);
    is(
        "cd /repo && git add -A && git commit -m 'feat: x' && git push",
        Some("/repo"),
        true,
        &[],
        false,
    );
    is(
        "git -C /repo add src/a.ts docs/b.md; git -C /repo commit -am x",
        Some("/repo"),
        false,
        &["src/a.ts", "docs/b.md"],
        true,
    );
    let heredoc = "cd /r\ngit add .\ngit commit -m \"$(cat <<'EOF'\nline one\nEOF\n)\"";
    is(heredoc, Some("/r"), true, &[], false);
    is("git commit --amend --no-edit", None, false, &[], false);
}

#[test]
fn which_diffs_want_which_review() {
    assert!(skills(&diff(&[], 0, &[])).is_empty());
    assert!(skills(&diff(&["docs/adr/0001.md", "README.md"], 900, &[])).is_empty());
    assert!(skills(&diff(&["pnpm-lock.yaml"], 900, &[])).is_empty());
    assert!(skills(&diff(&["src/a.ts"], 12, &[])).is_empty());
    assert_eq!(skills(&diff(&["src/a.ts"], 51, &[])), ["pr-review"]);
    let four = diff(&["a.ts", "b.ts", "c.ts", "d.ts"], 4, &[]);
    assert_eq!(skills(&four), ["pr-review"]);
    let ops = diff(&[".gitlab-ci.yml", "scripts/ci-fetch-secrets.sh"], 6, &[]);
    assert_eq!(skills(&ops), ["security-audit", "pr-review"]);
    assert!(
        classify_ship_diff(&ops)[0]
            .reason
            .contains(".gitlab-ci.yml (CI pipeline)")
    );
    assert!(skills(&diff(&["src/auth/login.test.ts"], 3, &[])).is_empty());
    for f in [
        ".gitlab-ci.yml",
        "infrastructure/sudoers.d/gitlab-runner",
        "scripts/prod-backup-dump.sh",
        ".env.production",
        "src/auth/token-store.ts",
        "db/migrations/001.sql",
    ] {
        assert!(matching_boundary(f).is_some(), "{f}");
    }
    assert!(matching_boundary("apps/api/src/main/java/Foo.java").is_none());
    assert!(matching_boundary("docs/runbooks/prod-deploy.md").is_none());
}

fn asks(said: &Said, skill: &str) -> bool {
    let text = said.deny.as_deref().unwrap_or_default();
    text.contains(&format!("skill: \"{skill}\""))
}

#[tokio::test]
async fn a_boundary_commit_needs_both_skills() {
    let p = repo(&[".gitlab-ci.yml", "src/x.ts"], 10);
    let mut ctx = p.ctx();
    let first = p.bash(&mut ctx, COMMIT).await;
    assert!(asks(&first, "security-audit") && asks(&first, "pr-review"));
    ran(&p, &mut ctx, "marvin:security-audit").await;
    let second = p.bash(&mut ctx, COMMIT).await;
    assert!(asks(&second, "pr-review") && !asks(&second, "security-audit"));
    ran(&p, &mut ctx, "pr-review").await;
    assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None);
}

#[tokio::test]
async fn a_reviewable_commit_needs_the_change_impact() {
    let p = repo(&["a.ts", "b.ts", "c.ts", "d.ts"], 20);
    p.graph();
    let mut ctx = p.ctx();
    ran(&p, &mut ctx, "pr-review").await;
    let deny = p.bash(&mut ctx, COMMIT).await.deny.unwrap();
    assert!(
        deny.contains("graph_change_impact") && deny.contains("cross-layer reference"),
        "{deny}"
    );
    p.allowed(
        &mut ctx,
        "mcp__marvin-graph__graph_change_impact",
        json!({}),
    )
    .await;
    assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None);

    // Small and docs-only commits are exempt; a rule that gives way refuses
    // twice, then the commit goes on.
    for (files, lines) in [
        (&["src/a.ts"][..], 5),
        (&["docs/a.md", "docs/b.md"][..], 200),
    ] {
        let p = repo(files, lines);
        p.graph();
        let mut ctx = p.ctx();
        assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None, "{files:?}");
    }
    let p = repo(&[".gitlab-ci.yml"], 3);
    p.graph();
    p.gives_way("builtin:ship-impact");
    let mut ctx = p.ctx();
    ran(&p, &mut ctx, "pr-review").await;
    ran(&p, &mut ctx, "security-audit").await;
    assert!(p.bash(&mut ctx, "git commit -m 1").await.deny.is_some());
    assert!(p.bash(&mut ctx, "git commit -m 2").await.deny.is_some());
    assert_eq!(p.bash(&mut ctx, "git commit -m 3").await.deny, None);
}

#[tokio::test]
async fn how_long_a_review_holds() {
    let p = repo(&["a.ts", "b.ts", "c.ts", "d.ts", "e.ts"], 16);
    let mut t1 = p.ctx();
    ran(&p, &mut t1, "pr-review").await;
    for command in ["git commit -m one", "git commit -m two"] {
        assert_eq!(p.bash(&mut t1, command).await.deny, None);
    }
    let mut t2 = p.ctx();
    assert!(p.bash(&mut t2, "git commit -m three").await.deny.is_some());
    ran(&p, &mut t2, "pr-review").await;
    assert_eq!(p.bash(&mut t2, "git commit -m three").await.deny, None);
    let mut t3 = p.ctx();
    assert!(p.bash(&mut t3, "git commit -m four").await.deny.is_some());
}

#[tokio::test]
async fn a_review_that_gives_way_and_one_that_does_not() {
    let p = repo(&["a.ts", "b.ts", "c.ts", "d.ts"], 20);
    p.gives_way("builtin:ship-review");
    let mut ctx = p.ctx();
    assert!(p.bash(&mut ctx, COMMIT).await.deny.is_some());
    assert!(p.bash(&mut ctx, COMMIT).await.deny.is_some());
    assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None);

    let p = repo(&[".env"], 1);
    let mut ctx = p.ctx();
    for _ in 0..5 {
        assert!(p.bash(&mut ctx, COMMIT).await.deny.is_some());
    }
    let past = p.bash(&mut ctx, COMMIT).await.deny.unwrap();
    assert!(past.contains("stop and tell the user"), "{past}");
    assert!(!past.contains("the commit is allowed"));
    ran(&p, &mut ctx, "security-audit").await;
    ran(&p, &mut ctx, "pr-review").await;
    assert_eq!(p.bash(&mut ctx, COMMIT).await.deny, None);
}

#[tokio::test]
async fn a_tab_is_judged_on_its_own_checkout() {
    let p = repo(&[".env"], 1);
    let tab = p.path(".marvin/worktrees/tab-x");
    p.git(&["worktree", "add", "-q", "-b", "tab-x", &tab]);
    let other = p.path(".marvin/worktrees/tab-y");
    p.git(&["worktree", "add", "-q", "-b", "tab-y", &other]);
    let of = |dir: &str| {
        DesignCtx::new(TurnSetup {
            session_cwd: dir.into(),
            ..p.setup()
        })
    };
    // The main checkout's staged `.env` is not the tab's commit.
    let mut a = of(&tab);
    assert_eq!(p.bash(&mut a, COMMIT).await.deny, None);
    for dir in [&tab, &other] {
        let file = std::path::Path::new(dir).join(".env");
        write(&file, "x\n");
        git(std::path::Path::new(dir), &["add", "-A"]);
    }
    let mut a = of(&tab);
    ran(&p, &mut a, "security-audit").await;
    ran(&p, &mut a, "pr-review").await;
    assert_eq!(p.bash(&mut a, COMMIT).await.deny, None);
    let mut b = of(&other);
    assert!(p.bash(&mut b, COMMIT).await.deny.is_some());
}
