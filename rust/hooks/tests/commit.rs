//! `commit-recognition.test.ts`, its table copied by script.

#![allow(clippy::unwrap_used)]

mod common;

use std::time::Instant;

use marvin_hooks::*;

fn want(
    dir: Option<&str>,
    add_all: bool,
    add_paths: &[&str],
    commit_all: bool,
) -> Option<CommitCommand> {
    Some(CommitCommand {
        unread: false,
        dir: dir.map(str::to_string),
        add_all,
        add_paths: add_paths.iter().map(|p| p.to_string()).collect(),
        commit_all,
    })
}
#[test]
fn every_way_of_writing_a_commit() {
    for (command, expected) in [
        ("git commit -m x", want(None, false, &[], false)),
        ("FOO=1 git commit -m x", want(None, false, &[], false)),
        (
            "A=\"b c\" B=2 git commit -m x",
            want(None, false, &[], false),
        ),
        ("env X=1 git commit -m x", want(None, false, &[], false)),
        ("env -i X=1 git commit -m x", want(None, false, &[], false)),
        ("command git commit -m x", want(None, false, &[], false)),
        ("command -p git commit -m x", want(None, false, &[], false)),
        ("exec git commit -m x", want(None, false, &[], false)),
        ("nohup git commit -m x", want(None, false, &[], false)),
        ("setsid git commit -m x", want(None, false, &[], false)),
        ("nice -n 5 git commit -m x", want(None, false, &[], false)),
        ("timeout 60 git commit -m x", want(None, false, &[], false)),
        ("sudo -u me git commit -m x", want(None, false, &[], false)),
        ("time -p git commit -m x", want(None, false, &[], false)),
        ("! git commit -m x", want(None, false, &[], false)),
        ("/usr/bin/git commit -m x", want(None, false, &[], false)),
        ("\\git commit -m x", want(None, false, &[], false)),
        ("\"git\" commit -m x", want(None, false, &[], false)),
        ("$(which git) commit -m x", want(None, false, &[], false)),
        (
            "/usr/libexec/git-core/git-commit -m x",
            want(None, false, &[], false),
        ),
        ("git --no-pager commit -m x", want(None, false, &[], false)),
        (
            "git -c user.name=a -c user.email=b commit -m x",
            want(None, false, &[], false),
        ),
        (
            "git -C sub commit -m x",
            want(Some("sub"), false, &[], false),
        ),
        (
            "git -C /r --git-dir=/r/.git --work-tree=/r commit -m x",
            want(Some("/r"), false, &[], false),
        ),
        (
            "git --work-tree /r --git-dir /r/.git commit -m x",
            want(Some("/r"), false, &[], false),
        ),
        (
            "git -C /a -C b commit -m x",
            want(Some("/a/b"), false, &[], false),
        ),
        (
            "env -C /r git commit -m x",
            want(Some("/r"), false, &[], false),
        ),
        ("(git commit -m x)", want(None, false, &[], false)),
        (
            "( cd /r && git commit -m x )",
            want(Some("/r"), false, &[], false),
        ),
        (
            "(cd /other && ls) && git commit -m x",
            want(None, false, &[], false),
        ),
        ("{ git commit -m x; }", want(None, false, &[], false)),
        ("true | git commit -F -", want(None, false, &[], false)),
        ("echo msg |git commit -F -", want(None, false, &[], false)),
        ("ls\ngit commit -m x", want(None, false, &[], false)),
        ("git \\\n  commit -m x", want(None, false, &[], false)),
        (
            "if true; then git commit -m x; fi",
            want(None, false, &[], false),
        ),
        (
            "if git commit -m x; then echo ok; fi",
            want(None, false, &[], false),
        ),
        (
            "while ! git commit -m x; do sleep 1; done",
            want(None, false, &[], false),
        ),
        (
            "for f in a b; do git commit -m $f; done",
            want(None, false, &[], false),
        ),
        (
            "case x in a) git commit -m x;; b) ls;; esac",
            want(None, false, &[], false),
        ),
        (
            "case x in\n b) ls;;\n a) git commit -m x;;\nesac",
            want(None, false, &[], false),
        ),
        ("f() { git commit -m x; }; f", want(None, false, &[], false)),
        ("git commit -m x &", want(None, false, &[], false)),
        ("git commit -m x > log 2>&1", want(None, false, &[], false)),
        (">log git commit -m x", want(None, false, &[], false)),
        ("bash -c 'git commit -m x'", want(None, false, &[], false)),
        (
            "sh -lc 'cd /r && git commit -m x'",
            want(Some("/r"), false, &[], false),
        ),
        (
            "/bin/zsh -c \"git commit -m x\"",
            want(None, false, &[], false),
        ),
        ("eval 'git commit -m x'", want(None, false, &[], false)),
        ("trap 'git commit -m x' EXIT", want(None, false, &[], false)),
        (
            "bash <<'EOF'\ngit commit -m x\nEOF",
            want(None, false, &[], false),
        ),
        ("echo $(git commit -m x)", want(None, false, &[], false)),
        (
            "echo \"done: `git commit -m x`\"",
            want(None, false, &[], false),
        ),
        (
            "out=\"$(git commit -m x 2>&1)\"",
            want(None, false, &[], false),
        ),
        (
            "find . -maxdepth 0 -exec git commit -m x \\;",
            want(None, false, &[], false),
        ),
        (
            "echo . | xargs git commit -m x",
            want(None, false, &[], false),
        ),
        ("git commit --dry-run", want(None, false, &[], false)),
        (
            "echo hi # don't\ngit commit -m x",
            want(None, false, &[], false),
        ),
        (
            "ls # it's here\ngit commit -m x # isn't it",
            want(None, false, &[], false),
        ),
        (
            "cd \"$(git rev-parse --show-toplevel)\" && git commit -m x",
            want(None, false, &[], false),
        ),
    ] {
        assert_eq!(parse_commit_command(command), expected, "{command}");
    }
}

#[test]
fn what_only_mentions_one() {
    for command in [
        "echo \"git commit\"",
        "echo git commit",
        "printf '%s' 'git commit -m x'",
        "grep -rn 'git commit' .",
        "rg git commit src",
        "git log --grep commit",
        "git log --grep='git commit'",
        "git tag -a v1 -m \"git commit\"",
        "gh pr create --body \"run git commit first\"",
        "git commit-graph write",
        "git commit-tree HEAD^{tree} -m x",
        "git show commit",
        "# git commit -m x",
        "ls # then git commit",
        "cat > notes <<'EOF'\ngit commit -m x\nEOF",
        "echo '$(git commit -m x)'",
        "command -v git commit",
        "src/git commit",
    ] {
        assert_eq!(parse_commit_command(command), None, "{command}");
    }
}

#[test]
fn what_it_stages_and_where_it_runs() {
    for (command, expected) in [
        (
            "git add -A && git commit -m 'a git commit message'",
            want(None, true, &[], false),
        ),
        (
            "git add a.ts 'b c.ts' > log && git --no-pager commit -m x",
            want(None, false, &["a.ts", "b c.ts"], false),
        ),
        (
            "FOO=1 git stage -u; (git commit -m x)",
            want(None, true, &[], false),
        ),
        (
            "bash -c 'git add -A && git commit -m x'",
            want(None, true, &[], false),
        ),
        ("git commit -am x", want(None, false, &[], true)),
        ("git commit --all -m x", want(None, false, &[], true)),
        (
            "git commit -m x auth/login.ts",
            want(None, false, &["auth/login.ts"], false),
        ),
        (
            "git commit -m 'm' -- a.ts b.ts",
            want(None, false, &["a.ts", "b.ts"], false),
        ),
        (
            "git commit -F msg.txt --author 'A <a@b>'",
            want(None, false, &[], false),
        ),
        (
            "cd a && cd b && git commit -m x",
            want(Some("a/b"), false, &[], false),
        ),
        (
            "git -C /other status && git commit -m x",
            want(None, false, &[], false),
        ),
        (
            "git commit -m x && cd /elsewhere",
            want(None, false, &[], false),
        ),
    ] {
        assert_eq!(parse_commit_command(command), expected, "{command}");
    }
}

#[test]
fn the_home_folder() {
    let home = std::env::var("HOME").unwrap();
    let dir = |c| parse_commit_command(c).unwrap().dir.unwrap();
    assert_eq!(
        dir("cd a && cd ~/r && git commit -m x"),
        format!("{home}/r")
    );
    assert_eq!(dir("git -C ~ commit -m x"), home);
}

/// Each of these takes the original's patterns from seconds to hours.
#[test]
fn the_parser_is_linear() {
    let n = 50_000;
    for command in [
        format!("git commit -m x {}", "\\\"".repeat(n)),
        format!("git commit -m x {}", "\"a\\".repeat(n)),
        format!("git commit -m x {}", "\"".repeat(n)),
        format!("git commit -m x {}", "'a".repeat(n)),
        format!("git commit -m x {}", "> ".repeat(n)),
        format!("git commit -m x {}", "1".repeat(n)),
        format!("git commit -m x {}", "<<a ".repeat(n)),
        format!("{}git commit -m x", "find . -exec ".repeat(n / 10)),
        format!("{}git commit -m x", "echo a; ".repeat(n)),
        format!("{}git commit -m x", "env -i ".repeat(n)),
    ] {
        let started = Instant::now();
        parse_commit_command(&command);
        let took = started.elapsed().as_millis();
        assert!(took < 1500, "{took} ms: {}", &command[..40]);
    }
}

/// Past the gate's work budget the answer is a commit nobody could read.
#[test]
fn a_command_too_much_to_read_is_an_unread_commit() {
    for command in [
        format!("echo {} && git commit -m x", "w".repeat(6_000_000)),
        format!("{}git commit -m x", "cd dddddddd; ".repeat(2_000)),
    ] {
        let read = parse_commit_command(&command).unwrap();
        assert!(read.unread, "{}", command.len());
        assert_eq!(
            (read.dir, read.add_paths.len(), read.commit_all),
            (None, 0, false)
        );
    }
    assert!(!parse_commit_command("git commit -m x").unwrap().unread);
}
