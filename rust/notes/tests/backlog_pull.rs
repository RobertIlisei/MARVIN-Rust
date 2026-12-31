//! What the runtime's pull writes on an item, and what a pulled tab may say
//! about it (ADR-0139).

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::paths::DataDir;
use marvin_claude::ToolResult;
use marvin_notes::backlog::{
    self, AddInput, BacklogItem, Claim, Status, UpdateFields, claim_for_pull, get_backlog_item,
    release_pull, show_ready,
};
use marvin_notes::tools::ToolSet;
use marvin_notes::tools::backlog::BacklogTools;
use serde_json::{Value, json};

const NOW: &str = "2026-05-01T10:00:00.000Z";

fn add(p: &Project, title: &str) -> String {
    let input = AddInput {
        title: title.into(),
        body: Some("Something to do.".into()),
        ..AddInput::default()
    };
    backlog::add_backlog_item(p.dir(), &input).unwrap().item.id
}

fn item(p: &Project, id: &str) -> BacklogItem {
    get_backlog_item(p.dir(), id).unwrap()
}

fn tab(p: &Project, session: &str, pulled: Option<&str>) -> BacklogTools {
    BacklogTools {
        cwd: p.dir().to_path_buf(),
        data: DataDir(p.dir().join("data")),
        marvin_session_id: Some(session.into()),
        branch: None,
        project_id: None,
        tabs: None,
        pulled: pulled.map(str::to_string),
    }
}

fn call(t: &BacklogTools, tool: &str, args: Value) -> (bool, String) {
    let r: ToolResult = t.call(tool, &args);
    let text = r
        .content
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    (r.is_error, text)
}

#[test]
fn a_pull_is_written_on_the_item_and_taken_back() {
    let p = project();
    let id = add(&p, "Repair the counter");
    show_ready(p.dir(), &id, true, "groomed").unwrap();
    assert!(item(&p, &id).ready);
    assert_eq!(item(&p, &id).to_json()["readyReason"], "groomed");

    let held = claim_for_pull(p.dir(), &id, "s1", "l1", NOW).unwrap();
    assert_eq!(held.status, Status::Doing);
    let read = item(&p, &id);
    assert_eq!(
        [&read.claimed_by, &read.claimed_via, &read.claimed_ledger],
        ["s1", "pull", "l1"]
    );
    assert!(!read.ready);
    // The same tab again, and another one.
    claim_for_pull(p.dir(), &id, "s1", "l2", NOW).unwrap();
    assert_eq!(item(&p, &id).claimed_ledger, "l1");
    assert!(claim_for_pull(p.dir(), &id, "s2", "l3", NOW).is_err());

    assert!(!release_pull(p.dir(), &id, "s2", None, 0).unwrap());
    assert!(release_pull(p.dir(), &id, "s1", Some("its tab was closed unmerged"), 0).unwrap());
    let read = item(&p, &id);
    assert_eq!(read.status, Status::Open);
    assert!(!read.ready && read.claimed_by.is_empty() && read.claimed_via.is_empty());
    assert!(
        read.body
            .contains("> note 1970-01-01 \u{2014} its tab was closed unmerged")
    );
}

#[test]
fn an_item_written_to_is_not_ready_any_more() {
    let p = project();
    let id = add(&p, "Repair the counter");
    let mark = || show_ready(p.dir(), &id, true, "groomed").unwrap();
    mark();
    let fields = UpdateFields {
        body: Some("Something else.".into()),
        ..UpdateFields::default()
    };
    backlog::update_backlog_item(p.dir(), &id, &fields, 0).unwrap();
    assert!(!item(&p, &id).ready);
    mark();
    backlog::append_backlog_note(p.dir(), &id, "a word").unwrap();
    assert!(!item(&p, &id).ready);
    mark();
    add(&p, "Repair the counter");
    assert!(!item(&p, &id).ready);
    mark();
    let claim = Claim {
        session_id: "s9".into(),
        branch: None,
    };
    backlog::claim_backlog_item(p.dir(), &id, &claim, NOW).unwrap();
    assert!(!item(&p, &id).ready);
    assert!(show_ready(p.dir(), &id, true, "held").is_err());
}

#[test]
fn a_tab_has_no_way_to_mark_an_item_ready() {
    let p = project();
    let id = add(&p, "Repair the counter");
    let t = tab(&p, "s1", None);
    call(
        &t,
        "backlog_update",
        json!({"id": id, "body": "x", "ready": true}),
    );
    call(
        &t,
        "backlog_add",
        json!({"title": "Repair the counter", "ready": true, "kind": "bug"}),
    );
    assert!(!item(&p, &id).ready);
}

#[test]
fn a_pulled_tab_takes_no_other_item_and_closes_none() {
    let p = project();
    let (own, other) = (
        add(&p, "Repair the counter"),
        add(&p, "Paint the old fence"),
    );
    claim_for_pull(p.dir(), &own, "s1", "l1", NOW).unwrap();
    let t = tab(&p, "s1", Some(&own));

    let (refused, said) = call(&t, "backlog_claim", json!({"id": other}));
    assert!(refused && said.contains("ADR-0139"), "{said}");
    assert_eq!(item(&p, &other).status, Status::Open);
    assert!(!call(&t, "backlog_claim", json!({"id": own})).0);

    let (refused, said) = call(
        &t,
        "backlog_resolve",
        json!({"id": own, "resolution": "done", "note": "all of it"}),
    );
    assert!(!refused && said.contains("proposal"), "{said}");
    let read = item(&p, &own);
    assert_eq!(read.status, Status::Doing);
    assert!(read.proposed.starts_with("done ") && read.proposed.ends_with(": all of it"));
    for (id, resolution) in [(&other, "done"), (&other, "keep"), (&own, "keep")] {
        assert!(
            call(
                &t,
                "backlog_resolve",
                json!({"id": id, "resolution": resolution})
            )
            .0
        );
    }
    assert_eq!(item(&p, &own).status, Status::Doing);
    assert_eq!(item(&p, &other).status, Status::Open);

    // What it noted down itself: kept, or proposed when it repaired it.
    let notes = |title: &str| {
        let (_, said) = call(
            &t,
            "backlog_add",
            json!({"title": title, "body": "beside the counter", "kind": "bug", "provisional": true}),
        );
        said.split('`').nth(1).unwrap().to_string()
    };
    let (kept, mended) = (notes("The bell rings twice"), notes("The lamp stays on"));
    for (id, resolution, status) in [
        (&kept, "keep", Status::Open),
        (&mended, "done", Status::Provisional),
    ] {
        let args = json!({"id": id, "resolution": resolution, "note": "seen beside the work"});
        let (refused, said) = call(&t, "backlog_resolve", args);
        assert!(!refused, "{said}");
        assert_eq!(item(&p, id).status, status, "{said}");
    }
    assert!(item(&p, &mended).proposed.starts_with("done "));
    let args = json!({"id": kept, "resolution": "dismissed"});
    assert!(call(&t, "backlog_resolve", args).0, "it is decided about");

    // The user's or the supervisor's word closes it.
    backlog::resolve_backlog_item(p.dir(), &own, Status::Done, None).unwrap();
    assert!(item(&p, &own).proposed.is_empty());
}
