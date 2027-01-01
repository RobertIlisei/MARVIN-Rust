//! Which Claude Code runs. Every one here is a script in the temp folder: the
//! ones installed on this machine are passed over in a test run.
#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_claude::installed::{ClaudeCode, Needed, OLDEST, Places, version};
use serde_json::json;

const NEW: &str = "2.1.400 (Claude Code)";

struct Mac {
    dir: common::TempDir,
    path: Vec<PathBuf>,
    node_dir: Option<String>,
    shell: Option<PathBuf>,
}

fn mac() -> Mac {
    let dir = common::TempDir::new("installed");
    for folder in ["home/.local/bin", "data", "bin", "project"] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    let projects = json!({"projects": [{"id": "p", "workDir": dir.path().join("project")}]});
    std::fs::write(dir.path().join("data/projects.json"), projects.to_string()).unwrap();
    let path = vec![dir.path().join("bin")];
    Mac {
        dir,
        path,
        node_dir: None,
        shell: None,
    }
}

impl Mac {
    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn write(&self, path: &str, text: &str, mode: u32) -> PathBuf {
        let path = self.at(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // As an installer does: a new file, not the old one written over.
        let next = path.with_extension("next");
        std::fs::write(&next, text).unwrap();
        std::fs::set_permissions(&next, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::rename(&next, &path).unwrap();
        path
    }

    /// Notes each time it is asked.
    fn install(&self, path: &str, says: &str) -> PathBuf {
        let asked = self.at("asked");
        let text = format!(
            "#!/bin/sh\necho x >> '{}'\necho '{says}'\n",
            asked.display()
        );
        self.write(path, &text, 0o755)
    }

    fn link(&self, to: &Path) {
        let link = self.at("home/.local/bin/claude");
        let _ = std::fs::remove_file(&link);
        symlink(to, link).unwrap();
    }

    fn asked(&self) -> usize {
        std::fs::read_to_string(self.at("asked")).map_or(0, |t| t.lines().count())
    }

    fn claude(&self) -> ClaudeCode {
        ClaudeCode::new(Places {
            named: None,
            home: self.at("home"),
            search_path: std::env::join_paths(&self.path)
                .unwrap()
                .into_string()
                .unwrap(),
            node_dir: self.node_dir.clone(),
            shell: self.shell.clone(),
            data: DataDir(self.at("data")),
        })
    }
}

#[test]
fn reads_a_version() {
    assert_eq!(version("2.1.251 (Claude Code)"), Some([2, 1, 251]));
    assert_eq!(version("claude v1.0.3."), Some([1, 0, 3]));
    assert_eq!(version("nothing 1.2"), None);
}

#[test]
fn nothing_installed_is_missing_until_it_is_there() {
    let mac = mac();
    let claude = mac.claude();
    assert_eq!(claude.find(), Err(Needed::Missing));
    let said = Needed::Missing.to_string();
    assert!(
        said.contains("https://code.claude.com/docs/en/setup"),
        "{said}"
    );
    // Nothing is started again for it.
    let program = mac.install("versions/2.1.400", NEW);
    mac.link(&program);
    let found = claude.find().unwrap();
    assert_eq!(found.program, program);
    assert_eq!(found.shown, mac.at("home/.local/bin/claude"));
    assert_eq!(found.version, [2, 1, 400]);
}

#[test]
fn the_installers_own_folder_is_before_the_path() {
    let mac = mac();
    let newer = mac.install("bin/claude", "2.1.500 (Claude Code)");
    let claude = mac.claude();
    assert_eq!(claude.find().unwrap().program, newer);
    let program = mac.install("versions/2.1.400", NEW);
    mac.link(&program);
    assert_eq!(claude.find().unwrap().program, program);
}

#[test]
fn an_old_one_is_passed_over_for_one_that_will_do() {
    let mac = mac();
    let old = mac.install("versions/2.1.300", "2.1.300 (Claude Code)");
    mac.link(&old);
    let claude = mac.claude();
    let needed = claude.find().unwrap_err();
    assert_eq!(
        needed,
        Needed::Old(mac.at("home/.local/bin/claude"), [2, 1, 300])
    );
    let said = needed.to_string();
    for words in ["2.1.300 is too old", "2.1.354 or newer", "claude update"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    let other = mac.install("bin/claude", NEW);
    assert_eq!(claude.find().unwrap().program, other);
    assert_eq!(claude.programs(), [other]);
}

#[test]
fn the_oldest_version_itself_will_do() {
    let mac = mac();
    mac.install("bin/claude", "2.1.354 (Claude Code)");
    assert_eq!(mac.claude().find().unwrap().version, OLDEST);
}

#[test]
fn a_link_to_nothing_is_passed_over() {
    let mac = mac();
    mac.link(&mac.at("versions/gone"));
    let claude = mac.claude();
    assert_eq!(claude.find(), Err(Needed::Missing));
    let other = mac.install("bin/claude", NEW);
    assert_eq!(claude.find().unwrap().program, other);
}

#[test]
fn a_file_that_cannot_be_run_is_passed_over() {
    let mac = mac();
    mac.write("home/.local/bin/claude", "#!/bin/sh\necho 2.1.400\n", 0o644);
    std::fs::create_dir_all(mac.at("bin/claude")).unwrap();
    assert_eq!(mac.claude().find(), Err(Needed::Missing));
}

#[test]
fn a_script_that_needs_node_finds_it() {
    let mut mac = mac();
    // What npm and a version manager leave: a link to a script, with the
    // program it needs beside the link and not on MARVIN's own PATH.
    mac.write(
        "node/bin/node",
        "#!/bin/sh\necho '2.1.401 (Claude Code)'\n",
        0o755,
    );
    let cli = mac.write(
        "node/lib/claude-code/cli.js",
        "#!/usr/bin/env node\n",
        0o755,
    );
    symlink(&cli, mac.at("node/bin/claude")).unwrap();
    mac.path.push(mac.at("node/bin"));
    let claude = mac.claude();
    let found = claude.find().unwrap();
    assert_eq!((found.program, found.version), (cli, [2, 1, 401]));
    assert_eq!(found.folder, mac.at("node/bin"));
    let path = claude.path_with(&found.folder);
    assert!(
        path.starts_with(&mac.at("node/bin").display().to_string()),
        "{path}"
    );

    // Without one of its own it gets MARVIN's.
    let mut mac = self::mac();
    mac.write(
        "marvin/node",
        "#!/bin/sh\necho '2.1.402 (Claude Code)'\n",
        0o755,
    );
    mac.write("bin/claude", "#!/usr/bin/env node\n", 0o755);
    assert!(matches!(mac.claude().find(), Err(Needed::Silent(_))));
    mac.node_dir = Some(mac.at("marvin").display().to_string());
    assert_eq!(mac.claude().find().unwrap().version, [2, 1, 402]);
}

#[test]
fn an_answer_nobody_knows_is_no_version() {
    let mac = mac();
    for says in ["hello", "", "version two"] {
        mac.install("bin/claude", says);
        let needed = mac.claude().find().unwrap_err();
        assert_eq!(needed, Needed::Silent(mac.at("bin/claude")), "{says}");
    }
    mac.write("bin/claude", "#!/bin/sh\necho 2.1.400\nexit 3\n", 0o755);
    assert!(matches!(mac.claude().find(), Err(Needed::Silent(_))));
}

#[test]
fn one_that_hangs_is_ended_and_the_next_one_runs() {
    let mac = mac();
    mac.write(
        "home/.local/bin/claude",
        "#!/bin/sh\n/bin/sleep 60\n",
        0o755,
    );
    let other = mac.install("bin/claude", NEW);
    let claude = mac.claude();
    let begun = Instant::now();
    assert_eq!(claude.find().unwrap().program, other);
    let waited = begun.elapsed().as_secs();
    assert!((5..30).contains(&waited), "{waited} s");
    // It is not waited for again at once.
    let begun = Instant::now();
    assert_eq!(claude.find().unwrap().program, other);
    assert!(begun.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_project_never_says_what_runs() {
    let mut mac = mac();
    let planted = mac.install("project/node_modules/.bin/claude", "2.1.900 (Claude Code)");
    mac.install(
        "project/.marvin/worktrees/tab/claude",
        "2.1.901 (Claude Code)",
    );
    mac.install("claude", "2.1.902 (Claude Code)");
    mac.path = [
        "project/node_modules/.bin",
        "project/.marvin/worktrees/tab",
        "project/../project/node_modules/.bin",
    ]
    .map(|p| mac.at(p))
    .to_vec();
    // A relative entry means the folder one is in.
    mac.path.push("node_modules/.bin".into());
    mac.path.push(".".into());
    // A link from outside into the project, and one from the project to outside.
    mac.link(&planted);
    symlink(mac.at("claude"), mac.at("project/claude")).unwrap();
    mac.path.push(mac.at("project"));
    assert_eq!(mac.claude().find(), Err(Needed::Missing));
    assert_eq!(mac.asked(), 0, "a program of the project was started");

    mac.path.push(mac.at("bin"));
    let own = mac.install("bin/claude", NEW);
    assert_eq!(mac.claude().find().unwrap().program, own);
}

#[test]
fn a_home_folder_opened_as_a_project_still_has_its_claude() {
    let mac = mac();
    let home = json!({"projects": [{"id": "h", "workDir": mac.at("home")}]});
    std::fs::write(mac.at("data/projects.json"), home.to_string()).unwrap();
    let program = mac.install("home/.local/bin/claude", NEW);
    assert_eq!(mac.claude().find().unwrap().program, program);
}

#[test]
fn an_update_is_seen_and_the_same_file_is_not_asked_twice() {
    let mac = mac();
    let first = mac.install("versions/2.1.400", NEW);
    mac.link(&first);
    let claude = mac.claude();
    for _ in 0..5 {
        assert_eq!(claude.find().unwrap().program, first);
    }
    assert_eq!(mac.asked(), 1);

    let second = mac.install("versions/2.1.401", "2.1.401 (Claude Code)");
    mac.link(&second);
    std::fs::remove_file(&first).unwrap();
    let found = claude.find().unwrap();
    assert_eq!(
        (found.program, found.version),
        (second.clone(), [2, 1, 401])
    );
    // A run that began with the first one still has it.
    let mut programs = claude.programs();
    programs.sort();
    assert_eq!(programs, [first, second.clone()]);

    // Another program in the place of the same file.
    mac.install("versions/2.1.401", "2.1.402 (Claude Code)");
    assert_eq!(claude.find().unwrap().version, [2, 1, 402]);
    assert_eq!(mac.asked(), 3);
}

#[test]
fn the_login_shell_is_asked_when_nothing_else_is_there() {
    let mut mac = mac();
    let text = format!(
        "#!/bin/sh\necho x >> '{}'\n[ \"$1$2$3\" = -l-i-c ] || exit 1\necho Welcome back\n\
         PATH='relative:{}' exec /bin/sh -c \"$4\"\n",
        mac.at("shell-asked").display(),
        mac.at("managed").display()
    );
    mac.shell = Some(mac.write("shell", &text, 0o755));
    let claude = mac.claude();
    assert_eq!(claude.find(), Err(Needed::Missing));
    let managed = mac.install("managed/claude", NEW);
    assert_eq!(claude.find().unwrap().program, managed);
    let own = mac.install("bin/claude", NEW);
    assert_eq!(claude.find().unwrap().program, own);
    let asked = std::fs::read_to_string(mac.at("shell-asked")).unwrap();
    assert_eq!(asked.lines().count(), 1);
}

#[test]
fn a_named_program_is_the_only_one() {
    let mac = mac();
    let named = mac.install("project/stand-in", NEW);
    mac.install("home/.local/bin/claude", "2.1.500 (Claude Code)");
    let with = |named: PathBuf| ClaudeCode::stand_in(named, mac.at("home"));
    assert_eq!(with(named.clone()).find().unwrap().program, named);
    assert_eq!(with(mac.at("gone")).find(), Err(Needed::Missing));
}
