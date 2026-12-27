//! `worktree-clone.test.ts` (ADR-0143): a cloned tree is the tree
//! `git worktree add` would have made.

#![allow(clippy::unwrap_used, clippy::type_complexity)]
#![cfg(target_os = "macos")]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use marvin_trees::clone::{self, Tools};
use marvin_trees::worktrees::{Record, SessionInput, list_worktrees, text};

const MARK: &str = "com.marvin.test-clone";

struct Clone {
    repo: Repo,
    root: String,
    outside: String,
}

fn chmod(path: String, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn setup() -> Clone {
    let repo = Repo::new();
    let root = fs::canonicalize(repo.root.path())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let outside = format!("{root}/outside");
    write(&outside, "secret.txt", "SECRET\n");
    for (file, body) in [
        (".gitignore", "node_modules/\ntarget/\n.env\n"),
        ("README.md", "readme\n"),
        ("src/a.ts", "const a = 1;\n"),
        ("src/deep/b.ts", "b\n"),
        ("docs/design/one.png", "PNG-ONE\n"),
        ("docs/design/two.png", "PNG-TWO\n"),
        ("docs/guide.md", "guide\n"),
        ("bin/run.sh", "#!/bin/sh\necho hi\n"),
        ("empty", ""),
        ("name with space/ünï.txt", "u\n"),
        ("-dash/-f", "dash\n"),
    ] {
        write(&repo.dir, file, body);
    }
    chmod(repo.path("bin/run.sh"), 0o755);
    symlink("guide.md", repo.path("docs/link.md")).unwrap();
    let it = Clone {
        repo,
        root,
        outside,
    };
    it.commit("init");
    it
}

fn snapshot(root: &str, rel: &str, out: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(Path::new(root).join(rel)).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if rel.is_empty() && name == ".git" {
            continue;
        }
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let at = Path::new(root).join(&r);
        let meta = fs::symlink_metadata(&at).unwrap();
        let mode = meta.mode() & 0o7777;
        if meta.file_type().is_symlink() {
            out.insert(r, format!("link {}", fs::read_link(&at).unwrap().display()));
        } else if meta.is_dir() {
            out.insert(r.clone(), format!("dir {mode:o}"));
            snapshot(root, &r, out);
        } else {
            out.insert(r, format!("file {mode:o} {:?}", fs::read(&at).unwrap()));
        }
    }
}

fn snap(root: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    snapshot(root, "", &mut out);
    out
}

fn path(rec: &Record) -> &str {
    text(rec, "path")
}

fn marked(path: &str) -> bool {
    run_in("/", "/usr/bin/xattr", &["-p", MARK, path]).is_ok()
}

fn status(tree: &str) -> String {
    git_in(
        tree,
        &[
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--ignored",
        ],
    )
}

impl Clone {
    fn commit(&self, message: &str) -> String {
        self.repo.git(&["add", "-A", "--", ".", ":!.marvin"]);
        self.repo
            .git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.repo.git(&["rev-parse", "HEAD"])
    }

    fn write(&self, rel: &str, body: &str) {
        write(&self.repo.dir, rel, body);
    }

    fn mark(&self, rel: &str) {
        run_in(
            "/",
            "/usr/bin/xattr",
            &["-w", MARK, "1", &self.repo.path(rel)],
        )
        .unwrap();
    }

    /// The tree git itself makes.
    fn reference(&self, rev: &str, sparse: &[&str]) -> BTreeMap<String, String> {
        let at = format!("{}/reference", self.root);
        let mut add = vec!["worktree", "add", "-q", "--detach"];
        if !sparse.is_empty() {
            add.push("--no-checkout");
        }
        add.extend([at.as_str(), rev]);
        self.repo.git(&add);
        if !sparse.is_empty() {
            let excluded: Vec<String> = sparse.iter().map(|p| format!("!/{p}/")).collect();
            let mut set = vec!["sparse-checkout", "set", "--no-cone", "--", "/*"];
            set.extend(excluded.iter().map(String::as_str));
            git_in(&at, &set);
            git_in(&at, &["checkout", "-q", rev]);
        }
        let taken = snap(&at);
        self.repo.git(&["worktree", "remove", "--force", &at]);
        taken
    }

    async fn try_tab(&self, session: &str, sparse: &[&str]) -> Result<Record, String> {
        let input = SessionInput {
            session_id: session,
            title: Some(session),
            sparse_exclude: sparse.iter().map(|s| s.to_string()).collect(),
            ..SessionInput::default()
        };
        self.repo
            .create_session_worktree(&self.repo.dir, input)
            .await
    }

    async fn tab(&self) -> Record {
        self.try_tab("s1", &[]).await.unwrap()
    }

    fn is_the_tree_of_git(&self, rec: &Record) {
        assert_eq!(snap(path(rec)), self.reference("HEAD", &[]));
        assert_eq!(status(path(rec)), "");
    }

    /// A tool that is a script.
    fn tool(&self, name: &str, body: &str) -> String {
        let at = format!("{}/{name}", self.root);
        fs::write(&at, format!("#!/bin/sh\n{body}\n")).unwrap();
        chmod(at.clone(), 0o755);
        at
    }

    async fn falls_back(&self) -> Record {
        self.mark("src/a.ts");
        self.mark("docs/design/one.png");
        let rec = self.tab().await;
        assert!(!marked(&format!("{}/src/a.ts", path(&rec))));
        assert!(!marked(&format!("{}/docs/design/one.png", path(&rec))));
        rec
    }
}

fn set_mtime(path: &str, at: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(at))
        .unwrap();
}

const SHARED: [&str; 4] = ["README.md", "src/a.ts", "docs/design/one.png", "bin/run.sh"];

#[tokio::test]
async fn makes_the_tree_git_makes_sharing_the_main_checkouts_files() {
    let it = setup();
    for f in SHARED {
        it.mark(f);
    }
    set_mtime(
        &it.repo.path("src/a.ts"),
        UNIX_EPOCH + Duration::from_secs(978_300_000),
    );
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
    for f in SHARED {
        assert!(marked(&format!("{}/{f}", path(&rec))), "{f}");
    }
    let made = fs::metadata(format!("{}/src/a.ts", path(&rec)))
        .unwrap()
        .modified()
        .unwrap();
    assert!(made > SystemTime::now() - Duration::from_secs(60));
    assert_eq!(
        it.repo
            .git(&["status", "--porcelain", "--", ".", ":!.marvin"]),
        ""
    );
}

#[tokio::test]
async fn leaves_the_index_holding_the_clones_stat_data_none_racy() {
    let it = setup();
    it.write("docs/guide.md", "dirty, so git rewrites this one\n");
    let clones = [
        "README.md",
        "src/a.ts",
        "src/deep/b.ts",
        "docs/design/one.png",
        "bin/run.sh",
    ];
    for f in clones {
        it.mark(f);
    }
    let rec = it.tab().await;
    let debug = git_in(path(&rec), &["ls-files", "--debug"]);
    let index = git_in(
        path(&rec),
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    );
    let index_at = fs::metadata(index).unwrap().mtime();
    let entries = regex::Regex::new(
        r"(?m)^(.+)\n\s+ctime: (\d+):\d+\n\s+mtime: (\d+):\d+\n\s+dev: \d+\s+ino: (\d+)\n.*\n\s+size: (\d+)",
    )
    .unwrap();
    let mut seen = 0;
    for found in entries.captures_iter(&debug) {
        seen += 1;
        let name = found[1].to_string();
        if name.starts_with('"') {
            continue;
        }
        let meta = fs::symlink_metadata(format!("{}/{name}", path(&rec))).unwrap();
        let number = |i: usize| found[i].parse::<i64>().unwrap();
        assert_eq!(
            (number(2), number(3), number(4), number(5)),
            (
                meta.ctime(),
                meta.mtime(),
                meta.ino() as i64,
                meta.size() as i64
            ),
            "{name}"
        );
        if clones.contains(&name.as_str()) {
            assert!(marked(&format!("{}/{name}", path(&rec))));
            assert!(meta.mtime() < index_at, "{name}");
        }
    }
    assert_eq!(seen, it.repo.git(&["ls-files"]).lines().count());
}

#[tokio::test]
async fn leaks_nothing_from_a_dirty_main_checkout() {
    let it = setup();
    it.write("src/a.ts", "const a = 2;\n");
    it.write("src/deep/b.ts", "a much longer uncommitted body\n");
    it.write("docs/guide.md", "staged\n");
    it.repo.git(&["add", "docs/guide.md"]);
    fs::remove_file(it.repo.path("README.md")).unwrap();
    fs::remove_dir_all(it.repo.path("bin")).unwrap();
    for file in [
        "src/untracked-secret.txt",
        "docs/design/untracked.png",
        "src/newdir/x.txt",
        ".env",
        "src/deep/node_modules/m/index.js",
        "docs/design/target/out.bin",
        "src/nested/f",
    ] {
        it.write(file, "SECRET\n");
    }
    git_in(&it.repo.path("src/nested"), &["init", "-q"]);
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
    assert_eq!(read(&it.repo.dir, "src/a.ts"), "const a = 2;\n");
}

#[tokio::test]
async fn is_right_when_the_main_checkout_is_not_on_the_base() {
    let it = setup();
    let old = it.repo.git(&["rev-parse", "HEAD"]);
    it.write("src/a.ts", "const a = 3;\n");
    it.write("src/added-later.ts", "later\n");
    it.write("later-dir/x", "x\n");
    fs::remove_file(it.repo.path("docs/design/two.png")).unwrap();
    fs::remove_dir_all(it.repo.path("src/deep")).unwrap();
    it.write("src/deep", "now a file\n");
    it.commit("later");
    let at = format!("{}/at-old", it.root);
    it.repo.git(&[
        "worktree",
        "add",
        "-q",
        "--no-checkout",
        "-b",
        "old",
        &at,
        &old,
    ]);
    let plan = clone::plan(&it.repo, &it.repo.dir, &it.root, &old, &[])
        .await
        .unwrap();
    clone::populate(&it.repo, &plan, &at).await.unwrap();
    assert_eq!(snap(&at), it.reference(&old, &[]));
    assert_eq!(status(&at), "");
}

#[tokio::test]
async fn does_not_follow_links_that_replaced_tracked_files_or_directories() {
    let it = setup();
    let secret = format!("{}/secret.txt", it.outside);
    fs::remove_file(it.repo.path("src/a.ts")).unwrap();
    symlink(&secret, it.repo.path("src/a.ts")).unwrap();
    for dir in ["docs/design", "src/deep"] {
        fs::remove_dir_all(it.repo.path(dir)).unwrap();
        symlink(&it.outside, it.repo.path(dir)).unwrap();
    }
    fs::remove_file(it.repo.path("docs/link.md")).unwrap();
    symlink(&secret, it.repo.path("docs/link.md")).unwrap();
    symlink(&it.outside, it.repo.path("src/untracked-link")).unwrap();
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
    assert_eq!(
        snap(&it.outside).into_keys().collect::<Vec<_>>(),
        ["secret.txt"]
    );
}

#[tokio::test]
async fn gives_the_modes_git_would_not_the_main_checkouts() {
    let it = setup();
    for (file, mode) in [
        ("src/a.ts", 0o600),
        ("README.md", 0o755),
        ("bin/run.sh", 0o644),
        ("docs/design", 0o700),
    ] {
        chmod(it.repo.path(file), mode);
    }
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
}

#[tokio::test]
async fn writes_the_committed_name_where_case_or_unicode_form_differs() {
    let it = setup();
    let rename = |from: &str, to: &str| fs::rename(it.repo.path(from), it.repo.path(to)).unwrap();
    rename("README.md", "readme.MD");
    rename("src/deep", "src/Deep");
    rename("docs/design/one.png", "docs/design/ONE.png");
    rename(
        "name with space/ünï.txt",
        "name with space/u\u{308}ni\u{308}.txt",
    );
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
}

#[tokio::test]
async fn does_not_take_a_crlf_copy_as_the_committed_lf_file() {
    let it = setup();
    it.write(".gitattributes", "* text=auto\n");
    it.commit("attrs");
    it.write("src/a.ts", "const a = 1;\r\n");
    it.mark("src/deep/b.ts");
    let rec = it.tab().await;
    assert_eq!(snap(path(&rec)), it.reference("HEAD", &[]));
    assert_eq!(read(path(&rec), "src/a.ts"), "const a = 1;\n");
    assert_eq!(status(path(&rec)), "");
    assert!(marked(&format!("{}/src/deep/b.ts", path(&rec))));
}

#[tokio::test]
async fn is_not_steered_by_uncommitted_gitattributes() {
    let it = setup();
    it.write(".gitattributes", "*.md -diff\n");
    it.commit("attrs");
    it.write(".gitattributes", "* text=auto\n");
    it.write("src/a.ts", "const a = 1;\r\n");
    it.write("src/.gitattributes", "* text eol=crlf\n");
    let rec = it.tab().await;
    it.is_the_tree_of_git(&rec);
}

#[tokio::test]
async fn falls_back_to_a_plain_checkout() {
    let cases: [(&str, fn(&Clone)); 7] = [
        ("eol=crlf", |it| {
            it.write(".gitattributes", "*.md text eol=crlf\n")
        }),
        ("a content filter", |it| {
            it.repo.git(&["config", "filter.up.smudge", "tr a-z A-Z"]);
            it.repo.git(&["config", "filter.up.clean", "tr A-Z a-z"]);
            it.write(".gitattributes", "*.md filter=up\n");
        }),
        ("ident", |it| {
            it.write(".gitattributes", "*.md ident\n");
            it.write("README.md", "$Id$\n");
        }),
        ("core.autocrlf", |it| {
            it.repo.git(&["config", "core.autocrlf", "true"]);
        }),
        ("core.symlinks=false", |it| {
            it.repo.git(&["config", "core.symlinks", "false"]);
        }),
        ("a sparse main checkout", |it| {
            it.repo.git(&["config", "core.sparseCheckout", "true"]);
        }),
        ("names that collide", |it| {
            let oid = it.repo.git(&["rev-parse", "HEAD:README.md"]);
            it.repo.git(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},readme.MD"),
            ]);
            it.repo.git(&["commit", "-qm", "collide"]);
        }),
    ];
    for (name, arrange) in cases {
        let it = setup();
        arrange(&it);
        if name != "names that collide" {
            it.commit("arrange");
        }
        let head = it.repo.git(&["rev-parse", "HEAD"]);
        let plan = clone::plan(&it.repo, &it.repo.dir, &it.root, &head, &[]).await;
        assert!(plan.is_err(), "{name}");
        let rec = it.falls_back().await;
        if name != "a sparse main checkout" {
            assert_eq!(snap(path(&rec)), it.reference("HEAD", &[]), "{name}");
        }
    }
}

#[tokio::test]
async fn falls_back_for_a_submodule() {
    let it = setup();
    let dir = it.repo.dir.clone();
    it.repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        &dir,
        "vendor/sub",
    ]);
    it.repo.git(&["commit", "-qm", "sub"]);
    let head = it.repo.git(&["rev-parse", "HEAD"]);
    let plan = clone::plan(&it.repo, &it.repo.dir, &it.root, &head, &[]).await;
    assert_eq!(plan.err().as_deref(), Some("submodules"));
    let rec = it.falls_back().await;
    assert_eq!(snap(path(&rec)), it.reference("HEAD", &[]));
}

#[tokio::test]
async fn falls_back_off_apfs() {
    let it = setup();
    let df = it.tool("df", "printf 'Filesystem Type\\n/dev/x hfs 1 1 1 1%% /\\n'");
    it.repo.set_clone_tools(Tools {
        df,
        ..Tools::default()
    });
    it.falls_back().await;
}

#[tokio::test]
async fn falls_back_when_a_clone_fails_and_leaves_one_clean_tree() {
    let it = setup();
    chmod(it.repo.path("docs/design/two.png"), 0o000);
    let rec = it.tab().await;
    let reference = {
        chmod(it.repo.path("docs/design/two.png"), 0o644);
        it.reference("HEAD", &[])
    };
    assert_eq!(snap(path(&rec)), reference);
    assert_eq!(status(path(&rec)), "");
    assert_eq!(
        it.repo
            .git(&["branch", "--list", "marvin/tab/*"])
            .lines()
            .count(),
        1
    );
    assert_eq!(list_worktrees(&it.repo.dir).len(), 1);
}

#[tokio::test]
async fn a_full_disk_fails_the_tab_and_leaves_nothing() {
    let it = setup();
    let cp = it.tool("cp", "echo 'cp: x: No space left on device' >&2; exit 1");
    it.repo.set_clone_tools(Tools {
        cp,
        ..Tools::default()
    });
    let why = it.try_tab("s1", &[]).await.unwrap_err();
    assert!(why.contains("No space left on device"), "{why}");
    assert!(list_worktrees(&it.repo.dir).is_empty());
    assert_eq!(it.repo.git(&["branch", "--list", "marvin/tab/*"]), "");
    assert!(!exists(it.repo.path(".marvin/worktrees/tab-s1")));
}

#[tokio::test]
async fn leaves_sparse_exclude_out_and_clones_the_rest() {
    for excluded in ["docs/design", "Docs/Design"] {
        let it = setup();
        it.write("docs/design/deep/three.png", "3\n");
        it.write("docs/design/.gitattributes", "* -text\n");
        it.commit("more");
        it.mark("src/a.ts");
        it.mark("docs/design/one.png");
        let rec = it.try_tab("s1", &[excluded]).await.unwrap();
        assert_eq!(
            snap(path(&rec)),
            it.reference("HEAD", &[excluded]),
            "{excluded}"
        );
        assert_eq!(status(path(&rec)), "");
        assert!(marked(&format!("{}/src/a.ts", path(&rec))));
        if excluded == "docs/design" {
            assert!(!exists(format!("{}/docs/design", path(&rec))));
            assert_eq!(
                git_in(path(&rec), &["ls-files", "docs/design"])
                    .lines()
                    .count(),
                4
            );
        }
    }
}

#[tokio::test]
async fn runs_the_post_checkout_hook_once() {
    let it = setup();
    let log = format!("{}/hook.log", it.root);
    let hook = it.repo.path(".git/hooks/post-checkout");
    fs::write(
        &hook,
        format!("#!/bin/sh\necho \"$1 $2 $3 $(pwd -P)\" >> \"{log}\"\n"),
    )
    .unwrap();
    chmod(hook, 0o755);
    let rec = it.tab().await;
    let head = it.repo.git(&["rev-parse", "HEAD"]);
    let said = fs::read_to_string(&log).unwrap();
    assert_eq!(
        said,
        format!("{} {head} 1 {}\n", "0".repeat(40), path(&rec))
    );
}

#[tokio::test]
async fn works_for_a_project_that_is_a_subdirectory() {
    let it = setup();
    let sub = it.repo.path("src");
    it.mark("docs/design/one.png");
    let input = SessionInput {
        session_id: "s-sub",
        title: Some("sub"),
        ..SessionInput::default()
    };
    let rec = it.repo.create_session_worktree(&sub, input).await.unwrap();
    assert!(marked(&format!("{}/docs/design/one.png", path(&rec))));
    let taken = snap(path(&rec));
    fs::remove_dir_all(format!("{sub}/.marvin")).unwrap();
    it.repo.git(&["worktree", "prune"]);
    assert_eq!(taken, it.reference("HEAD", &[]));
}
