//! `backlog-mcp.test.ts`, case by case. Arguments go through the same check
//! the server runs, then the handler.

mod common;

use common::*;
use marvin_base::paths::DataDir;
use marvin_claude::ToolResult;
use marvin_notes::backlog::{self, Severity, Status};
use marvin_notes::tools::ToolSet;
use marvin_notes::tools::backlog::BacklogTools;
use serde_json::{Value, json};

const LISTING: &str = include_str!("../src/tools/backlog.json");

struct Harness {
    p: Project,
    tools: BacklogTools,
    _data: tempfile::TempDir,
}

fn harness() -> Harness {
    let (p, data) = (project(), tempfile::tempdir().expect("temp"));
    let tools = BacklogTools {
        cwd: p.dir().to_path_buf(),
        data: DataDir(data.path().to_path_buf()),
        marvin_session_id: Some("sess-1".into()),
        branch: None,
        project_id: None,
        tabs: None,
        pulled: None,
    };
    Harness {
        p,
        tools,
        _data: data,
    }
}

fn text_of(r: &ToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_error(r: &ToolResult) -> bool {
    r.is_error
}

impl Harness {
    fn call(&self, tool: &str, args: Value) -> ToolResult {
        self.tools.call(tool, &args)
    }
    fn said(&self, tool: &str, args: Value) -> String {
        text_of(&self.call(tool, args))
    }
}

fn description(name: &str) -> String {
    let list: Vec<Value> = serde_json::from_str(LISTING).expect("listing");
    list.iter()
        .find(|t| t["name"] == name)
        .and_then(|t| t["description"].as_str())
        .expect("tool")
        .to_string()
}

#[test]
fn the_tools_name_the_trailer_relates_to_and_the_closed_index() {
    let add = description("backlog_add");
    assert!(add.contains("Fixes-Backlog: <slug>"));
    assert!(add.contains("closes nothing"));
    assert!(add.contains("relatesTo"));
    assert!(description("backlog_update").contains("relatesTo"));
    assert!(description("backlog_resolve").contains("Fixes-Backlog: <slug>"));
    assert!(description("backlog_list").contains("closed index"));
}

#[test]
fn add_accepts_the_severity_and_the_optional_fields() {
    let h = harness();
    let r = h.call(
        "backlog_add",
        json!({"title": "Add with every field", "priority": "high", "type": "debt", "release": "v3.2", "origin": "review-x", "waitsOn": "owner"}),
    );
    assert!(!is_error(&r));
    assert!(text_of(&r).contains("(high)"));
    let item = backlog::get_backlog_item(h.p.dir(), "add-with-every-field").expect("item");
    assert_eq!(
        (
            item.severity,
            item.kind.as_str(),
            item.blocked,
            item.blocked_on.as_str()
        ),
        (Severity::High, "chore", true, "owner")
    );
    assert_eq!(
        (item.release.as_str(), item.origin.as_str()),
        ("v3.2", "review-x")
    );
    assert!(
        h.said("backlog_list", json!({}))
            .contains("v3.2 \u{b7} waits on owner")
    );
}

#[test]
fn severity_and_its_alias_are_held_to_three_values() {
    let h = harness();
    assert!(!is_error(&h.call(
        "backlog_add",
        json!({"title": "Severity ok", "severity": "low"})
    )));
    assert!(is_error(&h.call(
        "backlog_add",
        json!({"title": "Severity bad", "severity": "med"})
    )));
}

#[test]
fn add_refuses_med_clearly_and_writes_nothing() {
    let h = harness();
    let r = h.call(
        "backlog_add",
        json!({"title": "Wrong spelling", "priority": "med"}),
    );
    assert!(is_error(&r));
    assert!(text_of(&r).contains("low, medium, high"));
    assert!(text_of(&r).contains("did you mean \"medium\""));
    assert!(
        h.said("backlog_list", json!({}))
            .contains("No open backlog items")
    );
}

#[test]
fn update_refuses_a_bad_priority_and_accepts_the_new_fields() {
    let h = harness();
    h.call("backlog_add", json!({"title": "Update me"}));
    assert!(is_error(&h.call(
        "backlog_update",
        json!({"id": "update-me", "priority": "hi"})
    )));
    let ok = h.said(
        "backlog_update",
        json!({"id": "update-me", "priority": "high", "release": "v4", "waitsOn": "reviewer"}),
    );
    assert!(ok.contains("severity=high"), "{ok}");
    assert!(ok.contains("release=v4"), "{ok}");
}

#[test]
fn relates_to_is_accepted_on_add_and_checked() {
    let h = harness();
    h.call("backlog_add", json!({"title": "The long running one"}));
    let ok = h.call(
        "backlog_add",
        json!({"title": "Its follow up", "relatesTo": "the-long-running-one"}),
    );
    assert!(!is_error(&ok));
    let bad = h.call(
        "backlog_add",
        json!({"title": "A dangling follow up", "relatesTo": "nothing-like-it"}),
    );
    assert!(is_error(&bad));
}

#[test]
fn list_reads_open_items_and_the_archive_only_when_asked() {
    let h = harness();
    let names = ["alpha", "bravo", "charlie", "delta", "echo"];
    for n in names {
        h.call("backlog_add", json!({"title": format!("Archived {n}")}));
    }
    h.call("backlog_add", json!({"title": "Still open"}));
    for (i, n) in names.iter().enumerate() {
        let status = if i % 2 == 1 {
            Status::Dismissed
        } else {
            Status::Done
        };
        backlog::resolve_backlog_item(h.p.dir(), &format!("archived-{n}"), status, None)
            .expect("resolve");
    }
    let open = h.said("backlog_list", json!({}));
    assert!(open.contains("Backlog (1):"), "{open}");
    assert!(open.contains("Still open"));
    assert!(!open.contains("Archived item"));
    let page = h.said("backlog_list", json!({"status": "all", "limit": 2}));
    assert!(page.contains("Closed (1\u{2013}2 of 5):"), "{page}");
    assert!(page.contains("offset 2"));
    let next = h.said(
        "backlog_list",
        json!({"status": "all", "limit": 2, "offset": 2}),
    );
    assert!(next.contains("Closed (3\u{2013}4 of 5):"));
    assert!(
        h.said("backlog_list", json!({"status": "done"}))
            .contains("of 3):")
    );
    assert!(
        h.said("backlog_list", json!({"status": "dismissed"}))
            .contains("of 2):")
    );
}
