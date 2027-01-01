//! ADR-0104, the addendum on merges: of an open merge of the project's line the
//! review counts what the tab itself brings.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use common::*;
use marvin_hooks::*;
use serde_json::{Value, json};

const CI: &str = ".github/workflows/deploy.yml";
const COMMIT: &str = "git commit -m merge";

/// A project on `main` and a tab's worktree cut from it.
struct Two {
    p: Project,
    tab: PathBuf,
}

/// Runs git where a conflict is an answer too.
fn try_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        write(&dir.join(name), text);
    }
    git(dir, &["add", "-A", "."]);
    git(dir, &["commit", "-qm", "work"]);
}

fn lines(n: usize, word: &str) -> String {
    format!("{word}\n").repeat(n)
}

impl Two {
    /// The line goes on with a CI file, a script and a large source file.
    fn new() -> Two {
        let two = Two::cut();
        two.line(&[
            (CI, "on: push\n"),
            ("deploy.sh", "echo\n"),
            ("src/large.ts", &lines(200, "x")),
            ("shared.ts", "one\ntwo\nthree\nfour\nline\n"),
        ]);
        two
    }

    fn cut() -> Two {
        let p = Project::new();
        p.repo();
        p.write(".gitignore", ".marvin/\n");
        commit(
            &p.root,
            &[
                ("shared.ts", "one\ntwo\nthree\nfour\nfive\n"),
                ("old.sh", "echo old\n"),
            ],
        );
        let tab = p.root.join(".marvin/worktrees/tab-a");
        p.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "tab-a",
            tab.to_str().unwrap(),
        ]);
        Two { p, tab }
    }

    fn line(&self, files: &[(&str, &str)]) {
        commit(&self.p.root, files);
    }

    fn own(&self, files: &[(&str, &str)]) {
        commit(&self.tab, files);
    }

    fn merge(&self, what: &str) {
        try_git(&self.tab, &["merge", "--no-commit", "--no-ff", what]);
        let git_dir = try_git(&self.tab, &["rev-parse", "--absolute-git-dir"]);
        assert!(Path::new(&git_dir).join("MERGE_HEAD").exists());
    }

    fn stage(&self, name: &str, text: &str) {
        write(&self.tab.join(name), text);
        git(&self.tab, &["add", name]);
    }

    fn ctx(&self) -> DesignCtx {
        DesignCtx::new(TurnSetup {
            session_cwd: self.tab.to_str().unwrap().into(),
            ..self.p.setup()
        })
    }

    async fn says_with(&self, command: &str, meta: Option<Value>) -> Said {
        let input = json!({"command": command});
        self.p
            .pre_with(&mut self.ctx(), "Bash", input, meta, &[])
            .await
    }

    async fn says(&self, command: &str) -> Said {
        self.says_with(command, cut_from("main")).await
    }

    /// The refusal, which has to be one of the review.
    async fn refusal(&self, command: &str) -> String {
        let deny = self.says(command).await.deny.expect(command);
        assert!(deny.contains("ship-review gate"), "{deny}");
        deny
    }
}

fn cut_from(line: &str) -> Option<Value> {
    Some(json!({"tree": {"mode": "worktree", "branch": "tab-a", "baseRef": line}}))
}

fn left_out(said: &Said) -> Option<Value> {
    said.effects.iter().find_map(|e| match e {
        Effect::Telemetry(t) if t["kind"] == "ship.review.merge" => Some(t.clone()),
        _ => None,
    })
}

fn counted_in_full(deny: &str, why: &str) -> bool {
    deny.contains("every file of it counts") && deny.contains(why)
}

#[tokio::test]
async fn what_the_line_brought_needs_no_review_here() {
    let two = Two::new();
    two.own(&[("mine.ts", "a\n")]);
    two.merge("main");
    let said = two.says(COMMIT).await;
    assert_eq!(said.deny, None);
    let log = left_out(&said).expect("the pass is on record");
    assert_eq!(
        (&log["line"], &log["leftOut"], &log["files"]),
        (&json!("main"), &json!(4), &json!(0))
    );
    assert!(
        !said
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Unreviewed(_)))
    );
    // What is written down about the session has the whole commit.
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: two.tab.to_str().unwrap().into(),
        spine_session: Some(("proj".into(), "s1".into())),
        ..two.p.setup()
    });
    let input = json!({"command": COMMIT});
    let said = two
        .p
        .pre_with(&mut ctx, "Bash", input, cut_from("main"), &[])
        .await;
    let sealed = said.effects.iter().find_map(|e| match e {
        Effect::CommittedPaths(files) => Some(files.len()),
        _ => None,
    });
    assert_eq!((said.deny, sealed), (None, Some(4)));

    // Deleted and made executable on the line, and a newer merge base.
    git(&two.tab, &["commit", "-qm", "merge"]);
    git(&two.p.root, &["rm", "-q", "old.sh"]);
    git(&two.p.root, &["update-index", "--chmod=+x", "deploy.sh"]);
    git(&two.p.root, &["commit", "-qm", "more"]);
    two.merge("main");
    assert_eq!(two.says(COMMIT).await.deny, None);
}

#[tokio::test]
async fn only_what_is_on_the_local_line() {
    let two = Two::new();
    two.merge("main");
    for (meta, why) in [
        (None, "no record of the line"),
        (cut_from(""), "no record of the line"),
        (cut_from("gone"), "no local branch `gone`"),
        (cut_from("marvin/tab/x"), "`marvin/tab/x` is a tab's branch"),
    ] {
        let deny = two.says_with(COMMIT, meta).await.deny.unwrap();
        assert!(counted_in_full(&deny, why), "{deny}");
        assert!(deny.contains("seals 4 files"), "{deny}");
    }

    // Another tab's branch, a remote's, and the line with more on top of it.
    for from in ["refs/heads/tab-b", "refs/remotes/origin/main"] {
        let two = Two::new();
        git(&two.p.root, &["checkout", "-qb", "side"]);
        two.line(&[("more.sh", "echo\n")]);
        git(&two.p.root, &["update-ref", from, "side"]);
        git(&two.p.root, &["checkout", "-q", "main"]);
        two.merge(from);
        let deny = two.refusal(COMMIT).await;
        assert!(
            counted_in_full(&deny, "not on the local branch `main`"),
            "{deny}"
        );
    }

    // A project beside this one, with a line of the same name.
    let (two, other) = (Two::new(), Two::new());
    other.merge("main");
    let command = format!("git -C {} commit -m x", other.tab.display());
    let deny = two.refusal(&command).await;
    assert!(counted_in_full(&deny, "another repository"), "{deny}");

    // Two at once: one of them is not on the line.
    let two = Two::new();
    git(&two.p.root, &["checkout", "-qb", "side", "HEAD~1"]);
    two.line(&[("more.sh", "echo\n")]);
    git(&two.p.root, &["checkout", "-q", "main"]);
    try_git(
        &two.tab,
        &["merge", "--no-commit", "--no-ff", "main", "side"],
    );
    let deny = two.refusal(COMMIT).await;
    assert!(counted_in_full(&deny, "several branches"), "{deny}");
}

/// The line that a tab moved itself, from its own checkout.
#[tokio::test]
async fn a_line_moved_from_outside_its_checkout() {
    for message in [&[][..], &["-m", "commit: x"]] {
        let two = Two::cut();
        two.own(&[("auth/login.ts", "open\n")]);
        let made = try_git(&two.tab, &["rev-parse", "HEAD"]);
        git(&two.tab, &["reset", "-q", "--hard", "HEAD~1"]);
        let mut args = vec!["update-ref"];
        args.extend(message);
        args.extend(["refs/heads/main", &made]);
        git(&two.tab, &args);
        two.merge("main");
        let deny = two.refusal(COMMIT).await;
        assert!(
            counted_in_full(&deny, "moved from outside the checkout"),
            "{deny}"
        );
    }
    // In the checkout that has it, but not by a commit or a merge.
    let two = Two::cut();
    git(&two.p.root, &["checkout", "-qb", "side"]);
    two.line(&[("more.sh", "echo\n")]);
    git(&two.p.root, &["checkout", "-q", "main"]);
    git(&two.p.root, &["update-ref", "refs/heads/main", "side"]);
    two.merge("main");
    let deny = two.refusal(COMMIT).await;
    assert!(counted_in_full(&deny, "moved from outside"), "{deny}");

    // In the same command as the commit, the line is read as it was before.
    let two = Two::new();
    git(&two.p.root, &["checkout", "-qb", "side"]);
    two.line(&[("more.sh", "echo\n")]);
    git(&two.p.root, &["checkout", "-q", "main"]);
    two.merge("side");
    let both = format!("git update-ref refs/heads/main side && {COMMIT}");
    let deny = two.refusal(&both).await;
    assert!(deny.contains("seals 5 files"), "{deny}");
}

#[tokio::test]
async fn what_the_tab_changed_in_the_merge_counts() {
    // An edit in a file the line brought.
    let two = Two::new();
    two.merge("main");
    two.stage(CI, "on: tag\n");
    let deny = two.refusal(COMMIT).await;
    assert!(
        deny.contains("seals 1 file /") && deny.contains(CI),
        "{deny}"
    );
    assert!(deny.contains("3 files of it are not counted"), "{deny}");
    assert!(deny.contains("already on `main`"), "{deny}");
    assert!(!deny.contains("large.ts") && !deny.contains("deploy.sh"));

    // Only its mode.
    let two = Two::new();
    two.merge("main");
    git(&two.tab, &["update-index", "--chmod=+x", "deploy.sh"]);
    assert!(two.refusal(COMMIT).await.contains("deploy.sh"));

    // A file of its own, and a file of the line's taken away again.
    let two = Two::new();
    two.merge("main");
    two.stage("auth/login.ts", "a\n");
    assert!(two.refusal(COMMIT).await.contains("auth/login.ts"));
    let two = Two::new();
    two.merge("main");
    git(&two.tab, &["rm", "-qf", "deploy.sh"]);
    assert!(two.refusal(COMMIT).await.contains("deploy.sh"));

    // The large file stays out of the lines as well.
    let two = Two::new();
    two.merge("main");
    two.stage("small.ts", "a\nb\n");
    let said = two.says(COMMIT).await;
    assert_eq!(said.deny, None);
    let log = left_out(&said).unwrap();
    assert_eq!(
        (&log["files"], &log["changedLines"]),
        (&json!(1), &json!(2))
    );
    let two = Two::new();
    two.merge("main");
    two.stage("mid.ts", &lines(60, "a"));
    let deny = two.refusal(COMMIT).await;
    assert!(deny.contains("1 file / 60 changed lines"), "{deny}");
}

#[tokio::test]
async fn both_sides_in_one_file_count() {
    // Put together by git, without a conflict.
    let two = Two::new();
    two.own(&[("shared.ts", "mine\ntwo\nthree\nfour\nfive\n")]);
    two.merge("main");
    assert_eq!(
        std::fs::read_to_string(two.tab.join("shared.ts")).unwrap(),
        "mine\ntwo\nthree\nfour\nline\n"
    );
    let said = two.says(COMMIT).await;
    assert_eq!(left_out(&said).unwrap()["files"], 1);

    // A conflict, unresolved and however it is resolved.
    for (resolved, staged) in [
        ("<<<<<<< not yet\n", false),
        ("on: both\n", true),
        ("on: push\n", true),
        ("on: mine\n", true),
    ] {
        let two = Two::new();
        two.own(&[(CI, "on: mine\n")]);
        two.merge("main");
        write(&two.tab.join(CI), resolved);
        let command = "git add -A && git commit -m merge";
        assert!(two.refusal(command).await.contains(CI), "{resolved}");
        if staged {
            git(&two.tab, &["add", CI]);
        }
        let deny = two.refusal(COMMIT).await;
        assert!(
            deny.contains("seals 1 file /") && deny.contains(CI),
            "{resolved}: {deny}"
        );
    }
}

#[tokio::test]
async fn work_that_is_dropped_counts() {
    // The tab's own, for what the line has.
    let two = Two::new();
    two.own(&[("old.sh", "echo mine\n")]);
    two.merge("main");
    git(&two.tab, &["checkout", "-q", "main", "--", "old.sh"]);
    assert!(two.refusal(COMMIT).await.contains("old.sh"));
    // The line's, for what the tab had.
    let two = Two::new();
    two.line(&[("old.sh", "echo line\n")]);
    two.merge("main");
    git(&two.tab, &["checkout", "-q", "HEAD", "--", "old.sh"]);
    assert!(two.refusal(COMMIT).await.contains("old.sh"));
    // What the tab had of the line's already, and more, is not dropped.
    let two = Two::new();
    two.own(&[("shared.ts", "mine\ntwo\nthree\nfour\nline\n")]);
    two.merge("main");
    let said = two.says(COMMIT).await;
    assert_eq!(left_out(&said).unwrap()["files"], 0);
}

/// What the same command stages is judged as it lies there.
#[tokio::test]
async fn the_content_that_will_be_sealed() {
    for command in [
        "git add -A && git commit -m x",
        "git add . && git commit -m x",
        "git add -u\ngit commit -m x",
        "git commit -am x",
        "git commit -a --no-edit",
        "git add .github deploy.sh && git commit -m x",
        "git commit -i -m x -- .github/workflows/deploy.yml",
    ] {
        let two = Two::new();
        two.merge("main");
        assert_eq!(two.says(command).await.deny, None, "{command}");
        write(&two.tab.join(CI), "on: tag\n");
        let deny = two.refusal(command).await;
        assert!(
            deny.contains("seals 1 file /") && deny.contains(CI),
            "{command}: {deny}"
        );
        // Edited and staged, then put back: what is sealed is the line's.
        git(&two.tab, &["add", "-A"]);
        write(&two.tab.join(CI), "on: push\n");
        assert!(two.refusal(COMMIT).await.contains(CI), "the index has it");
        let joined = !command.contains('\n');
        assert_eq!(two.says(command).await.deny.is_none(), joined, "{command}");
    }
    // Of a folder, what lies outside is judged by the index.
    let two = Two::new();
    two.merge("main");
    two.stage("deploy.sh", "echo mine\n");
    write(&two.tab.join("deploy.sh"), "echo\n");
    for command in [
        "cd src && git add . && git commit -m x",
        "git add -A src && git commit -m x",
        "git add src/large.ts && git commit -m x",
        "false && git add deploy.sh; git commit -m x",
    ] {
        write(&two.tab.join("src/large.ts"), "mine\n");
        assert!(
            two.refusal(command).await.contains("deploy.sh"),
            "{command}"
        );
    }
    // Each file's lines are those of the content that will be sealed.
    let two = Two::new();
    two.merge("main");
    two.stage("mid.ts", &lines(60, "a"));
    write(&two.tab.join("mid.ts"), "a\n");
    write(&two.tab.join("small.ts"), "a\n");
    let deny = two.refusal("git add small.ts && git commit -m x").await;
    assert!(deny.contains("2 files / 62 changed lines"), "{deny}");
    let both = "git add small.ts mid.ts && git commit -m x";
    assert_eq!(two.says(both).await.deny, None);
    // A new file that the command stages.
    let two = Two::new();
    two.merge("main");
    write(&two.tab.join("auth/login.ts"), "a\n");
    assert_eq!(two.says(COMMIT).await.deny, None);
    let deny = two.refusal("git add -A && git commit -m x").await;
    assert!(
        deny.contains("auth/login.ts") && !deny.contains(CI),
        "{deny}"
    );
}

#[tokio::test]
async fn a_command_that_is_not_read_counts_in_full() {
    let two = Two::new();
    two.merge("main");
    for command in [
        "make test && git commit -m x",
        "echo x > deploy.sh && git commit -am x",
        "git checkout HEAD -- old.sh && git commit -m x",
        "git rm -q --cached old.sh && git commit -m x",
        "git add -p && git commit -m x",
        "git add -f deploy.sh && git commit -m x",
        "git add '*.sh' && git commit -m x",
        "git add $F && git commit -m x",
        "git add nothing.ts && git commit -m x",
        "git commit --pathspec-from-file=list -m x",
        "git commit -p -m x",
        "GIT_INDEX_FILE=other git commit -m x",
        "export GIT_INDEX_FILE=other; git commit -m x",
        "git -c core.fileMode=false commit -m x",
        "bash -c 'git commit -m x'",
        "git commit -m x && git commit -m y",
        "echo deploy.sh | xargs git add; git commit -m x",
        "git commit -m \"$(git stash)\"",
        "if true; then git add deploy.sh; fi; git commit -m x",
    ] {
        let deny = two.refusal(command).await;
        assert!(
            deny.contains("every file of it counts"),
            "{command}: {deny}"
        );
    }
    for command in [
        "git commit --no-edit",
        "git commit -q --no-edit 2>&1 | tail -5",
        "git status -s && git commit -F - <<'EOF'\nMerge the line\n\nmake test\nEOF",
        "git commit -m \"$(cat <<'EOF'\nMerge the line\nEOF\n)\" && git log --oneline -3; echo done",
        &format!("cd {} && git commit -qm x", two.tab.display()),
        &format!("git -C {} commit -sm x >/dev/null", two.tab.display()),
    ] {
        assert_eq!(two.says(command).await.deny, None, "{command}");
    }
}

#[tokio::test]
async fn a_merge_that_cannot_be_worked_out_counts_in_full() {
    // Two points where the sides parted.
    let two = Two::new();
    two.own(&[("mine.ts", "a\n")]);
    git(&two.p.root, &["branch", "line-was", "main"]);
    git(&two.p.root, &["merge", "-q", "--no-ff", "-m", "m", "tab-a"]);
    git(&two.tab, &["merge", "-q", "--no-ff", "-m", "m", "line-was"]);
    two.line(&[("more.sh", "echo\n")]);
    two.merge("main");
    let deny = two.refusal(COMMIT).await;
    assert!(counted_in_full(&deny, "parted"), "{deny}");

    let two = Two::new();
    two.merge("main");
    let git_dir = try_git(&two.tab, &["rev-parse", "--absolute-git-dir"]);
    let file = Path::new(&git_dir).join("MERGE_HEAD");
    for text in ["", "main\n", "0123\n"] {
        std::fs::write(&file, text).unwrap();
        let deny = two.refusal(COMMIT).await;
        assert!(counted_in_full(&deny, "MERGE_HEAD"), "{deny}");
    }
    std::fs::write(&file, format!("{}\n", "1".repeat(40))).unwrap();
    let deny = two.refusal(COMMIT).await;
    assert!(counted_in_full(&deny, "git could not"), "{deny}");

    // An object of the line with another put in its place.
    let two = Two::new();
    two.merge("main");
    two.stage(CI, "on: tag\n");
    let tree = try_git(&two.tab, &["write-tree"]);
    let parent = try_git(&two.tab, &["rev-parse", "main~1"]);
    let forged = try_git(&two.tab, &["commit-tree", &tree, "-p", &parent, "-m", "x"]);
    git(&two.tab, &["replace", "main", &forged]);
    assert!(two.refusal(COMMIT).await.contains(CI));
}

/// An ordinary commit beside another checkout's merge, and the other rules on
/// this one.
#[tokio::test]
async fn nothing_else_changes() {
    let two = Two::new();
    two.stage(CI, "on: push\n");
    let deny = two.refusal(COMMIT).await;
    assert!(!deny.contains("merge is open"), "{deny}");
    let marked = try_git(&two.p.root, &["rev-parse", "HEAD"]);
    std::fs::write(two.p.root.join(".git/MERGE_HEAD"), format!("{marked}\n")).unwrap();
    let deny = two.refusal(COMMIT).await;
    assert!(!deny.contains("merge is open"), "{deny}");

    // The change impact is asked for the whole commit.
    let two = Two::new();
    two.p.graph();
    two.merge("main");
    let deny = two.says(COMMIT).await.deny.unwrap();
    assert!(
        deny.contains("ship-impact gate") && !deny.contains("ship-review gate"),
        "{deny}"
    );
    assert!(deny.contains("seals 4 files"), "{deny}");

    // So is an accepted rule about sensitive files.
    let two = Two::new();
    two.merge("main");
    let rule = json!({"message": "The CI needs its skill.", "trigger": {"tool": "^Bash$",
        "field": "command", "pattern": "git commit", "paths": ["*.sh", "**/*.yml"],
        "requireSkillThisSession": ["ci-check"]}});
    two.p.rows(vec![row("mine", "deny", rule)]);
    let deny = two.says(COMMIT).await.deny.unwrap();
    assert!(deny.contains("The CI needs its skill."), "{deny}");

    // And a number that another tree has too.
    let two = Two::cut();
    two.line(&[("db/0007-line.ts", "a\n")]);
    two.own(&[("db/0007-mine.ts", "b\n")]);
    two.merge("main");
    let deny = two.says(COMMIT).await.deny.unwrap();
    assert!(deny.contains("share a number"), "{deny}");
}

/// A merge that the gate let pass is not reported afterwards, and one that it
/// would have held is.
#[tokio::test(flavor = "multi_thread")]
async fn the_look_afterwards_agrees() {
    use marvin_base::projects::slugify_work_dir;
    let after = async |two: &Two, held: bool| -> Vec<String> {
        assert_eq!(two.says(COMMIT).await.deny.is_some(), held);
        let id = slugify_work_dir(&two.p.cwd());
        let none = marvin_practice::sets::Set::Blank;
        let to = two.p.rules.target(Some(&id), none, None);
        two.p.rules.choose(&id, to).unwrap();
        let mut ctx = two.ctx();
        let input = json!({"command": COMMIT});
        let pre = two
            .p
            .pre_with(&mut ctx, "Bash", input.clone(), cut_from("main"), &[])
            .await;
        assert_eq!(pre.deny, None);
        git(&two.tab, &["commit", "-qm", "merge"]);
        let effects = two.p.after(&mut ctx, "Bash", input, true).await;
        let mut missed: Vec<String> = pre
            .effects
            .iter()
            .chain(&effects)
            .filter_map(|e| match e {
                Effect::Unreviewed(skills) => Some(skills.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        missed.sort();
        missed.dedup();
        missed
    };
    let whole = async |two: &Two| {
        let dir = two.tab.to_str().unwrap();
        missing_reviews(dir, "main", "tab-a", &Value::Null).await
    };

    let two = Two::new();
    two.own(&[("shared.ts", "mine\ntwo\nthree\nfour\nfive\n")]);
    two.merge("main");
    assert!(after(&two, false).await.is_empty());
    assert_eq!(whole(&two).await, Some(vec![]));

    let both = ["pr-review", "security-audit"];
    let two = Two::new();
    two.merge("main");
    two.stage(CI, "on: tag\n");
    assert_eq!(after(&two, true).await, both);
    assert_eq!(whole(&two).await.unwrap().len(), 2);

    // A conflict resolved for the tab's side leaves nothing to seal in it.
    let two = Two::new();
    two.own(&[("deploy.sh", "echo mine\n")]);
    two.merge("main");
    two.stage("deploy.sh", "echo mine\n");
    assert_eq!(after(&two, true).await, both);
}

#[tokio::test]
async fn a_large_merge_is_read_in_time() {
    let two = Two::cut();
    for n in 0..1500 {
        let name = format!("src/area{}/file{n}.ts", n % 40);
        write(&two.p.root.join(name), &lines(40, "text"));
    }
    write(&two.p.root.join(CI), "on: push\n");
    git(&two.p.root, &["add", "-A"]);
    git(&two.p.root, &["commit", "-qm", "much"]);
    two.own(&[("mine.ts", "a\n")]);
    two.merge("main");
    for command in [COMMIT, "git add -A && git commit -m x"] {
        let started = Instant::now();
        let said = two.says(command).await;
        let took = started.elapsed();
        println!("{command}: {} ms", took.as_millis());
        assert_eq!(said.deny, None);
        assert_eq!(left_out(&said).unwrap()["leftOut"], 1501);
        assert!(took.as_secs() < 10, "{took:?}");
    }
}
