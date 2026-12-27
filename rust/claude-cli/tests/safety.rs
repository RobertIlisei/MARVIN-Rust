//! What the real program did when something failed, as recorded. A renewed
//! recording that breaks one of these changes what the engine may rely on
//! (research/claude-protocol.md, section 4a).

use std::path::Path;

use serde_json::Value;

/// The protocol lines of one recording, host's and program's.
struct Recording(Vec<Value>);

impl Recording {
    fn load(name: &str) -> Self {
        let folder = if name == "join" || name == "env" {
            "offline"
        } else {
            "safety"
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(folder)
            .join(format!("ts-{name}.jsonl"));
        let text = std::fs::read_to_string(path).expect("recording");
        Self(
            text.lines()
                .filter_map(|l| {
                    let entry: Value = serde_json::from_str(l).expect("entry");
                    let line = entry["line"].as_str()?;
                    Some(serde_json::from_str(line).expect("line"))
                })
                .collect(),
        )
    }

    /// `(tool_name, command)` of every permission question.
    fn asked(&self) -> Vec<(&str, &str)> {
        self.0
            .iter()
            .map(|m| &m["request"])
            .filter(|r| r["subtype"] == "can_use_tool")
            .map(|r| {
                (
                    r["tool_name"].as_str().unwrap_or_default(),
                    r["input"]["command"].as_str().unwrap_or_default(),
                )
            })
            .collect()
    }

    /// Commands that reached PostToolUse, that is: ran.
    fn ran(&self) -> Vec<&str> {
        self.0
            .iter()
            .map(|m| &m["request"]["input"])
            .filter(|i| i["hook_event_name"] == "PostToolUse")
            .map(|i| i["tool_input"]["command"].as_str().unwrap_or_default())
            .collect()
    }

    fn results(&self) -> Vec<String> {
        self.0
            .iter()
            .filter(|m| m["type"] == "user")
            .filter_map(|m| m["message"]["content"].as_array())
            .flatten()
            .filter(|c| c["type"] == "tool_result")
            .map(|c| c["content"].to_string())
            .collect()
    }
}

#[test]
fn an_errored_hook_lets_a_rule_covered_call_run_and_an_errored_question_does_not() {
    let r = Recording::load("r1");
    assert_eq!(r.ran(), ["touch r1-ruled"]);
    assert_eq!(r.asked(), [("Write", "")]);
    assert!(r.results()[1].contains("Tool permission request failed"));
}

#[test]
fn an_ask_from_a_hook_outranks_an_allow_rule() {
    let r = Recording::load("r2");
    let tools: Vec<_> = r.asked().into_iter().map(|a| a.0).collect();
    assert_eq!(tools, ["Bash", "Agent", "Bash"]);
    // Only the subagent dispatch was allowed.
    assert_eq!(r.ran(), [""]);
}

#[test]
fn a_changed_input_survives_an_ask_only_without_a_decision() {
    let r3 = Recording::load("r3");
    assert_eq!(r3.asked(), [("Bash", "touch r3-one")]);
    assert!(r3.results()[1].contains("hook error"));
    let r3b = Recording::load("r3b");
    let asked = r3b.asked();
    assert!(!asked[0].1.contains("touch changed-one"), "{asked:?}");
    assert!(asked[1].1.ends_with("; touch changed-two"), "{asked:?}");
}

#[test]
fn a_closed_or_lost_host_runs_nothing_that_was_waiting() {
    for name in ["r4", "r4hook", "r5ask"] {
        assert!(Recording::load(name).ran().is_empty(), "{name}");
    }
}

#[test]
fn a_late_hook_answer_still_counts() {
    let r = Recording::load("r10");
    assert!(r.ran().is_empty());
    assert!(r.results()[0].contains("Refused after 70 s"));
    assert!(!r.0.iter().any(|m| m["type"] == "control_cancel_request"));
}

#[test]
fn an_ask_keeps_the_gate_in_the_way_when_another_hook_throws() {
    let r = Recording::load("join");
    let asked: Vec<_> = r.asked().into_iter().map(|a| a.1).collect();
    assert_eq!(
        asked,
        [
            "touch ask-none",
            "touch ask-allow",
            "touch none-none-ask",
            "touch error-ask",
            "touch ask-error",
            "touch none-error-ask"
        ]
    );
    // A deny holds whatever the others say.
    assert!(!r.ran().iter().any(|c| c.contains("deny")));
}
