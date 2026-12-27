//! `plans-index.test.ts`, case by case.

mod common;

use common::*;
use marvin_notes::plans::index::*;

#[test]
fn takes_the_heading_and_strips_the_plan_prefix() {
    let p = summarise_plan(
        "close-the-3-open-items",
        "# Plan \u{2014} Close the 3 open items\n\ntext",
    );
    assert_eq!(p.title, "Close the 3 open items");
}

#[test]
fn handles_dashes_and_a_heading_without_prefix() {
    for (text, want) in [
        ("# Plan \u{2013} With en dash", "With en dash"),
        ("# Plan - With hyphen", "With hyphen"),
        ("# Just a title", "Just a title"),
    ] {
        assert_eq!(summarise_plan("s", text).title, want);
    }
}

#[test]
fn falls_back_to_the_slug() {
    assert_eq!(
        summarise_plan("some-plan-slug", "no heading here").title,
        "some plan slug"
    );
}

#[test]
fn counts_checkboxes_at_any_indent() {
    let text = [
        "# Plan \u{2014} x",
        "1. [ ] top level is not a checkbox list item",
        "- [x] done one",
        "- [ ] open one",
        "  - [x] nested done",
        "  - [ ] nested open",
        "* [x] star bullet done",
    ]
    .join("\n");
    let p = summarise_plan("x", &text);
    assert_eq!((p.total, p.done), (5, 3));
}

#[test]
fn reports_no_progress_without_checkboxes() {
    let p = summarise_plan("x", "# Plan \u{2014} prose only\n\njust text");
    assert_eq!(p.total, 0);
    assert_eq!(progress_label(&p), "");
}

#[test]
fn marks_a_finished_plan() {
    let of = |done| PlanSummary {
        slug: "a".into(),
        title: "t".into(),
        done,
        total: 5,
    };
    assert_eq!(progress_label(&of(2)), "2/5");
    assert_eq!(progress_label(&of(5)), "\u{2713} 5/5");
}

fn index(p: &Project) -> String {
    read(&p.dir().join(".marvin/plans.md"))
}

#[test]
fn writes_wikilinks() {
    let p = project();
    p.write(
        ".marvin/plans/alpha.md",
        "# Plan \u{2014} Alpha\n- [x] a\n- [ ] b\n",
    );
    assert_eq!(rewrite_plans_index(p.dir()), Ok(1));
    let text = index(&p);
    assert!(text.contains("[[plans/alpha|Alpha]] \u{2014} 1/2"));
    assert!(!text.contains("](plans/"));
}

#[test]
fn orders_newest_first() {
    let p = project();
    p.write(".marvin/plans/older.md", "# Plan \u{2014} Older\n");
    std::thread::sleep(std::time::Duration::from_millis(15));
    p.write(".marvin/plans/newer.md", "# Plan \u{2014} Newer\n");
    rewrite_plans_index(p.dir()).expect("index");
    let text = index(&p);
    assert!(text.find("Newer") < text.find("Older"));
}

#[test]
fn does_nothing_on_a_project_without_plans() {
    assert_eq!(rewrite_plans_index(project().dir()), Ok(0));
}

#[test]
fn regenerates_in_place() {
    let p = project();
    p.write(".marvin/plans/a.md", "# Plan \u{2014} A\n");
    rewrite_plans_index(p.dir()).expect("first");
    rewrite_plans_index(p.dir()).expect("second");
    assert_eq!(index(&p).matches("[[plans/a|A]]").count(), 1);
}
