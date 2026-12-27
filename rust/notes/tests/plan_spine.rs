//! `plan-spine.test.ts`, case by case.

use marvin_notes::plans::spine::*;
use serde_json::{Value, json};

fn spine(statuses: &[&str]) -> Value {
    spine_with(statuses, json!("p"))
}

fn spine_with(statuses: &[&str], active: Value) -> Value {
    let steps: Vec<Value> = statuses
        .iter()
        .enumerate()
        .map(|(i, status)| {
            json!({"id": format!("step {}", i + 1), "content": format!("Step {}", i + 1), "status": status, "subtasks": []})
        })
        .collect();
    json!({"activePlanId": active, "plans": [{"id": "p", "title": "A plan", "text": "# Plan", "steps": steps}]})
}

fn todo(content: &str, status: &str) -> Value {
    json!({"content": content, "status": status, "activeForm": content})
}

fn done(content: &str) -> Value {
    todo(content, "completed")
}

const AT: &str = "2026-09-11T17:46:42.540Z";

fn apply(state: &Value, todos: Value) -> Applied {
    apply_todos_to_spine(state, &todos, AT)
}

fn statuses_of(state: &Value) -> Vec<String> {
    state["plans"][0]["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .map(|s| s["status"].as_str().expect("status").to_string())
        .collect()
}

#[test]
fn reads_the_grammar_of_a_plan_tag() {
    let tag = |s: &str| parse_plan_tag(s).expect("tag");
    let t = tag("[3] Do the thing");
    assert_eq!(
        (t.lo, t.hi, t.sub, t.text.as_str()),
        (3.0, 3.0, None, "Do the thing")
    );
    let t = tag("[3-8] Close several");
    assert_eq!((t.lo, t.hi, t.sub), (3.0, 8.0, None));
    let t = tag("[8.1] A sub-task");
    assert_eq!((t.lo, t.hi, t.sub.as_deref()), (8.0, 8.0, Some("1")));
    assert_eq!(tag("[8.1a] A third level").sub.as_deref(), Some("1a"));
}

#[test]
fn rejects_a_descending_range_and_a_range_with_a_sub_key() {
    assert!(parse_plan_tag("[8-3] backwards").is_none());
    assert!(parse_plan_tag("[3-8.1] nonsense").is_none());
}

#[test]
fn a_tag_number_above_the_bound_is_plain_text() {
    let at = parse_plan_tag("[1-1000] all").expect("at the bound");
    assert_eq!((at.lo, at.hi), (1.0, MAX_PLAN_STEP));
    let huge = "9".repeat(400);
    for content in [
        "[1001] x",
        "[1-1001] x",
        "[9007199254740992] x",
        "[1-100000000] x",
        &format!("[{huge}] x"),
    ] {
        assert!(parse_plan_tag(content).is_none(), "{content}");
        assert!(steps_closed_by_batch(&json!([done(content)])).is_empty());
    }
}

#[test]
fn answers_nothing_for_untagged_prose() {
    assert!(parse_plan_tag("Write ADR-0384").is_none());
    assert!(parse_plan_tag("").is_none());
}

#[test]
fn expands_ranges_and_counts_only_completed_rows() {
    let batch = json!([
        done("[1] one"),
        done("[2-4] two through four"),
        todo("[5] five", "in_progress"),
        done("[6.1] a sub-task")
    ]);
    assert_eq!(steps_closed_by_batch(&batch), [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn closes_nothing_for_a_malformed_or_untagged_batch() {
    assert!(steps_closed_by_batch(&Value::Null).is_empty());
    assert!(steps_closed_by_batch(&json!([done("Write ADR-0384")])).is_empty());
}

#[test]
fn rebased_fires_on_a_self_contained_list_of_another_size() {
    assert!(looks_rebased(&[1.0, 2.0, 3.0, 4.0], 9));
}

#[test]
fn rebased_does_not_fire_on_a_full_plan_update() {
    assert!(!looks_rebased(&[1.0, 2.0, 3.0, 4.0], 4));
}

#[test]
fn rebased_does_not_fire_on_a_partial_or_small_batch() {
    assert!(!looks_rebased(&[3.0, 4.0, 5.0], 9));
    assert!(!looks_rebased(&[1.0, 2.0], 9));
}

#[test]
fn moves_the_tagged_steps_of_the_active_plan_only() {
    let before = spine(&["completed", "in_progress", "pending", "pending"]);
    let out = apply(
        &before,
        json!([
            done("[1] one"),
            done("[2] two"),
            todo("[3] three", "in_progress"),
            todo("[4] four", "pending")
        ]),
    );
    assert!(out.changed);
    assert_eq!(
        statuses_of(&out.state),
        ["completed", "completed", "in_progress", "pending"]
    );
}

#[test]
fn expands_a_range_tag_across_every_step() {
    let out = apply(&spine(&["pending"; 3]), json!([done("[1-3] all of it")]));
    assert_eq!(statuses_of(&out.state), ["completed"; 3]);
}

#[test]
fn carries_every_other_field_through() {
    let mut before = spine(&["pending"]);
    let subtasks = json!([{"content": "a sub-task", "status": "pending"}]);
    before["plans"][0]["steps"][0]["subtasks"] = subtasks.clone();
    let out = apply(&before, json!([done("[1] one")]));
    let step = &out.state["plans"][0]["steps"][0];
    assert_eq!(step["status"], "completed");
    assert_eq!(step["subtasks"], subtasks);
    assert_eq!(step["content"], "Step 1");
    assert_eq!(statuses_of(&before), ["pending"]);
}

#[test]
fn refuses_a_rebased_batch() {
    let statuses = ["completed", "in_progress", "pending", "pending", "pending"];
    let out = apply(
        &spine(&statuses),
        json!([
            done("[1] unrelated work"),
            done("[2] unrelated work"),
            done("[3] unrelated work")
        ]),
    );
    assert!(out.distrusted);
    assert!(!out.changed);
    assert_eq!(statuses_of(&out.state), statuses);
}

#[test]
fn applies_nothing_from_an_untagged_batch() {
    let statuses = [
        "completed",
        "completed",
        "in_progress",
        "pending",
        "pending",
        "pending",
    ];
    let out = apply(
        &spine(&statuses),
        json!([
            done("Confirm baseUrl display-only fix"),
            done("Write ADR-0384"),
            done("Operator PATCH/DELETE endpoints + audit"),
            done("Test-connection endpoint on both planes"),
            done("Operator SPA modals + regenerate types"),
            done("Verify M2, security-audit, pr-review, commit")
        ]),
    );
    assert_eq!(
        (out.tagged_rows, out.total_rows, out.changed),
        (0, 6, false)
    );
    assert_eq!(statuses_of(&out.state), statuses);
}

#[test]
fn does_nothing_without_a_named_active_plan() {
    let out = apply(
        &spine_with(&["pending"], Value::Null),
        json!([done("[1] one")]),
    );
    assert!(!out.changed);
}

#[test]
fn ignores_out_of_range_ordinals() {
    let out = apply(
        &spine(&["pending"]),
        json!([done("[1] one"), done("[9] nine")]),
    );
    assert_eq!(statuses_of(&out.state), ["completed"]);
}

#[test]
fn stamps_the_watermark_whenever_the_batch_was_joinable() {
    let out = apply(
        &spine(&["completed", "completed"]),
        json!([done("[1] one"), done("[2] two")]),
    );
    assert!(out.joined);
    assert!(!out.changed);
    assert_eq!(out.state["lastTodoAt"], AT);
}

#[test]
fn leaves_no_watermark_when_nothing_could_be_joined() {
    let out = apply(
        &spine(&["pending"]),
        json!([done("Untagged and confident")]),
    );
    assert!(!out.joined);
    assert!(out.state.get("lastTodoAt").is_none());
}

#[test]
fn survives_every_malformed_shape() {
    for bad in [
        Value::Null,
        json!(42),
        json!("nope"),
        json!({}),
        json!({"plans": "no"}),
        json!({"plans": []}),
    ] {
        assert!(!apply(&bad, json!([done("[1] one")])).changed, "{bad}");
    }
    assert!(!apply(&spine(&["pending"]), Value::Null).changed);
    assert!(!apply(&spine(&["pending"]), json!([null, 7, {}])).changed);
}
