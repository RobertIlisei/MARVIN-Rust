//! `backlog.test.ts`, case by case.

mod common;

use common::*;
use marvin_notes::backlog::*;

#[test]
fn add_writes_a_slugged_file_and_an_index_entry_status_open() {
    let p = project();
    let res = add(
        &p,
        AddInput {
            body: text("One-directional check lets handler-without-spec pass silently."),
            severity: sev("high"),
            session_id: text("sess-1"),
            ..input("Tighten conformance test to flag handler\u{2286}spec")
        },
    )
    .expect("add");
    assert!(res.created);
    assert_eq!(res.item.status, Status::Open);
    assert_eq!(res.item.severity, Severity::High);
    assert_eq!(res.item.session_id, "sess-1");
    assert!(p.item_path(&res.item.id).exists());
    let index = p.index();
    assert!(index.contains(&res.item.title));
    assert!(index.contains("(high)"));
    assert!(index.contains(&format!("[[backlog/{}]]", res.item.id)));
}

#[test]
fn re_adding_the_same_title_dedups() {
    let p = project();
    let a = park(&p, "Cache the computed field");
    let b = add(
        &p,
        AddInput {
            severity: sev("low"),
            ..input("Cache the computed field")
        },
    )
    .expect("add");
    assert!(!b.created);
    assert_eq!(b.item.id, a.item.id);
    assert_eq!(b.item.severity, Severity::Low);
    assert_eq!(p.list().len(), 1);
}

#[test]
fn list_backlog_filters_by_status() {
    let p = project();
    park(&p, "Item one");
    park(&p, "Item two");
    assert_eq!(list_backlog(p.dir(), Some("open")).len(), 2);
    assert_eq!(list_backlog(p.dir(), Some("done")).len(), 0);
}

#[test]
fn resolve_done_removes_it_from_the_index_but_keeps_the_file() {
    let p = project();
    let id = park(&p, "Resolve me").item.id;
    let (item, _) =
        resolve_backlog_item(p.dir(), &id, Status::Done, Some("fixed")).expect("resolve");
    assert_eq!(item.status, Status::Done);
    assert!(p.item_path(&id).exists());
    let index = p.index();
    assert!(!index.contains("Resolve me"));
    assert!(index.contains("_No open backlog items._"));
    assert!(item.body.contains("fixed"));
}

#[test]
fn update_edits_severity_and_replaces_body_by_id() {
    let p = project();
    let id = add(
        &p,
        AddInput {
            body: text("original body"),
            severity: sev("low"),
            ..input("Edit me")
        },
    )
    .expect("add")
    .item
    .id;
    let update = |fields: UpdateFields| update_backlog_item(p.dir(), &id, &fields, 0);
    let item = update(UpdateFields {
        severity: sev("high"),
        ..UpdateFields::default()
    })
    .expect("severity");
    assert_eq!(
        (item.severity, item.body.as_str()),
        (Severity::High, "original body")
    );
    let item = update(UpdateFields {
        body: text("rewritten body"),
        ..UpdateFields::default()
    })
    .expect("body");
    assert_eq!(
        (item.severity, item.body.as_str()),
        (Severity::High, "rewritten body")
    );
    assert!(p.index().contains("(high)"));
    let both = update(UpdateFields {
        severity: sev("medium"),
        body: Some("x".repeat(MAX_BODY_CHARS + 100)),
        ..UpdateFields::default()
    })
    .expect_err("over the cap");
    assert!(both.message().contains(&MAX_BODY_CHARS.to_string()));
    let still = p.find(&id);
    assert_eq!(
        (still.severity, still.body.as_str()),
        (Severity::High, "rewritten body")
    );
    assert!(
        update_backlog_item(
            p.dir(),
            "no-such-id",
            &UpdateFields {
                severity: sev("low"),
                ..UpdateFields::default()
            },
            0
        )
        .is_err()
    );
}

#[test]
fn a_note_on_an_item_at_the_description_cap_is_appended() {
    let p = project();
    let body = format!("{}END", "b".repeat(MAX_BODY_CHARS - 20));
    let id = add(
        &p,
        AddInput {
            body: Some(body),
            ..input("near the cap")
        },
    )
    .expect("add")
    .item
    .id;
    let note = "wave 3: M4 landed in abc123 (FooIT 3/3)";
    let item = set_backlog_status(p.dir(), &id, Status::Open, Some(note), None).expect("note");
    assert!(item.body.ends_with(&format!("> open \u{2014} {note}")));
}

#[test]
fn a_note_that_would_overflow_the_notes_budget_is_refused_and_nothing_is_lost() {
    let p = project();
    let id = add(
        &p,
        AddInput {
            body: text("short"),
            ..input("many notes")
        },
    )
    .expect("add")
    .item
    .id;
    let big = "n".repeat(MAX_NOTES_CHARS - 50);
    set_backlog_status(p.dir(), &id, Status::Open, Some(&big), None).expect("first");
    let refused =
        resolve_backlog_item(p.dir(), &id, Status::Done, Some(&"x".repeat(200))).expect_err("over");
    assert!(refused.message().contains(&MAX_NOTES_CHARS.to_string()));
    assert_eq!(p.find(&id).status, Status::Open);
}

#[test]
fn the_description_cap_still_refuses_an_over_long_body_even_when_notes_are_short() {
    let p = project();
    let body = format!(
        "{}\n\n> open \u{2014} a note",
        "d".repeat(MAX_BODY_CHARS + 5)
    );
    assert!(
        add(
            &p,
            AddInput {
                body: Some(body),
                ..input("long desc")
            }
        )
        .is_err()
    );
}

#[test]
fn updates_note_appends_a_dated_line_and_leaves_status_and_claim_alone() {
    let p = project();
    let id = add(
        &p,
        AddInput {
            body: text("outcome"),
            ..input("claimed item")
        },
    )
    .expect("add")
    .item
    .id;
    let claim = Claim {
        session_id: "tab-1".into(),
        branch: text("b"),
    };
    set_backlog_status(p.dir(), &id, Status::Doing, None, Some(&claim)).expect("doing");
    let now = marvin_base::js::date_parse("2026-09-29T10:00:00Z").expect("date");
    let item = update_backlog_item(
        p.dir(),
        &id,
        &UpdateFields {
            note: text("wave 3 landed in abc123"),
            ..UpdateFields::default()
        },
        now,
    )
    .expect("note");
    assert_eq!(
        item.body,
        "outcome\n\n> note 2026-09-29 \u{2014} wave 3 landed in abc123"
    );
    assert_eq!(
        (item.status, item.claimed_by.as_str()),
        (Status::Doing, "tab-1")
    );
}

#[test]
fn appends_a_note_that_fits() {
    let p = project();
    let id = add(
        &p,
        AddInput {
            body: text("short"),
            ..input("roomy")
        },
    )
    .expect("add")
    .item
    .id;
    let item = set_backlog_status(
        p.dir(),
        &id,
        Status::Open,
        Some("progress: M1 landed"),
        None,
    )
    .expect("note");
    assert!(item.body.ends_with("> open \u{2014} progress: M1 landed"));
}

#[test]
fn doing_marks_it_in_progress_in_the_index() {
    let p = project();
    let id = park(&p, "Promote me").item.id;
    let item = set_backlog_status(p.dir(), &id, Status::Doing, None, None).expect("doing");
    assert_eq!(item.status, Status::Doing);
    assert!(p.index().contains("[~]"));
    assert!(p.index().contains("Promote me"));
}

#[test]
fn re_adding_a_resolved_item_re_opens_it() {
    let p = project();
    let id = park(&p, "Recurring thing").item.id;
    resolve_backlog_item(p.dir(), &id, Status::Dismissed, None).expect("dismiss");
    assert_eq!(park(&p, "Recurring thing").item.status, Status::Open);
}

#[test]
fn resolve_on_an_unknown_id_errors() {
    let p = project();
    assert!(resolve_backlog_item(p.dir(), "nope", Status::Done, None).is_err());
}

fn provisional(title: &str) -> AddInput {
    AddInput {
        provisional: true,
        ..input(title)
    }
}

#[test]
fn provisional_add_stores_the_status_and_shows_a_question_mark() {
    let p = project();
    let r = add(&p, provisional("Noticed a one-directional check")).expect("add");
    assert_eq!(r.item.status, Status::Provisional);
    assert!(p.index().contains("[?]"));
    assert!(p.index().contains("Noticed a one-directional check"));
}

#[test]
fn confirming_a_provisional_item_promotes_it_to_open() {
    let p = project();
    let a = add(&p, provisional("Tighten the retry path")).expect("add");
    assert_eq!(a.item.status, Status::Provisional);
    assert_eq!(park(&p, "Tighten the retry path").item.status, Status::Open);
}

#[test]
fn a_provisional_re_add_never_downgrades_an_open_item() {
    let p = project();
    assert_eq!(
        park(&p, "Add an integration test").item.status,
        Status::Open
    );
    let b = add(&p, provisional("Add an integration test")).expect("add");
    assert_eq!(b.item.status, Status::Open);
}

#[test]
fn keep_promotes_a_provisional_item() {
    let p = project();
    let id = add(&p, provisional("Maybe cache this"))
        .expect("add")
        .item
        .id;
    let item = set_backlog_status(p.dir(), &id, Status::Open, None, None).expect("keep");
    assert_eq!(item.status, Status::Open);
}

/// The rail filled with plain files: the original adds them one by one.
fn fill_the_rail(p: &Project, prefix: &str) {
    for i in 0..MAX_OPEN_ITEMS {
        p.write(
            &format!(".marvin/backlog/{prefix}-{i}.md"),
            &format!("---\nid: {prefix}-{i}\ntitle: {prefix} {i}\nstatus: open\n---\n\nx\n"),
        );
    }
}

#[test]
fn provisional_capture_bypasses_the_open_count_rail() {
    let p = project();
    fill_the_rail(&p, "open-item");
    assert!(add(&p, input("confirmed overflow")).is_err());
    let prov = add(&p, provisional("noticed past the cap")).expect("captured");
    assert_eq!(prov.item.status, Status::Provisional);
}

#[test]
fn rejects_an_over_length_title() {
    let p = project();
    assert!(add(&p, input(&"x".repeat(MAX_TITLE_CHARS + 1))).is_err());
}

#[test]
fn rejects_an_over_length_body() {
    let p = project();
    let r = add(
        &p,
        AddInput {
            body: Some("y".repeat(MAX_BODY_CHARS + 1)),
            ..input("ok")
        },
    );
    assert!(r.is_err());
}

#[test]
fn rejects_new_items_past_the_open_count_rail() {
    let p = project();
    fill_the_rail(&p, "item-number");
    assert!(add(&p, input("one too many")).is_err());
}

#[test]
fn accepts_an_actionable_follow_up() {
    assert!(classify_backlog_text("Add a retry-path integration test", "").is_ok());
}

#[test]
fn rejects_verification_and_commit_status() {
    assert!(classify_backlog_text("tsc clean and vitest 1420/1420 passing", "").is_err());
    assert!(classify_backlog_text("changes not pushed yet", "").is_err());
}

#[test]
fn rejects_a_decision() {
    assert!(classify_backlog_text("We decided to use SSE over polling", "").is_err());
}

fn item(id: Option<&str>, title: &str, body: &str, status: Status) -> BacklogItem {
    let slug: String = title
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .collect::<Vec<_>>()
        .join("-");
    BacklogItem {
        id: id.map_or(slug, str::to_string),
        title: title.into(),
        body: body.into(),
        status,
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
        created: "2026-08-06T00:00:00.000Z".into(),
        updated: "2026-08-06T00:00:00.000Z".into(),
    }
}

fn titled(title: &str) -> BacklogItem {
    item(None, title, "", Status::Open)
}

fn score(a: &str, b: &str) -> f64 {
    backlog_similarity(&titled(a), &titled(b))
}

#[test]
fn scores_a_reworded_duplicate_as_related() {
    assert!(
        score(
            "Fix the file-tree outline crash on refresh",
            "Stop the outline crashing when the tree refreshes"
        ) >= 0.5
    );
}

#[test]
fn scores_unrelated_work_as_unrelated() {
    assert!(
        score(
            "Fix the file-tree outline crash on refresh",
            "Add a retry path to the cost tracker upload"
        ) < 0.5
    );
}

#[test]
fn a_shared_file_path_is_strong_but_not_sufficient_evidence() {
    let open = |t: &str, b: &str| item(None, t, b, Status::Open);
    let shared = open("Widen the sidebar indent", "In FileTreeView.swift");
    let other = open("Cache git badges per turn", "See FileTreeView.swift:412");
    assert!(backlog_similarity(&shared, &other) < 0.5);
    let closer = open("Cache the sidebar indent guides", "FileTreeView.swift");
    assert!(backlog_similarity(&shared, &closer) >= 0.5);
}

const SECDEF_A: &str = "Audit SECURITY DEFINER functions in public now owned by BYPASSRLS webstore_migrate post-ADR-0901 transfer";
const SECDEF_B: &str = "SECURITY DEFINER function ownership escalated webstore_app to webstore_migrate on V202601011000 routine transfer";

#[test]
fn catches_a_duplicate_past_the_slug_cutoff() {
    assert!(score(SECDEF_A, SECDEF_B) >= NEAR_DUPLICATE_SCORE);
}

#[test]
fn one_common_role_name_is_not_enough() {
    assert!(
        score(
            "Decide internal_audit DML posture: existing tables full DML to webstore_app vs ADP SELECT,INSERT tamper-evidence posture",
            "Verify MAINTAIN grant to webstore_app on wholesaler_portfolio_summary does not reverse V202601021400 matview hardening"
        ) < NEAR_DUPLICATE_SCORE
    );
}

#[test]
fn keeps_unrelated_items_from_the_same_session_far_apart() {
    assert!(
        score(
            "prod-backup-dump.sh fails on wholesaler_grants - FORCE RLS blocks webstore_app pg_dump",
            "Extend RolePermissionsIT to guard against per-table-vs-per-grantee re-grant regressions on ownership transfer"
        ) < RELATED_MIN_SCORE
    );
}

#[test]
fn is_not_fooled_by_shared_imperative_verbs() {
    assert!(score("Fix the login redirect", "Fix the export button") < 0.5);
}

#[test]
fn ignores_version_strings_and_abbreviations_as_file_paths() {
    let a = item(
        None,
        "Bump the runtime",
        "we shipped 0.1.60, e.g. the cask",
        Status::Open,
    );
    let b = item(
        None,
        "Retune the poller",
        "was 0.1.60, e.g. every 15s",
        Status::Open,
    );
    assert!(backlog_similarity(&a, &b) < 0.5);
}

fn target() -> BacklogItem {
    item(
        Some("fix-the-outline-crash"),
        "Fix the outline crash",
        "",
        Status::Open,
    )
}

#[test]
fn related_excludes_itself_and_resolved_items() {
    let others = [
        target(),
        item(
            Some("dup-done"),
            "Fix the outline crash on refresh",
            "",
            Status::Done,
        ),
        item(
            Some("dup-dismissed"),
            "Fix the outline crash in the sidebar",
            "",
            Status::Dismissed,
        ),
    ];
    assert!(related_backlog_items(&target(), &others).is_empty());
}

#[test]
fn related_includes_provisional_and_doing_items() {
    let others = [
        item(
            Some("dup-prov"),
            "Fix the outline crash on refresh",
            "",
            Status::Provisional,
        ),
        item(
            Some("dup-doing"),
            "Fix the outline crash in the sidebar",
            "",
            Status::Doing,
        ),
    ];
    let mut ids: Vec<String> = related_backlog_items(&target(), &others)
        .into_iter()
        .map(|i| i.id)
        .collect();
    ids.sort();
    assert_eq!(ids, ["dup-doing", "dup-prov"]);
}

#[test]
fn related_caps_the_number_of_candidates() {
    let others: Vec<BacklogItem> = (0..RELATED_MAX + 4)
        .map(|n| {
            item(
                Some(&format!("dup-{n}")),
                &format!("Fix the outline crash variant {n}"),
                "",
                Status::Open,
            )
        })
        .collect();
    assert_eq!(related_backlog_items(&target(), &others).len(), RELATED_MAX);
}

fn ids(items: &[BacklogItem]) -> Vec<String> {
    items.iter().map(|i| i.id.clone()).collect()
}

#[test]
fn add_reports_a_near_duplicate_the_slug_dedup_cannot_see() {
    let p = project();
    let first = park(&p, "Fix the file-tree outline crash on refresh");
    assert!(first.related.is_empty());
    let second = park(&p, "Stop the outline crashing when the tree refreshes");
    assert!(second.duplicate_of.is_some());
    assert_eq!(second.item.id, first.item.id);
    assert!(p.item_path(&first.item.id).exists());
    assert_eq!(ids(&second.related), [first.item.id]);
}

#[test]
fn resolve_reports_still_live_siblings_without_touching_them() {
    let p = project();
    let a = park(&p, "Fix the outline crash on refresh");
    let b = park(&p, "Fix the outline crash in the sidebar");
    let (_, related) =
        resolve_backlog_item(p.dir(), &a.item.id, Status::Done, None).expect("resolve");
    assert_eq!(ids(&related), std::slice::from_ref(&b.item.id));
    let after = p.find(&b.item.id);
    assert_eq!(after.status, Status::Open);
    assert_eq!(after.updated, b.item.updated);
    assert!(p.index().contains(&b.item.title));
}

#[test]
fn reports_nothing_when_the_backlog_holds_unrelated_work() {
    let p = project();
    park(&p, "Add a retry path to the cost tracker");
    assert!(
        park(&p, "Widen the sidebar indent guides")
            .related
            .is_empty()
    );
}

#[test]
fn defaults_to_unspecified_and_round_trips() {
    let p = project();
    let a = park(&p, "Plain item");
    assert_eq!(
        (a.item.kind.as_str(), a.item.blocked),
        ("unspecified", false)
    );
    let b = add(
        &p,
        AddInput {
            kind: text("bug"),
            blocked: Some(true),
            blocked_on: text("vendor patch"),
            ..input("Classified item")
        },
    )
    .expect("add");
    let reread = p.find(&b.item.id);
    assert_eq!(
        (
            reread.kind.as_str(),
            reread.blocked,
            reread.blocked_on.as_str()
        ),
        ("bug", true, "vendor patch")
    );
}

#[test]
fn an_item_file_written_before_kind_and_blocked_still_parses() {
    let p = project();
    p.write(
        ".marvin/backlog/legacy.md",
        "---\nid: legacy\ntitle: An older item\nstatus: open\nseverity: high\nsessionId: \ncreated: 2026-01-01T00:00:00.000Z\nupdated: 2026-01-01T00:00:00.000Z\n---\n\nbody\n",
    );
    let item = p.find("legacy");
    assert_eq!(
        (item.kind.as_str(), item.blocked, item.severity),
        ("unspecified", false, Severity::High)
    );
}

#[test]
fn an_omitted_kind_on_re_add_keeps_the_classification() {
    let p = project();
    add(
        &p,
        AddInput {
            kind: text("docs"),
            ..input("Keep my kind")
        },
    )
    .expect("add");
    let b = add(
        &p,
        AddInput {
            severity: sev("high"),
            ..input("Keep my kind")
        },
    )
    .expect("add");
    assert_eq!(
        (b.item.kind.as_str(), b.item.severity),
        ("docs", Severity::High)
    );
}

fn classify(blocked_on: &str, kind: &str) -> UpdateFields {
    UpdateFields {
        kind: text(kind),
        blocked: Some(true),
        blocked_on: text(blocked_on),
        ..UpdateFields::default()
    }
}

#[test]
fn update_edits_kind_and_blocked_without_touching_status() {
    let p = project();
    let id = park(&p, "Reclassify me").item.id;
    let r = update_backlog_item(p.dir(), &id, &classify("CI", "test"), 0).expect("update");
    assert_eq!(
        (r.kind.as_str(), r.blocked, r.status),
        ("test", true, Status::Open)
    );
}

#[test]
fn a_kind_or_blocked_edit_leaves_updated_alone() {
    let p = project();
    let a = park(&p, "Do not touch my clock").item;
    let r = update_backlog_item(p.dir(), &a.id, &classify("x", "bug"), 0).expect("update");
    assert_eq!((r.kind.as_str(), r.updated), ("bug", a.updated));
}

#[test]
fn a_body_or_severity_edit_does_bump_updated() {
    let p = project();
    let a = park(&p, "Substance changed").item;
    std::thread::sleep(std::time::Duration::from_millis(5));
    let fields = UpdateFields {
        body: text("new detail"),
        ..UpdateFields::default()
    };
    let r = update_backlog_item(p.dir(), &a.id, &fields, 0).expect("update");
    assert_ne!(r.updated, a.updated);
}

#[test]
fn parses_an_empty_field_as_empty_not_as_the_next_line() {
    let p = project();
    p.write(
        ".marvin/backlog/x.md",
        "---\nid: x\ntitle: An item\nstatus: open\nseverity: low\nkind: chore\nblocked: false\nblockedOn:\nsessionId: dea26a4f-3324\ncreated: 2026-08-18T12:10:39.358Z\nupdated: 2026-08-18T12:10:39.358Z\n---\n\nbody\n",
    );
    let item = p.find("x");
    assert_eq!(
        (item.blocked_on.as_str(), item.session_id.as_str()),
        ("", "dea26a4f-3324")
    );
}

#[test]
fn repair_blanks_a_value_that_is_really_another_field() {
    assert_eq!(repair_swallowed_field("sessionId: dea26a4f-3324"), "");
    assert_eq!(
        repair_swallowed_field("sessionId: created: 2026-08-10T19:32:49.646Z"),
        ""
    );
}

#[test]
fn repair_preserves_a_legitimate_value() {
    for value in ["undecided policy", "waiting on legal: DPA signature", ""] {
        assert_eq!(repair_swallowed_field(value), value);
    }
}

#[test]
fn refuses_a_restatement_and_hands_back_the_original() {
    let p = project();
    let first = park(
        &p,
        "ADR-0902: confirm generated_at-as-issued_date proxy for SHIP_DOCUMENT",
    );
    assert!(first.created);
    let second = park(
        &p,
        "ADR-0902: confirm generated_at proxies issued_date for SHIP_DOCUMENT",
    );
    assert!(!second.created);
    assert!(second.duplicate_of.is_some());
    assert_eq!(second.item.id, first.item.id);
    assert_eq!(p.list().len(), 1);
}

#[test]
fn lets_different_work_through() {
    let p = project();
    park(&p, "Add archive_mode gauge to prod-wal-guard-metrics.sh");
    assert!(park(&p, "Provision Vault database static role webstore-app").created);
    assert_eq!(p.list().len(), 2);
}

#[test]
fn force_re_admits_a_refused_item() {
    let p = project();
    park(
        &p,
        "Verify prod .env WEBSTORE_POSTGRES_IMAGE and build-push",
    );
    let forced = add(
        &p,
        AddInput {
            force: true,
            ..input("Verify prod /opt/webstore/.env WEBSTORE_POSTGRES_IMAGE and build-push flow")
        },
    )
    .expect("add");
    assert!(forced.created);
    assert_eq!(p.list().len(), 2);
}

#[test]
fn never_blocks_an_update_to_an_existing_item() {
    let p = project();
    let with = |s: &str| AddInput {
        severity: sev(s),
        ..input("Fix the flaky retention IT")
    };
    let a = add(&p, with("low")).expect("add");
    let b = add(&p, with("high")).expect("add");
    assert!(b.duplicate_of.is_none());
    assert_eq!((b.item.severity, b.item.id), (Severity::High, a.item.id));
}

fn claim(session: &str, branch: Option<&str>) -> Claim {
    Claim {
        session_id: session.into(),
        branch: branch.map(str::to_string),
    }
}

fn holder_of(item: &BacklogItem) -> Option<String> {
    describe_claim(&item.claimed_by, &item.claimed_branch)
}

#[test]
fn claims_with_a_holder_and_refuses_a_second_claimant() {
    let p = project();
    let id = add(
        &p,
        AddInput {
            severity: sev("high"),
            ..input("Fix the advisory lock autocommit in the reverify job")
        },
    )
    .expect("add")
    .item
    .id;
    let take = |c: &Claim| claim_backlog_item(p.dir(), &id, c, &marvin_base::js::now_iso());
    let (_, already) = take(&claim("sess-a", Some("marvin/tab/fix-the-lock"))).expect("claim");
    assert!(!already);
    let held = list_backlog(p.dir(), Some("doing")).remove(0);
    assert_eq!(
        (
            held.id.as_str(),
            held.claimed_by.as_str(),
            held.claimed_branch.as_str()
        ),
        (id.as_str(), "sess-a", "marvin/tab/fix-the-lock")
    );
    assert_eq!(holder_of(&held).as_deref(), Some("tab: fix-the-lock"));
    assert!(p.index().contains("\u{b7} tab: fix-the-lock"));
    let second = take(&claim("sess-b", None));
    assert!(
        matches!(second, Err(ClaimRefusal::Held { ref holder, .. }) if holder == "tab: fix-the-lock")
    );
    assert!(take(&claim("sess-a", None)).expect("again").1);
    let (done, _) = resolve_backlog_item(p.dir(), &id, Status::Done, None).expect("resolve");
    assert_eq!((done.claimed_by.as_str(), done.status), ("", Status::Done));
    assert!(take(&claim("sess-b", None)).is_err());
    assert!(!p.index().contains("fix-the-lock"));
}

#[test]
fn a_near_duplicate_of_a_held_item_names_the_holder() {
    let p = project();
    let title =
        "CacheWarmupRefreshJob runScheduled self-invokes transactional run without a transaction";
    let id = add(
        &p,
        AddInput {
            severity: sev("high"),
            ..input(title)
        },
    )
    .expect("add")
    .item
    .id;
    let session = "1a2b3c4d-0000-4000-8000-000000000001";
    claim_backlog_item(
        p.dir(),
        &id,
        &claim(session, None),
        &marvin_base::js::now_iso(),
    )
    .expect("claim");
    assert_eq!(holder_of(&p.list()[0]).as_deref(), Some("session 1a2b3c4d"));
    assert_eq!(
        note_claim_branch(p.dir(), session, "marvin/tab/fix-cache-warmup"),
        1
    );
    assert_eq!(
        holder_of(&p.list()[0]).as_deref(),
        Some("tab: fix-cache-warmup")
    );
    for wording in [title.to_string(), format!("Fix: {title}")] {
        let again = add(
            &p,
            AddInput {
                severity: sev("high"),
                session_id: text("other-tab"),
                ..input(&wording)
            },
        )
        .expect("add");
        assert!(!again.created);
        assert_eq!(again.duplicate_of.as_deref(), Some(id.as_str()));
        assert_eq!(
            again.duplicate_held_by.as_deref(),
            Some("tab: fix-cache-warmup")
        );
    }
    assert_eq!(p.list().len(), 1);
}

#[test]
fn doing_with_a_claim_records_the_holder_and_any_other_status_clears_it() {
    let p = project();
    let id = park(&p, "Sweep every advisory lock call site for the same bug")
        .item
        .id;
    let c = claim("s1", Some("marvin/tab/sweep"));
    let doing = set_backlog_status(p.dir(), &id, Status::Doing, None, Some(&c)).expect("doing");
    assert_eq!(doing.claimed_by, "s1");
    let raw = read(&p.item_path(&id));
    assert!(raw.contains("claimedBy: s1\nclaimedBranch: marvin/tab/sweep\nclaimedAt: "));
    let listed = p.list().remove(0);
    assert_eq!(
        (listed.claimed_by.as_str(), listed.claimed_branch.as_str()),
        ("s1", "marvin/tab/sweep")
    );
    let back = set_backlog_status(p.dir(), &id, Status::Open, None, None).expect("open");
    assert_eq!(
        (back.claimed_by.as_str(), back.claimed_at.as_str()),
        ("", "")
    );
    assert!(!read(&p.item_path(&id)).contains("claimedBy"));
}
