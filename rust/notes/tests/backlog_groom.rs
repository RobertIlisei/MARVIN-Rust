//! `backlog-groom.test.ts`, case by case.

use marvin_notes::backlog::groom::{Options, Report, groom_backlog, render_groom_report};
use marvin_notes::backlog::{BacklogItem, Severity, Status};

fn now() -> i64 {
    marvin_base::js::date_parse("2026-08-12T12:00:00.000Z").expect("date")
}

fn days_ago(n: i64) -> String {
    marvin_base::js::iso(now() - n * 86_400_000)
}

fn item(id: &str) -> BacklogItem {
    BacklogItem {
        id: id.into(),
        title: id.replace('-', " "),
        body: String::new(),
        status: Status::Open,
        severity: Severity::Medium,
        kind: "unspecified".into(),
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
        created: days_ago(1),
        updated: days_ago(1),
    }
}

fn with(id: &str, change: impl FnOnce(&mut BacklogItem)) -> BacklogItem {
    let mut it = item(id);
    change(&mut it);
    it
}

fn groom(items: &[BacklogItem]) -> Report {
    groom_backlog(items, &Options::at(now()))
}

fn kinds_of(report: &Report) -> Vec<String> {
    report
        .findings
        .iter()
        .map(|f| format!("{}:{}", f.kind.as_str(), f.item.id))
        .collect()
}

fn kinds(items: &[BacklogItem]) -> Vec<String> {
    kinds_of(&groom(items))
}

fn kinds_with_missing_files(items: &[BacklogItem]) -> Vec<String> {
    let none = |_: &str| false;
    kinds_of(&groom_backlog(
        items,
        &Options {
            file_exists: Some(&none),
            ..Options::at(now())
        },
    ))
}

#[test]
fn flags_a_provisional_item_nobody_reviewed() {
    let items = [with("never-reviewed", |i| {
        i.status = Status::Provisional;
        i.created = days_ago(20);
    })];
    assert_eq!(kinds(&items), ["unreviewed:never-reviewed"]);
}

#[test]
fn does_not_flag_a_recent_provisional_item() {
    let items = [with("fresh", |i| i.status = Status::Provisional)];
    assert!(kinds(&items).is_empty());
}

#[test]
fn flags_an_item_past_the_stale_threshold() {
    let items = [with("old", |i| i.updated = days_ago(45))];
    assert_eq!(kinds(&items), ["stale:old"]);
}

#[test]
fn flags_a_high_severity_item_left_sitting() {
    let items = [with("urgent", |i| {
        i.severity = Severity::High;
        i.created = days_ago(30);
    })];
    assert_eq!(kinds(&items), ["aging-high-severity:urgent"]);
}

#[test]
fn flags_a_reference_to_a_missing_file() {
    let items = [with("moved", |i| {
        i.body = "Fix the guard in src/gone.ts".into()
    })];
    assert_eq!(
        kinds_with_missing_files(&items),
        ["dangling-reference:moved"]
    );
}

#[test]
fn reports_each_duplicate_cluster_once() {
    let items = [
        with("a", |i| i.title = "Fix the outline crash on refresh".into()),
        with("b", |i| {
            i.title = "Fix the outline crash in the sidebar".into()
        }),
    ];
    let report = groom(&items);
    let found: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.kind.as_str() == "duplicate")
        .collect();
    assert_eq!(found.len(), 1);
    let related: Vec<&str> = found[0].related.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(related, ["b"]);
}

#[test]
fn ignores_resolved_items() {
    let items = [
        with("done-old", |i| {
            i.status = Status::Done;
            i.updated = days_ago(400);
        }),
        with("dismissed-old", |i| {
            i.status = Status::Dismissed;
            i.updated = days_ago(400);
        }),
    ];
    let r = groom(&items);
    assert!(r.findings.is_empty());
    assert_eq!((r.live, r.scanned), (0, 2));
}

#[test]
fn skips_the_file_check_without_file_exists() {
    let items = [with("refs", |i| i.body = "see src/whatever.ts".into())];
    assert!(kinds(&items).is_empty());
}

#[test]
fn ignores_a_bare_filename() {
    let items = [with("bare", |i| i.body = "update README.md please".into())];
    assert!(kinds_with_missing_files(&items).is_empty());
}

#[test]
fn does_not_pile_stale_onto_a_flagged_item() {
    let items = [with("both", |i| {
        i.status = Status::Provisional;
        i.created = days_ago(60);
        i.updated = days_ago(60);
    })];
    assert_eq!(kinds(&items), ["unreviewed:both"]);
}

#[test]
fn survives_an_unreadable_timestamp() {
    let items = [with("bad-date", |i| {
        i.created = "not-a-date".into();
        i.updated = "not-a-date".into();
    })];
    assert!(kinds(&items).is_empty());
}

#[test]
fn puts_the_most_actionable_kinds_first() {
    let items = [
        with("z-stale", |i| i.updated = days_ago(90)),
        with("y-unreviewed", |i| {
            i.status = Status::Provisional;
            i.created = days_ago(30);
        }),
        with("x-dup-1", |i| {
            i.title = "Fix the login redirect loop".into()
        }),
        with("x-dup-2", |i| {
            i.title = "Fix the redirect loop on login".into()
        }),
    ];
    let order: Vec<&str> = groom(&items)
        .findings
        .iter()
        .map(|f| f.kind.as_str())
        .collect();
    assert_eq!(order[0], "duplicate");
    let at = |k: &str| order.iter().position(|o| *o == k);
    assert!(at("unreviewed") < at("stale"));
}

#[test]
fn caps_findings_and_says_so() {
    let items: Vec<BacklogItem> = (0..10)
        .map(|n| {
            with(&format!("stale-{n}"), |i| {
                i.title = format!("unrelated subject {n}");
                i.updated = days_ago(99);
            })
        })
        .collect();
    let r = groom_backlog(
        &items,
        &Options {
            max_findings: Some(3),
            ..Options::at(now())
        },
    );
    assert_eq!(r.findings.len(), 3);
    assert!(r.truncated);
    assert!(render_groom_report(&r).contains("capped"));
}

#[test]
fn reports_a_healthy_backlog_plainly() {
    let r = groom(&[item("fine")]);
    assert!(render_groom_report(&r).to_lowercase().contains("healthy"));
}

#[test]
fn says_these_are_heuristics_and_forbids_acting() {
    let r = groom(&[with("old", |i| i.updated = days_ago(60))]);
    let text = render_groom_report(&r);
    let lower = text.to_lowercase();
    assert!(lower.contains("heuristic"));
    assert!(lower.contains("do not resolve, merge, re-prioritise, or edit"));
    assert!(text.contains("`old`"));
}

#[test]
fn flags_an_aging_bug_at_a_lower_bar() {
    let items = [with("old-bug", |i| {
        i.kind = "bug".into();
        i.updated = days_ago(20);
    })];
    assert_eq!(kinds(&items), ["aging-bug:old-bug"]);
}

#[test]
fn does_not_nag_about_an_aging_investigation() {
    let items = [with("research", |i| {
        i.kind = "investigate".into();
        i.updated = days_ago(90);
    })];
    assert!(kinds(&items).is_empty());
}

#[test]
fn still_flags_an_aging_chore_or_feature() {
    for (id, kind) in [("c", "chore"), ("f", "feature")] {
        let items = [with(id, |i| {
            i.kind = kind.into();
            i.updated = days_ago(60);
        })];
        assert_eq!(kinds(&items), [format!("stale:{id}")]);
    }
}

fn blocked(id: &str, on: &str, days: i64, kind: &str) -> BacklogItem {
    with(id, |i| {
        i.blocked = true;
        i.blocked_on = on.into();
        i.updated = days_ago(days);
        i.kind = kind.into();
    })
}

#[test]
fn never_calls_a_blocked_item_stale() {
    let items = [blocked(
        "waiting",
        "accountant sign-off",
        120,
        "unspecified",
    )];
    assert!(kinds(&items).is_empty());
}

#[test]
fn does_not_flag_a_blocked_aging_bug() {
    let items = [blocked("blocked-bug", "vendor fix", 90, "bug")];
    assert!(kinds(&items).is_empty());
}

#[test]
fn flags_blocked_with_no_reason() {
    let items = [blocked("vague", "  ", 1, "unspecified")];
    assert_eq!(kinds(&items), ["blocked-without-reason:vague"]);
}
