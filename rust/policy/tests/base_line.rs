//! ADR-0104: a shell command in a tab that moves or deletes the line the tab
//! was cut from is the user's to allow.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

mod common;

use std::process::Command;

use common::{Temp, dirs, env};
use marvin_policy::base_line::base_line_question;

/// A project on `main`, a tab's worktree of it, and a repository of its own
/// beside the two.
struct Project {
    _temp: Temp,
    main: String,
    tab: String,
    other: String,
}

fn git(cwd: &str, args: &[&str]) {
    let done = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_remove("GIT_DIR")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs([("GIT_AUTHOR_NAME", "t"), ("GIT_COMMITTER_NAME", "t")])
        .envs([
            ("GIT_AUTHOR_EMAIL", "t@example.invalid"),
            ("GIT_COMMITTER_EMAIL", "t@example.invalid"),
        ])
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

impl Project {
    fn new(name: &str) -> Self {
        let temp = Temp::new(&format!("base-line-{name}"));
        let (main, other) = (
            format!("{}/proj", temp.path()),
            format!("{}/other", temp.path()),
        );
        for repo in [&main, &other] {
            dirs(&format!("{repo}/src"));
            git(repo, &["init", "-q", "-b", "main"]);
            git(repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        }
        let tab = format!("{main}/.marvin/worktrees/tab-a");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "marvin/tab/a", &tab],
        );
        dirs(&format!("{tab}/src"));
        Project {
            _temp: temp,
            main,
            tab,
            other,
        }
    }

    fn asks_of(&self, command: &str, line: &str) -> Option<String> {
        let command = command
            .replace("MAIN", &self.main)
            .replace("OTHER", &self.other);
        base_line_question(&env(), &command, &self.tab, &self.main, line)
    }

    fn asks(&self, command: &str) -> Option<String> {
        self.asks_of(command, "main")
    }
}

#[test]
fn what_moves_or_deletes_the_line_asks() {
    let p = Project::new("moves");
    for command in [
        "git update-ref refs/heads/main abc",
        "git update-ref -m 'commit: x' refs/heads/main abc",
        "git update-ref -d refs/heads/main",
        "git update-ref --stdin < moves.txt",
        "git update-ref refs/heads/Main abc",
        "git update-ref main-worktree/HEAD abc",
        "git -C MAIN update-ref HEAD abc",
        "git branch -f main abc",
        "git branch --force main abc",
        "git branch -qf main",
        "git branch -D main",
        "git branch -d other main",
        "git branch --delete --force main",
        "git branch -M main",
        "git branch -M other main",
        "git branch -m main old",
        "git branch -C other main",
        "git fetch . other:main",
        "git fetch -u . +other:refs/heads/main",
        "git fetch origin main:main",
        "git fetch --depth 1 origin main:main",
        "git fetch origin 'refs/heads/*:refs/heads/*'",
        "git fetch origin dev:dev main:heads/main",
        "git pull origin other:main",
        "git pull --rebase origin +main:main",
        "git checkout -B main abc",
        "git checkout -fBmain",
        "git switch -C main abc",
        "git switch --force-create main",
        "git switch --force-create=main abc",
        "git symbolic-ref refs/heads/main refs/heads/other",
        "git symbolic-ref -d refs/heads/main",
        "git symbolic-ref HEAD refs/heads/main",
        "git worktree add -B main ../x abc",
        "git worktree add -f ../x -B main",
    ] {
        let said = p.asks(command);
        assert!(said.is_some_and(|s| s.contains("`main`")), "{command}");
    }
}

#[test]
fn however_the_command_is_wrapped() {
    let p = Project::new("wrapped");
    for command in [
        "git -C MAIN branch -f main abc",
        "git -C MAIN/src branch -f main abc",
        "git --git-dir=MAIN/.git update-ref refs/heads/main abc",
        "git --git-dir MAIN/.git update-ref refs/heads/main abc",
        "cd /tmp && GIT_DIR=MAIN/.git git update-ref refs/heads/main abc",
        "env X=1 git branch -D main",
        "command git branch -D main",
        "/usr/bin/git branch -D main",
        "sh -c 'git update-ref refs/heads/main abc'",
        "bash -c \"cd src && git branch -f main abc\"",
        "bash <<'EOF'\ngit branch -f main abc\nEOF",
        "echo 'git branch -f main abc' | sh",
        "npm test && git add -A; git commit -m x && git branch -f main",
        "cd src && git update-ref refs/heads/main HEAD",
        "(cd MAIN && git update-ref refs/heads/main abc)",
        "x=$(git branch -f main abc)",
        "git init && git branch -f main abc",
        "mkdir made && cd made && git branch -f main abc",
        // Which branch, or where, only the running shell could tell.
        "git branch -D \"$b\"",
        "git branch -D @{-1}",
        "git update-ref \"$ref\" abc",
        "git fetch . \"x:$line\"",
        "git branch --merged | xargs git branch -d",
        "cd \"$somewhere\" && git branch -f main abc",
    ] {
        assert!(p.asks(command).is_some(), "{command}");
    }
}

#[test]
fn everything_else_runs_on() {
    let p = Project::new("others");
    for command in [
        "",
        "npm test",
        // The tab's own branch, and any other.
        "git add -A && git commit -m 'git branch -f main abc'",
        "git merge --no-commit main",
        "git rebase main",
        "git reset --hard main",
        "git update-ref HEAD abc",
        "git update-ref refs/heads/marvin/tab/a abc",
        "git update-ref refs/tags/main abc",
        "git branch -f other main",
        "git branch -D maintenance feature/main",
        "git branch -D \"tmp-$i\"",
        "git branch -M other",
        "git branch -C main copy",
        "git branch new main",
        "git branch -u origin/main",
        "git branch -dr origin/main",
        "git checkout -b new main",
        "git checkout -B new main",
        "git checkout main -- src/a.ts",
        "git switch -C new main",
        "git switch --force other",
        "git worktree add -B new ../x main",
        "git worktree add ../x main",
        // Taking in, without writing to the line.
        "git fetch",
        "git fetch --all --prune",
        "git fetch origin",
        "git fetch origin main",
        "git fetch origin +main:refs/remotes/origin/main",
        "git fetch origin '+refs/heads/*:refs/remotes/origin/*'",
        "git fetch git@host.invalid:main",
        "git fetch origin main:other",
        "git fetch origin \"$b\"",
        "git pull",
        "git pull origin main",
        // Looking.
        "git rev-parse refs/heads/main",
        "git show-ref --verify refs/heads/main",
        "git for-each-ref refs/heads",
        "git symbolic-ref HEAD",
        "git symbolic-ref --short refs/remotes/origin/HEAD",
        "git branch --list main",
        "git branch --contains main",
        "git branch --merged main",
        "git log main..HEAD",
        "git diff main",
        // Words, not commands.
        "echo git branch -f main abc",
        "grep -rn 'git update-ref refs/heads/main' docs",
        "cat > notes.md <<'EOF'\ngit branch -D main\nEOF",
        // Another repository, also one the command makes.
        "git -C OTHER branch -f main abc",
        "cd OTHER/src && git checkout -B main",
        "cd /nowhere && git update-ref refs/heads/main abc",
        "mkdir made && cd made && git init -q && git branch -M main",
        "cd src && git init -q -b main && git checkout -B main",
        "git init -q made && git -C made branch -M main",
        "git clone -q OTHER made && cd made && git branch -f main abc",
        "d=$(mktemp -d) && cd \"$d\" && git init -q && git checkout -B main",
    ] {
        assert_eq!(p.asks(command), None, "{command}");
    }
}

#[test]
fn the_line_is_the_one_on_record() {
    let p = Project::new("record");
    assert_eq!(p.asks_of("git branch -f main abc", "release/v2"), None);
    assert!(
        p.asks_of("git branch -f release/v2 abc", "release/v2")
            .is_some()
    );
    assert!(
        p.asks_of("git fetch . 'x:refs/heads/release/*'", "release/v2")
            .is_some()
    );
    assert_eq!(p.asks_of("git branch -f main abc", ""), None);
}

#[test]
fn it_says_what_the_command_would_do() {
    let p = Project::new("words");
    for (command, says) in [
        (
            "git update-ref refs/heads/main abc",
            "put `main` on another commit",
        ),
        ("git branch -D main", "delete `main`"),
        ("git branch -m main old", "give `main` another name"),
        (
            "git symbolic-ref HEAD refs/heads/main",
            "tie `main` to another name",
        ),
        ("git update-ref --stdin", "can be `main`"),
    ] {
        let said = p.asks(command).unwrap();
        assert!(said.contains(says), "{command}: {said}");
        assert!(said.contains("the line this tab was cut from"), "{said}");
    }
}
