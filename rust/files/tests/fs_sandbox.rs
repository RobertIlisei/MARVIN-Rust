//! `fs-sandbox.test.ts`, `fs-sandbox-view.test.ts` and `session-cwd.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use common::{Env, canonical, folder, git, put};
use marvin_files::fs_sandbox::{
    CheckErr, CheckOk, SandboxError, check_fs_path, check_view_path, describe, viewable_temp_roots,
};
use marvin_files::session_cwd::validate_session_cwd;
use serde_json::json;
use tempfile::TempDir;

type Outcome = Result<CheckOk, CheckErr>;

struct Sandbox {
    env: Env,
    _dir: TempDir,
    tmp: String,
}

fn sandbox() -> Sandbox {
    let env = Env::new();
    let (dir, tmp) = folder();
    put(&tmp, "hello.txt", "hi");
    put(&tmp, "sub/nested.txt", "nested");
    env.register(&tmp);
    env.register(&format!("{tmp}/sub"));
    Sandbox {
        env,
        _dir: dir,
        tmp,
    }
}

impl Sandbox {
    fn check(&self, cwd: &str, target: &str, must_exist: bool, directory: bool) -> Outcome {
        check_fs_path(&self.env.ctx(), cwd, target, must_exist, directory).unwrap()
    }

    fn file(&self, target: &str) -> Outcome {
        self.check(&self.tmp, &format!("{}/{target}", self.tmp), true, false)
    }
}

fn error(outcome: Outcome) -> SandboxError {
    outcome.unwrap_err().error
}

#[test]
fn accepts_files_and_directories_inside_the_folder() {
    let s = sandbox();
    let found = s.file("hello.txt").unwrap();
    assert_eq!(found.absolute_path, format!("{}/hello.txt", s.tmp));
    assert!(!found.is_directory);
    assert!(s.file("sub/nested.txt").is_ok());
    let dir = s.check(&s.tmp, &format!("{}/sub", s.tmp), true, true);
    assert!(dir.unwrap().is_directory);
    assert_eq!(error(s.file("sub")), SandboxError::IsDirectory);
}

#[test]
fn accepts_a_missing_target_when_it_need_not_exist() {
    let s = sandbox();
    let target = format!("{}/new.txt", s.tmp);
    let found = s.check(&s.tmp, &target, false, false).unwrap();
    assert!(!found.exists);
    assert_eq!(found.absolute_path, target);
}

#[test]
fn rejects_what_leaves_the_folder_or_is_not_a_path() {
    let s = sandbox();
    let sub = format!("{}/sub", s.tmp);
    let up = s.check(&sub, &format!("{}/hello.txt", s.tmp), true, false);
    assert_eq!(error(up), SandboxError::PathEscapesCwd);
    let outside = error(s.check(&s.tmp, "/etc/passwd", true, false));
    assert!(matches!(
        outside,
        SandboxError::PathEscapesCwd | SandboxError::NotFound | SandboxError::SymlinkRejected
    ));
    assert_eq!(
        error(s.file("bad\0name.txt")),
        SandboxError::PathContainsNull
    );
    assert_eq!(error(s.file(&"x".repeat(1200))), SandboxError::PathTooLong);
    let relative = s.check("relative/dir", "anything", true, false);
    assert_eq!(error(relative), SandboxError::CwdNotAbsolute);
}

#[test]
fn rejects_symlinks_and_ancestor_symlinks() {
    let s = sandbox();
    symlink("/etc/passwd", format!("{}/leak.txt", s.tmp)).unwrap();
    assert_eq!(error(s.file("leak.txt")), SandboxError::SymlinkRejected);

    let (_other, other) = folder();
    put(&other, "secret.txt", "gotcha");
    let linked = format!("{}/cache", s.tmp);
    symlink(&other, &linked).unwrap();
    let direct = s.check(&s.tmp, &linked, true, true);
    assert_eq!(error(direct), SandboxError::SymlinkRejected);
    let via = error(s.file("cache/secret.txt"));
    assert!(matches!(
        via,
        SandboxError::SymlinkEscapesCwd | SandboxError::SymlinkRejected
    ));
}

#[test]
fn a_missing_target_is_not_found() {
    let s = sandbox();
    assert_eq!(error(s.file("does-not-exist.txt")), SandboxError::NotFound);
    let deep = format!("{}/nope/still-nope/file.txt", s.tmp);
    match s.check(&s.tmp, &deep, false, false) {
        Ok(found) => assert!(!found.exists),
        Err(e) => assert!(matches!(
            e.error,
            SandboxError::ParentNotFound | SandboxError::SymlinkEscapesCwd
        )),
    }
}

// ── The viewer's read-only check ────────────────────────────────────────────

struct View {
    env: Env,
    _dirs: Vec<TempDir>,
    tmp: String,
    scratch: String,
    elsewhere: String,
}

fn view_world() -> View {
    let env = Env::new();
    let (a, tmp) = folder();
    let (b, scratch) = folder();
    let (c, elsewhere) = folder();
    put(&tmp, "hello.txt", "hi");
    put(&scratch, "shots/a.png", "png-bytes");
    put(&elsewhere, "secret.txt", "secret");
    env.register(&tmp);
    View {
        env,
        _dirs: vec![a, b, c],
        tmp,
        scratch,
        elsewhere,
    }
}

impl View {
    fn roots(&self, target: &str, roots: &[String]) -> Outcome {
        check_view_path(&self.env.ctx(), &self.tmp, target, Some(roots)).unwrap()
    }

    fn view(&self, target: &str) -> Outcome {
        self.roots(target, std::slice::from_ref(&self.scratch))
    }

    fn default_roots(&self, target: &str) -> Outcome {
        check_view_path(&self.env.ctx(), &self.tmp, target, None).unwrap()
    }
}

#[test]
fn a_project_file_is_not_flagged_and_a_temp_file_is() {
    let v = view_world();
    let inside = v.view(&format!("{}/hello.txt", v.tmp)).unwrap();
    assert!(!inside.outside_project);
    let shot = format!("{}/shots/a.png", v.scratch);
    let found = v.view(&shot).unwrap();
    assert!(found.outside_project);
    assert_eq!(found.absolute_path, shot);
}

#[test]
fn opens_through_a_symlinked_temp_root() {
    let v = view_world();
    let alias = format!("{}/tmp-alias", v.elsewhere);
    symlink(&v.scratch, &alias).unwrap();
    let found = v
        .roots(
            &format!("{alias}/shots/a.png"),
            std::slice::from_ref(&alias),
        )
        .unwrap();
    assert_eq!(found.absolute_path, format!("{}/shots/a.png", v.scratch));
}

#[test]
fn refuses_what_is_outside_the_project_and_the_temp_roots() {
    let v = view_world();
    let secret = format!("{}/secret.txt", v.elsewhere);
    assert_eq!(error(v.view(&secret)), SandboxError::PathEscapesCwd);
    let base = v.elsewhere.rsplit('/').next().unwrap();
    assert!(
        v.view(&format!("{}/../{base}/secret.txt", v.scratch))
            .is_err()
    );
    let climb = marvin_files::nodefs::relative(&v.tmp, &format!("{}/shots/a.png", v.scratch));
    assert!(v.view(&climb).is_err());

    let lookalike = format!("{}-evil", v.scratch);
    put(&lookalike, "x.png", "x");
    assert!(v.view(&format!("{lookalike}/x.png")).is_err());
    fs::remove_dir_all(&lookalike).unwrap();

    let absent = v.view(&format!("{}/nope.txt", v.elsewhere));
    assert_eq!(error(v.view(&secret)), error(absent));
}

#[test]
fn refuses_links_directories_pipes_and_nul_under_a_temp_root() {
    let v = view_world();
    let shot = format!("{}/shots/a.png", v.scratch);
    let link = format!("{}/link.png", v.scratch);
    symlink(&shot, &link).unwrap();
    assert_eq!(error(v.view(&link)), SandboxError::SymlinkRejected);
    symlink(&v.elsewhere, format!("{}/out", v.scratch)).unwrap();
    let through = v.view(&format!("{}/out/secret.txt", v.scratch));
    assert_eq!(error(through), SandboxError::SymlinkEscapesCwd);
    assert!(v.view(&format!("{}/shots", v.scratch)).is_err());
    let fifo = format!("{}/pipe", v.scratch);
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(error(v.view(&fifo)), SandboxError::NotRegularFile);
    let missing = v.view(&format!("{}/nope.png", v.scratch));
    assert_eq!(error(missing), SandboxError::NotFound);
    assert!(v.view(&format!("{shot}\0.txt")).is_err());
}

#[test]
fn the_write_check_and_an_unregistered_folder_get_no_temp_file() {
    let v = view_world();
    let shot = format!("{}/shots/a.png", v.scratch);
    let ctx = v.env.ctx();
    assert!(
        check_fs_path(&ctx, &v.tmp, &shot, true, false)
            .unwrap()
            .is_err()
    );
    let roots = std::slice::from_ref(&v.scratch);
    let other = check_view_path(&ctx, &v.elsewhere, &shot, Some(roots)).unwrap();
    assert_eq!(error(other), SandboxError::CwdNotRegistered);
}

#[test]
fn default_roots_take_both_spellings_of_the_temp_folders() {
    let v = view_world();
    let slash_tmp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = slash_tmp.path().to_string_lossy().into_owned();
    put(&dir, "capture.png", "png");
    let found = v.default_roots(&format!("{dir}/capture.png")).unwrap();
    assert!(found.outside_project);
    assert_eq!(
        found.absolute_path,
        format!("{}/capture.png", canonical(slash_tmp.path()))
    );

    let own = tempfile::tempdir().unwrap();
    let raw = own.path().to_string_lossy().into_owned();
    put(&raw, "c.png", "png");
    for base in [raw, canonical(own.path())] {
        assert!(v.default_roots(&format!("{base}/c.png")).is_ok(), "{base}");
    }

    // A test's home folder is itself under the temp folder, so "a file in the
    // home folder is refused" is the next test's: home is never a root.
    for target in ["/tmpx/evil.png", "/tmp/../etc/passwd"] {
        assert!(v.default_roots(target).is_err(), "{target}");
    }
}

#[test]
fn temp_roots_hold_the_temp_folder_and_never_root_or_home() {
    let v = view_world();
    let mut ctx = v.env.ctx();
    let roots = viewable_temp_roots(&ctx);
    assert!(roots.contains(&canonical(&std::env::temp_dir())));
    let home = ctx.home.clone();
    for (value, absent) in [("/".to_string(), "/".to_string()), (home.clone(), home)] {
        ctx.env.retain(|(k, _)| k != "TMPDIR");
        ctx.env.push(("TMPDIR".into(), value));
        assert!(!viewable_temp_roots(&ctx).contains(&absent));
    }
}

#[test]
fn a_refusal_reads_as_a_sentence_for_every_code() {
    let text = describe(SandboxError::PathEscapesCwd, "/Users/x/.ssh/id_rsa");
    assert!(text.contains("outside the project"));
    assert!(text.contains("/Users/x/.ssh/id_rsa"));
    assert!(!text.contains("path-escapes-cwd"));
    for code in SandboxError::ALL {
        let text = describe(code, "/p");
        assert!(text.len() > 15);
        assert_ne!(text, code.code());
    }
}

// ── Session worktrees ───────────────────────────────────────────────────────

struct Repo {
    env: Env,
    _dir: TempDir,
    path: String,
}

fn repo() -> Repo {
    let env = Env::new();
    let (dir, path) = folder();
    git(&env, &path, &["init", "-q", "-b", "main"]);
    git(&env, &path, &["config", "user.email", "t@x"]);
    git(&env, &path, &["config", "user.name", "t"]);
    put(&path, "README.md", "hi\n");
    git(&env, &path, &["add", "."]);
    git(&env, &path, &["commit", "-qm", "init"]);
    env.register(&path);
    Repo {
        env,
        _dir: dir,
        path,
    }
}

impl Repo {
    /// What `createWorktree` leaves behind: the checkout and its record.
    fn worktree(&self, slug: &str) -> String {
        let path = format!("{}/.marvin/worktrees/{slug}", self.path);
        git(
            &self.env,
            &self.path,
            &["worktree", "add", "-q", "-b", slug, &path],
        );
        let record = json!({ "worktrees": [{ "path": path, "slug": slug }] });
        put(&self.path, ".marvin/worktrees.json", record.to_string());
        path
    }

    fn status(&self, cwd: &str) -> Option<u16> {
        validate_session_cwd(&self.env.ctx(), Some(cwd))
            .unwrap()
            .err()
            .map(|(status, _)| status)
    }
}

#[test]
fn accepts_the_project_root_and_a_recorded_worktree() {
    let r = repo();
    let ctx = r.env.ctx();
    let root = validate_session_cwd(&ctx, Some(&r.path)).unwrap().unwrap();
    assert_eq!((&root.work_dir, &root.cwd), (&r.path, &r.path));
    assert!(root.worktree.is_none());
    let tree = r.worktree("session-tab");
    let found = validate_session_cwd(&ctx, Some(&tree)).unwrap().unwrap();
    assert_eq!((&found.work_dir, &found.cwd), (&r.path, &tree));
    assert_eq!(found.worktree.unwrap()["slug"], "session-tab");
}

#[test]
fn refuses_unknown_gone_and_unregistered_folders() {
    let r = repo();
    let rogue = format!("{}/.marvin/worktrees/rogue", r.path);
    fs::create_dir_all(&rogue).unwrap();
    assert_eq!(r.status(&rogue), Some(403));
    let tree = r.worktree("gone");
    git(&r.env, &r.path, &["worktree", "remove", "--force", &tree]);
    assert_eq!(r.status(&tree), Some(409));
    let (_other, other) = folder();
    assert_eq!(r.status(&other), Some(403));
    assert!(r.status("relative/path").is_some());
    assert!(r.status("").is_some());
}

#[test]
fn a_worktree_folder_is_its_own_boundary() {
    let r = repo();
    let tree = r.worktree("sandbox");
    let ctx = r.env.ctx();
    let inside = format!("{tree}/README.md");
    assert!(
        check_fs_path(&ctx, &tree, &inside, true, false)
            .unwrap()
            .is_ok()
    );
    let main = format!("{}/README.md", r.path);
    let escaped = check_fs_path(&ctx, &tree, &main, true, false).unwrap();
    assert_eq!(error(escaped), SandboxError::PathEscapesCwd);
    let rogue = format!("{}/.marvin/worktrees/rogue2", r.path);
    fs::create_dir_all(&rogue).unwrap();
    let refused = check_fs_path(&ctx, &rogue, &format!("{rogue}/x"), false, false).unwrap();
    assert_eq!(error(refused), SandboxError::CwdNotRegistered);
}
