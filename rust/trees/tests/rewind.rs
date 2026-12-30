//! `rewind.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::time::{Duration, Instant, SystemTime};

use common::*;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_sessions::meta::{self, Seed};
use marvin_sessions::transcript;
use marvin_trees::rewind::{
    BEFORE_DEADLINE, MAX_INTERVALS, Scope, Stop, Tab, Waited, user_has_hooks,
};
use marvin_trees::rewind_git::Limits;
use serde_json::{Value, json};

const P: &str = "proj-rw";

fn repo() -> Repo {
    let repo = Repo::new();
    repo.commit(".gitignore", "*.log\nbuild/\n");
    repo.commit("a.txt", "a0\n");
    repo.commit("dir/b.txt", "b0\n");
    repo
}

fn put(repo: &Repo, rel: &str, body: &str) {
    write(&repo.dir, rel, body);
}

fn at(repo: &Repo, rel: &str) -> Option<String> {
    fs::read_to_string(repo.path(rel)).ok()
}

fn data(repo: &Repo) -> DataDir {
    DataDir(repo.data.clone().into())
}

fn tab_of(sid: &str) -> Tab {
    Tab {
        project_id: P.into(),
        session_id: sid.into(),
    }
}

fn posture() -> Value {
    json!({"model": "m", "advisorModel": null, "personality": "neutral",
        "permissionStrategy": "auto", "thinkingMode": "high"})
}

fn record_tab(
    repo: &Repo,
    sid: &str,
    tree: Value,
    work_dir: &str,
    patch: &[(&str, Option<Value>)],
) {
    let seed = Seed {
        work_dir: work_dir.into(),
        tree,
        posture: posture(),
    };
    meta::upsert_session_meta(&data(repo), P, sid, seed, patch, js::now_ms())
        .unwrap()
        .unwrap();
}

fn tab(repo: &Repo, sid: &str) {
    record_tab(repo, sid, json!({"mode": "shared"}), &repo.dir.clone(), &[]);
}

fn append(repo: &Repo, sid: &str, mut line: Value) {
    line["at"] = js::now_iso().into();
    transcript::append_session_turn(&data(repo), P, sid, &line).unwrap();
}

struct Turn<'a> {
    cwd: Option<&'a str>,
    sdk: &'a str,
    fresh: bool,
}

impl Default for Turn<'_> {
    fn default() -> Self {
        Self {
            cwd: None,
            sdk: "sdk-1",
            fresh: false,
        }
    }
}

async fn start(repo: &Repo, sid: &str, id: &str, how: &Turn<'_>) -> Option<u64> {
    append(
        repo,
        sid,
        json!({"type": "turn.user", "message": format!("message {id}")}),
    );
    let mut started =
        json!({"type": "turn.started", "marvinSessionId": sid, "projectId": P, "turnId": id});
    if how.fresh {
        started["sdkSessionFresh"] = true.into();
    }
    append(repo, sid, started);
    let cwd = how.cwd.map_or_else(|| repo.dir.clone(), str::to_string);
    ready(
        repo,
        repo.begin_turn_capture(&tab_of(sid), id, &cwd, Limits::default())
            .await,
    )
    .await
}

/// The capture with its first snapshot recorded or given up, as a write finds it.
async fn ready(repo: &Repo, capture: Option<u64>) -> Option<u64> {
    if let Some(id) = capture {
        repo.capture_ready(id).await;
    }
    capture
}

async fn finish(repo: &Repo, sid: &str, id: &str, how: &Turn<'_>, capture: Option<u64>) {
    let uuid = format!("uuid-{id}");
    repo.world
        .conversations
        .lock()
        .unwrap()
        .entry(how.sdk.into())
        .or_default()
        .push(uuid.clone());
    append(
        repo,
        sid,
        json!({"type": "cli.event",
        "event": {"type": "assistant", "uuid": uuid, "session_id": how.sdk, "parent_tool_use_id": null}}),
    );
    end(repo, capture).await;
    append(
        repo,
        sid,
        json!({"type": "turn.completed", "durationMs": 1, "costUsd": 0, "tokenUsage": null, "sessionId": how.sdk}),
    );
}

async fn end(repo: &Repo, capture: Option<u64>) {
    if let Some(closing) = capture.and_then(|id| repo.end_turn_capture(id)) {
        closing.await.unwrap();
    }
}

async fn turn_with(repo: &Repo, sid: &str, id: &str, how: Turn<'_>, edit: impl FnOnce()) {
    let capture = start(repo, sid, id, &how).await;
    edit();
    finish(repo, sid, id, &how, capture).await;
}

async fn turn(repo: &Repo, sid: &str, id: &str, edit: impl FnOnce()) {
    turn_with(repo, sid, id, Turn::default(), edit).await;
}

async fn preview(repo: &Repo, sid: &str, turn_id: &str) -> Value {
    repo.preview_rewind(&tab_of(sid), turn_id).await.unwrap()
}

fn code<T: std::fmt::Debug>(out: Result<T, Stop>) -> String {
    match out {
        Err(Stop::Refused(refusal)) => refusal.code,
        other => panic!("no refusal: {other:?}"),
    }
}

async fn apply(
    repo: &Repo,
    sid: &str,
    turn_id: &str,
    scope: Scope,
    expect: &str,
) -> Result<Value, Stop> {
    repo.apply_rewind(&tab_of(sid), turn_id, scope, Some(expect))
        .await
}

async fn rewind(repo: &Repo, sid: &str, turn_id: &str, scope: Scope) -> Value {
    let shown = preview(repo, sid, turn_id).await;
    let token = shown["files"]["token"].as_str().unwrap_or("").to_string();
    apply(repo, sid, turn_id, scope, &token).await.unwrap()
}

fn skipped(out: &Value) -> Vec<String> {
    let mut all: Vec<String> = out
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["path"].as_str().unwrap().into())
        .collect();
    all.sort();
    all
}

fn lines(repo: &Repo, sid: &str) -> Vec<transcript::Line> {
    transcript::load_session(&data(repo), P, sid)
        .unwrap()
        .unwrap()
}

fn user_messages(repo: &Repo, sid: &str) -> Vec<String> {
    transcript::apply_rewinds(lines(repo, sid))
        .unwrap()
        .iter()
        .map(transcript::Line::value)
        .filter(|t| t["type"] == "turn.user")
        .map(|t| t["message"].as_str().unwrap().to_string())
        .collect()
}

fn last_sdk(repo: &Repo, sid: &str) -> Value {
    transcript::SdkSessionIds::default()
        .last(&data(repo), P, sid)
        .unwrap()
}

fn record(repo: &Repo, sid: &str) -> meta::Meta {
    meta::read_session_meta(&data(repo), P, sid)
        .unwrap()
        .unwrap()
}

fn marvin_refs(repo: &Repo) -> Vec<String> {
    repo.git(&["for-each-ref", "--format=%(refname)", "refs/marvin"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn forks(repo: &Repo) -> Vec<(String, String)> {
    repo.world.forks.lock().unwrap().clone()
}

#[tokio::test]
async fn puts_back_edits_new_files_and_deletions_and_leaves_head_index_and_branches() {
    let repo = repo();
    let sid = "s-files";
    tab(&repo, sid);
    put(&repo, "staged.txt", "staged by the user\n");
    repo.git(&["add", "staged.txt"]);
    turn(&repo, sid, "t1", || put(&repo, "a.txt", "a1\n")).await;
    turn(&repo, sid, "t2", || {
        put(&repo, "a.txt", "a2\n");
        fs::remove_file(repo.path("dir/b.txt")).unwrap();
        put(&repo, "new/deep/c.txt", "n\n");
    })
    .await;
    let index = repo.git(&["ls-files", "-s"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let commits = repo.git(&["log", "--all", "--format=%s"]);
    let shown = preview(&repo, sid, "t2").await;
    assert_eq!(
        shown["files"]["changes"],
        json!([{"path": "a.txt", "action": "restore"},
        {"path": "dir/b.txt", "action": "recreate"}, {"path": "new/deep/c.txt", "action": "delete"}])
    );
    assert_eq!(shown["files"]["skipped"], json!([]));
    assert_eq!(
        at(&repo, "a.txt").unwrap(),
        "a2\n",
        "a preview changes nothing"
    );
    let done = rewind(&repo, sid, "t2", Scope::Files).await;
    assert_eq!(
        done["restored"],
        json!(["a.txt", "dir/b.txt", "new/deep/c.txt"])
    );
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
    assert_eq!(at(&repo, "dir/b.txt").unwrap(), "b0\n");
    assert!(!exists(repo.path("new")));
    assert_eq!(repo.git(&["ls-files", "-s"]), index);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert!(marvin_refs(&repo).contains(&"refs/marvin/rewind/s-files/t1-pre".to_string()));
    assert_eq!(repo.git(&["log", "--all", "--format=%s"]), commits);
    assert_eq!(
        repo.git(&["branch", "--all", "--format=%(refname:short)"]),
        "main"
    );
}

#[tokio::test]
async fn skips_and_reports_files_changed_outside_the_turns() {
    let repo = repo();
    let sid = "s-outside";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {
        put(&repo, "a.txt", "a1\n");
        put(&repo, "dir/b.txt", "b1\n");
        put(&repo, "mine.txt", "m1\n");
    })
    .await;
    put(&repo, "a.txt", "edited by hand between turns\n");
    turn(&repo, sid, "t2", || put(&repo, "mine.txt", "m2\n")).await;
    put(&repo, "dir/b.txt", "edited by hand after the last turn\n");
    put(&repo, "notes.txt", "a new file of the user's\n");
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(done["restored"], json!(["mine.txt"]));
    assert_eq!(
        skipped(&done["skipped"]),
        ["a.txt", "dir/b.txt", "notes.txt"]
    );
    assert_eq!(
        at(&repo, "a.txt").unwrap(),
        "edited by hand between turns\n"
    );
    assert_eq!(
        at(&repo, "dir/b.txt").unwrap(),
        "edited by hand after the last turn\n"
    );
    assert_eq!(
        at(&repo, "notes.txt").unwrap(),
        "a new file of the user's\n"
    );
    assert_eq!(at(&repo, "mine.txt"), None);
}

#[tokio::test]
async fn leaves_a_file_the_user_saved_while_the_turn_ran() {
    let repo = repo();
    let sid = "s-saved";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {
        put(&repo, "a.txt", "a1\n");
        put(&repo, "dir/b.txt", "typed in the editor\n");
        repo.note_user_write(&repo.path("dir/b.txt"));
    })
    .await;
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(done["restored"], json!(["a.txt"]));
    assert_eq!(skipped(&done["skipped"]), ["dir/b.txt"]);
}

#[tokio::test]
async fn never_reads_ignored_files_or_secrets_into_git_and_leaves_them() {
    let repo = repo();
    let sid = "s-secret";
    tab(&repo, sid);
    let big = "x".repeat(Limits::default().max_file_bytes as usize + 1);
    turn(&repo, sid, "t1", || {
        put(&repo, "a.txt", "a1\n");
        put(&repo, ".env", "TOKEN=hunter2-secret\n");
        put(&repo, "build/out.log", "ignored\n");
        put(&repo, "big.bin", &big);
    })
    .await;
    let blob = repo.git(&["hash-object", ".env"]);
    assert!(run_in(&repo.dir, "git", &["cat-file", "-e", &blob]).is_err());
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(done["restored"], json!(["a.txt"]));
    assert_eq!(at(&repo, ".env").unwrap(), "TOKEN=hunter2-secret\n");
    assert_eq!(at(&repo, "build/out.log").unwrap(), "ignored\n");
    assert_eq!(at(&repo, "big.bin").unwrap().len(), big.len());
    assert_eq!(
        preview(&repo, sid, "t1").await["files"]["notCaptured"],
        json!([".env", "big.bin"])
    );
}

#[tokio::test]
async fn does_not_overwrite_a_file_that_became_too_large() {
    let repo = repo();
    let sid = "s-grew";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || put(&repo, "a.txt", "a1\n")).await;
    let huge = "y".repeat(Limits::default().max_file_bytes as usize + 1);
    put(&repo, "a.txt", &huge);
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(done["restored"], json!([]));
    assert_eq!(at(&repo, "a.txt").unwrap(), huge);
}

#[tokio::test]
async fn restores_over_a_link_and_never_writes_through_one() {
    let repo = repo();
    let sid = "s-link";
    tab(&repo, sid);
    let (_root, outside) = temp();
    turn(&repo, sid, "t1", || {
        fs::remove_dir_all(repo.path("dir")).unwrap();
        symlink(&outside, repo.path("dir")).unwrap();
    })
    .await;
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(at(&repo, "dir/b.txt").unwrap(), "b0\n");
    assert!(!exists(format!("{outside}/b.txt")));
    assert!(
        done["restored"]
            .as_array()
            .unwrap()
            .contains(&"dir/b.txt".into())
    );
}

#[tokio::test]
async fn refuses_when_head_moved_since_the_message() {
    let repo = repo();
    let sid = "s-head";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || put(&repo, "a.txt", "a1\n")).await;
    repo.git(&["commit", "-qam", "committed"]);
    let shown = preview(&repo, sid, "t1").await;
    assert_eq!(shown["files"]["available"], false);
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("HEAD has moved")
    );
    assert_eq!(shown["conversation"]["available"], true);
    assert_eq!(
        code(apply(&repo, sid, "t1", Scope::Both, "").await),
        "head-moved"
    );
    assert!(forks(&repo).is_empty());
    assert_eq!(user_messages(&repo, sid), ["message t1"]);
}

#[tokio::test]
async fn refuses_when_the_files_changed_after_the_list_was_shown() {
    let repo = repo();
    let sid = "s-stale";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || put(&repo, "a.txt", "a1\n")).await;
    let token = preview(&repo, sid, "t1").await["files"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    turn(&repo, sid, "t2", || put(&repo, "dir/b.txt", "b2\n")).await;
    assert_eq!(
        code(apply(&repo, sid, "t1", Scope::Files, &token).await),
        "changed-since-preview"
    );
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
}

#[tokio::test]
async fn can_rewind_further_back_after_a_rewind() {
    let repo = repo();
    let sid = "s-twice";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || put(&repo, "a.txt", "a1\n")).await;
    turn(&repo, sid, "t2", || put(&repo, "a.txt", "a2\n")).await;
    rewind(&repo, sid, "t2", Scope::Files).await;
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(done["skipped"], json!([]));
    assert_eq!(at(&repo, "a.txt").unwrap(), "a0\n");
}

fn mode(path: String, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

#[tokio::test]
async fn keeps_the_record_and_the_undo_when_one_file_cannot_be_written() {
    let repo = repo();
    let sid = "s-locked";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {
        put(&repo, "a.txt", "a1\n");
        put(&repo, "dir/b.txt", "b1\n");
    })
    .await;
    mode(repo.path("dir"), 0o500);
    let done = rewind(&repo, sid, "t1", Scope::Files).await;
    mode(repo.path("dir"), 0o700);
    assert_eq!(done["restored"], json!(["a.txt"]));
    assert_eq!(
        done["skipped"],
        json!([{"path": "dir/b.txt", "reason": "could not be written"}])
    );
    let undone = repo.undo_rewind(&tab_of(sid)).await.unwrap();
    assert_eq!(undone["restored"], json!(["a.txt"]));
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
}

#[tokio::test]
async fn undoes_once_keeping_anything_edited_since() {
    let repo = repo();
    let sid = "s-undo";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {
        put(&repo, "a.txt", "a1\n");
        put(&repo, "dir/b.txt", "b1\n");
    })
    .await;
    rewind(&repo, sid, "t1", Scope::Files).await;
    put(&repo, "dir/b.txt", "edited after the rewind\n");
    let undone = repo.undo_rewind(&tab_of(sid)).await.unwrap();
    assert_eq!(undone["restored"], json!(["a.txt"]));
    assert_eq!(skipped(&undone["skipped"]), ["dir/b.txt"]);
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
    assert_eq!(at(&repo, "dir/b.txt").unwrap(), "edited after the rewind\n");
    assert_eq!(
        code(repo.undo_rewind(&tab_of(sid)).await),
        "nothing-to-undo"
    );
}

#[tokio::test]
async fn attributes_nothing_to_a_turn_that_ran_beside_another_in_one_checkout() {
    let repo = repo();
    tab(&repo, "s-a");
    tab(&repo, "s-b");
    let how = Turn::default();
    let a = start(&repo, "s-a", "a1", &how).await;
    turn(&repo, "s-b", "b1", || {
        put(&repo, "dir/b.txt", "written by b\n")
    })
    .await;
    put(&repo, "a.txt", "written by a\n");
    finish(&repo, "s-a", "a1", &how, a).await;
    let done = rewind(&repo, "s-a", "a1", Scope::Files).await;
    assert_eq!(done["restored"], json!([]));
    assert_eq!(at(&repo, "dir/b.txt").unwrap(), "written by b\n");
    assert_eq!(skipped(&done["skipped"]), ["a.txt", "dir/b.txt"]);
}

#[tokio::test]
async fn attributes_nothing_while_another_sessions_job_writes_the_checkout() {
    let repo = repo();
    tab(&repo, "s-mine");
    repo.world.foreign.lock().unwrap().push(repo.dir.clone());
    turn(&repo, "s-mine", "t1", || put(&repo, "a.txt", "a1\n")).await;
    repo.world.foreign.lock().unwrap().clear();
    let done = rewind(&repo, "s-mine", "t1", Scope::Files).await;
    assert_eq!(done["restored"], json!([]));
    assert_eq!(at(&repo, "a.txt").unwrap(), "a1\n");
}

#[tokio::test]
async fn refuses_while_this_tab_is_busy_and_while_a_shared_neighbour_is_live() {
    let repo = repo();
    tab(&repo, "s-busy");
    tab(&repo, "s-other");
    turn(&repo, "s-busy", "t1", || put(&repo, "a.txt", "a1\n")).await;
    let busy = |sid: &str, on: bool| {
        let mut all = repo.world.busy.lock().unwrap();
        if on {
            all.insert(sid.into());
        } else {
            all.remove(sid);
        }
    };
    busy("s-busy", true);
    assert_eq!(
        code(repo.preview_rewind(&tab_of("s-busy"), "t1").await),
        "turn-live"
    );
    busy("s-busy", false);
    repo.world
        .jobs
        .lock()
        .unwrap()
        .insert("s-busy".into(), "a build".into());
    assert_eq!(
        code(apply(&repo, "s-busy", "t1", Scope::Conversation, "").await),
        "job-running"
    );
    repo.world.jobs.lock().unwrap().clear();
    busy("s-other", true);
    let shown = preview(&repo, "s-busy", "t1").await;
    assert_eq!(shown["files"]["available"], false);
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("shared checkout"),
        "{shown}"
    );
    assert_eq!(shown["conversation"]["available"], true);
    assert_eq!(
        code(apply(&repo, "s-busy", "t1", Scope::Files, "").await),
        "shared-busy"
    );
    busy("s-other", false);
    assert_eq!(
        preview(&repo, "s-busy", "t1").await["files"]["available"],
        true
    );
}

#[tokio::test]
async fn a_failed_snapshot_leaves_no_file_rewind_and_the_turn_goes_on() {
    let repo = repo();
    let sid = "s-cap";
    tab(&repo, sid);
    put(&repo, "many/1", "1");
    put(&repo, "many/2", "2");
    let limits = Limits {
        max_files: 1,
        ..Limits::default()
    };
    let capture = repo
        .begin_turn_capture(&tab_of(sid), "t1", &repo.dir, limits)
        .await;
    end(&repo, ready(&repo, capture).await).await;
    append(&repo, sid, json!({"type": "turn.user", "message": "m"}));
    append(&repo, sid, json!({"type": "turn.started", "turnId": "t1"}));
    let shown = preview(&repo, sid, "t1").await;
    assert_eq!(shown["files"]["available"], false);
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("No file snapshot"),
        "{shown}"
    );
    let none = Limits {
        deadline: Duration::ZERO,
        ..Limits::default()
    };
    let why = repo.capture_snapshot(&repo.dir, none).await.unwrap_err();
    assert!(why.to_string().contains("too long"), "{why}");
}

#[tokio::test]
async fn keeps_a_bounded_number_of_snapshots_and_removes_them_with_the_session() {
    let repo = repo();
    let sid = "s-prune";
    tab(&repo, sid);
    for i in 0..=MAX_INTERVALS {
        turn(&repo, sid, &format!("t{i}"), || {
            put(&repo, "a.txt", &format!("{i}\n"))
        })
        .await;
    }
    let refs = marvin_refs(&repo);
    assert_eq!(refs.len(), MAX_INTERVALS * 2);
    assert!(!refs.iter().any(|r| r.ends_with("/t0-pre")));
    repo.drop_session_rewind(&tab_of(sid)).await;
    assert!(marvin_refs(&repo).is_empty());
    assert_eq!(preview(&repo, sid, "t3").await["files"]["available"], false);
}

#[tokio::test]
async fn works_inside_a_tabs_worktree_and_its_refs_can_be_dropped_after_it_is_gone() {
    let repo = repo();
    let (_root, parent) = temp();
    let tree = format!("{parent}/wt");
    repo.git(&["worktree", "add", "-q", "-b", "marvin/tab/x", &tree]);
    let sid = "s-wt";
    let base = repo.git(&["rev-parse", "HEAD"]);
    record_tab(
        &repo,
        sid,
        json!({"mode": "worktree", "slug": "x", "path": tree, "branch": "marvin/tab/x", "base": base}),
        &repo.dir.clone(),
        &[],
    );
    let how = Turn {
        cwd: Some(&tree),
        ..Turn::default()
    };
    turn_with(&repo, sid, "t1", how, || {
        write(&tree, "a.txt", "from the tab\n")
    })
    .await;
    rewind(&repo, sid, "t1", Scope::Files).await;
    assert_eq!(read(&tree, "a.txt"), "a0\n");
    assert_eq!(git_in(&tree, &["status", "--porcelain"]), "");
    repo.git(&["worktree", "remove", "--force", &tree]);
    repo.drop_session_rewind(&tab_of(sid)).await;
    assert!(marvin_refs(&repo).is_empty());
}

#[tokio::test]
async fn says_a_project_without_git_has_no_snapshots() {
    let repo = repo();
    let (_root, plain) = temp();
    let sid = "s-plain";
    record_tab(&repo, sid, json!({"mode": "shared"}), &plain, &[]);
    let how = Turn {
        cwd: Some(&plain),
        ..Turn::default()
    };
    turn_with(&repo, sid, "t1", how, || write(&plain, "a.txt", "x")).await;
    let shown = preview(&repo, sid, "t1").await;
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("not a git repository"),
        "{shown}"
    );
}

fn seeds(repo: &Repo) -> Vec<String> {
    fs::read_dir(repo.path(".git"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("marvin-rewind-index."))
        .collect()
}

fn age(repo: &Repo, rel: &str) {
    let file = fs::File::options()
        .write(true)
        .open(repo.path(rel))
        .unwrap();
    let past = SystemTime::now() - Duration::from_secs(3600);
    file.set_times(fs::FileTimes::new().set_modified(past))
        .unwrap();
}

async fn open(repo: &Repo, sid: &str, turn_id: &str) -> Option<u64> {
    ready(
        repo,
        repo.begin_turn_capture(&tab_of(sid), turn_id, &repo.dir, Limits::default())
            .await,
    )
    .await
}

/// A capture that is not waited for.
async fn start_beside(repo: &Repo, sid: &str, turn_id: &str, deadline: Duration) -> u64 {
    let limits = Limits {
        deadline,
        ..Limits::default()
    };
    repo.begin_turn_capture(&tab_of(sid), turn_id, &repo.dir, limits)
        .await
        .unwrap()
}

/// A `git add` that takes `seconds`, so every capture here does.
fn slow_checkout(repo: &Repo, seconds: u32) {
    repo.slow_filter(seconds);
    put(repo, "big.slow", "before\n");
}

fn mark_turn(repo: &Repo, sid: &str, turn_id: &str) {
    append(repo, sid, json!({"type": "turn.user", "message": "m"}));
    append(
        repo,
        sid,
        json!({"type": "turn.started", "turnId": turn_id}),
    );
}

#[tokio::test]
async fn the_turn_starts_at_once_and_a_write_finds_the_checkout_as_it_was() {
    let repo = repo();
    let sid = "s-beside";
    tab(&repo, sid);
    slow_checkout(&repo, 2);
    let started = Instant::now();
    let capture = start_beside(&repo, sid, "t1", Duration::from_secs(15)).await;
    assert!(started.elapsed() < Duration::from_secs(1));
    // Two calls of one turn wait on the same snapshot.
    let (one, two) = tokio::join!(
        repo.await_before_snapshot(capture, std::future::pending()),
        repo.await_before_snapshot(capture, std::future::pending()),
    );
    assert_eq!((one, two), (Some(Waited::Taken), Some(Waited::Taken)));
    assert!(started.elapsed() > Duration::from_millis(1500));
    assert_eq!(
        repo.await_before_snapshot(capture, std::future::pending())
            .await,
        None
    );
    put(&repo, "a.txt", "written by the turn\n");
    mark_turn(&repo, sid, "t1");
    end(&repo, Some(capture)).await;
    repo.no_filter();
    let shown = preview(&repo, sid, "t1").await;
    assert!(
        shown["files"]["changes"].to_string().contains("a.txt"),
        "{shown}"
    );
}

#[tokio::test]
async fn a_message_says_why_it_has_no_snapshot() {
    let repo = repo();
    let sid = "s-late";
    tab(&repo, sid);
    slow_checkout(&repo, 4);
    let capture = start_beside(&repo, sid, "t1", Duration::from_secs(1)).await;
    assert_eq!(
        repo.await_before_snapshot(capture, std::future::pending())
            .await,
        Some(Waited::Voided)
    );
    mark_turn(&repo, sid, "t1");
    end(&repo, Some(capture)).await;
    repo.no_filter();
    let shown = preview(&repo, sid, "t1").await;
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("not ready within 1 s"),
        "{shown}"
    );
    assert!(!marvin_refs(&repo).iter().any(|r| r.contains("t1-pre")));
}

#[tokio::test]
async fn a_stopped_turn_ends_the_wait_at_once() {
    let repo = repo();
    let sid = "s-stop";
    tab(&repo, sid);
    slow_checkout(&repo, 5);
    let capture = start_beside(&repo, sid, "t1", Duration::from_secs(15)).await;
    let started = Instant::now();
    assert_eq!(
        repo.await_before_snapshot(capture, std::future::ready(()))
            .await,
        Some(Waited::Stopped)
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    end(&repo, Some(capture)).await;
}

#[tokio::test]
async fn restores_no_files_while_another_first_snapshot_is_being_taken() {
    let repo = repo();
    tab(&repo, "s-mine");
    tab(&repo, "s-theirs");
    turn(&repo, "s-mine", "t1", || {
        put(&repo, "a.txt", "by my turn\n")
    })
    .await;
    slow_checkout(&repo, 3);
    // Their turn is not in the live registry: the capture alone has to refuse.
    let theirs = start_beside(&repo, "s-theirs", "u1", Duration::from_secs(15)).await;
    let refused = apply(&repo, "s-mine", "t1", Scope::Files, "").await;
    assert_eq!(code(refused), "shared-busy");
    assert_eq!(read(&repo.dir, "a.txt"), "by my turn\n");
    repo.capture_ready(theirs).await;
    end(&repo, Some(theirs)).await;
}

#[tokio::test]
async fn the_second_of_two_turns_writes_after_both_snapshots() {
    let repo = repo();
    let sid = "s-two";
    tab(&repo, sid);
    slow_checkout(&repo, 1);
    let first = start_beside(&repo, sid, "t1", Duration::from_secs(15)).await;
    repo.await_before_snapshot(first, std::future::pending())
        .await;
    put(&repo, "big.slow", "after one\n");
    let closing = repo.end_turn_capture(first);
    let second = start_beside(&repo, sid, "t2", Duration::from_secs(15)).await;
    assert_eq!(
        repo.await_before_snapshot(second, std::future::pending())
            .await,
        Some(Waited::Taken)
    );
    assert!(marvin_refs(&repo).iter().any(|r| r.contains("t1-post")));
    if let Some(closing) = closing {
        closing.await.unwrap();
    }
    end(&repo, Some(second)).await;
}

#[test]
fn a_hook_of_the_users_holds_the_turn() {
    let repo = repo();
    let file = std::path::Path::new(&repo.dir).join("settings.json");
    assert!(!user_has_hooks(&file));
    let seen = |text: &str| {
        fs::write(&file, text).unwrap();
        user_has_hooks(&file)
    };
    assert!(!seen("{}"));
    assert!(!seen(r#"{"hooks":{"PreToolUse":[]}}"#));
    assert!(seen(r#"{"hooks":{"PostToolUse":[{}]}}"#));
    assert!(seen(r#"{"hooks":{"UserPromptSubmit":[{}]}}"#));
    assert!(seen("not json"));
}

#[tokio::test]
async fn gives_up_on_the_first_snapshot_after_three_seconds() {
    let repo = repo();
    repo.set_capture_deadline(BEFORE_DEADLINE);
    let sid = "s-slow";
    tab(&repo, sid);
    repo.slow_filter(8);
    put(&repo, "big.slow", "x\n");
    let started = Instant::now();
    let capture = open(&repo, sid, "t1").await;
    let took = started.elapsed();
    assert!(took < BEFORE_DEADLINE + Duration::from_secs(2), "{took:?}");
    end(&repo, capture).await;
    append(&repo, sid, json!({"type": "turn.user", "message": "m"}));
    append(&repo, sid, json!({"type": "turn.started", "turnId": "t1"}));
    repo.no_filter();
    let shown = preview(&repo, sid, "t1").await;
    assert!(
        shown["files"]["reason"]
            .as_str()
            .unwrap()
            .contains("No file snapshot"),
        "{shown}"
    );
}

#[tokio::test]
async fn gives_up_a_closing_snapshot_the_next_turn_would_wait_too_long_for() {
    let repo = repo();
    repo.set_capture_deadline(BEFORE_DEADLINE);
    let sid = "s-slow-after";
    tab(&repo, sid);
    repo.slow_filter(6);
    let first = open(&repo, sid, "t1").await.unwrap();
    put(&repo, "big.slow", "x\n");
    let closing = repo.end_turn_capture(first);
    let started = Instant::now();
    end(&repo, open(&repo, sid, "t2").await).await;
    let took = started.elapsed();
    assert!(
        took < BEFORE_DEADLINE * 2 + Duration::from_secs(2),
        "{took:?}"
    );
    if let Some(closing) = closing {
        closing.await.unwrap();
    }
    assert!(!marvin_refs(&repo).iter().any(|r| r.contains("t1-post")));
}

#[tokio::test]
async fn a_rewind_right_after_a_turn_waits_for_its_closing_snapshot() {
    let repo = repo();
    let sid = "s-settling";
    tab(&repo, sid);
    append(&repo, sid, json!({"type": "turn.user", "message": "m"}));
    append(&repo, sid, json!({"type": "turn.started", "turnId": "t1"}));
    let capture = open(&repo, sid, "t1").await.unwrap();
    put(&repo, "a.txt", "a1\n");
    let closing = repo.end_turn_capture(capture);
    let shown = preview(&repo, sid, "t1").await;
    assert_eq!(
        shown["files"]["changes"],
        json!([{"path": "a.txt", "action": "restore"}])
    );
    assert_eq!(shown["files"]["skipped"], json!([]));
    drop(closing);
}

/// ADR-0144: MARVIN takes a snapshot by itself, so a program that only the
/// repository names does not run for it, and its file is named as left out.
#[tokio::test]
async fn a_snapshot_runs_no_filter_that_only_the_repository_names() {
    let repo = repo();
    repo.commit("own.x", "one\n");
    repo.commit("sub/own.x", "one\n");
    repo.commit("users.y", "one\n");
    let ran = repo.path(".git/ran");
    let own = format!("touch '{ran}'; cat");
    repo.git(&["config", "filter.own.clean", &own]);
    repo.git(&["config", "filter.own.smudge", &own]);
    let users = "[filter \"users\"]\n\tclean = tr a-z A-Z\n";
    fs::write(repo.users_config(), users).unwrap();
    put(
        &repo,
        ".git/info/attributes",
        "*.x filter=own\n*.y filter=users\n",
    );
    // Only looked at again, and changed.
    age(&repo, "own.x");
    for name in ["sub/own.x", "users.y", "a.txt"] {
        put(&repo, name, "two\n");
    }
    let took = repo
        .capture_snapshot(&repo.dir, Limits::default())
        .await
        .unwrap();
    assert!(!fs::exists(&ran).unwrap());
    let holds = |name: &str| repo.git(&["show", &format!("{}:{name}", took.tree)]);
    assert_eq!(
        (holds("a.txt"), holds("users.y")),
        ("two".into(), "TWO".into())
    );
    assert!(took.excluded.contains(&"sub/own.x".to_string()), "{took:?}");
    assert_eq!(
        (holds("own.x"), holds("sub/own.x")),
        ("one".into(), "one".into())
    );
}

async fn snapshot(repo: &Repo) -> String {
    repo.capture_snapshot(&repo.dir, Limits::default())
        .await
        .unwrap()
        .tree
}

#[tokio::test]
async fn keeps_a_refreshed_index_for_a_stale_one_and_never_writes_the_users() {
    let repo = repo();
    age(&repo, "a.txt");
    age(&repo, "dir/b.txt");
    let index = fs::read(repo.path(".git/index")).unwrap();
    let first = snapshot(&repo).await;
    assert_eq!(seeds(&repo).len(), 1);
    assert_eq!(snapshot(&repo).await, first);
    assert_eq!(fs::read(repo.path(".git/index")).unwrap(), index);
}

#[tokio::test]
async fn sees_a_file_edited_in_the_same_second_with_the_kept_index_in_use() {
    let repo = repo();
    for i in 0..5 {
        put(&repo, "a.txt", &format!("v{i}\n"));
        repo.git(&["add", "a.txt"]);
        age(&repo, "dir/b.txt");
        let tree = snapshot(&repo).await;
        assert_eq!(
            repo.git(&["show", &format!("{tree}:a.txt")]),
            format!("v{i}")
        );
        put(&repo, "a.txt", &format!("w{i}\n"));
        let tree = snapshot(&repo).await;
        assert_eq!(
            repo.git(&["show", &format!("{tree}:a.txt")]),
            format!("w{i}")
        );
    }
    assert_eq!(seeds(&repo).len(), 1);
}

#[tokio::test]
async fn drops_the_kept_index_when_the_real_one_changes() {
    let repo = repo();
    age(&repo, "a.txt");
    age(&repo, "dir/b.txt");
    snapshot(&repo).await;
    let kept = seeds(&repo);
    repo.git(&["rm", "-q", "--cached", "a.txt"]);
    put(&repo, ".gitignore", "*.log\nbuild/\na.txt\n");
    put(&repo, "a.txt", "private now\n");
    age(&repo, "a.txt");
    age(&repo, "dir/b.txt");
    let tree = snapshot(&repo).await;
    assert!(
        !repo
            .git(&["ls-tree", "-r", "--name-only", &tree])
            .lines()
            .any(|l| l == "a.txt")
    );
    assert_ne!(seeds(&repo), kept);
}

#[tokio::test]
async fn forks_the_conversation_before_the_message_hides_what_followed_and_keeps_the_file() {
    let repo = repo();
    let sid = "s-conv";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    turn(&repo, sid, "t2", || put(&repo, "a.txt", "a2\n")).await;
    let before = lines(&repo, sid).len();
    let done = rewind(&repo, sid, "t2", Scope::Conversation).await;
    assert_eq!(done["message"], "message t2");
    assert_eq!(forks(&repo), [("sdk-1".to_string(), "uuid-t1".to_string())]);
    assert_eq!(at(&repo, "a.txt").unwrap(), "a2\n");
    assert_eq!(last_sdk(&repo, sid), "fork-1");
    assert_eq!(user_messages(&repo, sid), ["message t1"]);
    assert_eq!(lines(&repo, sid).len(), before + 1);
    let tail = transcript::load_session_tail(&data(&repo), P, sid, 2.0)
        .unwrap()
        .unwrap();
    assert_eq!(tail.total_turns, 5);
    assert!(
        record(&repo, sid)["rewindNote"]
            .as_str()
            .unwrap()
            .contains("NOT rewound")
    );
}

#[tokio::test]
async fn survives_a_restart_the_resume_id_is_read_from_the_transcript() {
    let repo = repo();
    let sid = "s-restart";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    turn(&repo, sid, "t2", || {}).await;
    rewind(&repo, sid, "t2", Scope::Conversation).await;
    assert_eq!(last_sdk(&repo, sid), "fork-1");
}

#[tokio::test]
async fn starts_a_fresh_conversation_when_there_is_nothing_before_the_message() {
    let repo = repo();
    let sid = "s-first";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    let shown = preview(&repo, sid, "t1").await;
    assert_eq!(
        (
            &shown["conversation"]["fresh"],
            &shown["conversation"]["hiddenMessages"]
        ),
        (&true.into(), &1.into())
    );
    rewind(&repo, sid, "t1", Scope::Conversation).await;
    assert!(forks(&repo).is_empty());
    assert_eq!(last_sdk(&repo, sid), Value::Null);
    assert!(user_messages(&repo, sid).is_empty());
    turn_with(
        &repo,
        sid,
        "t2",
        Turn {
            sdk: "sdk-2",
            fresh: true,
            cwd: None,
        },
        || {},
    )
    .await;
    turn_with(
        &repo,
        sid,
        "t3",
        Turn {
            sdk: "sdk-3",
            fresh: true,
            cwd: None,
        },
        || {},
    )
    .await;
    rewind(&repo, sid, "t3", Scope::Conversation).await;
    assert_eq!(last_sdk(&repo, sid), Value::Null);
}

fn on_fork<'a>() -> Turn<'a> {
    Turn {
        sdk: "fork-1",
        ..Turn::default()
    }
}

#[tokio::test]
async fn forks_the_conversation_each_entry_belongs_to() {
    let repo = repo();
    let sid = "s-chain";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    turn(&repo, sid, "t2", || {}).await;
    rewind(&repo, sid, "t2", Scope::Conversation).await;
    turn_with(&repo, sid, "t3", on_fork(), || {}).await;
    turn_with(&repo, sid, "t4", on_fork(), || {}).await;
    rewind(&repo, sid, "t4", Scope::Conversation).await;
    assert_eq!(
        forks(&repo).last().unwrap(),
        &("fork-1".into(), "uuid-t3".into())
    );
    rewind(&repo, sid, "t3", Scope::Conversation).await;
    assert_eq!(
        forks(&repo).last().unwrap(),
        &("sdk-1".into(), "uuid-t1".into())
    );
    assert_eq!(user_messages(&repo, sid), ["message t1"]);
}

#[tokio::test]
async fn changes_nothing_when_the_fork_fails() {
    let repo = repo();
    let sid = "s-nofork";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    turn(&repo, sid, "t2", || put(&repo, "a.txt", "a2\n")).await;
    *repo.world.fork_fails.lock().unwrap() = Some("no such session".into());
    let token = preview(&repo, sid, "t2").await["files"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        code(apply(&repo, sid, "t2", Scope::Both, &token).await),
        "fork-failed"
    );
    assert_eq!(at(&repo, "a.txt").unwrap(), "a2\n");
    assert_eq!(user_messages(&repo, sid), ["message t1", "message t2"]);
}

#[tokio::test]
async fn undo_brings_conversation_and_files_back_until_something_new_is_said() {
    let repo = repo();
    let sid = "s-both";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    turn(&repo, sid, "t2", || put(&repo, "a.txt", "a2\n")).await;
    rewind(&repo, sid, "t2", Scope::Both).await;
    assert_eq!(at(&repo, "a.txt").unwrap(), "a0\n");
    assert_eq!(
        repo.undo_rewind(&tab_of(sid)).await.unwrap()["conversation"],
        true
    );
    assert_eq!(at(&repo, "a.txt").unwrap(), "a2\n");
    assert_eq!(user_messages(&repo, sid), ["message t1", "message t2"]);
    assert_eq!(last_sdk(&repo, sid), "sdk-1");
    assert_eq!(record(&repo, sid).get("rewindNote"), None);
    rewind(&repo, sid, "t2", Scope::Conversation).await;
    turn_with(
        &repo,
        sid,
        "t3",
        Turn {
            sdk: "fork-2",
            ..Turn::default()
        },
        || {},
    )
    .await;
    assert_eq!(
        code(repo.undo_rewind(&tab_of(sid)).await),
        "nothing-to-undo"
    );
}

#[tokio::test]
async fn refuses_a_message_it_does_not_have() {
    let repo = repo();
    let sid = "s-steer";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    append(&repo, sid, json!({"type": "turn.user", "message": "steer"}));
    assert_eq!(
        code(repo.preview_rewind(&tab_of(sid), "nope").await),
        "no-message"
    );
}

#[tokio::test]
async fn forgets_what_only_the_hidden_turns_did() {
    let repo = repo();
    let sid = "s-meta";
    tab(&repo, sid);
    turn(&repo, sid, "t1", || {}).await;
    let patch = [
        ("skillsRun", Some(json!(["early", "late"]))),
        (
            "skillsRunAt",
            Some(json!({"early": "2000-01-01T00:00:00.000Z", "late": "2999-01-01T00:00:00.000Z"})),
        ),
        ("scopeMetAt", Some(json!("2999-01-01T00:00:00.000Z"))),
    ];
    record_tab(
        &repo,
        sid,
        json!({"mode": "shared"}),
        &repo.dir.clone(),
        &patch,
    );
    turn(&repo, sid, "t2", || {}).await;
    rewind(&repo, sid, "t2", Scope::Conversation).await;
    assert_eq!(record(&repo, sid)["skillsRun"], json!(["early"]));
    assert_eq!(record(&repo, sid).get("scopeMetAt"), None);
}

/// The 3 s are for taking the snapshot, as in the original. Cut while it was
/// being recorded, it stayed listed with no closing one, and the turn's files
/// counted as changed by someone else.
#[tokio::test]
async fn a_snapshot_once_taken_is_recorded_however_long_that_takes() {
    let mut repo = repo();
    let bin = format!("{}/slow-bin", repo.data);
    let git = common::run_in(&repo.dir, "/bin/sh", &["-c", "command -v git"]).unwrap();
    common::write(
        &bin,
        "git",
        &format!("#!/bin/sh\ncase \"$*\" in *update-ref*) sleep 4;; esac\nexec {git} \"$@\"\n"),
    );
    fs::set_permissions(format!("{bin}/git"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = common::environment(&repo.data);
    for (name, value) in &mut env {
        if name == "PATH" {
            *value = format!("{bin}:{value}");
        }
    }
    let slow = repo.restarted(env);
    repo.trees = slow;
    repo.set_capture_deadline(BEFORE_DEADLINE);
    let sid = "s-recorded";
    tab(&repo, sid);
    let capture = open(&repo, sid, "t1").await;
    put(&repo, "made.txt", "x\n");
    end(&repo, capture).await;
    append(&repo, sid, json!({"type": "turn.user", "message": "m"}));
    append(&repo, sid, json!({"type": "turn.started", "turnId": "t1"}));
    let shown = preview(&repo, sid, "t1").await;
    assert_eq!(shown["files"]["changes"][0]["path"], "made.txt", "{shown}");
}
