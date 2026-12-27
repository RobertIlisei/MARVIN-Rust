//! Recorded real sessions, played by `fake-claude`: no network, no model.
//!
//! `ts-*` were recorded through the TypeScript SDK, `rs-*` through this crate.
//! Replaying a `ts-*` recording checks that the crate says to the program what
//! the SDK said (permission answers, hook outputs, MCP replies, control
//! requests); the replayer exits non-zero on any difference.

mod common;
#[path = "common/scenarios.rs"]
mod scenarios;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

const FAKE: &str = env!("CARGO_BIN_EXE_fake-claude");
const SCENARIOS: [&str; 9] = [
    "plain",
    "perm",
    "hookmcp",
    "interrupt",
    "resume",
    "timeout",
    "subfg",
    "subbg",
    "full",
];

fn recordings() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sessions")
}

async fn replay(side: &str, which: &str) -> Value {
    let tmp = common::TempDir::new("replay");
    let dir = tmp.path().join("work");
    std::fs::create_dir_all(&dir).expect("work dir");
    std::fs::write(tmp.path().join("rs-session.txt"), "recorded").expect("session id");
    let recording = recordings().join(format!("{side}-{which}.jsonl"));
    let env = BTreeMap::from([
        (
            "FAKE_CLAUDE_REPLAY".to_owned(),
            recording.display().to_string(),
        ),
        ("LAB_PROJECT".to_owned(), format!("/tmp/lab/proj/{side}")),
    ]);
    scenarios::run(which, FAKE.into(), &dir, env, "claude-haiku-5-5")
        .await
        .expect("replay runs")
}

fn check(which: &str, seen: &Value) {
    let result = &seen["result"][0];
    if which == "interrupt" {
        assert_eq!(result["subtype"], "error_during_execution", "{seen:#}");
        assert_eq!(
            seen["summary"]["error"], "Claude Code process exited with code 1",
            "{seen:#}"
        );
        assert_eq!(
            seen["summary"]["interrupt"]["still_queued"],
            serde_json::json!([])
        );
        return;
    }
    assert_eq!(seen["summary"].get("error"), None, "{seen:#}");
    assert_eq!(result["subtype"], "success", "{seen:#}");
    let calls = seen["calls"].as_array().expect("calls");
    let called = |name: &str| calls.iter().filter(|c| c[0] == name).count();
    match which {
        "full" => {
            assert_eq!(called("canUseTool"), 3);
            assert_eq!(seen["summary"]["skill"][0], "labplug:lab-skill");
            assert_eq!(seen["summary"]["lifecycle"][4], "second completed");
        }
        "subfg" | "subbg" => {
            // Every call from the subagent carries its id, in the hooks and in
            // the permission questions; refusing by that id held.
            let mine = |c: &&Value| c[1] != "Agent";
            assert!(
                calls.iter().filter(mine).all(|c| c[2].is_string()),
                "{seen:#}"
            );
            assert_eq!(called("canUseTool"), 4);
            assert_eq!(seen["summary"]["w.txt"], false);
        }
        "perm" => {
            assert_eq!(called("canUseTool"), 2);
            assert_eq!(result["denials"], 1);
            assert_eq!(seen["summary"]["dryRun"]["canRewind"], true);
            assert_eq!(seen["summary"]["rewind"]["canRewind"], true);
        }
        "hookmcp" => {
            for name in ["pre", "post", "postfail", "stop"] {
                assert_eq!(called(name), 1, "{name}: {seen:#}");
            }
            assert_eq!(called("canUseTool"), 2);
        }
        _ => {}
    }
}

#[tokio::test]
async fn replays_the_sessions_recorded_through_the_typescript_sdk() {
    for which in SCENARIOS {
        check(which, &replay("ts", which).await);
    }
}

#[tokio::test]
async fn replays_the_sessions_recorded_through_this_crate() {
    for which in SCENARIOS {
        check(which, &replay("rs", which).await);
    }
}

/// Message types and order, with what depends on the model or the clock left
/// out: thinking, rate-limit reports, state reports, message ids.
fn shape(side: &str, which: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in common::json_lines(&recordings().join(format!("{side}-{which}.jsonl"))) {
        let dir = entry["dir"].as_str().unwrap_or_default().to_owned();
        if dir == "start" {
            continue;
        }
        let Some(line) = entry["line"].as_str() else {
            if dir == "exit" {
                out.push(format!("exit {}", entry["code"]));
            }
            continue;
        };
        let m: Value = serde_json::from_str(line).expect("recorded JSON");
        let kind = m["type"].as_str().unwrap_or_default();
        let subtype = m["subtype"].as_str().unwrap_or_default();
        let what = match kind {
            "rate_limit_event" => continue,
            "system" if matches!(subtype, "session_state_changed" | "thinking_tokens") => continue,
            "control_request" => {
                let r = &m["request"];
                let detail = r["tool_name"]
                    .as_str()
                    .or_else(|| r["message"]["method"].as_str())
                    .or_else(|| r["input"]["hook_event_name"].as_str())
                    .unwrap_or_default();
                format!("{} {detail}", r["subtype"].as_str().unwrap_or_default())
            }
            "control_response" => m["response"]["subtype"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            "assistant" | "user" => {
                let blocks: Vec<&str> = match m["message"]["content"].as_array() {
                    Some(list) => list
                        .iter()
                        .filter_map(|b| b["type"].as_str())
                        .filter(|t| *t != "thinking")
                        .collect(),
                    None => vec!["text"],
                };
                if blocks.is_empty() {
                    continue;
                }
                blocks.join("+")
            }
            "stream_event" => continue,
            "command_lifecycle" => m["state"].as_str().unwrap_or_default().to_owned(),
            _ => subtype.to_owned(),
        };
        out.push(format!("{dir} {kind} {what}"));
    }
    out
}

/// The comparison of the two real runs of each scenario. Each direction is
/// compared on its own: how the two interleave depends on timing.
#[test]
fn both_real_runs_have_the_same_message_types_and_order() {
    for which in SCENARIOS {
        let (ts, rs) = (shape("ts", which), shape("rs", which));
        assert!(!ts.is_empty());
        // The model's own prose and how it batches calls differs from run to run; what the program asks
        // and what the host answers does not.
        let dirs: &[&str] = if which.starts_with("sub") || which == "full" {
            &["in control", "out control_request", "exit "]
        } else {
            &["in ", "out ", "exit "]
        };
        for dir in dirs {
            let only = |list: &[String]| -> Vec<String> {
                list.iter()
                    .filter(|l| l.starts_with(*dir))
                    .cloned()
                    .collect()
            };
            assert_eq!(only(&ts), only(&rs), "scenario {which}");
        }
    }
}
