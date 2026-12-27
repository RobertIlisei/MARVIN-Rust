//! skill-frontmatter.test.ts
#![allow(clippy::unwrap_used)]

mod common;

use marvin_settings::frontmatter::{Frontmatter, parse};
use marvin_settings::skills::list_project;

fn doc(fm: &str) -> Frontmatter {
    parse(&format!("---\n{fm}\n---\n\nbody\n"))
}

fn description(fm: &str) -> Option<String> {
    doc(fm).description
}

fn both(name: &str, text: &str) -> Frontmatter {
    Frontmatter {
        name: Some(name.into()),
        description: Some(text.into()),
    }
}

#[test]
fn reads_plain_and_quoted_one_line_scalars() {
    assert_eq!(
        doc("name: pdf\ndescription: Make PDFs."),
        both("pdf", "Make PDFs.")
    );
    assert_eq!(
        doc("name: 'a'\ndescription: \"Say \\\"hi\\\"\"")
            .name
            .as_deref(),
        Some("a")
    );
}

#[test]
fn folded_scalar_joins_the_indented_lines_with_spaces() {
    let fm = [
        "name: data-export-runbook",
        "description: >",
        "  Sample App bulk data export saga runbook. Use this skill whenever you are:",
        "  (1) modifying DataExportService,",
        "  or \"export user data\".",
    ]
    .join("\n");
    assert_eq!(
        doc(&fm),
        both(
            "data-export-runbook",
            "Sample App bulk data export saga runbook. Use this skill whenever you are: (1) modifying DataExportService, or \"export user data\"."
        )
    );
}

#[test]
fn folded_scalar_with_a_chomping_indicator_is_the_text() {
    assert_eq!(
        description("description: >-\n  one\n  two").as_deref(),
        Some("one two")
    );
    assert_eq!(
        description("description: >+\n  one\n  two").as_deref(),
        Some("one two")
    );
}

#[test]
fn literal_scalar_keeps_its_line_breaks() {
    assert_eq!(
        description("description: |\n  line one\n  line two").as_deref(),
        Some("line one\nline two")
    );
    assert_eq!(
        description("description: |-\n  line one").as_deref(),
        Some("line one")
    );
}

#[test]
fn blank_line_in_a_folded_scalar_is_a_paragraph_break() {
    assert_eq!(
        description("description: >\n  first\n\n  second").as_deref(),
        Some("first\nsecond")
    );
}

#[test]
fn block_ends_at_the_next_top_level_key() {
    let fm = "description: >\n  folded text\n  continues\nname: after";
    assert_eq!(doc(fm), both("after", "folded text continues"));
}

#[test]
fn plain_scalar_continues_on_indented_lines() {
    assert_eq!(
        description("description: starts here\n  and goes on").as_deref(),
        Some("starts here and goes on")
    );
}

#[test]
fn empty_block_scalar_is_an_empty_description() {
    assert_eq!(
        description("name: x\ndescription: >\n").as_deref(),
        Some("")
    );
    assert_eq!(description("name: x\ndescription: |").as_deref(), Some(""));
}

#[test]
fn no_frontmatter_or_an_unterminated_block_gives_nothing() {
    assert_eq!(parse("just text"), Frontmatter::default());
    assert_eq!(parse("---\nname: x\n"), Frontmatter::default());
}

#[test]
fn listing_reports_the_folded_text() {
    let f = common::Fixture::new();
    let root = f.base().join("p");
    common::write(
        &root.join(".marvin/skills/evidence-pack-runbook/SKILL.md"),
        "---\nname: evidence-pack-runbook\ndescription: >\n  Milestone evidence-bundle process.\n  Use when preparing a delivery.\n---\n\nbody\n",
    );
    let skills = list_project(&root);
    assert_eq!(
        skills[0].description,
        "Milestone evidence-bundle process. Use when preparing a delivery."
    );
    assert!(skills[0].load_issue.is_none());
}

#[test]
fn listing_blocks_a_block_scalar_without_text() {
    let f = common::Fixture::new();
    let root = f.base().join("p");
    common::write(
        &root.join(".marvin/skills/empty-one/SKILL.md"),
        "---\nname: empty-one\ndescription: >\n---\n\nbody\n",
    );
    let skills = list_project(&root);
    assert_eq!(skills[0].description, "");
    assert!(skills[0].load_issue.as_ref().unwrap().0);
}
