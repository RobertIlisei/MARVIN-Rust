#![allow(clippy::unwrap_used)]

use marvin_engine::{health, scan};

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
fn reads_a_cli_version() {
    assert_eq!(health::version("2.1.251 (Claude Code)"), Some([2, 1, 251]));
    assert_eq!(health::version("claude v1.0.3."), Some([1, 0, 3]));
    assert_eq!(health::version("nothing"), None);
}
