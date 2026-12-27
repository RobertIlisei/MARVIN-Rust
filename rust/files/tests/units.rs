//! `fs-write-confirm-registry.test.ts`, `notices.test.ts`,
//! `ci-status.test.ts`, and the git watch.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use common::{Env, folder, git, put};
use marvin_base::js;
use marvin_files::ci_status::{CiState, CiStatus, interpret_ci_runs, render_ci_status};
use marvin_files::fs_write_confirm_registry::{FsConfirms, StoredOp};
use marvin_files::git_watch::GitWatch;
use marvin_files::notices::{
    MAX_LIVE_NOTICES, MAX_NOTICE_CHARS, add_notice, notices_reminder, read_notices,
    render_notices_block, retire_notice,
};
use serde_json::{Value, json};

const CWD: &str = "/tmp/proj";

fn permanent(names: &[&str]) -> StoredOp {
    StoredOp::DeletePermanent {
        paths: names.iter().map(|n| format!("{CWD}/{n}")).collect(),
    }
}

#[test]
fn a_token_is_opaque_unique_and_lives_sixty_seconds() {
    let confirms = FsConfirms::default();
    let a = confirms.mint(permanent(&["a.ts"]), CWD).unwrap();
    let b = confirms.mint(permanent(&["a.ts"]), CWD).unwrap();
    assert!(a.token.len() > 16);
    assert_eq!(a.expires_in, 60);
    assert_ne!(a.token, b.token);
}

#[test]
fn a_matching_token_is_consumed_once() {
    let confirms = FsConfirms::default();
    let op = permanent(&["doomed.ts"]);
    let token = confirms.mint(op.clone(), CWD).unwrap().token;
    assert_eq!(confirms.consume(Some(&token), &op, CWD), Ok(()));
    let again = confirms.consume(Some(&token), &op, CWD);
    assert_eq!(again, Err("unknown or consumed token"));
}

#[test]
fn a_missing_or_mismatched_token_is_rejected() {
    let confirms = FsConfirms::default();
    let op = permanent(&["a.ts"]);
    assert!(confirms.consume(None, &op, CWD).is_err());
    let consume = |minted: StoredOp, run: &StoredOp, cwd: &str| {
        let token = confirms.mint(minted, CWD).unwrap().token;
        confirms.consume(Some(&token), run, cwd)
    };
    let cwd = consume(op.clone(), &op, "/different/cwd");
    assert!(cwd.unwrap_err().contains("cwd"));
    let trash = StoredOp::DeleteTrash {
        paths: vec![format!("{CWD}/a.ts")],
    };
    assert!(consume(op.clone(), &trash, CWD).unwrap_err().contains("op"));
    let other = consume(permanent(&["small.ts"]), &permanent(&["big.ts"]), CWD);
    assert!(other.unwrap_err().contains("op"));
    assert!(consume(op, &permanent(&["a.ts", "b.ts"]), CWD).is_err());
    let rename = |from: &str, to: &str| StoredOp::Rename {
        from: from.into(),
        to: to.into(),
    };
    assert!(consume(rename("a", "b"), &rename("b", "a"), CWD).is_err());
}

#[test]
fn a_token_expires() {
    let clock = Arc::new(AtomicU64::new(0));
    let seen = clock.clone();
    let confirms = FsConfirms::with_clock(move || seen.load(Ordering::SeqCst));
    let op = permanent(&["a.ts"]);
    let token = confirms.mint(op.clone(), CWD).unwrap().token;
    clock.store(60_000, Ordering::SeqCst);
    assert!(confirms.consume(Some(&token), &op, CWD).is_err());
}

// ── Notices ─────────────────────────────────────────────────────────────────

const NOW: &str = "2026-11-11T10:00:00.000Z";

fn now() -> i64 {
    js::date_parse(NOW).unwrap()
}

fn iso(hours: f64) -> String {
    js::iso(now() + (hours * 3_600_000.0) as i64)
}

fn entry(over: Value) -> Value {
    let mut base = json!({
        "id": "n-1",
        "text": "the test machine is back at a new address",
        "createdAt": iso(-1.0),
        "expiresAt": iso(23.0),
        "author": "user",
    });
    for (key, value) in over.as_object().unwrap() {
        if value.is_null() {
            base.as_object_mut().unwrap().remove(key);
        } else {
            base[key] = value.clone();
        }
    }
    base
}

fn file(root: &str, value: impl ToString) {
    put(root, ".marvin/notices.json", value.to_string());
}

#[test]
fn a_good_entry_is_kept_and_a_bad_file_is_nothing() {
    let (_dir, root) = folder();
    assert!(read_notices(&root, now()).is_empty());
    for bad in ["{not json".to_string(), json!({ "id": "x" }).to_string()] {
        file(&root, bad);
        assert!(read_notices(&root, now()).is_empty());
    }
    file(&root, json!([entry(json!({}))]));
    assert_eq!(read_notices(&root, now()).len(), 1);
}

#[test]
fn over_long_expired_and_malformed_entries_are_dropped() {
    let (_dir, root) = folder();
    let ids = |root: &str| -> Vec<String> {
        read_notices(root, now())
            .into_iter()
            .map(|n| n.id)
            .collect()
    };
    file(
        &root,
        json!([
            entry(json!({ "id": "long", "text": "x".repeat(MAX_NOTICE_CHARS + 1) })),
            entry(json!({ "id": "old", "expiresAt": iso(-0.5) })),
            entry(json!({ "id": "forever", "createdAt": iso(-1.0), "expiresAt": iso(24.0 * 8.0) })),
            entry(json!({ "id": "good" })),
        ]),
    );
    assert_eq!(ids(&root), ["good"]);
    file(
        &root,
        json!([
            entry(json!({ "id": "a", "author": "tab" })),
            entry(json!({ "id": "b", "expiresAt": null })),
            entry(json!({ "id": "c", "expiresAt": "tomorrow" })),
            entry(json!({ "id": "../d" })),
            entry(json!({ "id": "e", "text": "  \n " })),
            entry(json!({ "id": "f", "text": 42 })),
            "string",
            null,
            entry(json!({ "id": "ok" })),
        ]),
    );
    assert_eq!(ids(&root), ["ok"]);
}

#[test]
fn control_characters_are_removed_and_the_newest_eight_kept() {
    let (_dir, root) = folder();
    file(
        &root,
        json!([entry(
            json!({ "text": "line one\nline\u{0} two\u{1b}[31m" })
        )]),
    );
    assert_eq!(read_notices(&root, now())[0].text, "line one line two[31m");
    let many: Vec<Value> = (0..12)
        .map(|i| {
            let i = f64::from(i);
            entry(json!({
                "id": format!("n{i}"),
                "createdAt": iso(-20.0 + i),
                "expiresAt": iso(10.0 + i),
            }))
        })
        .collect();
    file(&root, Value::Array(many));
    let live = read_notices(&root, now());
    assert_eq!(live.len(), MAX_LIVE_NOTICES);
    assert_eq!(live.last().unwrap().id, "n11");
}

#[test]
fn a_notice_is_posted_for_a_day_and_retired_by_id() {
    let (_dir, root) = folder();
    let posted = add_notice(&root, Some("hello"), "supervisor", None, now())
        .unwrap()
        .unwrap();
    assert_eq!(posted.expires_at, iso(24.0));
    assert_eq!(read_notices(&root, now()).len(), 1);
    assert!(retire_notice(&root, &posted.id, now()).unwrap());
    assert!(read_notices(&root, now()).is_empty());
    assert!(!retire_notice(&root, "nope", now()).unwrap());
}

#[test]
fn empty_long_lived_and_ninth_notices_are_refused() {
    let (_dir, root) = folder();
    let add = |text: &str, ttl: Option<Value>| {
        add_notice(&root, Some(text), "user", ttl.as_ref(), now())
            .unwrap()
            .is_ok()
    };
    assert!(!add(" ", None));
    assert!(!add(&"x".repeat(401), None));
    assert!(!add("a", Some(json!(24 * 7 + 1))));
    assert!(!add("a", Some(json!(0))));
    for i in 0..MAX_LIVE_NOTICES {
        assert!(add(&format!("n{i}"), None));
    }
    assert!(!add("one more", None));
}

#[test]
fn the_reminder_says_it_is_neither_consent_nor_scope_and_vouches_for_no_author() {
    let (_dir, root) = folder();
    assert!(notices_reminder(&root, now()).is_none());
    assert!(render_notices_block(&[]).is_none());
    file(
        &root,
        json!([
            entry(json!({ "author": "user" })),
            entry(json!({ "id": "n-2", "author": "supervisor" })),
        ]),
    );
    let block = notices_reminder(&root, now()).unwrap();
    for part in [
        "Project notices",
        "neither the user's consent",
        "change of your scope",
        "author is not verified",
        "the test machine is back at a new address",
    ] {
        assert!(block.contains(part), "{part}");
    }
    let lines: Vec<&str> = block.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(lines.len(), 2);
    for line in lines {
        assert!(line.starts_with("- (until "));
        assert!(!line.contains("the user") && !line.contains("the supervisor"));
    }
}

// ── CI status ───────────────────────────────────────────────────────────────

const HEAD: &str = "abc1234def5678";
const OTHER: &str = "999888777666";

fn run(over: Value) -> Value {
    let mut base = json!({
        "headSha": HEAD,
        "status": "completed",
        "conclusion": "success",
        "workflowName": "test",
        "url": "https://gh/run/1",
    });
    for (key, value) in over.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}

fn read(over: Value) -> CiStatus {
    interpret_ci_runs(&[run(over)], Some(HEAD))
}

#[test]
fn verdicts_for_this_commit() {
    assert_eq!(read(json!({})).state, CiState::Green);
    for c in ["failure", "timed_out", "cancelled", "startup_failure"] {
        assert_eq!(read(json!({ "conclusion": c })).state, CiState::Red, "{c}");
    }
    let running = read(json!({ "status": "in_progress", "conclusion": null }));
    assert_eq!(running.state, CiState::Running);
    for c in ["neutral", "skipped", "action_required", ""] {
        assert_ne!(
            read(json!({ "conclusion": c })).state,
            CiState::Green,
            "{c}"
        );
    }
}

#[test]
fn a_run_for_another_commit_says_nothing_about_this_one() {
    let stale = read(json!({ "headSha": OTHER }));
    assert_eq!(stale.state, CiState::Stale);
    assert_eq!(stale.run_sha.as_deref(), Some(OTHER));
    assert_eq!(stale.head_sha.as_deref(), Some(HEAD));
    let red = read(json!({ "headSha": OTHER, "conclusion": "failure" }));
    assert_eq!(red.state, CiState::Stale);
    assert_eq!(interpret_ci_runs(&[], Some(HEAD)).state, CiState::Unknown);
    assert_eq!(
        interpret_ci_runs(&[run(json!({}))], None).state,
        CiState::Unknown
    );
    assert_eq!(
        interpret_ci_runs(&[json!({})], Some(HEAD)).state,
        CiState::Stale
    );
    let odd = json!({ "headSha": 42, "status": null });
    assert_eq!(interpret_ci_runs(&[odd], Some(HEAD)).state, CiState::Stale);
}

#[test]
fn the_auditor_is_told_what_each_verdict_is_worth() {
    let red = render_ci_status(&read(json!({ "conclusion": "failure" })));
    assert!(red.contains("CI RED") && red.contains("contradicts the build"));
    let stale = render_ci_status(&read(json!({ "headSha": OTHER })));
    assert!(stale.contains("says NOTHING about the current commit"));
    assert!(stale.contains("do not treat it as a pass"));
    let unknown = CiStatus {
        state: CiState::Unknown,
        reason: Some("gh CLI unavailable".into()),
        run_sha: None,
        head_sha: None,
        workflow: None,
        conclusion: None,
        url: None,
    };
    let text = render_ci_status(&unknown);
    assert!(text.contains("absence of evidence, not evidence of a pass"));
    let queued = read(json!({ "status": "queued", "conclusion": null }));
    assert!(render_ci_status(&queued).contains("premature"));
}

#[test]
fn the_watch_anchors_first_and_then_reports_new_commits() {
    let env = Env::new();
    let (_dir, root) = folder();
    git(&env, &root, &["init", "-q"]);
    let commit = |message: &str| {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@x"];
        let mut args = identity.to_vec();
        args.extend(["commit", "-q", "--allow-empty", "-m", message]);
        git(&env, &root, &args);
    };
    commit("one");
    let watch = GitWatch::default();
    let ctx = env.ctx();
    assert!(watch.detect_new_commits(&ctx, &root).is_empty());
    commit("two\twith tab");
    let found = watch.detect_new_commits(&ctx, &root);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, "two\twith tab");
    assert_eq!(found[0].short_sha.len(), 7);
    assert!(watch.detect_new_commits(&ctx, &root).is_empty());
    watch.reset_commit_cursor(&root);
    commit("three");
    assert!(watch.detect_new_commits(&ctx, &root).is_empty());
}
