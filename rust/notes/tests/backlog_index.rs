//! `backlog-index.test.ts`, case by case.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::SystemTime;

use common::*;
use marvin_notes::backlog::index::{CLOSED_INDEX_FILE, parse_closed_index, serialize_closed_index};
use marvin_notes::backlog::*;

fn backlog_dir(p: &Project) -> PathBuf {
    p.dir().join(".marvin/backlog")
}
fn idx_path(p: &Project) -> PathBuf {
    p.dir().join(".marvin").join(CLOSED_INDEX_FILE)
}
fn mtime(path: &std::path::Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .expect("mtime")
}

fn legacy_file(id: &str, status: &str, severity: &str, updated: &str, title: &str) -> String {
    format!(
        "---\nid: {id}\ntitle: {title}\nstatus: {status}\nseverity: {severity}\nkind: bug\n\
         blocked: false\nblockedOn: \nsessionId: s\ncreated: 2026-11-01T00:00:00.000Z\nupdated: {updated}\n---\n\nbody of {id}\n"
    )
}

const UPDATED: &str = "2026-11-02T00:00:00.000Z";

fn seed_legacy(p: &Project, open: usize, done: usize, dismissed: usize) {
    let write = |id: &str, content: String| p.write(&format!(".marvin/backlog/{id}.md"), &content);
    for i in 0..open {
        let id = format!("open-{i}");
        let status = if i % 5 == 0 { "doing" } else { "open" };
        let severity = if i % 2 == 1 { "med" } else { "hi" };
        write(&id, legacy_file(&id, status, severity, UPDATED, &id));
    }
    for i in 0..done {
        let id = format!("done-{i}");
        let updated = format!("2026-11-{:02}T00:00:00.000Z", 10 + i);
        write(&id, legacy_file(&id, "done", "med", &updated, &id));
    }
    for i in 0..dismissed {
        let id = format!("dismissed-{i}");
        write(&id, legacy_file(&id, "dismissed", "med", UPDATED, &id));
    }
}

fn ids(items: &[BacklogItem]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

fn resolved_page(p: &Project, status: Option<Status>, limit: f64, offset: f64) -> ResolvedPage {
    list_resolved(p.dir(), status, Some(limit), Some(offset))
}

fn serialized(text: &str) -> String {
    serialize_closed_index(&parse_closed_index(text))
}

#[test]
fn reading_a_legacy_store_builds_the_index_and_touches_no_item_file() {
    let p = project();
    seed_legacy(&p, 6, 4, 3);
    let before: BTreeMap<PathBuf, (String, SystemTime)> = std::fs::read_dir(backlog_dir(&p))
        .expect("dir")
        .map(|e| {
            let path = e.expect("entry").path();
            (path.clone(), (read(&path), mtime(&path)))
        })
        .collect();
    let open = p.list();
    assert_eq!(open.len(), 6);
    assert!(open.iter().all(|i| !i.status.is_resolved()));
    assert_eq!(closed_counts(p.dir()), (4, 3));
    assert!(!backlog_dir(&p).join("archive").exists());
    for (path, (text, at)) in before {
        assert_eq!(read(&path), text);
        assert_eq!(mtime(&path), at);
    }
    let mut severities: Vec<&str> = open.iter().map(|i| i.severity.as_str()).collect();
    severities.sort();
    assert_eq!(
        severities,
        ["high", "high", "high", "medium", "medium", "medium"]
    );
}

#[test]
fn the_index_is_one_line_per_closed_item_newest_first_and_stable() {
    let p = project();
    seed_legacy(&p, 1, 4, 0);
    p.list();
    let first = read(&idx_path(&p));
    let at = mtime(&idx_path(&p));
    let listed: Vec<&str> = first
        .split('\n')
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(1))
        .collect();
    assert_eq!(listed, ["done-3", "done-2", "done-1", "done-0"]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    p.list();
    closed_counts(p.dir());
    assert_eq!(read(&idx_path(&p)), first);
    assert_eq!(mtime(&idx_path(&p)), at);
    assert_eq!(serialized(&first), first);
}

#[test]
fn resolving_moves_the_line_to_the_closed_index_and_reopening_takes_it_back() {
    let p = project();
    let id = park(&p, "Move me around").item.id;
    p.list();
    resolve_backlog_item(p.dir(), &id, Status::Dismissed, None).expect("dismiss");
    assert!(backlog_dir(&p).join("move-me-around.md").exists());
    assert!(read(&idx_path(&p)).contains("dismissed\tmove-me-around\t"));
    assert!(p.list().is_empty());
    assert_eq!(closed_counts(p.dir()), (0, 1));
    set_backlog_status(p.dir(), &id, Status::Done, None, None).expect("done");
    assert_eq!(closed_counts(p.dir()), (1, 0));
    let back = set_backlog_status(p.dir(), &id, Status::Open, None, None).expect("open");
    assert!(!back.reopened_at.is_empty());
    assert!(!read(&idx_path(&p)).contains("move-me-around"));
    assert_eq!(ids(&p.list()), ["move-me-around"]);
}

#[test]
fn a_missing_stale_or_wrong_index_is_rebuilt_from_the_files() {
    let p = project();
    seed_legacy(&p, 2, 3, 1);
    p.list();
    p.write(
        ".marvin/backlog/done-1.md",
        &legacy_file(
            "done-1",
            "open",
            "med",
            UPDATED,
            "reopened by hand with a longer title",
        ),
    );
    assert!(ids(&p.list()).contains(&"done-1"));
    assert_eq!(closed_counts(p.dir()), (2, 1));
    std::fs::remove_file(backlog_dir(&p).join("done-0.md")).expect("rm");
    assert_eq!(closed_counts(p.dir()), (1, 1));
    std::fs::remove_file(idx_path(&p)).expect("rm");
    assert_eq!(closed_counts(p.dir()), (1, 1));
    assert!(idx_path(&p).exists());
    std::fs::write(idx_path(&p), "not an index\n\u{0}\tx\n").expect("garble");
    assert_eq!(closed_counts(p.dir()), (1, 1));
}

#[test]
fn a_line_whose_file_changed_size_is_not_trusted() {
    let p = project();
    seed_legacy(&p, 0, 2, 0);
    p.list();
    let idx: Vec<String> = read(&idx_path(&p))
        .split('\n')
        .map(|line| {
            let mut columns: Vec<&str> = line.split('\t').collect();
            if columns.len() > 4 && columns[1] == "done-0" {
                columns[4] = "999999";
            }
            columns.join("\t")
        })
        .collect();
    std::fs::write(idx_path(&p), idx.join("\n")).expect("write");
    let page = list_resolved(p.dir(), None, None, None);
    let mut listed = ids(&page.items);
    listed.sort();
    assert_eq!(listed, ["done-0", "done-1"]);
    assert!(!read(&idx_path(&p)).contains("999999"));
}

#[test]
fn concurrent_scans_cannot_tear_the_index() {
    let p = project();
    seed_legacy(&p, 2, 40, 10);
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| resolved_page(&p, None, 5.0, 0.0));
        }
    });
    let text = read(&idx_path(&p));
    assert_eq!(parse_closed_index(&text).len(), 50);
    assert_eq!(serialized(&text), text);
    let stray: Vec<String> = marvin_base::fsx::read_dir_names(&p.dir().join(".marvin"))
        .expect("dir")
        .into_iter()
        .filter(|f| f.ends_with(".tmp"))
        .collect();
    assert!(stray.is_empty(), "{stray:?}");
}

#[test]
fn a_symlinked_item_is_not_an_item() {
    let p = project();
    seed_legacy(&p, 1, 0, 0);
    std::os::unix::fs::symlink("/etc/hosts", backlog_dir(&p).join("linked.md")).expect("link");
    assert_eq!(ids(&p.list()), ["open-0"]);
}

#[test]
fn pages_closed_items_newest_first_with_the_total() {
    let p = project();
    seed_legacy(&p, 0, 7, 0);
    let first = resolved_page(&p, None, 3.0, 0.0);
    assert_eq!(ids(&first.items), ["done-6", "done-5", "done-4"]);
    assert_eq!((first.total, first.has_more, first.offset), (7, true, 0.0));
    let last = resolved_page(&p, None, 3.0, 6.0);
    assert_eq!(ids(&last.items), ["done-0"]);
    assert!(!last.has_more);
}

#[test]
fn filters_by_status_without_losing_the_page() {
    let p = project();
    seed_legacy(&p, 0, 3, 4);
    let page = list_resolved(p.dir(), Some(Status::Dismissed), Some(2.0), None);
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|i| i.status == Status::Dismissed));
    assert_eq!((page.total, page.has_more), (4, true));
}

#[test]
fn the_overview_counts_the_closed_items() {
    let p = project();
    seed_legacy(&p, 3, 5, 2);
    let o = backlog_overview(p.dir());
    assert_eq!(o.open.len(), 3);
    let counts = o.counts.to_json();
    for (key, want) in [
        ("open", 2),
        ("doing", 1),
        ("done", 5),
        ("dismissed", 2),
        ("active", 3),
    ] {
        assert_eq!(counts[key], want, "{key}");
    }
    assert_eq!((o.done, o.dismissed), (5, 2));
    assert_eq!(list_backlog(p.dir(), Some("all")).len(), 10);
}

#[test]
fn the_open_index_names_the_closed_count_and_compact_fields() {
    let p = project();
    seed_legacy(&p, 0, 2, 0);
    add(
        &p,
        AddInput {
            release: text("v3.2"),
            waits_on: text("owner"),
            ..input("Compact fields")
        },
    )
    .expect("add");
    let index = p.index();
    assert!(index.contains("2 closed items are not listed here"));
    assert!(index.contains("v3.2 \u{b7} waits on owner"));
    assert_eq!(
        index.split('\n').filter(|l| l.starts_with("- [")).count(),
        1
    );
}

#[test]
fn severity_folds_every_spelling_and_unknown_reads_as_medium() {
    for (raw, want) in [
        ("med", "medium"),
        ("medium", "medium"),
        ("MED", "medium"),
        ("hi", "high"),
        ("high", "high"),
        ("lo", "low"),
        ("low", "low"),
        ("", "medium"),
        ("whatever", "medium"),
    ] {
        assert_eq!(normalize_severity(raw).as_str(), want, "{raw}");
    }
    assert!(lenient_severity("whatever").is_none());
    assert_eq!(Severity::Medium.legacy(), "med");
}

#[test]
fn severity_is_written_only_as_low_medium_high() {
    assert_eq!(parse_severity(&"medium".into()), Ok(Severity::Medium));
    let bad = parse_severity(&"med".into()).expect_err("legacy");
    assert!(bad.contains("low, medium, high"), "{bad}");
    assert!(bad.contains("did you mean \"medium\""), "{bad}");
    assert!(parse_severity(&"urgent-ish".into()).is_err());
}

#[test]
fn the_store_refuses_an_invalid_severity_and_writes_nothing() {
    let p = project();
    let res = add(
        &p,
        AddInput {
            severity: sev("med"),
            ..input("Bad severity")
        },
    );
    assert!(res.is_err());
    assert!(!backlog_dir(&p).join("bad-severity.md").exists());
    let id = add(
        &p,
        AddInput {
            severity: sev("high"),
            ..input("Good severity")
        },
    )
    .expect("add")
    .item
    .id;
    let fields = UpdateFields {
        severity: sev("hi"),
        ..UpdateFields::default()
    };
    assert!(update_backlog_item(p.dir(), &id, &fields, 0).is_err());
    assert_eq!(
        get_backlog_item(p.dir(), &id).map(|i| i.severity),
        Some(Severity::High)
    );
}

fn note(n: &str) -> UpdateFields {
    UpdateFields {
        note: text(n),
        ..UpdateFields::default()
    }
}

#[test]
fn an_older_file_is_rewritten_only_when_its_item_is_written() {
    let p = project();
    seed_legacy(&p, 2, 0, 0);
    let path = backlog_dir(&p).join("open-1.md");
    let before = read(&path);
    assert_eq!(p.find("open-1").severity, Severity::Medium);
    assert_eq!(read(&path), before);
    update_backlog_item(p.dir(), "open-1", &note("touched"), 0).expect("note");
    let after = read(&path);
    assert!(after.lines().any(|l| l == "severity: medium"));
    assert!(!after.lines().any(|l| l.starts_with("priority:")));
    assert!(read(&backlog_dir(&p).join("open-0.md")).contains("severity: hi"));
}

#[test]
fn type_writes_kind_and_waits_on_writes_blocked_on() {
    let p = project();
    let a = add(
        &p,
        AddInput {
            r#type: text("debt"),
            waits_on: text("the owner"),
            release: text("v3.2"),
            origin: text("review-x"),
            ..input("Alias round")
        },
    )
    .expect("add")
    .item;
    assert_eq!(
        (
            a.kind.as_str(),
            a.blocked,
            a.blocked_on.as_str(),
            a.release.as_str(),
            a.origin.as_str()
        ),
        ("chore", true, "the owner", "v3.2", "review-x")
    );
    let file = read(&backlog_dir(&p).join("alias-round.md"));
    assert!(
        !file
            .lines()
            .any(|l| l.starts_with("type:") || l.starts_with("waitsOn:"))
    );
    assert!(file.lines().any(|l| l == "kind: chore"));
    assert!(file.lines().any(|l| l == "blockedOn: the owner"));
    let idea = add(
        &p,
        AddInput {
            r#type: text("idea"),
            ..input("Idea alias")
        },
    )
    .expect("add");
    assert_eq!(idea.item.kind, "feature");
    let explicit = add(
        &p,
        AddInput {
            r#type: text("bug"),
            kind: text("docs"),
            ..input("Kind wins")
        },
    )
    .expect("add");
    assert_eq!(explicit.item.kind, "docs");
}

#[test]
fn update_takes_the_aliases_keeps_omitted_fields_and_refuses_an_unknown_type() {
    let p = project();
    add(
        &p,
        AddInput {
            release: text("v1"),
            ..input("Update by alias")
        },
    )
    .expect("add");
    let update = |f: UpdateFields| update_backlog_item(p.dir(), "update-by-alias", &f, 0);
    let upd = update(UpdateFields {
        r#type: text("bug"),
        waits_on: text("reviewer"),
        ..UpdateFields::default()
    })
    .expect("update");
    assert_eq!(
        (
            upd.kind.as_str(),
            upd.blocked,
            upd.blocked_on.as_str(),
            upd.release.as_str()
        ),
        ("bug", true, "reviewer", "v1")
    );
    let cleared = update(UpdateFields {
        waits_on: text(""),
        blocked: Some(false),
        ..UpdateFields::default()
    })
    .expect("clear");
    assert_eq!((cleared.blocked_on.as_str(), cleared.blocked), ("", false));
    assert!(
        update(UpdateFields {
            r#type: text("epic"),
            ..UpdateFields::default()
        })
        .is_err()
    );
    assert!(
        add(
            &p,
            AddInput {
                r#type: text("epic"),
                ..input("Bad type")
            }
        )
        .is_err()
    );
}

#[test]
fn release_and_origin_refuse_an_over_long_line_and_a_body_lookalike_is_not_a_field() {
    let p = project();
    let long = add(
        &p,
        AddInput {
            release: Some("x".repeat(60)),
            ..input("Long release")
        },
    );
    assert!(long.is_err());
    assert!(!backlog_dir(&p).join("long-release.md").exists());
    let a = add(
        &p,
        AddInput {
            body: text("release: v9\norigin: nowhere"),
            ..input("Body lookalike")
        },
    )
    .expect("add");
    assert_eq!(a.item.release, "");
}

fn full_item(p: &Project) -> String {
    let a = park(p, "Long running stage item").item;
    let notes: Vec<String> = (0..20)
        .map(|i| {
            format!(
                "> note 2026-11-0{} \u{2014} {}",
                (i % 9) + 1,
                "progress ".repeat(23)
            )
        })
        .collect();
    let notes = marvin_base::js::slice_to(&notes.join("\n"), MAX_NOTES_CHARS - 50);
    let fields = UpdateFields {
        body: Some(format!("{}\n\n{notes}", a.body)),
        ..UpdateFields::default()
    };
    update_backlog_item(p.dir(), &a.id, &fields, 0).expect("fill");
    a.id
}

#[test]
fn a_note_that_does_not_fit_names_relates_to_and_writes_nothing() {
    let p = project();
    let id = full_item(&p);
    let path = backlog_dir(&p).join(format!("{id}.md"));
    let before = read(&path);
    let res = update_backlog_item(p.dir(), &id, &note(&"x".repeat(200)), 0).expect_err("full");
    assert!(res.message().contains(&format!("relatesTo: \"{id}\"")));
    assert!(res.message().contains("Nothing was written"));
    assert_eq!(read(&path), before);
    let resolve =
        resolve_backlog_item(p.dir(), &id, Status::Done, Some(&"y".repeat(200))).expect_err("full");
    assert!(resolve.message().contains("relatesTo"));
}

#[test]
fn a_follow_up_is_filed_with_relates_to() {
    let p = project();
    let id = full_item(&p);
    let relates = |title: &str, to: &str| {
        add(
            &p,
            AddInput {
                relates_to: text(to),
                ..input(title)
            },
        )
    };
    let next = relates("Second half of the stage item", &id).expect("add");
    assert_eq!(next.item.relates_to, id);
    assert_eq!(
        get_backlog_item(p.dir(), "second-half-of-the-stage-item").map(|i| i.relates_to),
        Some(id.clone())
    );
    let bad = relates("Points nowhere", "no-such-item").expect_err("unknown");
    assert!(bad.message().contains("not a backlog item"));
    resolve_backlog_item(p.dir(), &id, Status::Done, None).expect("done");
    assert!(relates("Third part, after the first closed", &id).is_ok());
}

fn git(p: &Project, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(p.dir())
        .env("HOME", p.dir())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_tracked_store_keeps_git_status_clean() {
    let p = project();
    seed_legacy(&p, 8, 30, 6);
    git(&p, &["init", "-q", "-b", "main"]);
    git(&p, &["config", "commit.gpgsign", "false"]);
    park(&p, "Seed the open index");
    git(&p, &["add", "-A"]);
    git(&p, &["commit", "-qm", "tracked store"]);
    assert_eq!(git(&p, &["status", "--porcelain"]), "");
    let _ = std::fs::remove_file(idx_path(&p));
    assert_eq!(closed_counts(p.dir()), (30, 6));
    assert!(idx_path(&p).exists());
    assert_eq!(git(&p, &["status", "--porcelain"]), "");
    assert!(
        git(&p, &["status", "--porcelain", "--ignored"])
            .contains(&format!("!! .marvin/{CLOSED_INDEX_FILE}"))
    );
    park(&p, "A brand new follow up");
    resolve_backlog_item(p.dir(), "open-2", Status::Done, None).expect("done");
    let paths = |out: String| {
        let mut list: Vec<String> = out
            .split('\n')
            .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
            .collect();
        list.sort();
        list
    };
    assert_eq!(
        paths(git(&p, &["status", "--porcelain"])),
        [
            ".marvin/backlog.md",
            ".marvin/backlog/a-brand-new-follow-up.md",
            ".marvin/backlog/open-2.md"
        ]
    );
    let untracked: Vec<String> = git(&p, &["status", "--porcelain", "--untracked-files=all"])
        .split('\n')
        .filter(|l| l.starts_with("??"))
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_string))
        .collect();
    assert_eq!(untracked, [".marvin/backlog/a-brand-new-follow-up.md"]);
}

#[test]
fn listing_closed_items_keeps_the_pages_after_one_that_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp");
    let store = dir.path().join(".marvin/backlog");
    std::fs::create_dir_all(&store).expect("dirs");
    // Newest first: items 500 down to 1 fill the first page.
    for i in 0..=500 {
        let text = format!(
            "---\ntitle: d {i}\nstatus: done\nupdated: 2026-01-01T00:{:02}:{:02}.000Z\n---\n",
            i / 60,
            i % 60
        );
        std::fs::write(store.join(format!("d-{i}.md")), text).expect("write");
    }
    marvin_notes::backlog::closed_counts(dir.path());
    for i in 1..=500 {
        let none = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(store.join(format!("d-{i}.md")), none).expect("mode");
    }
    let listed = marvin_notes::backlog::list_backlog(dir.path(), Some("done"));
    let ids: Vec<&str> = listed.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["d-0"]);
}
