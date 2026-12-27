//! `reminder-dedupe.test.ts`, case by case.

use marvin_notes::reminder_dedupe::*;

const NOTE: &str = "You are working in an isolated git worktree at /w on branch b.";
const SPINE: &str = "[1] first step (in progress)\n[2] second step";
const T0: i64 = 1_000_000;

type Sent = (Option<String>, Option<String>);

/// One turn as the runner drives it: build reminders, then `init` confirms them.
fn turn(
    key: &str,
    resume: Option<&str>,
    init: &str,
    note: Option<&str>,
    spine: Option<&str>,
    now: i64,
) -> Sent {
    let sent = (
        reminder_for_turn(key, resume, "session", note, now),
        reminder_for_turn(key, resume, "spine", spine, now),
    );
    confirm_reminders(key, resume, init);
    sent
}

fn sent(note: Option<&str>, spine: Option<&str>) -> Sent {
    (note.map(str::to_string), spine.map(str::to_string))
}

const BOTH: (Option<&str>, Option<&str>) = (Some(NOTE), Some(SPINE));

fn first(key: &str) {
    turn(key, None, "sdk-1", BOTH.0, BOTH.1, T0);
}

fn same(key: &str, resume: &str, init: &str, now: i64) -> Sent {
    turn(key, Some(resume), init, BOTH.0, BOTH.1, now)
}

fn both() -> Sent {
    sent(BOTH.0, BOTH.1)
}

fn nothing() -> Sent {
    sent(None, None)
}

#[test]
fn sends_on_turn_one_then_nothing_while_unchanged() {
    let k = "s-unchanged";
    assert_eq!(turn(k, None, "sdk-1", BOTH.0, BOTH.1, T0), both());
    for minute in [1, 2] {
        assert_eq!(same(k, "sdk-1", "sdk-1", T0 + minute * 60_000), nothing());
    }
}

#[test]
fn sends_only_the_changed_spine() {
    let k = "s-changed";
    first(k);
    let next = "[1] first step (done)\n[2] second step (in progress)";
    assert_eq!(
        turn(
            k,
            Some("sdk-1"),
            "sdk-1",
            Some(NOTE),
            Some(next),
            T0 + 60_000
        ),
        sent(None, Some(next))
    );
}

#[test]
fn brings_both_back_after_a_compaction() {
    let k = "s-compact";
    first(k);
    assert_eq!(same(k, "sdk-1", "sdk-1", T0 + 60_000), nothing());
    forget_reminders(k);
    assert_eq!(same(k, "sdk-1", "sdk-1", T0 + 120_000), both());
    assert_eq!(same(k, "sdk-1", "sdk-1", T0 + 180_000), nothing());
}

#[test]
fn brings_both_back_after_hours() {
    let k = "s-hours";
    first(k);
    let inside = T0 + RESEND_AFTER_MS - 1;
    assert_eq!(same(k, "sdk-1", "sdk-1", inside), nothing());
    assert_eq!(same(k, "sdk-1", "sdk-1", inside + 3 * 3_600_000), both());
}

#[test]
fn brings_both_back_when_the_resume_lands_in_another_session() {
    let k = "s-newsession";
    first(k);
    assert_eq!(same(k, "sdk-1", "sdk-2", T0 + 60_000), nothing());
    assert_eq!(same(k, "sdk-2", "sdk-2", T0 + 120_000), both());
}

#[test]
fn brings_both_back_when_resuming_a_session_it_did_not_deliver_to() {
    let k = "s-otherresume";
    first(k);
    assert_eq!(same(k, "sdk-other", "sdk-other", T0 + 60_000), both());
}

#[test]
fn a_turn_that_never_reached_init_delivered_nothing() {
    let k = "s-aborted";
    assert_eq!(
        reminder_for_turn(k, None, "session", Some(NOTE), T0).as_deref(),
        Some(NOTE)
    );
    assert_eq!(
        turn(k, None, "sdk-1", BOTH.0, BOTH.1, T0 + 1000)
            .0
            .as_deref(),
        Some(NOTE)
    );
}

#[test]
fn a_note_that_disappears_and_returns_is_sent_again() {
    let k = "s-gap";
    first(k);
    assert_eq!(
        turn(k, Some("sdk-1"), "sdk-1", Some(NOTE), None, T0 + 60_000),
        nothing()
    );
    assert_eq!(
        same(k, "sdk-1", "sdk-1", T0 + 120_000),
        sent(None, Some(SPINE))
    );
}

#[test]
fn a_restart_sends_everything() {
    assert_eq!(same("s-after-restart", "sdk-1", "sdk-1", T0), both());
}

#[test]
fn the_skipped_reminders_are_absent_from_the_suffix() {
    // `turnReminders` belongs to the turn runner; what it is fed is checked here.
    let k = "s-suffix";
    first(k);
    for (slot, text) in [("session", NOTE), ("spine", SPINE)] {
        assert_eq!(
            reminder_for_turn(k, Some("sdk-1"), slot, Some(text), T0 + 60_000),
            None
        );
    }
}
