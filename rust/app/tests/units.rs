#![allow(clippy::unwrap_used)]

use marvin_engine::models::{Model, for_provider, newest_opus, parse};
use marvin_engine::{health, scan};
use serde_json::json;

#[test]
fn scan_reports_every_string_with_its_key() {
    let mut found = Vec::new();
    scan::strings(
        r#"{"a":"1","b":["2",{"c":"3"}],"d":{"e":"x\"\u00fc\ud83d\ude00"},"f":4}"#,
        |k, v| found.push(format!("{k}={v}")),
    );
    assert_eq!(found, ["a=1", "b=2", "c=3", "e=x\"ü😀"]);
}

#[test]
fn newest_opus_and_provider_ids() {
    let page = json!({"data": [
        {"id": "claude-opus-4", "created_at": "2025-01-01T00:00:00Z"},
        {"id": "claude-sonnet-9", "created_at": "2027-01-01T00:00:00Z"},
        {"id": "claude-opus-5", "created_at": "2026-01-01T00:00:00Z"},
        {"id": "anthropic/claude-opus-9", "created": 0},
    ]});
    let models = parse(&page).unwrap();
    assert_eq!(models[3].created_at, "1970-01-01T00:00:00.000Z");
    assert_eq!(newest_opus(&models), Some("claude-opus-5"));
    assert_eq!(
        for_provider("claude-opus-5", &models, true),
        "anthropic/claude-opus-9"
    );
    let none: [Model; 0] = [];
    assert_eq!(
        for_provider("claude-opus-5", &none, true),
        "anthropic/claude-opus-4.1"
    );
    assert_eq!(for_provider("claude-opus-5", &none, false), "claude-opus-5");
}

#[test]
fn reads_a_cli_version() {
    assert_eq!(health::version("2.1.251 (Claude Code)"), Some([2, 1, 251]));
    assert_eq!(health::version("claude v1.0.3."), Some([1, 0, 3]));
    assert_eq!(health::version("nothing"), None);
}
