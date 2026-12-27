//! Replays every call the original's own tests make to a ported function, and
//! expects the original's answer byte for byte. Recorded with
//! `difftest/record.setup.ts`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

#[path = "../difftest/dispatch.rs"]
mod dispatch;

use marvin_policy::Unreadable;
use serde_json::Value;

/// Where the original throws and the port answers with a refusal instead.
fn refused(answer: &Value) -> bool {
    let ret = &answer["ret"];
    answer["throw"] == true
        || ((ret["class"] == "deny" || ret["decision"] == "deny")
            && ret["reason"] == Unreadable.to_string())
}

#[test]
fn every_call_the_original_tests_make_gets_the_same_answer() {
    let calls = include_str!("fixtures/originals.jsonl");
    let mut wrong = Vec::new();
    let mut count = 0;
    for line in calls.lines() {
        let call: Value = serde_json::from_str(line).unwrap();
        let answer = dispatch::dispatch(&call);
        count += 1;
        let same = if call["throw"] == true {
            refused(&answer)
        } else {
            answer["ret"] == call["ret"]
        };
        if !same {
            wrong.push(format!(
                "{}\n  args {}\n  want {}\n  got  {}\n  in {}",
                call["fn"], call["args"], call["ret"], answer, call["tests"][0]
            ));
        }
    }
    assert!(count > 1000, "fixtures missing");
    assert!(
        wrong.is_empty(),
        "{} of {count} differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(15)].join("\n")
    );
}
