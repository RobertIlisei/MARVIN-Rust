//! The watch route's first answer after a start does not wait for git, and what
//! git has not said is "not known yet", never a zero or an empty tree. The
//! cases of `watch-first-answer.test.ts`.

#![allow(clippy::unwrap_used)]

#[path = "common/app.rs"]
mod app;

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use app::{App, PROJECT, git, write};
use serde_json::{Value, json};

/// A git that takes `<dir>/slow` seconds over what reads a tree, and fails the
/// call that names `<dir>/fail`.
struct Stand {
    dir: tempfile::TempDir,
}

impl Stand {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let real = std::process::Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
        let at = dir.path().display();
        let file = dir.path().join("git");
        write(
            &file,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do\n  [ -f {at}/fail ] && [ \"$a\" = \"$(cat {at}/fail)\" ] && exit 1\n  case \"$a\" in diff|status|ls-files|rev-list) [ -f {at}/slow ] && sleep \"$(cat {at}/slow)\" ;; esac\ndone\nexec {real} \"$@\"\n"
            ),
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn set(&self, name: &str, text: Option<&str>) {
        let file = self.dir.path().join(name);
        match text {
            Some(text) => write(file, text),
            None => {
                let _ = std::fs::remove_file(file);
            }
        }
    }
}

async fn tab_with_commit(app: &App, id: &str) -> String {
    let tree = app.tab(id).await;
    let path = tree["path"].as_str().unwrap().to_string();
    write(format!("{path}/README.md"), "changed\n");
    git(&path, &["commit", "-qam", "work"]);
    path
}

async fn timed(app: &App, id: &str, fresh: bool) -> (Value, Duration) {
    let at = Instant::now();
    (app.row(id, fresh).await, at.elapsed())
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_in_time_names_what_is_missing_and_has_it_later() {
    let stand = Stand::new();
    let app = App::with_path(Some(stand.dir.path()));
    tab_with_commit(&app, "tab-a").await;
    stand.set("slow", Some("3"));

    let (first, took) = timed(&app, "tab-a", false).await;
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(first["notKnownYet"], json!(["worktree", "diff"]));
    assert_eq!(first["worktree"], Value::Null);
    assert_eq!(first["diff"], Value::Null);

    stand.set("slow", None);
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let row = app.row("tab-a", false).await;
        if row.get("notKnownYet").is_none() {
            assert_eq!(row["worktree"]["commits"], 1);
            assert_eq!(row["worktree"]["behind"], 0);
            assert_eq!(row["diff"]["files"], 1);
            break;
        }
        assert!(Instant::now() < end, "{row}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fresh_waits_for_the_tree_it_is_asked_about() {
    let stand = Stand::new();
    let app = App::with_path(Some(stand.dir.path()));
    tab_with_commit(&app, "tab-a").await;
    stand.set("slow", Some("1"));

    let row = app.row("tab-a", true).await;
    assert_eq!(row["worktree"]["commits"], 1);
    assert_eq!(row["worktree"]["dirty"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_waits_for_git_holds_no_bounded_one_up() {
    let stand = Stand::new();
    let app = App::with_path(Some(stand.dir.path()));
    tab_with_commit(&app, "tab-a").await;
    stand.set("slow", Some("2"));

    let waiting = {
        let (followups, engine, repo) =
            (app.followups.clone(), app.engine.clone(), app.repo.clone());
        tokio::spawn(async move {
            followups
                .watch_rows(&engine, PROJECT, &repo, vec!["tab-a".into()], false, None)
                .await
                .unwrap()
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (row, took) = timed(&app, "tab-a", false).await;
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert!(row["notKnownYet"].is_array(), "{row}");
    let whole = waiting.await.unwrap();
    assert_eq!(whole[0]["worktree"]["commits"], 1);
    assert_eq!(whole[0]["diff"]["files"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_the_last_diff_while_a_new_one_is_on_its_way() {
    let stand = Stand::new();
    let app = App::with_path(Some(stand.dir.path()));
    let path = tab_with_commit(&app, "tab-a").await;
    assert_eq!(app.row("tab-a", false).await["diff"]["files"], 1);
    write(format!("{path}/b.md"), "b\n");
    git(&path, &["add", "-A"]);
    git(&path, &["commit", "-qm", "b"]);
    stand.set("slow", Some("2"));

    let row = app.row("tab-a", false).await;
    assert_eq!(row["diff"]["files"], 1);
    assert!(row.get("notKnownYet").is_none(), "{row}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_call_that_fails_is_not_a_zero() {
    let stand = Stand::new();
    let app = App::with_path(Some(stand.dir.path()));
    tab_with_commit(&app, "tab-a").await;
    stand.set("fail", Some("ls-files"));
    assert_eq!(app.row("tab-a", false).await["diff"], Value::Null);

    stand.set("fail", Some("--count"));
    let tree = app.row("tab-a", true).await["worktree"].clone();
    assert!(tree.get("behind").is_none(), "{tree}");
    assert_eq!(tree["dirty"], true);
}

/// ADR-0012: the feed looks at every tab, whatever its repository names.
#[tokio::test(flavor = "multi_thread")]
async fn a_row_is_made_without_the_programs_of_the_repository() {
    let app = App::with_path(None);
    let path = tab_with_commit(&app, "tab-a").await;
    let ran = format!("{}/.git/ran", app.repo);
    let filter = format!("touch '{ran}'; cat");
    git(&app.repo, &["config", "filter.f.clean", &filter]);
    write(format!("{}/.git/info/attributes", app.repo), "* filter=f\n");
    write(format!("{path}/README.md"), "changed again\n");
    let row = app.row("tab-a", true).await;
    assert_eq!(row["diff"]["files"], 1, "{row}");
    assert_eq!(row["worktree"]["dirty"], true, "{row}");
    assert!(!std::path::Path::new(&ran).exists());
}
