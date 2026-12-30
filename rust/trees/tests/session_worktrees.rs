//! `session-worktrees.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::js;
use marvin_trees::worktrees::{SessionInput, list_worktrees, set, text};

#[tokio::test]
async fn is_cut_from_head_with_its_own_prefixes_and_a_session_bound_record() {
    let repo = Repo::new();
    let rec = repo.tab("abcdef12-0000", Some("Fix the widget")).await;
    assert_eq!(text(&rec, "kind"), "session");
    assert_eq!(text(&rec, "sessionId"), "abcdef12-0000");
    assert_eq!(text(&rec, "branch"), "marvin/tab/fix-the-widget");
    assert_eq!(
        text(&rec, "path"),
        repo.path(".marvin/worktrees/tab-fix-the-widget")
    );
    assert_eq!(text(&rec, "base"), repo.git(&["rev-parse", "HEAD"]));
    assert!(exists(format!("{}/README.md", text(&rec, "path"))));
    // Idempotent per session.
    assert_eq!(
        text(&repo.tab("abcdef12-0000", None).await, "slug"),
        text(&rec, "slug")
    );
    let found = repo
        .find_session_worktree(&repo.dir, "abcdef12-0000")
        .unwrap();
    assert_eq!(text(&found, "slug"), text(&rec, "slug"));
}

#[tokio::test]
async fn stays_session_while_open_and_is_never_swept() {
    let repo = Repo::new();
    let rec = repo.tab("s1", None).await;
    commit_in(text(&rec, "path"), "a.txt", "x\n");
    let all = repo.reconcile(&repo.dir, later()).await.unwrap();
    assert_eq!(text(&all[0], "state"), "session");
    assert_eq!(all[0]["commits"], 1);
    assert!(repo.sweep(&repo.dir, later()).await.unwrap().is_empty());
    assert!(exists(text(&rec, "path")));
    let out = repo
        .remove_worktree(&repo.dir, text(&rec, "slug"), false)
        .await
        .unwrap();
    assert!(out.refused.unwrap().contains("open chat tab"));
}

#[tokio::test]
async fn closed_is_ready_with_commits_and_empty_without_only_empty_is_swept() {
    let repo = Repo::new();
    let with_work = repo.tab("s-work", None).await;
    let no_work = repo.tab("s-none", None).await;
    commit_in(text(&with_work, "path"), "b.txt", "x\n");
    repo.close("s-work");
    repo.close("s-none");
    let states = repo.states(js::now_ms()).await;
    assert_eq!(states[text(&with_work, "slug")], "ready");
    assert_eq!(states[text(&no_work, "slug")], "empty");
    let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    let branches: Vec<&str> = swept.iter().map(|s| s.branch.as_str()).collect();
    assert_eq!(branches, [text(&no_work, "branch")]);
    assert!(exists(text(&with_work, "path")));
    repo.reopen_session_record(&repo.dir, "s-work").unwrap();
    assert_eq!(repo.state_of(&with_work).await, "session");
}

#[tokio::test]
async fn sweep_leaves_a_closed_spent_tree_alone_while_its_session_has_a_turn() {
    let repo = Repo::new();
    let rec = repo.tab("busy-sess", None).await;
    repo.close("busy-sess");
    repo.world.busy.lock().unwrap().insert("busy-sess".into());
    assert!(
        repo.sweep(&repo.dir, js::now_ms())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(exists(text(&rec, "path")));
    repo.world.busy.lock().unwrap().clear();
    let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert_eq!(swept.len(), 1);
    assert_eq!(swept[0].branch, text(&rec, "branch"));
    assert!(swept[0].deleted_branch);
    assert!(!exists(text(&rec, "path")));
}

#[tokio::test]
async fn renames_the_branch_from_the_first_commit_subject_once_keeping_the_directory() {
    let repo = Repo::new();
    let rec = repo
        .tab(
            "name-sess",
            Some("@/tmp/somewhere/.marvin/attachments/6B57DF3"),
        )
        .await;
    let path = text(&rec, "path");
    assert!(
        repo.name_session_branch(&repo.dir, "name-sess")
            .await
            .is_none()
    );
    commit_in(path, "a.ts", "a\n");
    commit_in(path, "b.ts", "b\n");
    let renamed = repo
        .name_session_branch(&repo.dir, "name-sess")
        .await
        .unwrap();
    assert_eq!(
        renamed,
        (
            text(&rec, "branch").to_string(),
            "marvin/tab/add-a-ts".to_string()
        )
    );
    repo.git(&["rev-parse", "--verify", "--quiet", "marvin/tab/add-a-ts"]);
    assert!(
        run_in(
            &repo.dir,
            "git",
            &["rev-parse", "--verify", "--quiet", text(&rec, "branch")]
        )
        .is_err()
    );
    let after = repo.find_session_worktree(&repo.dir, "name-sess").unwrap();
    assert_eq!(text(&after, "branch"), "marvin/tab/add-a-ts");
    assert_eq!(text(&after, "slug"), text(&rec, "slug"));
    assert_eq!(text(&after, "path"), path);
    let all = repo.reconcile(&repo.dir, js::now_ms()).await.unwrap();
    let w = all
        .iter()
        .find(|w| text(w, "slug") == text(&rec, "slug"))
        .unwrap();
    assert_eq!(
        (text(w, "branch"), text(w, "state")),
        ("marvin/tab/add-a-ts", "session")
    );
    assert_eq!(w["commits"], 2);
    commit_in(path, "c.ts", "c\n");
    assert!(
        repo.name_session_branch(&repo.dir, "name-sess")
            .await
            .is_none()
    );
    let other = repo.tab("other-sess", Some("other")).await;
    commit_in(text(&other, "path"), "a.ts", "again\n");
    let to = repo
        .name_session_branch(&repo.dir, "other-sess")
        .await
        .unwrap()
        .1;
    assert_eq!(to, "marvin/tab/add-a-ts-2");
}

fn catch_up(tree: &str) {
    git_in(tree, &["merge", "-q", "--no-edit", "main"]);
}

#[tokio::test]
async fn names_the_branch_from_the_tabs_own_commit_never_from_a_catch_up_merge() {
    let repo = Repo::new();
    let rec = repo.tab("own-sess", Some("own work")).await;
    commit_in(text(&rec, "path"), "mine.ts", "mine\n");
    repo.commit("theirs.ts", "theirs\n");
    catch_up(text(&rec, "path"));
    let to = repo
        .name_session_branch(&repo.dir, "own-sess")
        .await
        .unwrap()
        .1;
    assert_eq!(to, "marvin/tab/add-mine-ts");
}

#[tokio::test]
async fn does_not_name_a_branch_whose_only_new_commits_came_from_a_catch_up_merge() {
    let repo = Repo::new();
    let rec = repo.tab("merge-only", Some("merge only")).await;
    repo.commit("theirs.ts", "theirs\n");
    catch_up(text(&rec, "path"));
    assert!(
        repo.name_session_branch(&repo.dir, "merge-only")
            .await
            .is_none()
    );
    assert!(!set(
        &repo.find_session_worktree(&repo.dir, "merge-only").unwrap(),
        "named"
    ));
    commit_in(text(&rec, "path"), "mine.ts", "mine\n");
    let to = repo
        .name_session_branch(&repo.dir, "merge-only")
        .await
        .unwrap()
        .1;
    assert_eq!(to, "marvin/tab/add-mine-ts");
}

#[tokio::test]
async fn own_changes_are_the_tabs_own_and_uncommitted_files_not_merged_in_ones() {
    let repo = Repo::new();
    let rec = repo.tab("own-files", Some("own files")).await;
    let path = text(&rec, "path");
    commit_in(path, "mine.ts", "mine\n");
    repo.commit("theirs.ts", "theirs\n");
    catch_up(path);
    write(path, "wip.ts", "wip\n");
    let own = repo
        .session_own_changes(path, text(&rec, "base"), "main")
        .await;
    assert_eq!(own.files, ["mine.ts", "wip.ts"]);
    assert_eq!(own.branch, text(&rec, "branch"));
}

/// git quotes a name with an accent, a quote or a space.
const ODD: &str = "né \"q\" x.txt";

#[tokio::test]
async fn own_changes_read_odd_names_as_they_are_and_a_rename_under_both_names() {
    let repo = Repo::new();
    repo.git(&["config", "core.quotePath", "true"]);
    repo.commit(
        "old name.txt",
        "a body long enough to be seen as a rename\n",
    );
    repo.commit("a tracked.txt", "one\n");
    let rec = repo.tab("odd-own", Some("odd own")).await;
    let path = text(&rec, "path");
    commit_in(path, ODD, "x\n");
    write(path, "a tracked.txt", "two\n");
    git_in(path, &["mv", "old name.txt", "né new.txt"]);
    git_in(path, &["mv", "README.md", "READ 'me'.md"]);
    git_in(
        path,
        &["commit", "-qm", "mv", "--", "README.md", "READ 'me'.md"],
    );
    write(path, "șt 'u'.txt", "u\n");
    let own = repo
        .session_own_changes(path, text(&rec, "base"), "main")
        .await;
    let mut wanted = vec![
        "a tracked.txt",
        ODD,
        "old name.txt",
        "né new.txt",
        "README.md",
        "READ 'me'.md",
        "șt 'u'.txt",
    ];
    wanted.sort_by(|a, b| js::cmp_utf16(a, b));
    assert_eq!(own.files, wanted);
}

#[tokio::test]
async fn refuses_a_merge_over_an_uncommitted_file_with_an_odd_name_naming_it() {
    let repo = Repo::new();
    repo.git(&["config", "core.quotePath", "true"]);
    repo.commit(ODD, "one\n");
    let rec = repo.tab("odd-block", Some("odd block")).await;
    commit_in(text(&rec, "path"), ODD, "theirs\n");
    repo.close("odd-block");
    write(&repo.dir, ODD, "mine\n");
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(!out.ok);
    assert!(
        out.message.contains(&format!(
            "Uncommitted changes to {ODD} would be overwritten"
        )),
        "{}",
        out.message
    );
    assert_eq!(read(&repo.dir, ODD), "mine\n");
}

#[tokio::test]
async fn refuses_a_merge_that_would_move_away_a_file_with_uncommitted_changes() {
    let repo = Repo::new();
    repo.commit(
        ODD,
        "a body long enough for git to see the move as a rename\n",
    );
    let rec = repo.tab("odd-mv", Some("odd mv")).await;
    git_in(text(&rec, "path"), &["mv", ODD, "moved.txt"]);
    git_in(text(&rec, "path"), &["commit", "-qm", "mv"]);
    repo.close("odd-mv");
    write(&repo.dir, ODD, "mine\n");
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(
        out.message.contains(&format!(
            "Uncommitted changes to {ODD} would be overwritten"
        )),
        "{}",
        out.message
    );
    assert_eq!(read(&repo.dir, ODD), "mine\n");
}

#[tokio::test]
async fn sets_aside_dirty_bookkeeping_with_an_odd_name_and_puts_it_back() {
    let repo = Repo::new();
    repo.git(&["config", "core.quotePath", "true"]);
    let file = ".marvin/memory/né \"n\" x.md";
    let commit = |dir: &str, body: &str| {
        write(dir, file, body);
        git_in(dir, &["add", "-f", "--", file]);
        git_in(dir, &["commit", "-qm", "note"]);
    };
    commit(&repo.dir, "one\n\ntwo\n\nthree\n");
    let rec = repo.tab("odd-book", Some("odd book")).await;
    commit(text(&rec, "path"), "theirs\n\ntwo\n\nthree\n");
    repo.close("odd-book");
    write(&repo.dir, file, "one\n\ntwo\n\nmine\n");
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(out.ok, "{}", out.message);
    let said = read(&repo.dir, file);
    assert!(said.contains("theirs") && said.contains("mine"), "{said}");
}

#[tokio::test]
async fn replace_cuts_a_fresh_worktree_and_detaches_the_merged_one() {
    let repo = Repo::new();
    let rec = repo.tab("recut-sess", Some("first go")).await;
    commit_in(text(&rec, "path"), "x.ts", "x\n");
    repo.close("recut-sess");
    assert!(repo.merge_worktree(&repo.dir, text(&rec, "slug")).await.ok);
    assert_eq!(repo.state_of(&rec).await, "merged");
    let input = SessionInput {
        session_id: "recut-sess",
        title: Some("first go"),
        replace: true,
        ..SessionInput::default()
    };
    let fresh = repo
        .create_session_worktree(&repo.dir, input)
        .await
        .unwrap();
    assert_ne!(text(&fresh, "slug"), text(&rec, "slug"));
    assert_eq!(text(&fresh, "base"), repo.git(&["rev-parse", "HEAD"]));
    let found = repo.find_session_worktree(&repo.dir, "recut-sess").unwrap();
    assert_eq!(text(&found, "slug"), text(&fresh, "slug"));
    let old = list_worktrees(&repo.dir)
        .into_iter()
        .find(|w| text(w, "slug") == text(&rec, "slug"))
        .unwrap();
    assert!(old.get("sessionId").is_none());
    assert!(set(&old, "finishedAt"));
    let swept = repo.sweep(&repo.dir, js::now_ms()).await.unwrap();
    assert_eq!(swept.len(), 1);
    assert_eq!(
        (swept[0].slug.as_str(), swept[0].deleted_branch),
        (text(&rec, "slug"), true)
    );
    assert_eq!(repo.state_of(&fresh).await, "session");
}

#[tokio::test]
async fn merge_folds_a_closed_tabs_branch_in_and_derives_merged() {
    let repo = Repo::new();
    let rec = repo.tab("s-merge", None).await;
    commit_in(text(&rec, "path"), "c.txt", "x\n");
    repo.close("s-merge");
    assert!(repo.merge_worktree(&repo.dir, text(&rec, "slug")).await.ok);
    assert!(exists(repo.path("c.txt")));
    assert_eq!(repo.state_of(&rec).await, "merged");
}

const LOG: &str = ".marvin/advisor-caveats.md";

fn seed_log(repo: &Repo) {
    write(&repo.dir, LOG, "# caveats\n- base entry\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "seed log"]);
}

fn commit_log(dir: &str, body: &str) {
    write(dir, LOG, body);
    git_in(dir, &["add", LOG]);
    git_in(dir, &["commit", "-qm", "log"]);
}

#[tokio::test]
async fn an_uncommitted_runtime_append_is_set_aside_merged_and_kept() {
    let repo = Repo::new();
    seed_log(&repo);
    let rec = repo.tab("s-bk1", None).await;
    let path = text(&rec, "path");
    commit_in(path, "f.txt", "x\n");
    commit_log(path, "# caveats\n- base entry\n- branch entry\n");
    repo.close("s-bk1");
    write(&repo.dir, LOG, "# caveats\n- base entry\n- runtime entry\n");
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(out.ok, "{}", out.message);
    let log = read(&repo.dir, LOG);
    assert!(
        log.contains("- branch entry") && log.contains("- runtime entry"),
        "{log}"
    );
    assert!(exists(repo.path("f.txt")));
}

#[tokio::test]
async fn a_conflict_confined_to_bookkeeping_keeps_both_sides() {
    let repo = Repo::new();
    seed_log(&repo);
    let rec = repo.tab("s-bk2", None).await;
    commit_log(
        text(&rec, "path"),
        "# caveats\n- base entry\n- branch entry\n",
    );
    repo.close("s-bk2");
    write(&repo.dir, LOG, "# caveats\n- base entry\n- main entry\n");
    repo.git(&["commit", "-qam", "main log"]);
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(out.ok, "{}", out.message);
    let log = read(&repo.dir, LOG);
    assert!(
        log.contains("- branch entry") && log.contains("- main entry"),
        "{log}"
    );
    assert!(!log.contains("<<<<<<<"));
    assert_eq!(
        repo.git(&["status", "--porcelain", "--untracked-files=no"]),
        ""
    );
}

#[tokio::test]
async fn a_conflict_in_real_code_still_stops_the_merge_with_nothing_half_done() {
    let repo = Repo::new();
    repo.commit("code.ts", "a\n");
    let rec = repo.tab("s-bk3", None).await;
    commit_in(text(&rec, "path"), "code.ts", "branch\n");
    repo.close("s-bk3");
    repo.commit("code.ts", "main\n");
    let head = repo.git(&["rev-parse", "HEAD"]);
    assert!(!repo.merge_worktree(&repo.dir, text(&rec, "slug")).await.ok);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        repo.git(&["status", "--porcelain", "--untracked-files=no"]),
        ""
    );
}

#[tokio::test]
async fn merge_of_an_open_tab_is_refused_only_while_it_has_a_turn() {
    let repo = Repo::new();
    let rec = repo.tab("s-live", None).await;
    commit_in(text(&rec, "path"), "d.txt", "x\n");
    repo.world.busy.lock().unwrap().insert("s-live".into());
    assert!(!repo.merge_worktree(&repo.dir, text(&rec, "slug")).await.ok);
    repo.world.busy.lock().unwrap().clear();
    let out = repo.merge_worktree(&repo.dir, text(&rec, "slug")).await;
    assert!(out.ok, "{}", out.message);
}

#[tokio::test]
async fn discard_removes_checkout_and_branch_only_after_the_tab_closed() {
    let repo = Repo::new();
    let rec = repo.tab("s-discard", None).await;
    commit_in(text(&rec, "path"), "e.txt", "x\n");
    assert!(
        !repo
            .discard_worktree(&repo.dir, text(&rec, "slug"))
            .await
            .unwrap()
            .0
    );
    repo.close("s-discard");
    assert!(
        repo.discard_worktree(&repo.dir, text(&rec, "slug"))
            .await
            .unwrap()
            .0
    );
    assert!(!exists(text(&rec, "path")));
    assert!(
        run_in(
            &repo.dir,
            "git",
            &["rev-parse", "--verify", "--quiet", text(&rec, "branch")]
        )
        .is_err()
    );
    assert!(
        !list_worktrees(&repo.dir)
            .iter()
            .any(|w| text(w, "slug") == text(&rec, "slug"))
    );
    let implementer = repo.create_worktree(&repo.dir, "impl").await.unwrap();
    assert!(
        !repo
            .discard_worktree(&repo.dir, text(&implementer, "slug"))
            .await
            .unwrap()
            .0
    );
}

#[tokio::test]
async fn a_session_branch_the_registry_lost_is_adopted_as_an_open_tab() {
    let repo = Repo::new();
    let rec = repo.tab("s-lost", None).await;
    commit_in(text(&rec, "path"), "f.txt", "x\n");
    std::fs::remove_file(repo.path(".marvin/worktrees.json")).unwrap();
    let all = repo.reconcile(&repo.dir, later()).await.unwrap();
    let adopted = all
        .iter()
        .find(|w| text(w, "branch") == text(&rec, "branch"))
        .unwrap();
    assert_eq!(
        (text(adopted, "kind"), text(adopted, "state")),
        ("session", "session")
    );
    assert_eq!(text(adopted, "path"), text(&rec, "path"));
    assert!(repo.sweep(&repo.dir, later()).await.unwrap().is_empty());
}

#[tokio::test]
async fn implementer_records_from_before_reconcile_as_before() {
    let repo = Repo::new();
    let implementer = repo.create_worktree(&repo.dir, "old style").await.unwrap();
    assert!(implementer.get("kind").is_none());
    assert_eq!(
        repo.states(later()).await[text(&implementer, "slug")],
        "empty"
    );
    let swept = repo.sweep(&repo.dir, later()).await.unwrap();
    let branches: Vec<&str> = swept.iter().map(|s| s.branch.as_str()).collect();
    assert_eq!(branches, [text(&implementer, "branch")]);
}

/// What the tab's own record says of its tree.
fn tree_of(record: &marvin_trees::worktrees::Record) -> serde_json::Value {
    let mut tree = serde_json::json!({"mode": "worktree"});
    for key in ["slug", "path", "branch", "base"] {
        tree[key] = record[key].clone();
    }
    tree
}

/// A closed tab whose folder was deleted, and whose branch holds its work.
#[tokio::test]
async fn a_closed_tabs_branch_is_checked_out_again_where_it_was() {
    for registry_too in [false, true] {
        let repo = Repo::new();
        let rec = repo.tab("back", Some("Fix the widget")).await;
        let (path, branch) = (text(&rec, "path").to_string(), text(&rec, "branch"));
        commit_in(&path, "work.ts", "mine\n");
        repo.close("back");
        repo.commit("later.ts", "main went on\n");
        std::fs::remove_dir_all(&path).unwrap();
        if registry_too {
            std::fs::remove_file(repo.path(".marvin/worktrees.json")).unwrap();
        }
        let tip = repo.git(&["rev-parse", branch]);
        let made = repo
            .check_out_prepared_again(&repo.dir, "back", &tree_of(&rec))
            .await
            .unwrap();
        for key in ["slug", "path", "branch", "base"] {
            assert_eq!(made.record[key], rec[key], "{key}");
        }
        assert_eq!(read(&path, "work.ts"), "mine\n");
        assert_eq!(git_in(&path, &["rev-parse", "HEAD"]), tip);
        assert_eq!(git_in(&path, &["symbolic-ref", "--short", "HEAD"]), branch);
        assert_eq!(git_in(&path, &["status", "--porcelain"]), "");
        assert_eq!(
            repo.git(&[
                "branch",
                "--list",
                "marvin/tab/*",
                "--format=%(refname:short)"
            ]),
            branch
        );
        // Closed until the caller opens it.
        assert_eq!(repo.state_of(&rec).await, "ready");
    }
}

#[tokio::test]
async fn a_branch_that_cannot_be_checked_out_again_stays_as_it_is() {
    let repo = Repo::new();
    let rec = repo.tab("held", None).await;
    let (path, branch) = (text(&rec, "path").to_string(), text(&rec, "branch"));
    commit_in(&path, "work.ts", "mine\n");
    repo.close("held");
    std::fs::remove_dir_all(&path).unwrap();
    repo.git(&["worktree", "prune"]);
    let tip = repo.git(&["rev-parse", branch]);
    let elsewhere = format!("{}/elsewhere", repo.data);
    repo.git(&["worktree", "add", "-q", &elsewhere, branch]);
    let why = repo
        .check_out_prepared_again(&repo.dir, "held", &tree_of(&rec))
        .await
        .err()
        .unwrap();
    assert!(why.contains(branch) && why.contains("elsewhere"), "{why}");
    assert!(!exists(&path));
    assert_eq!(repo.git(&["rev-parse", branch]), tip);
    assert_eq!(git_in(&elsewhere, &["rev-parse", "HEAD"]), tip);
    assert_eq!(repo.state_of(&rec).await, "ready");

    // A path outside the project's worktrees folder is not made.
    repo.git(&["worktree", "remove", "--force", &elsewhere]);
    std::fs::remove_file(repo.path(".marvin/worktrees.json")).unwrap();
    let mut tree = tree_of(&rec);
    tree["path"] = elsewhere.clone().into();
    let outside = repo
        .check_out_prepared_again(&repo.dir, "held", &tree)
        .await;
    assert!(outside.err().unwrap().contains("worktrees folder"));
    assert!(!exists(&elsewhere));
}
