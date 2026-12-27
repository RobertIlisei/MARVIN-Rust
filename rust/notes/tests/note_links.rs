//! `note-links.test.ts`, case by case.

use marvin_notes::backlog::links::*;

fn adr_index() -> AdrIndex {
    AdrIndex::from([
        ("211".into(), "docs/adr/0211-retry-policy-defaults".into()),
        (
            "64".into(),
            "docs/adr/0064-export-and-retention-purge".into(),
        ),
    ])
}

fn exists(p: &str) -> bool {
    ["src/app.ts", "ansible/site.yml"].contains(&p)
}

fn links(text: &str) -> Vec<String> {
    derive_links(text, &adr_index(), exists)
}

#[test]
fn resolves_an_adr_reference_to_its_file() {
    assert_eq!(
        links("Land ADR-0211 storage cutover"),
        ["[[docs/adr/0211-retry-policy-defaults|ADR-0211]]"]
    );
}

#[test]
fn matches_the_forms_people_write() {
    for text in ["ADR-0211", "ADR 211", "adr-211", "ADR0211"] {
        assert_eq!(links(text).len(), 1, "{text}");
    }
}

#[test]
fn omits_an_unresolvable_adr() {
    assert!(links("see ADR-9999").is_empty());
}

#[test]
fn links_each_adr_once() {
    assert_eq!(
        links("ADR-0211 \u{2026} ADR-211 again \u{2026} ADR-0211").len(),
        1
    );
}

#[test]
fn links_a_path_that_exists() {
    assert_eq!(
        links("broken in ansible/site.yml"),
        ["[[ansible/site.yml]]"]
    );
}

#[test]
fn skips_a_path_that_no_longer_exists() {
    assert!(links("see src/deleted.ts").is_empty());
}

#[test]
fn skips_a_bare_filename() {
    assert!(links("update README.md").is_empty());
}

#[test]
fn puts_adrs_before_files() {
    let found = links("ADR-64 covers src/app.ts");
    assert!(found[0].contains("ADR-64"));
    assert_eq!(found[1], "[[src/app.ts]]");
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn emits_nothing_when_nothing_resolved() {
    assert_eq!(render_link_trailer(&[]), "");
}

#[test]
fn strip_round_trips_a_rendered_trailer() {
    let body = "The real note text.\nSecond line.";
    let with = format!("{body}{}", render_link_trailer(&owned(&["[[a]]", "[[b]]"])));
    assert_eq!(strip_link_trailer(&with), body);
}

#[test]
fn stripping_is_idempotent() {
    let body = "text";
    let mut doc = format!("{body}{}", render_link_trailer(&owned(&["[[a]]"])));
    for _ in 0..3 {
        doc = strip_link_trailer(&doc) + &render_link_trailer(&owned(&["[[a]]"]));
    }
    assert_eq!(doc.matches(LINK_MARKER).count(), 1);
    assert_eq!(strip_link_trailer(&doc), body);
}

#[test]
fn leaves_a_body_without_a_trailer() {
    assert_eq!(strip_link_trailer("just a body"), "just a body");
}

#[test]
fn keeps_text_written_after_the_trailer() {
    let body = "Outcome: X.";
    let doc = format!(
        "{body}{}\n## Progress 2026-09-25\nM1 landed in abc123.\n",
        render_link_trailer(&owned(&["[[a]]"]))
    );
    assert_eq!(
        strip_link_trailer(&doc),
        format!("{body}\n\n## Progress 2026-09-25\nM1 landed in abc123.")
    );
    let twice = format!(
        "{doc}{}Deferred 2026-09-26.",
        render_link_trailer(&owned(&["[[b]]"]))
    );
    assert_eq!(
        strip_link_trailer(&twice),
        format!("{body}\n\n## Progress 2026-09-25\nM1 landed in abc123.\n\nDeferred 2026-09-26.")
    );
}

#[test]
fn does_not_link_one_adr_by_number_and_by_path() {
    let index = AdrIndex::from([("211".into(), "docs/adr/0211-three-level-retry".into())]);
    let found = derive_links(
        "Land ADR-0211 per docs/adr/0211-three-level-retry.md",
        &index,
        |_| true,
    );
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("|ADR-0211]]"));
}
