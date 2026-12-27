//! `backlog-derive.test.ts`, case by case. Real git repositories in temp folders.

#![allow(clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::*;
use marvin_base::paths::DataDir;
use marvin_base::projects::slugify_work_dir;
use marvin_notes::backlog::derive::*;
use marvin_notes::backlog::*;

/// The derivation keeps a process-wide cache keyed by folder; every test has
/// its own folder, so they need no reset between them.
struct Repo {
    p: Project,
    data: tempfile::TempDir,
    n: std::cell::Cell<u32>,
}

fn git_in(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .envs(env.iter().copied())
        .output()
        .expect("git");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    )
}

fn repo() -> Repo {
    let r = Repo {
        p: project(),
        data: tempfile::tempdir().expect("temp"),
        n: std::cell::Cell::new(0),
    };
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["config", "commit.gpgsign", "false"]);
    r.p.write(".gitignore", ".marvin/\n");
    r.git(&["add", ".gitignore"]);
    r.git(&["commit", "-qm", "init"]);
    r
}

impl Repo {
    fn dir(&self) -> &Path {
        self.p.dir()
    }
    fn work_dir(&self) -> &str {
        self.p.dir().to_str().expect("utf-8")
    }
    fn data_dir(&self) -> DataDir {
        DataDir(self.data.path().to_path_buf())
    }
    fn git(&self, args: &[&str]) -> String {
        let (ok, out) = git_in(self.dir(), args, &[]);
        assert!(ok, "git {args:?}");
        out
    }
    /// One commit with a message, each touching its own file.
    fn commit_with(&self, message: &str, env: &[(&str, &str)]) -> String {
        self.n.set(self.n.get() + 1);
        let n = self.n.get();
        self.p.write(&format!("f{n}.txt"), &format!("{n}\n"));
        self.git(&["add", "-A"]);
        let (ok, _) = git_in(self.dir(), &["commit", "-m", message], env);
        assert!(ok, "commit {message}");
        self.git(&["rev-parse", "HEAD"])
    }
    fn commit(&self, message: &str) -> String {
        self.commit_with(message, &[])
    }
    fn park(&self, title: &str) -> String {
        park(&self.p, title).item.id
    }
    fn item(&self, id: &str) -> Option<BacklogItem> {
        get_backlog_item(self.dir(), id)
    }
    fn status(&self, id: &str) -> Status {
        self.item(id).expect("item").status
    }
    fn derive(&self) -> DerivedReport {
        derive_backlog_from_git(&self.data_dir(), self.work_dir(), true, None)
    }
    fn derive_at(&self, now: Option<i64>) -> DerivedReport {
        derive_backlog_from_git(&self.data_dir(), self.work_dir(), false, now)
    }
    /// A tab's session meta: open until `closed_at` is set.
    fn tab(&self, session: &str, closed_at: Option<&str>) {
        let project = slugify_work_dir(self.work_dir());
        let mut meta = serde_json::json!({
            "version": 1,
            "marvinSessionId": session,
            "projectId": project,
            "workDir": self.work_dir(),
            "tree": {"mode": "shared"},
            "posture": {"model": "claude-sonnet-5"},
        });
        if let Some(at) = closed_at {
            meta["closedAt"] = at.into();
        }
        let path = self
            .data_dir()
            .session_meta_file(&project, session)
            .unwrap();
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, meta.to_string()).expect("meta");
    }
}

fn resolved_ids(r: &DerivedReport) -> Vec<String> {
    let mut ids: Vec<String> = r.resolved.iter().map(|x| x.id.clone()).collect();
    ids.sort();
    ids
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn wait() {
    std::thread::sleep(Duration::from_millis(1100));
}

#[test]
fn a_trailer_on_the_integration_branch_closes_the_item_with_evidence() {
    let r = repo();
    let id = r.park("Fix the flaky retention test");
    let sha = r.commit(&format!(
        "fix: the retention test\n\nBody.\n\nFixes-Backlog: {id}"
    ));
    let report = r.derive();
    assert_eq!(report.branch.as_deref(), Some("main"));
    assert_eq!(
        report.resolved,
        [Resolved {
            id: id.clone(),
            sha: sha.clone(),
            subject: "fix: the retention test".into()
        }]
    );
    let item = r.item(&id).expect("item");
    assert_eq!(
        (
            item.status,
            item.resolved_by.as_str(),
            item.evidence.as_str()
        ),
        (Status::Done, "derived", sha.as_str())
    );
    assert!(item.body.contains(&sha[..12]));
    assert!(r.p.item_path(&id).exists());
    assert!(r.p.list().is_empty());
    assert_eq!(closed_counts(r.dir()), (1, 0));
}

#[test]
fn a_side_branch_fix_counts_only_after_the_merge() {
    let r = repo();
    let id = r.park("Close the release branch gap");
    r.git(&["checkout", "-q", "-b", "release/v3.2"]);
    let fix = r.commit(&format!("fix: the gap\n\nFixes-Backlog: {id}"));
    r.git(&["checkout", "-q", "main"]);
    r.commit("feat: unrelated work on main");
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Open);
    r.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "merge: release/v3.2",
        "release/v3.2",
    ]);
    assert_eq!(resolved_ids(&r.derive()), std::slice::from_ref(&id));
    assert_eq!(r.item(&id).expect("item").evidence, fix);
}

#[test]
fn several_trailers_and_a_comma_list_close_several_items() {
    let r = repo();
    let a = r.park("First of three");
    let b = r.park("Second of three");
    let c = r.park("Third of three");
    r.commit(&format!(
        "fix: two at once\n\nFixes-Backlog: {a}\nFixes-Backlog: {b}"
    ));
    r.commit(&format!(
        "fix: one more\n\nBacklog: ignored reference\nFixes-Backlog: {c}"
    ));
    assert_eq!(resolved_ids(&r.derive()), sorted(vec![a, b, c]));
    assert!(r.p.list().is_empty());
}

#[test]
fn an_unknown_slug_is_reported_and_never_created() {
    let r = repo();
    r.commit("fix: typo in the trailer\n\nFixes-Backlog: fix-teh-thing");
    let report = r.derive();
    let values: Vec<&str> = report.ignored.iter().map(|i| i.value.as_str()).collect();
    assert_eq!(values, ["fix-teh-thing"]);
    assert!(r.item("fix-teh-thing").is_none());
    assert!(!r.p.item_path("fix-teh-thing").exists());
}

#[test]
fn a_done_or_dismissed_item_is_not_touched() {
    let r = repo();
    let done = r.park("Already done by a person");
    let dismissed = r.park("Already dismissed by a person");
    resolve_backlog_item(r.dir(), &done, Status::Done, Some("by hand")).expect("done");
    resolve_backlog_item(r.dir(), &dismissed, Status::Dismissed, None).expect("dismiss");
    r.commit(&format!(
        "fix: later\n\nFixes-Backlog: {done}\nFixes-Backlog: {dismissed}"
    ));
    let report = r.derive();
    assert!(report.resolved.is_empty());
    assert!(report.ignored.is_empty());
    let item = r.item(&done).expect("item");
    assert_eq!(
        (
            item.status,
            item.resolved_by.as_str(),
            item.evidence.as_str()
        ),
        (Status::Done, "", "")
    );
    assert_eq!(r.status(&dismissed), Status::Dismissed);
}

#[test]
fn a_provisional_item_waits_for_keep_or_dismiss() {
    let r = repo();
    let id = add(
        &r.p,
        AddInput {
            provisional: true,
            ..input("Captured in flight")
        },
    )
    .expect("add")
    .item
    .id;
    r.commit(&format!("fix: it\n\nFixes-Backlog: {id}"));
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Provisional);
}

#[test]
fn a_commit_older_than_the_item_does_not_close_it() {
    let r = repo();
    let old = "2026-01-02T03:04:05Z";
    r.commit_with(
        "fix: long ago\n\nFixes-Backlog: filed-after-its-fix",
        &[("GIT_COMMITTER_DATE", old), ("GIT_AUTHOR_DATE", old)],
    );
    let id = r.park("Filed after its fix");
    assert_eq!(id, "filed-after-its-fix");
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Open);
}

#[test]
fn a_reopened_item_is_not_closed_again_by_the_same_commit() {
    let r = repo();
    let id = r.park("Reopened by hand");
    r.commit(&format!("fix: first try\n\nFixes-Backlog: {id}"));
    assert_eq!(r.derive().resolved.len(), 1);
    wait();
    let reopened = set_backlog_status(r.dir(), &id, Status::Open, None, None).expect("open");
    assert_eq!(
        (
            reopened.status,
            reopened.resolved_by.as_str(),
            reopened.evidence.as_str()
        ),
        (Status::Open, "", "")
    );
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Open);
    wait();
    let second = r.commit(&format!("fix: second try\n\nFixes-Backlog: {id}"));
    assert_eq!(
        r.derive().resolved,
        [Resolved {
            id,
            sha: second,
            subject: "fix: second try".into()
        }]
    );
}

#[test]
fn a_revert_does_not_reopen_a_derived_done() {
    let r = repo();
    let id = r.park("Fixed then reverted");
    let fix = r.commit(&format!("fix: it\n\nFixes-Backlog: {id}"));
    r.derive();
    r.git(&["revert", "--no-edit", &fix]);
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Done);
}

#[test]
fn only_a_real_trailer_counts() {
    let r = repo();
    let id = r.park("Mentioned in prose");
    r.commit(&format!(
        "fix: something\n\nI looked at Fixes-Backlog: {id} and moved on.\nFixes-Backlog: {id} is mentioned here too.\n\nSigned-off-by: t"
    ));
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Open);
}

#[test]
fn backlog_is_a_reference_and_closes_nothing() {
    let r = repo();
    let id = r.park("Only referenced");
    r.commit(&format!("docs: note\n\nBacklog: {id}"));
    r.commit(&format!("docs: another\n\nBacklog: {id}, points 1 to 4."));
    assert!(r.derive().resolved.is_empty());
    assert_eq!(r.status(&id), Status::Open);
}

#[test]
fn the_whole_value_must_be_a_list_of_existing_slugs() {
    let r = repo();
    let one = r.park("Short");
    assert_eq!(one, "short");
    let a = r.park("Alpha item here");
    let b = r.park("Bravo item here");
    r.commit(&format!("fix: prose\n\nFixes-Backlog: {a}, points 1 to 4."));
    r.commit(&format!(
        "fix: half\n\nFixes-Backlog: {b} (tab half), {one}"
    ));
    r.commit(&format!("fix: missing\n\nFixes-Backlog: {a}, no-such-item"));
    r.commit("fix: lone word\n\nFixes-Backlog: to");
    let report = r.derive();
    assert!(report.resolved.is_empty());
    let values = sorted(report.ignored.iter().map(|i| i.value.clone()).collect());
    assert_eq!(
        values,
        sorted(vec![
            format!("{a}, no-such-item"),
            format!("{a}, points 1 to 4."),
            format!("{b} (tab half), {one}"),
            "to".into(),
        ])
    );
    for id in [&one, &a, &b] {
        assert_eq!(r.status(id), Status::Open);
    }
    assert!(!r.p.item_path("no-such-item").exists());
    r.commit("chore: unrelated");
    assert!(r.derive().ignored.is_empty());
}

#[test]
fn two_trailer_lines_and_a_comma_list_close_all_named() {
    let r = repo();
    let a = r.park("List one here");
    let b = r.park("List two here");
    let c = r.park("List three here");
    r.commit(&format!(
        "fix: lists\n\nFixes-Backlog: {a}, {b}\nFixes-Backlog: {c}"
    ));
    assert_eq!(resolved_ids(&r.derive()), sorted(vec![a, b, c]));
}

fn claim(r: &Repo, id: &str, session: &str, branch: Option<&str>) {
    let c = Claim {
        session_id: session.into(),
        branch: branch.map(str::to_string),
    };
    claim_backlog_item(r.dir(), id, &c, &marvin_base::js::now_iso()).expect("claim");
}

#[test]
fn an_item_held_by_an_open_tab_waits_for_the_tab() {
    let r = repo();
    let id = r.park("Held by a live tab");
    let session = "live-session-1";
    claim(&r, &id, session, Some("marvin/tab/held"));
    r.tab(session, None);
    r.commit(&format!("fix: it\n\nFixes-Backlog: {id}"));
    let first = r.derive();
    assert!(first.resolved.is_empty());
    assert_eq!(first.held, std::slice::from_ref(&id));
    let item = r.item(&id).expect("item");
    assert_eq!(
        (item.status, item.claimed_by.as_str()),
        (Status::Doing, session)
    );
    r.tab(session, Some(&marvin_base::js::now_iso()));
    let second = r.derive_at(Some(marvin_base::js::now_ms() + 60_000));
    assert_eq!(resolved_ids(&second), std::slice::from_ref(&id));
    let item = r.item(&id).expect("item");
    assert_eq!((item.status, item.claimed_by.as_str()), (Status::Done, ""));
}

#[test]
fn a_claim_by_an_unknown_session_is_cleared_with_the_closure() {
    let r = repo();
    let id = r.park("Stale claim");
    claim(&r, &id, "gone-session", None);
    r.commit(&format!("fix: it\n\nFixes-Backlog: {id}"));
    assert_eq!(resolved_ids(&r.derive()), std::slice::from_ref(&id));
    assert_eq!(r.item(&id).expect("item").claimed_by, "");
}

#[test]
fn the_cache_reads_no_history_for_an_unchanged_tip() {
    let r = repo();
    let a = r.park("First fix");
    r.commit(&format!("fix: a\n\nFixes-Backlog: {a}"));
    let first = r.derive();
    assert!(!first.cached);
    assert_eq!(first.resolved.len(), 1);
    assert!(r.derive().cached);
    let b = r.park("Second fix");
    r.commit(&format!("fix: b\n\nFixes-Backlog: {b}"));
    let next = r.derive();
    assert!(!next.cached);
    assert_eq!(resolved_ids(&next), [b]);
    assert_eq!(next.trailer_commits, 2);
}

#[test]
fn inside_the_ttl_calls_share_one_answer() {
    let r = repo();
    let early = r.park("Filed before the fix");
    r.commit(&format!(
        "fix: both\n\nFixes-Backlog: {early}\nFixes-Backlog: filed-just-now"
    ));
    assert_eq!(resolved_ids(&r.derive_at(None)), [early]);
    wait();
    r.park("Filed just now");
    let second = r.derive_at(None);
    assert!(second.cached);
    assert!(second.resolved.is_empty());
}

#[test]
fn derives_nothing_outside_a_repository_or_on_a_detached_head() {
    let r = repo();
    let plain = project();
    park(&plain, "No repo here");
    let report = derive_backlog_from_git(
        &r.data_dir(),
        plain.dir().to_str().expect("utf-8"),
        true,
        None,
    );
    assert!(report.branch.is_none());
    let why = report.skipped.expect("why");
    assert!(
        why.contains("not a git repository") || why.contains("detached"),
        "{why}"
    );
    let head = r.git(&["rev-parse", "HEAD"]);
    r.git(&["checkout", "-q", "--detach", &head]);
    assert!(integration_branch(r.work_dir()).branch.is_none());
    assert!(r.derive().skipped.expect("why").contains("detached"));
}

fn record_base(r: &Repo, base: &str, base_ref: &str) {
    let doc = serde_json::json!({"worktrees": [{
        "slug": "t", "path": "x", "branch": "marvin/tab/t", "base": base, "baseRef": base_ref,
        "createdAt": "2026-11-27T00:00:00Z", "task": "t", "state": "session"
    }]});
    r.p.write(".marvin/worktrees.json", &format!("{doc}\n"));
}

fn choice(branch: &str, source: &'static str) -> IntegrationChoice {
    IntegrationChoice {
        branch: Some(branch.into()),
        source: Some(source),
        skipped: None,
    }
}

#[test]
fn uses_the_base_tabs_are_cut_from() {
    let r = repo();
    let id = r.park("Fixed on the base");
    let fix = r.commit(&format!("fix: on main\n\nFixes-Backlog: {id}"));
    r.git(&["checkout", "-q", "-b", "train/wip", "HEAD~1"]);
    record_base(&r, &fix, "main");
    assert_eq!(
        integration_branch(r.work_dir()),
        choice("main", "configured")
    );
    let report = r.derive();
    assert_eq!(report.branch.as_deref(), Some("main"));
    assert_eq!(resolved_ids(&report), [id]);
}

#[test]
fn falls_back_to_the_checkouts_branch() {
    let r = repo();
    assert_eq!(integration_branch(r.work_dir()), choice("main", "checkout"));
    record_base(&r, "0", "deleted-branch");
    assert_eq!(integration_branch(r.work_dir()), choice("main", "checkout"));
}

#[test]
fn derives_nothing_while_a_merge_is_in_progress() {
    let r = repo();
    let id = r.park("Fixed during a merge");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.p.write("shared.txt", "side\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "side change"]);
    r.git(&["checkout", "-q", "main"]);
    r.p.write("shared.txt", "main\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", &format!("fix: it\n\nFixes-Backlog: {id}")]);
    assert!(!git_in(r.dir(), &["merge", "side"], &[]).0);
    let busy = r.derive();
    assert!(busy.resolved.is_empty());
    assert!(busy.skipped.expect("why").contains("merge is in progress"));
    assert_eq!(r.status(&id), Status::Open);
    r.git(&["merge", "--abort"]);
    assert_eq!(resolved_ids(&r.derive()), [id]);
}

#[test]
fn the_resolution_is_persisted() {
    let r = repo();
    let id = r.park("Persisted once");
    r.commit(&format!("fix: it\n\nFixes-Backlog: {id}"));
    r.derive();
    r.git(&["checkout", "-q", "--detach"]);
    assert_eq!(r.status(&id), Status::Done);
    assert!(
        read(&r.p.item_path(&id))
            .lines()
            .any(|l| l == "resolvedBy: derived")
    );
}

#[test]
fn parse_trailer_log_reads_groups_and_malformed_lines() {
    let out = "abc1234\u{0}2026-11-27T10:00:00+02:00\u{0}fix: x\u{0}Alpha-One, beta-two\ngamma\nnot a slug list.\n\u{1e}\n\
               def5678\u{0}2026-11-26T10:00:00+02:00\u{0}docs: y\u{0}\n\u{1e}";
    let log = parse_trailer_log(out);
    let groups: Vec<Vec<String>> = log.groups.iter().map(|g| g.slugs.clone()).collect();
    assert_eq!(groups, [vec!["alpha-one", "beta-two"], vec!["gamma"]]);
    assert_eq!(
        (
            log.groups[1].commit.sha.as_str(),
            log.groups[1].commit.subject.as_str()
        ),
        ("abc1234", "fix: x")
    );
    let malformed: Vec<&str> = log.malformed.iter().map(|m| m.value.as_str()).collect();
    assert_eq!(malformed, ["not a slug list."]);
    assert_eq!(log.commits, 1);
}

#[test]
fn parse_slug_list_accepts_only_whole_slugs() {
    assert_eq!(
        parse_slug_list("a, b-c ,d"),
        Ok(vec!["a".into(), "b-c".into(), "d".into()])
    );
    for bad in [
        "",
        "a b",
        "a, b.",
        "a (half), b",
        "a, points 1 to 4.",
        "A_B",
        "a,,b",
        "-a",
    ] {
        assert!(parse_slug_list(bad).is_err(), "{bad:?}");
    }
}
