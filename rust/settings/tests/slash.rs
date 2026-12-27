//! slash-commands.test.ts
#![allow(clippy::unwrap_used)]

use marvin_settings::slash::*;
use serde_json::{Value, json};

fn cmd(name: &str, description: &str) -> Command {
    Command {
        name: name.into(),
        description: description.into(),
        argument_hint: String::new(),
    }
}

fn names(list: &[Command]) -> Vec<&str> {
    list.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn keeps_the_fields_and_strips_a_slash() {
    let out = normalise(
        &json!([{ "name": "/emil-design-eng", "description": "UI polish philosophy", "argumentHint": "<area>" }]),
    );
    let mut want = cmd("emil-design-eng", "UI polish philosophy");
    want.argument_hint = "<area>".into();
    assert_eq!(out, [want]);
}

#[test]
fn sorts_and_drops_duplicates() {
    let out = normalise(&json!([
        { "name": "zeta", "description": "" },
        { "name": "alpha", "description": "" },
        { "name": "alpha", "description": "dupe" },
    ]));
    assert_eq!(names(&out), ["alpha", "zeta"]);
}

#[test]
fn bad_shapes_never_leak() {
    for raw in [
        Value::Null,
        json!("nope"),
        json!([null, 42, {}, { "description": "no name" }]),
    ] {
        assert!(normalise(&raw).is_empty());
    }
    let out = normalise(&json!([{ "name": "ok", "description": 5, "argumentHint": null }]));
    assert_eq!(out, [cmd("ok", "")]);
}

fn sample() -> Vec<Command> {
    normalise(&json!([
        { "name": "emil-design-eng", "description": "UI polish and component design" },
        { "name": "review-animations", "description": "Review motion code against a craft bar" },
        { "name": "improve-animations", "description": "Audit motion and plan fixes" },
        { "name": "prototype", "description": "Build several UI versions behind a picker" },
        { "name": "graphify", "description": "knowledge graph" },
    ]))
}

#[test]
fn ranks_exact_prefix_substring_description() {
    let c = sample();
    assert_eq!(filter(&c, "emil", 60)[0].name, "emil-design-eng");
    assert_eq!(filter(&c, "prototype", 60)[0].name, "prototype");
    let anim = filter(&c, "animations", 60);
    assert!(names(&anim).contains(&"review-animations"));
    assert!(names(&anim).contains(&"improve-animations"));
}

#[test]
fn matches_the_description() {
    assert_eq!(
        names(&filter(&sample(), "craft", 60)),
        ["review-animations"]
    );
}

#[test]
fn an_empty_query_returns_everything() {
    assert_eq!(filter(&sample(), "", 60).len(), 5);
}

#[test]
fn respects_the_limit() {
    assert_eq!(filter(&sample(), "", 2).len(), 2);
}

#[test]
fn no_match_is_empty() {
    assert!(filter(&sample(), "zzzznope", 60).is_empty());
}

fn r(name: &str, q: &str) -> Option<u8> {
    rank(&cmd(name, ""), q)
}

#[test]
fn ranks_exact_above_prefix_above_segment_above_substring() {
    assert_eq!(r("prototype", "prototype"), Some(0));
    assert_eq!(r("improve-animations", "improve"), Some(1));
    assert_eq!(r("improve-animations", "anim"), Some(2));
    assert_eq!(r("improve-animations", "mations"), Some(3));
}

#[test]
fn matches_initials() {
    assert_eq!(r("improve-animations", "ia"), Some(4));
    assert_eq!(r("emil-design-eng", "ede"), Some(4));
}

#[test]
fn matches_a_subsequence() {
    assert_eq!(r("improve-animations", "improveanim"), Some(5));
    assert!(r("pick-ui-library", "pickui").unwrap() <= 5);
}

#[test]
fn falls_back_to_the_description() {
    assert_eq!(
        rank(&cmd("review-animations", "craft bar for motion"), "craft"),
        Some(6)
    );
    assert_eq!(rank(&cmd("prototype", "build variants"), "zzzq"), None);
}

#[test]
fn orders_a_realistic_query() {
    let all = [
        cmd("improve-animations", "audit motion"),
        cmd("find-animation-opportunities", "find motion gaps"),
        cmd("review-animations", "review motion"),
        cmd("animation-vocabulary", "name the effect"),
    ];
    let out = filter(&all, "anim", 60);
    assert_eq!(out[0].name, "animation-vocabulary");
    assert_eq!(out.len(), 4);
}

#[test]
fn an_empty_query_keeps_more_than_forty() {
    let many: Vec<Command> = (0..51).map(|i| cmd(&format!("cmd-{i:02}"), "")).collect();
    assert!(filter(&many, "", 60).len() >= 51);
}

#[test]
fn offers_groom_with_nothing_else() {
    assert!(names(&merge(&[], &[])).contains(&"groom"));
}

#[test]
fn a_project_skill_does_not_shadow_a_native_command() {
    let merged = merge(&[], &[cmd("groom", "someone else's")]);
    let groom: Vec<_> = merged.iter().filter(|c| c.name == "groom").collect();
    assert_eq!(groom.len(), 1);
    assert!(groom[0].description.to_lowercase().contains("backlog"));
}

#[test]
fn groom_expands_to_an_instruction_that_forbids_acting() {
    let out = expand_native("/groom").unwrap().to_lowercase();
    assert!(out.contains("backlog_groom"));
    assert!(out.contains("do not resolve, dismiss, merge, re-prioritise, or edit"));
    assert!(out.contains("do not start working on one"));
}

#[test]
fn trailing_words_become_an_instruction() {
    let out = expand_native("/groom only the high severity ones").unwrap();
    assert!(out.contains("Additional instruction: only the high severity ones"));
}

#[test]
fn leaves_other_messages_alone() {
    for text in ["groom the backlog please", "/notacommand", ""] {
        assert_eq!(expand_native(text), None);
    }
}

#[test]
fn a_mention_does_not_fire() {
    assert_eq!(expand_native("what does /groom do?"), None);
}

#[test]
fn the_command_name_is_case_insensitive() {
    assert!(expand_native("/GROOM").is_some());
}

#[test]
fn refine_expands_and_forbids_writing() {
    let out = expand_native("/refine").unwrap();
    assert!(out.contains("Propose only"));
    assert!(out.contains("do NOT call `remember` or `backlog_add`"));
    assert!(out.contains("At most 5 proposals"));
    assert!(
        out.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("none at all is a valid answer")
    );
}

#[test]
fn refine_refuses_to_be_a_self_audit() {
    let out = expand_native("/refine").unwrap();
    assert!(out.contains("This is NOT an audit"));
    assert!(out.contains("Definition of Done was honestly met"));
    assert!(out.contains("If the user shares audit findings"));
}

#[test]
fn refine_carries_arguments() {
    let out = expand_native("/refine focus on the migration work").unwrap();
    assert!(out.contains("Additional instruction: focus on the migration work"));
}

#[test]
fn refine_is_not_triggered_by_a_mention() {
    assert_eq!(expand_native("we should /refine later"), None);
}
