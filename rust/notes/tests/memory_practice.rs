//! `memory-practice.test.ts`, case by case.

use marvin_notes::tools::memory::validate_remember_payload;

const EVIDENCE: &str = "Three fixes reasoned from source were wrong; a geometry probe found the container at y=52 and the tree at y=0 \u{2014} 52pt, exactly the title bar.";

fn refusal(hook: &str, body: Option<&str>, kind: &str) -> String {
    validate_remember_payload(hook, body, Some(kind)).unwrap_or_default()
}

#[test]
fn rejects_a_lesson_with_no_body() {
    let hook = "Prefer measuring over reasoning about layout bugs";
    assert!(refusal(hook, None, "practice").contains("must cite the evidence"));
}

#[test]
fn rejects_a_body_too_thin_to_be_evidence() {
    let out = refusal("Measure first", Some("It works better."), "practice");
    assert!(out.contains("advice, not a lesson"));
}

#[test]
fn accepts_a_lesson_that_says_what_happened() {
    let hook = "Measure a layout bug before theorising about it";
    assert_eq!(
        validate_remember_payload(hook, Some(EVIDENCE), Some("practice")),
        None
    );
}

#[test]
fn no_evidence_floor_on_other_classes() {
    assert_eq!(
        validate_remember_payload("The API listens on 8080", None, Some("project")),
        None
    );
    assert_eq!(
        validate_remember_payload("Prefers prose to bullet lists", None, Some("user")),
        None
    );
}

#[test]
fn still_rejects_activity_dressed_as_a_lesson() {
    let body = format!("{EVIDENCE} All 4262/4262 tests passing and tsc clean.");
    let out = refusal(
        "Always run the suite before pushing",
        Some(&body),
        "practice",
    );
    assert!(out.contains("activity/status"));
}
