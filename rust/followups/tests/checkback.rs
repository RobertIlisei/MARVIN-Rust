//! `checkback-guard.test.ts`.

#![allow(clippy::unwrap_used)]

use marvin_followups::checkback::{Detection, detect, is_covered, parse_delay_seconds, wakeup_for};

const REAL_2026_08_07: &str = "Steps [5]-[7] landed (ADMIN/MANAGER reconcile flows + VIEWER disabled-button check). Dev stack is starting in the background; I'll check readiness and run the Playwright verification in ~2.5 minutes.";

fn found(text: &str) -> Detection {
    detect(text).unwrap_or_else(|| panic!("not detected: {text}"))
}

#[test]
fn catches_the_observed_failure_and_parses_seven_minutes() {
    let d = found(
        "Verified ModularityTests 4/4 green locally, committed as `7fd1a7c6`, and pushed. New pipeline `#2701545119` is running — I'll check back in ~7 minutes.",
    );
    assert_eq!(d.delay_seconds, 420);
    assert_eq!(d.quote, "I'll check back in ~7 minutes.");
}

#[test]
fn flags_a_check_back_promise() {
    for text in [
        "I'll check back once CI finishes.",
        "Kicking off the deploy — I'll report back when it's done.",
        "I'll keep an eye on the build and let you know.",
        "I'll be monitoring the pipeline.",
        "I'll continue when it reports green.",
        "Check back in a few minutes for the result.",
    ] {
        assert!(detect(text).is_some(), "{text}");
    }
}

/// The tab waits for the user there; the user's answer is the next turn.
#[test]
fn a_promise_that_waits_for_the_users_word_is_none_to_come_back() {
    for text in [
        "The table is ready. I'll run the import just before this commit, when you say go.",
        "I'll finish the second half once you have picked a colour.",
        "I'll report back after you confirm the list.",
        "Two files are left. When you say go, I'll check them in one step.",
        "I'll continue with the labels as soon as you're happy with the first one.",
        "I'll test the printer in the hall on your go-ahead.",
    ] {
        assert_eq!(detect(text), None, "{text}");
    }
    // Something else than the user's word is waited for as well, or a time is
    // named.
    for text in [
        "I'll check back when the import completes, or when you say stop.",
        "I'll check back in 10 minutes, or once you write.",
        "I'll look again when your import completes.",
    ] {
        assert!(detect(text).is_some(), "{text}");
    }
    // The next sentence is judged for itself.
    let both = "I'll run the import when you say go. I'll check back once the copy is done.";
    assert_eq!(found(both).quote, "I'll check back once the copy is done.");
}

#[test]
fn defaults_to_five_minutes_without_a_time() {
    assert_eq!(found("I'll check back once it's done.").delay_seconds, 300);
}

#[test]
fn leaves_text_without_a_promise_alone() {
    for text in [
        "Done — ModularityTests are 4/4 green and pushed. Anything else?",
        "You could check back later if you want, but it's already merged.",
        "The build takes about 7 minutes to run in CI.",
        "I checked the logs and fixed the missing import.",
        "",
    ] {
        assert_eq!(detect(text), None, "{text}");
    }
}

#[test]
fn clamps_a_named_delay_into_the_window() {
    assert_eq!(found("I'll check back in 30 seconds.").delay_seconds, 60);
    assert_eq!(found("I'll check back in 48 hours.").delay_seconds, 86_400);
}

#[test]
fn parses_units() {
    assert_eq!(parse_delay_seconds("~7 minutes"), Some(420));
    assert_eq!(parse_delay_seconds("in 2 hours"), Some(7200));
    assert_eq!(parse_delay_seconds("90 seconds"), Some(90));
    assert_eq!(parse_delay_seconds("in 3 min"), Some(180));
    assert_eq!(parse_delay_seconds("once it's done"), None);
}

#[test]
fn the_wakeup_quotes_the_promise_and_forbids_another_one() {
    let (reason, prompt) = wakeup_for(&Detection {
        quote: "I'll check back in ~7 minutes".into(),
        delay_seconds: 420,
        has_explicit_delay: true,
    });
    assert!(reason.contains("ADR-0055"));
    assert!(prompt.contains("I'll check back in ~7 minutes"));
    assert!(prompt.contains("Do NOT simply re-promise"));
}

#[test]
fn the_real_wordy_sentence_is_detected() {
    let d = found(REAL_2026_08_07);
    assert_eq!(d.delay_seconds, 150);
    assert!(d.has_explicit_delay);
    assert!(d.quote.contains("Playwright verification"));
    found("I'll check readiness and run the Playwright verification in ~2 minutes.");
    assert_eq!(found("I'll verify in ~1.5 hours.").delay_seconds, 5400);
    for text in [
        "I'll re-run the suite once the stack is up.",
        "I'll verify the flows after the build finishes.",
        "I'll confirm the fix when CI goes green.",
        "I'll kick off the e2e run once the server is listening.",
    ] {
        assert!(detect(text).is_some(), "{text}");
    }
    assert_eq!(detect("You could check back later if you want."), None);
    assert_eq!(detect("The pipeline takes about 7 minutes to run."), None);
}

#[test]
fn a_job_covers_only_a_promise_without_a_time() {
    let timed = found(REAL_2026_08_07);
    let open = found("I'll continue once the build finishes.");
    assert!(!open.has_explicit_delay);
    assert!(!is_covered(&timed, false, true));
    assert!(is_covered(&open, false, true));
    assert!(is_covered(&timed, true, false));
    assert!(is_covered(&open, true, false));
    assert!(!is_covered(&timed, false, false));
    assert!(!is_covered(&open, false, false));
}

#[test]
fn catches_promises_that_name_completion() {
    for text in [
        "It's running as tracked background task b8ey1tvp0; I'll act on its real completion output rather than guess.",
        "I'll act on the result when it finishes.",
        "I'll respond once the job exits.",
        "I'll handle it on completion.",
    ] {
        assert!(detect(text).is_some(), "{text}");
    }
    for text in [
        "The job completes in about an hour.",
        "You could check the completion output yourself.",
        "I acted on the completion output already.",
        "Completion is expected shortly.",
    ] {
        assert_eq!(detect(text), None, "{text}");
    }
}

#[test]
fn catches_a_claim_of_an_armed_watcher() {
    for text in [
        "Restarted the stale dev API in the background and scheduled a check in ~2 minutes before re-running the Playwright spec.",
        "I scheduled a check in ~2 minutes.",
        "armed a wakeup for 5 minutes",
        "set up a recheck after the build",
    ] {
        assert!(detect(text).is_some(), "{text}");
    }
    for text in [
        "The user scheduled a meeting in the morning.",
        "I scheduled the backup to run nightly.",
        "A check was already scheduled by the runtime.",
        "scheduled maintenance in production",
    ] {
        assert_eq!(detect(text), None, "{text}");
    }
}
