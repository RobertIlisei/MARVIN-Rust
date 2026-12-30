//! `backlog-notify.test.ts`, case by case. The original's injected `deps` are
//! the `Tabs` trait.

mod common;

use std::process::Command;
use std::sync::Mutex;

use common::*;
use marvin_notes::backlog::notify::*;
use marvin_notes::backlog::{BacklogItem, Severity, Status};

fn item(id: &str, title: &str, body: &str) -> BacklogItem {
    BacklogItem {
        id: id.into(),
        title: title.into(),
        body: body.into(),
        status: Status::Done,
        severity: Severity::Medium,
        kind: "bug".into(),
        release: String::new(),
        origin: String::new(),
        relates_to: String::new(),
        resolved_by: String::new(),
        evidence: String::new(),
        reopened_at: String::new(),
        blocked: false,
        blocked_on: String::new(),
        session_id: String::new(),
        claimed_by: String::new(),
        claimed_branch: String::new(),
        claimed_at: String::new(),
        claimed_via: String::new(),
        claimed_ledger: String::new(),
        proposed: String::new(),
        ready: false,
        ready_reason: String::new(),
        created: String::new(),
        updated: String::new(),
    }
}

#[test]
fn the_notice_names_the_sender_item_and_paths() {
    let t = resolution_notice_text(
        &item("fix-lock", "Fix the lock", ""),
        Some("marvin/tab/fix-lock"),
        &["apps/api/Job.java".to_string()],
    );
    for part in [
        "[notice from tab fix-lock]",
        "`fix-lock`",
        "marked done",
        "apps/api/Job.java",
        "not an instruction from the user",
    ] {
        assert!(t.contains(part), "{part}");
    }
    assert!(
        resolution_notice_text(&item("x", "x", ""), None, &[])
            .contains("[notice from another tab]")
    );
}

fn git(p: &Project, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(p.dir())
        .env("HOME", p.dir())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repo() -> Project {
    let p = project();
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "user.email", "t@x"]);
    git(&p, &["config", "user.name", "t"]);
    git(&p, &["config", "commit.gpgsign", "false"]);
    p.write("README.md", "hi\n");
    git(&p, &["add", "."]);
    git(&p, &["commit", "-qm", "init"]);
    p
}

fn session(id: &str, branch: Option<(&str, &str)>) -> OpenSession {
    OpenSession {
        marvin_session_id: id.into(),
        branch: branch.map(|b| b.0.to_string()),
        base: branch.map(|b| b.1.to_string()),
    }
}

struct Deps {
    sessions: Vec<OpenSession>,
    live: Option<&'static str>,
    injected: Mutex<Vec<String>>,
    queued: Mutex<Vec<String>>,
}

impl Deps {
    fn new(sessions: Vec<OpenSession>, live: Option<&'static str>) -> Self {
        Deps {
            sessions,
            live,
            injected: Mutex::default(),
            queued: Mutex::default(),
        }
    }
}

impl Tabs for Deps {
    fn open_sessions(&self, _project: &str) -> Vec<OpenSession> {
        self.sessions.clone()
    }
    fn inject(&self, _project: &str, session: &str, text: &str) -> bool {
        let live = self.live == Some(session);
        if live {
            self.injected.lock().expect("lock").push(text.to_string());
        }
        live
    }
    fn enqueue(&self, _project: &str, session: &str, text: &str) -> bool {
        self.queued
            .lock()
            .expect("lock")
            .push(format!("{session}:{}", &text[..20]));
        true
    }
}

#[test]
fn injects_queues_skips_and_never_the_sender() {
    let p = repo();
    let branch_with = |name: &str, file: &str| {
        let base = git(&p, &["rev-parse", "HEAD"]);
        git(&p, &["checkout", "-q", "-b", name]);
        p.write(file, "x\n");
        git(&p, &["add", file]);
        git(&p, &["commit", "-qm", "touch"]);
        git(&p, &["checkout", "-q", "main"]);
        base
    };
    let a = branch_with("marvin/tab/a", "apps/api/Job.java");
    let b = branch_with("marvin/tab/b", "docs/other.md");
    let tab_a = Some(("marvin/tab/a", a.as_str()));
    let deps = Deps::new(
        vec![
            session("sender", Some(("marvin/tab/sender", &a))),
            session("live-a", tab_a),
            session("idle-a", tab_a),
            session("tab-b", Some(("marvin/tab/b", &b))),
            session("shared", None),
        ],
        Some("live-a"),
    );
    let out = notify_tabs_of_resolution(
        &deps,
        "p",
        p.dir(),
        "sender",
        Some("marvin/tab/sender"),
        &item(
            "fix-job",
            "Fix apps/api/Job.java lock",
            "see apps/api/Job.java",
        ),
    );
    let told: Vec<(&str, &str)> = out
        .iter()
        .map(|n| (n.to_session_id.as_str(), n.delivered))
        .collect();
    assert_eq!(
        told,
        [
            ("live-a", "injected"),
            ("idle-a", "queued"),
            ("tab-b", "skipped"),
            ("shared", "queued")
        ]
    );
    let injected = deps.injected.lock().expect("lock");
    assert_eq!(injected.len(), 1);
    assert!(injected[0].contains("[notice from tab sender]"));
}

#[test]
fn an_item_naming_no_path_reaches_every_tab_bounded() {
    let p = repo();
    let sessions = (0..MAX_NOTICES_PER_RESOLUTION + 3)
        .map(|i| session(&format!("s{i}"), None))
        .collect();
    let out = notify_tabs_of_resolution(
        &Deps::new(sessions, None),
        "p",
        p.dir(),
        "nobody",
        None,
        &item("general", "Tidy the thing", "no paths here"),
    );
    assert_eq!(out.len(), MAX_NOTICES_PER_RESOLUTION);
    assert!(out.iter().all(|n| n.delivered == "queued"));
}

/// Git quotes a name outside ASCII unless asked for NUL, and lists only the new
/// name of a renamed file unless told not to pair them.
#[test]
fn an_overlap_is_seen_for_an_accented_name_and_for_a_renamed_file() {
    let p = repo();
    p.write("src/a.rs", "one\ntwo\nthree\nfour\n");
    git(&p, &["add", "src/a.rs"]);
    git(&p, &["commit", "-qm", "a"]);
    let base = git(&p, &["rev-parse", "HEAD"]);
    git(&p, &["checkout", "-q", "-b", "marvin/tab/a"]);
    p.write("docs/résumé.md", "x\n");
    git(&p, &["mv", "src/a.rs", "src/b.rs"]);
    git(&p, &["add", "docs"]);
    git(&p, &["commit", "-qm", "touch"]);
    git(&p, &["checkout", "-q", "main"]);
    for named in ["docs/résumé.md", "src/a.rs"] {
        let deps = Deps::new(
            vec![session("idle", Some(("marvin/tab/a", base.as_str())))],
            None,
        );
        let out = notify_tabs_of_resolution(
            &deps,
            "p",
            p.dir(),
            "sender",
            None,
            &item("x", "Fix it", &format!("see {named}")),
        );
        assert_eq!(out[0].delivered, "queued", "{named}");
    }
}
