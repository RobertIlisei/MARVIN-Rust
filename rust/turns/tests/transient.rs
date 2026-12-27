//! `transient-errors.test.ts`.

use marvin_turns::transient::{MAX_AUTO_CONTINUES, classify, continue_prompt, delay_seconds};
use marvin_turns::turn_end::CUT_SHORT_MESSAGE;

#[test]
fn transport_failures_continue() {
    for message in [
        "API Error: Stream idle timeout - partial response received",
        "socket hang up",
        "read ECONNRESET",
        "fetch failed",
        "Error 529: overloaded",
        "503 Service Unavailable",
        "Gateway timeout",
        "connection reset by peer",
        "request timeout",
        CUT_SHORT_MESSAGE,
    ] {
        assert!(classify(message).transient, "{message}");
    }
    assert!(continue_prompt(CUT_SHORT_MESSAGE, 1).contains("was not refused by the user"));
}

#[test]
fn what_must_never_continue_by_itself() {
    for message in [
        "Prompt is too long: 210000 tokens",
        "context length exceeded",
        "AbortError: The operation was aborted",
        "cancelled by user",
        "401 Unauthorized",
        "invalid API key",
        "permission denied",
        "Your credit balance is too low",
        "quota exceeded",
        "AbortError: stream idle timeout, operation aborted",
        "API Error 400: prompt is too long, connection closed",
    ] {
        let verdict = classify(message);
        assert!(!verdict.transient, "{message}");
        assert!(verdict.reason.starts_with("terminal:"), "{message}");
    }
    let unknown = classify("TypeError: cannot read property 'x' of undefined");
    assert!(!unknown.transient && unknown.reason.contains("unrecognised"));
    for silent in ["", "   "] {
        assert!(!classify(silent).transient);
    }
}

#[test]
fn the_loop_is_bounded() {
    assert_eq!(
        [0, 1, 2, 3, 99].map(delay_seconds),
        [60, 180, 420, 420, 420]
    );
    assert_eq!(MAX_AUTO_CONTINUES, 3);
}

#[test]
fn the_prompt_says_resume_and_stays_small() {
    let prompt = continue_prompt("Stream idle timeout", 1);
    assert!(prompt.contains("Pick up exactly where you left off"));
    assert!(prompt.contains("Do not restart the task"));
    assert!(prompt.contains("may have completed some of its work"));
    assert!(continue_prompt("boom", 2).contains("[auto-continue 2/3]"));
    assert!(continue_prompt(&"x".repeat(5000), 1).len() < 700);
}
