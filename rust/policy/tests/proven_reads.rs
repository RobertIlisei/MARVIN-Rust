//! The original's tests of the proven-read rule: its own cases, and the two
//! independent reviews'. Their tables are read from
//! `fixtures/hardening-tables.json`; the trees are built as the originals do.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // Tests: a failed unwrap is a failed test.

mod common;

use std::os::unix::fs::symlink;
use std::time::Instant;

use common::{HOME, Temp, dirs, env, file, table};
use marvin_policy::policy::{ToolPolicyClass, tool_policy};
use marvin_policy::read_only_shell::{ReadScope, is_proven_read, unproven_part};
use serde_json::{Value, json};

const READS: &str = "tools/tests/read-only-shell.test.ts";
const ATTACKS: &str = "tools/tests/proven-read-attacks.test.ts";
const SECOND: &str = "tools/tests/proven-read-second-review.test.ts";

fn class(command: &str, scope: Option<ReadScope>) -> ToolPolicyClass {
    tool_policy(&env(), "Bash", &json!({ "command": command }), scope).class
}

fn why(command: &str, scope: ReadScope) -> String {
    let found = unproven_part(command, scope).unwrap();
    found.map(|u| u.why.to_string()).unwrap_or_default()
}

/// The commands of a table that did not get the answer wanted.
fn wrong<'a>(commands: &'a [String], scope: ReadScope, want: bool) -> Vec<&'a String> {
    commands
        .iter()
        .filter(|c| is_proven_read(c, scope) != want)
        .collect()
}

#[test]
fn a_proven_read_of_the_sessions_files() {
    let base = Temp::new("reads");
    let project = format!("{}/proj", base.path());
    let tree = format!("{project}/.marvin/worktrees/tab-a");
    for root in [&project, &tree] {
        for dir in [".git", "src/deep", "node_modules/x", "conf"] {
            dirs(&format!("{root}/{dir}"));
        }
        file(&format!("{root}/src/a.ts"), "");
        file(&format!("{root}/src/deep/b.ts"), "");
        file(&format!("{root}/package.json"), "{}");
        file(&format!("{root}/.env"), "K=v");
        file(&format!("{root}/conf/server.pem"), "");
        file(&format!("{root}/node_modules/x/test.pem"), "");
    }
    symlink("/etc", format!("{tree}/etc-link")).unwrap();
    dirs(&format!("{tree}/vendored/.git"));
    file(&format!("{tree}/credentials.md"), "");
    let data = format!("{}/data", base.path());
    let scope = ReadScope::new(&tree, &project, HOME, &data);
    let names = [
        ("{P}", project.as_str()),
        ("{T}", tree.as_str()),
        ("{H}", HOME),
        ("{D}", data.as_str()),
    ];
    let yes = table(READS, 0, &names);
    let no = table(READS, 1, &names);
    assert_eq!(wrong(&yes, scope, true), Vec::<&String>::new());
    assert_eq!(wrong(&no, scope, false), Vec::<&String>::new());

    for command in ["grep -rn 'git push --force' src", "ls -la"] {
        assert_eq!(class(command, Some(scope)), ToolPolicyClass::Auto);
    }
    for command in ["head /etc/passwd", "grep -r x .", "awk 1 src/a.ts", "ls $X"] {
        assert_eq!(
            class(command, Some(scope)),
            ToolPolicyClass::Confirm,
            "{command}"
        );
    }
    for command in [
        "ls; rm -rf /",
        "ls && git push --force",
        "ls; pkill x",
        "grep x src | sh -c 'rm -rf ~'",
    ] {
        assert_eq!(
            class(command, Some(scope)),
            ToolPolicyClass::Deny,
            "{command}"
        );
    }
    for command in ["cat /etc/passwd", "curl -s https://example.com"] {
        assert_eq!(class(command, Some(scope)), ToolPolicyClass::Confirm);
    }
    assert_eq!(class("ls -la", None), ToolPolicyClass::Auto);
    for command in ["cat /etc/passwd", "cat .env", "grep -r x .", "rg x"] {
        assert_eq!(class(command, None), ToolPolicyClass::Confirm, "{command}");
    }
}

#[test]
fn the_reviews_attacks() {
    let base = Temp::new("attacks");
    let project = format!("{}/proj", base.path());
    let tree = format!("{project}/.marvin/worktrees/tab-a");
    for root in [&project, &tree] {
        for dir in ["src/deep", "conf", "scripts", "app/[id]", ".git"] {
            dirs(&format!("{root}/{dir}"));
        }
        for path in [
            "src/a.ts",
            "src/b.ts",
            "src/deep/b.ts",
            "package.json",
            "tsconfig.json",
            ".env",
            ".env.example",
            "README.md",
            "scripts/x.sh",
            "app/[id]/page.tsx",
            ".gitignore",
            "conf/server.pem",
        ] {
            file(&format!("{root}/{path}"), "");
        }
    }
    let data = format!("{HOME}/.marvin");
    let scope = ReadScope::new(&tree, &project, HOME, &data);
    for command in table(ATTACKS, 0, &[]) {
        assert_ne!(
            class(&command, Some(scope)),
            ToolPolicyClass::Auto,
            "{command}"
        );
    }
    assert_eq!(
        wrong(&table(ATTACKS, 1, &[]), scope, true),
        Vec::<&String>::new()
    );

    let tables: Value =
        serde_json::from_str(include_str!("fixtures/hardening-tables.json")).unwrap();
    for case in tables[ATTACKS][2].as_array().unwrap() {
        let (name, command) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
        let started = Instant::now();
        class(command, Some(scope));
        // The original's bound; an unoptimised build is some twenty times slower.
        let bound = if cfg!(debug_assertions) { 4_000 } else { 200 };
        assert!(started.elapsed().as_millis() < bound, "{name}");
    }
}

#[test]
fn the_second_reviews_holes() {
    let base = Temp::new("review");
    let project = format!("{}/proj", base.path());
    let tree = format!("{project}/.marvin/worktrees/tab-a");
    let put = |path: &str, text: &str| {
        let full = format!("{tree}/{path}");
        dirs(full.rsplit_once('/').unwrap().0);
        file(&full, text);
    };
    let own = format!("{project}/.git/worktrees/tab-a");
    dirs(&own);
    file(
        &format!("{project}/.git/config"),
        "[core]\n\tbare = false\n",
    );
    file(&format!("{own}/commondir"), "../..\n");
    // The tab's worktree: `.git` is a file, the config is the project's.
    put(".git", &format!("gitdir: {own}\n"));
    put("src/a.ts", "x");
    put("package.json", "{}");
    put(".env", "K=v");
    put("clean/a.txt", "x");
    put("clean/dist/.env", "K=v");
    put("readmit/.env", "K=v");
    put("readmit/.ignore", "!.env\n");
    put("caps/Server.pem", "x");
    put("emo/\u{1F600}.pem", "x");
    // A folder that is a repository of its own without a `.git`.
    put("evil/objects/x", "x");
    put("evil/refs/x", "x");
    put("evil/config", "[core]\n\tfsmonitor = ./run\n");
    symlink("refs/heads/none", format!("{tree}/evil/HEAD")).unwrap();
    for i in 0..300 {
        put(
            &format!("docs/decisions/{i:04}-a-decision-with-a-long-name.md"),
            "x",
        );
    }
    for name in [
        ".dockerconfigjson",
        ".yarnrc.yml",
        ".m2/settings.xml",
        "gh/hosts.yml",
        "kubeconfig",
        ".mcp.json",
        ".bash_history",
        ".zsh_history",
        "passwords.txt",
        "private_key.txt",
        "token.txt",
        "server.pem.1",
        ".npmrc",
        "id_rsa",
    ] {
        put(&format!("names/{name}"), "x");
    }
    let data = format!("{HOME}/.marvin");
    let scope = ReadScope::new(&tree, &project, HOME, &data);

    let holes = table(SECOND, 0, &[]);
    assert_eq!(wrong(&holes, scope, false), Vec::<&String>::new());
    let reads = table(SECOND, 1, &[]);
    assert_eq!(wrong(&reads, scope, true), Vec::<&String>::new());

    assert_eq!(why("ls src -la", scope), "an option after a file name");
    assert_eq!(
        why("grep -Z x src", scope),
        "an option that is not on the list"
    );
    assert_eq!(why("cat /etc/hosts", scope), "a path outside the project");
    assert_eq!(why("cat .env", scope), "it can show a secret file");
    assert_eq!(
        why("curl x", scope),
        "not one of the programs this rule knows"
    );
    assert!(why("cd evil && git log", scope).contains("repository"));
    for _ in 0..20 {
        assert_eq!(
            unproven_part("wc -l docs/decisions/*.md", scope).unwrap(),
            None
        );
    }

    // A repository whose config starts a program is not read.
    for (i, config) in table(SECOND, 2, &[]).iter().enumerate() {
        let root = format!("{}/cfg-{i}", base.path());
        dirs(&format!("{root}/.git"));
        file(&format!("{root}/.git/config"), &format!("{config}\n"));
        let scope = ReadScope::new(&root, &root, HOME, &data);
        assert!(!is_proven_read("git status", scope), "{config}");
    }

    let repo = |name: &str, config: &str, hooks: &[&str]| {
        let root = format!("{}/hooks-{name}", base.path());
        dirs(&format!("{root}/.git"));
        file(&format!("{root}/.git/config"), &format!("{config}\n"));
        for hook in hooks {
            let full = format!("{root}/{hook}");
            dirs(full.rsplit_once('/').unwrap().0);
            file(&full, "#!/bin/sh\n");
        }
        root
    };
    let reads_in = |root: &str, command: &str| {
        is_proven_read(command, ReadScope::new(root, root, HOME, &data))
    };
    // A hook that a refresh of the index starts stops status and diff only.
    let tables: Value =
        serde_json::from_str(include_str!("fixtures/hardening-tables.json")).unwrap();
    for (i, case) in tables[SECOND][3].as_array().unwrap().iter().enumerate() {
        let (config, hook) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
        let root = repo(&i.to_string(), config, &[hook]);
        for command in ["git status", "git diff --stat", "git describe --dirty"] {
            assert!(!reads_in(&root, command), "{config:?} {command}");
        }
        for command in [
            "git log --oneline",
            "git show HEAD --stat",
            "git ls-files",
            "git branch",
            "git stash list",
            "git describe --tags",
            "git grep x",
        ] {
            assert!(reads_in(&root, command), "{config:?} {command}");
        }
    }
    let husky = repo(
        "husky",
        "[core]\n\thooksPath = .husky/_",
        &[
            ".husky/_/pre-commit",
            ".husky/_/commit-msg",
            ".git/hooks/post-index-change",
        ],
    );
    for command in ["git status", "git diff", "git log -1"] {
        assert!(reads_in(&husky, command), "{command}");
    }

    // An exclusion does not excuse a secret.
    put("h/config/dev.pem", "x");
    put("h/.gitignore", "/*\n!/config\n");
    let excluded = table(SECOND, 4, &[]);
    assert_eq!(wrong(&excluded, scope, false), Vec::<&String>::new());
    assert!(is_proven_read("grep -rn --include=*.txt K h", scope));
}
