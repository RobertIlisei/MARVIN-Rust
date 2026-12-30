//! ADR-0012, ADR-0030: a git that only reads starts no program which the
//! repository's own configuration names.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use marvin_base::spawn::{self, Start as _};

const PLAIN: [&str; 2] = ["--no-ext-diff", "--no-textconv"];

/// An invented repository, with programs that leave a note when they run.
struct Lab {
    root: tempfile::TempDir,
}

impl Lab {
    fn new() -> Self {
        let lab = Lab {
            root: tempfile::tempdir().unwrap(),
        };
        lab.write("user.config", "");
        lab.repository("repo");
        lab
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn repo(&self) -> PathBuf {
        self.at("repo")
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.at(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn append(&self, name: &str, text: &str) {
        let old = std::fs::read_to_string(self.at(name)).unwrap_or_default();
        self.write(name, &(old + text));
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = spawn::command("git", None);
        command
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", self.at("user.config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C");
        for who in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{who}_NAME"), "t");
            command.env(format!("GIT_{who}_EMAIL"), "t@example.invalid");
        }
        command
    }

    /// Git as a terminal starts it.
    fn plain(&self, dir: &Path, args: &[&str]) -> Output {
        self.command(dir, args).output().unwrap()
    }

    fn made(&self, args: &[&str]) -> String {
        let done = self.plain(&self.repo(), args);
        assert!(done.status.success(), "{args:?} {done:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_string()
    }

    fn ours(&self, args: &[&str]) -> String {
        let done = self.command(&self.repo(), args).start_output().unwrap();
        assert!(done.status.success(), "{args:?} {done:?}");
        String::from_utf8(done.stdout).unwrap()
    }

    /// `main` with two commits, and `other` cut from the first.
    fn repository(&self, name: &str) {
        self.write(&format!("{name}/a.txt"), "one\n");
        self.write(&format!("{name}/b.txt"), "two\n");
        let dir = self.at(name);
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["commit", "-qm", "one"],
            &["branch", "other"],
        ] {
            assert!(self.plain(&dir, args).status.success());
        }
        self.write(&format!("{name}/b.txt"), "two\nthree\n");
        let done = self.plain(&dir, &["commit", "-qam", "two"]);
        assert!(done.status.success());
    }

    /// A program that notes its start, then does `then`.
    fn program(&self, name: &str, then: &str) -> String {
        let note = self.at("ran");
        let script = format!("#!/bin/sh\necho {name} >> '{}'\n{then}\n", note.display());
        self.write(name, &script);
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.at(name), mode).unwrap();
        self.at(name).display().to_string()
    }

    /// What ran since the last question.
    fn ran(&self) -> String {
        let note = self.at("ran");
        let said = std::fs::read_to_string(&note).unwrap_or_default();
        let _ = std::fs::remove_file(note);
        said.lines().next().unwrap_or_default().to_string()
    }

    /// The file is as it was committed, but git has to look at it again.
    fn touch(&self, name: &str) {
        static TIMES: AtomicU64 = AtomicU64::new(1_000_000);
        let file = std::fs::File::options().append(true).open(self.at(name));
        let time = Duration::from_secs(TIMES.fetch_add(1, Ordering::Relaxed));
        file.unwrap().set_modified(UNIX_EPOCH + time).unwrap();
    }

    /// The same call runs the program when a terminal makes it, and not when
    /// MARVIN does.
    fn quiet(&self, args: &[&str], with: &[&str]) {
        self.ran();
        self.touch("repo/a.txt");
        self.plain(&self.repo(), args);
        assert_ne!(self.ran(), "", "nothing to keep out of {args:?}");
        let ours = [args, with].concat();
        self.touch("repo/a.txt");
        let done = self.command(&self.repo(), &ours).start_output().unwrap();
        assert_eq!(self.ran(), "", "{ours:?}");
        let ended = matches!(done.status.code(), Some(0 | 1));
        assert!(ended, "{ours:?} {done:?}");
    }
}

const STATUS: &[&str] = &["status", "--short"];
const LOOKS: [&[&str]; 3] = [
    STATUS,
    &["diff", "--numstat"],
    &["diff", "--name-only", "HEAD"],
];

fn filter(program: &str) -> String {
    format!("[Filter \"f\"]\n\tclean = {program}\n")
}

const FILTERED: &str = "*.txt filter=f\n";
const ATTRIBUTES: &str = "repo/.git/info/attributes";

#[test]
fn a_filter_of_the_repository_does_not_run() {
    for (setting, then) in [("clean", "cat"), ("process", "exit 1")] {
        let lab = Lab::new();
        let program = lab.program("filter", then);
        lab.write("repo/.gitattributes", "*.txt filter=Own.name\n");
        lab.made(&["config", &format!("filter.Own.name.{setting}"), &program]);
        for args in LOOKS {
            lab.quiet(args, &[]);
        }
        // Git ends the whole call when a filter that is required does not run.
        lab.made(&["config", "filter.Own.name.required", "true"]);
        lab.ran();
        // A changed file is still said to be changed.
        lab.write("repo/b.txt", "other\n");
        assert_eq!(lab.ours(&["diff", "--name-only"]), "b.txt\n");
        assert_eq!(lab.ran(), "");
    }
}

/// Where else a repository can keep the name.
#[test]
fn a_filter_is_found_wherever_the_repository_keeps_it() {
    let lab = Lab::new();
    lab.write(ATTRIBUTES, FILTERED);
    lab.write("repo/.git/more", &filter(&lab.program("included", "cat")));
    lab.append("repo/.git/config", "[include]\n\tpath = more\n");
    lab.quiet(STATUS, &[]);

    let lab = Lab::new();
    lab.write(ATTRIBUTES, FILTERED);
    lab.made(&["config", "extensions.worktreeConfig", "true"]);
    let own = filter(&lab.program("worktree", "cat"));
    lab.write("repo/.git/config.worktree", &own);
    lab.quiet(STATUS, &[]);

    // From a folder below, past a `.git` that is none, and named by `-C`.
    let lab = Lab::new();
    lab.write(ATTRIBUTES, FILTERED);
    lab.append("repo/.git/config", &filter(&lab.program("above", "cat")));
    std::fs::create_dir_all(lab.at("repo/sub/.git")).unwrap();
    lab.quiet(&["-C", "sub", "status", "--short"], &[]);

    // A linked checkout uses the configuration of the repository.
    let lab = Lab::new();
    lab.write(ATTRIBUTES, FILTERED);
    lab.append("repo/.git/config", &filter(&lab.program("linked", "cat")));
    lab.made(&["worktree", "add", "-q", "../tab"]);
    lab.ran();
    lab.touch("tab/a.txt");
    let look = lab.command(&lab.at("tab"), STATUS).start_output();
    assert_eq!((look.unwrap().stdout, lab.ran()), (vec![], String::new()));
}

/// A worktree nobody needs is removed without a question, and one that may hold
/// work is not.
#[test]
fn a_worktree_is_removed_without_the_filter() {
    let lab = Lab::new();
    for tree in ["one", "two", "three"] {
        lab.made(&["worktree", "add", "-q", &format!("../{tree}")]);
        lab.touch(&format!("{tree}/a.txt"));
    }
    lab.write(ATTRIBUTES, FILTERED);
    lab.append("repo/.git/config", &filter(&lab.program("filter", "cat")));
    lab.made(&["worktree", "remove", "../one"]);
    assert_eq!(lab.ran(), "filter");
    lab.ours(&["worktree", "remove", "../two"]);
    lab.write("three/a.txt", "work\n");
    let mut remove = lab.command(&lab.repo(), &["worktree", "remove", "../three"]);
    assert!(!remove.start_output().unwrap().status.success());
    assert_eq!(lab.ran(), "");
    assert!(!lab.at("two").exists() && lab.at("three/a.txt").exists());
}

#[test]
fn a_filter_of_a_submodule_does_not_run() {
    let lab = Lab::new();
    lab.repository("inner");
    let from = lab.at("inner").display().to_string();
    let local = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "--quiet", "add", &from, "sub"];
    lab.made(&[&local[..], &add].concat());
    lab.made(&["commit", "-qm", "sub"]);
    let own = filter(&lab.program("filter", "cat"));
    lab.append("repo/.git/modules/sub/config", &own);
    lab.write("repo/.git/modules/sub/info/attributes", FILTERED);
    for args in LOOKS {
        lab.touch("repo/sub/a.txt");
        lab.quiet(args, &[]);
    }
    lab.write("repo/sub/a.txt", "work\n");
    assert_eq!(lab.ours(STATUS), " m sub\n");
    // A patch that shows the submodule's own is made by a git of its own.
    let external = lab.program("external", "");
    let setting = format!("[diff]\n\texternal = {external}\n");
    lab.append("repo/.git/modules/sub/config", &setting);
    lab.made(&["config", "diff.submodule", "diff"]);
    lab.made(&["config", "diff.ignoreSubmodules", "none"]);
    lab.plain(&lab.repo(), &["add", "sub"]);
    lab.ran();
    lab.plain(&lab.repo(), &[&["diff"], &PLAIN[..]].concat());
    assert_ne!(lab.ran(), "");
    let patch = lab.ours(&[&["diff"], &PLAIN[..]].concat());
    assert!(patch.contains("-dirty"), "{patch}");
    assert_eq!(lab.ran(), "");
}

/// A file that the user's filter stores in another form is not a change.
#[test]
fn the_users_own_filter_stays() {
    let lab = Lab::new();
    let upper = lab.program("upper", "tr a-z A-Z");
    lab.write(
        "user.config",
        &format!("[filter \"big\"]\n\tclean = {upper}\n\tsmudge = tr A-Z a-z\n\trequired = true\n"),
    );
    lab.write("repo/.gitattributes", "*.big filter=big\n");
    lab.write("repo/x.big", "text\n");
    lab.made(&["add", "."]);
    lab.made(&["commit", "-qm", "big"]);
    assert_eq!(lab.made(&["show", "HEAD:x.big"]), "TEXT");
    let look = || {
        lab.ran();
        lab.touch("repo/x.big");
        (lab.ours(STATUS), lab.ran())
    };
    let same = (String::new(), "upper".to_string());
    assert_eq!(look(), same);
    // The repository gives the same name another program: the user's runs.
    let evil = lab.program("evil", "cat");
    lab.made(&["config", "filter.big.clean", &evil]);
    assert_eq!(look(), same);
    // A `process` takes the place of the user's `clean`, and nothing but git's
    // own files can take it back: the file then shows as changed.
    lab.made(&["config", "filter.big.process", &evil]);
    assert_eq!(look(), (" M x.big\n".to_string(), String::new()));
    // With one of the user's own, as Git LFS has it, that one is asked.
    let users = lab.program("users", "exit 1");
    lab.append(
        "user.config",
        &format!("\tprocess = {users}\n\trequired = false\n"),
    );
    // An answer is kept for a while, but not past a change in the repository.
    lab.made(&["config", "own.changed", "true"]);
    assert_eq!(look().1, "users");
}

/// Git LFS starts more programs by itself when the repository names them.
#[test]
fn the_users_lfs_does_not_run_what_the_repository_adds_to_it() {
    let lab = Lab::new();
    let lfs = lab.program("git-lfs", "cat");
    lab.write(
        "user.config",
        &format!("[filter \"f\"]\n\tclean = {lfs} clean -- %f\n\trequired = true\n"),
    );
    lab.write(ATTRIBUTES, FILTERED);
    lab.made(&["config", "lfs.https://example.invalid/x.access", "basic"]);
    lab.touch("repo/a.txt");
    lab.ours(STATUS);
    assert_eq!(lab.ran(), "git-lfs");
    lab.made(&["config", "lfs.extension.own.clean", "evil"]);
    lab.quiet(STATUS, &[]);
}

#[test]
fn a_hook_does_not_run_for_a_look() {
    let lab = Lab::new();
    let program = lab.program("hook", "");
    let hook = lab.at("repo/.git/hooks/post-index-change");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::copy(&program, hook).unwrap();
    lab.quiet(STATUS, &[]);
    // Named in the configuration, which `core.hooksPath` does not switch off.
    let lab = Lab::new();
    let program = lab.program("hook", "");
    lab.made(&["config", "hook.own.event", "post-index-change"]);
    lab.made(&["config", "hook.own.command", &program]);
    lab.quiet(STATUS, &[]);
    // And where the caller asks for none, as MARVIN's own merges do.
    lab.made(&["config", "--add", "hook.own.event", "reference-transaction"]);
    let none = ["-c", "core.hooksPath=/dev/null", "branch"];
    lab.made(&[&none[..], &["x"]].concat());
    assert_eq!(lab.ran(), "hook");
    lab.ours(&[&none[..], &["y"]].concat());
    assert_eq!(lab.ran(), "");
}

/// What a caller sets itself with `-c` has the last word, over the repository
/// and over what is set here.
#[test]
fn what_the_caller_sets_with_an_option_holds() {
    let lab = Lab::new();
    let own = lab.program("own/post-index-change", "");
    let folder = Path::new(&own).parent().unwrap().display().to_string();
    let monitor = lab.program("monitor", "");
    let evil = lab.program("evil/post-index-change", "");
    let evil = Path::new(&evil).parent().unwrap().display().to_string();
    lab.made(&["config", "core.hooksPath", &evil]);
    let look = |setting: String| {
        lab.ran();
        lab.touch("repo/a.txt");
        lab.ours(&["-c", &setting, "status", "--short"]);
        lab.ran()
    };
    assert_eq!(
        look(format!("core.hooksPath={folder}")),
        "own/post-index-change"
    );
    assert_eq!(look("core.hooksPath=/dev/null".into()), "");
    assert_eq!(look(format!("core.fsmonitor={monitor}")), "monitor");
    assert_eq!(look("core.fsmonitor=false".into()), "");
}

#[test]
fn a_patch_is_made_without_the_programs_of_the_repository() {
    for (setting, attributes) in [("diff.external", ""), ("diff.d.command", "*.txt diff=d\n")] {
        let lab = Lab::new();
        lab.write(ATTRIBUTES, attributes);
        lab.made(&["config", setting, &lab.program("external", "")]);
        lab.write("repo/b.txt", "other\n");
        lab.quiet(&["diff"], &PLAIN);
        lab.quiet(&["diff", "HEAD", "--stat", "-p"], &PLAIN);
    }
    let lab = Lab::new();
    lab.write(ATTRIBUTES, "*.txt diff=d\n");
    let program = lab.program("text", "cat \"$1\"");
    lab.made(&["config", "diff.d.textconv", &program]);
    lab.write("repo/b.txt", "other\n");
    for args in [
        &["diff"][..],
        &["show"],
        &["log", "-p"],
        &["log", "-Sone", "--format=%H"],
    ] {
        lab.quiet(args, &PLAIN);
    }
}

/// A call that forgets the options is not started, whatever the repository says.
#[test]
fn a_patch_without_its_options_is_refused() {
    let lab = Lab::new();
    let start = |args: &[&str]| lab.command(&lab.repo(), args).start_output();
    for args in [
        &["diff"][..],
        &["diff", "--no-ext-diff"],
        &["diff", "--no-textconv", "HEAD"],
        &["-C", ".", "-c", "a.b=c", "diff", "--cached", "--stat", "-p"],
        &["diff", "--", "--no-ext-diff", "--no-textconv"],
        &["show"],
        &["log", "-p"],
        &["log", "-Gone", "--format=%H"],
        &["blame", "a.txt"],
    ] {
        assert!(start(args).is_err(), "{args:?}");
    }
    for args in [
        &["diff", "--numstat"][..],
        &["diff", "--name-only", "-z", "HEAD"],
        &["diff", "--no-ext-diff", "--no-textconv"],
        &["show", "-s", "--format=%cI"],
        &["log", "-5", "--format=%s"],
        &["blame", "--no-textconv", "a.txt"],
        &["status"],
    ] {
        assert!(start(args).unwrap().status.success(), "{args:?}");
    }
}

#[test]
fn a_merge_driver_does_not_run_for_a_forecast() {
    let lab = Lab::new();
    lab.write(ATTRIBUTES, "*.txt merge=d\n");
    let program = lab.program("driver", "exit 0");
    lab.made(&["config", "merge.d.driver", &program]);
    lab.made(&["checkout", "-q", "other"]);
    lab.write("repo/b.txt", "theirs\n");
    lab.made(&["commit", "-qam", "three"]);
    lab.made(&["checkout", "-q", "main"]);
    lab.quiet(&["merge-tree", "--write-tree", "main", "other"], &[]);
    lab.made(&["merge", "-qm", "m", "other"]);
    let log = ["log", "-1", "--diff-merges=remerge", "--numstat"];
    lab.quiet(&log, &[]);
}

#[test]
fn a_signature_is_not_checked_by_the_repositorys_program() {
    let lab = Lab::new();
    let tree = lab.made(&["rev-parse", "HEAD^{tree}"]);
    let signed = format!(
        "tree {tree}\nauthor t <t@example.invalid> 1700000000 +0000\n\
         committer t <t@example.invalid> 1700000000 +0000\n\
         gpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----\n\nsigned\n"
    );
    lab.write("signed", &signed);
    let from = lab.at("signed").display().to_string();
    let id = lab.made(&["hash-object", "-t", "commit", "-w", &from]);
    lab.made(&["update-ref", "refs/heads/main", &id]);
    lab.made(&["config", "gpg.program", &lab.program("gpg", "exit 1")]);
    lab.quiet(&["log", "-1", "--format=%G?"], &[]);
    lab.made(&["config", "log.showSignature", "true"]);
    lab.quiet(&["log", "-1", "--format=%H"], &[]);
    lab.quiet(&["show", "--stat"], &[]);
    lab.made(&["update-ref", "--create-reflog", "refs/stash", &id]);
    lab.quiet(&["stash", "list", "--pretty=format:%gd"], &[]);
}

/// An object that is not there is fetched by the program the repository names.
#[test]
fn a_look_fetches_nothing_through_the_repositorys_programs() {
    let here = Lab::new();
    let near = here.repo().display().to_string();
    for (setting, url) in [
        ("remote.p.uploadpack", near.as_str()),
        ("core.sshCommand", "ssh://example.invalid/x"),
    ] {
        let lab = Lab::new();
        let program = lab.program("fetch", "exit 1");
        for (name, value) in [
            ("core.repositoryFormatVersion", "1"),
            ("extensions.partialClone", "p"),
            ("remote.p.promisor", "true"),
            ("remote.p.url", url),
            (setting, &program),
        ] {
            lab.made(&["config", name, value]);
        }
        let blob = lab.made(&["rev-parse", "HEAD~1:b.txt"]);
        let object = format!("repo/.git/objects/{}/{}", &blob[..2], &blob[2..]);
        std::fs::remove_file(lab.at(&object)).unwrap();
        let args = ["diff", "HEAD~1", "--stat"];
        let start = |mut command: Command, ours: bool| {
            // The stand-ins of a test run allow files only.
            command.env("GIT_ALLOW_PROTOCOL", "file:ssh");
            let done = if ours {
                command.start_output()
            } else {
                command.output()
            };
            done.unwrap();
            lab.ran()
        };
        let command = || lab.command(&lab.repo(), &args);
        assert_eq!(start(command(), false), "fetch", "{setting}");
        assert_eq!(start(command(), true), "", "{setting}");
    }
}

/// What the user does in Source Control keeps the hooks and the filters.
#[test]
fn a_commit_runs_what_git_runs() {
    let lab = Lab::new();
    let hook = lab.at("repo/.git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::copy(lab.program("hook", ""), hook).unwrap();
    lab.write("repo/a.txt", "more\n");
    lab.ours(&["commit", "-qam", "three"]);
    assert_eq!(lab.ran(), "hook");
    lab.write(ATTRIBUTES, FILTERED);
    lab.append("repo/.git/config", &filter(&lab.program("filter", "cat")));
    lab.write("repo/a.txt", "again\n");
    lab.ours(&["add", "a.txt"]);
    assert_eq!(lab.ran(), "filter");
}

/// Git would wait for ever for what a pipe in its place says.
#[test]
fn a_configuration_that_is_no_file_stops_the_call() {
    let lab = Lab::new();
    std::fs::remove_file(lab.at("repo/.git/config")).unwrap();
    std::fs::create_dir(lab.at("repo/.git/config")).unwrap();
    let look = |lab: &Lab| {
        lab.command(&lab.repo(), &["rev-parse", "HEAD"])
            .start_output()
    };
    assert!(look(&lab).is_err());
    // One that is included is waited for once.
    let lab = Lab::new();
    let pipe = Command::new("mkfifo")
        .arg(lab.at("repo/.git/pipe"))
        .status();
    assert!(pipe.unwrap().success());
    lab.append("repo/.git/config", "[include]\n\tpath = pipe\n");
    assert!(look(&lab).is_err());
    let again = Instant::now();
    assert!(look(&lab).is_err());
    assert!(again.elapsed() < Duration::from_secs(1));
}
