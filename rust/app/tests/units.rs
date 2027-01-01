#![allow(clippy::unwrap_used)]

use marvin_engine::scan;

#[test]
fn scan_reports_every_string_with_its_key() {
    let mut found = Vec::new();
    scan::strings(
        r#"{"a":"1","b":["2",{"c":"3"}],"d":{"e":"x\"\u00fc\ud83d\ude00"},"f":4}"#,
        |k, v| found.push(format!("{k}={v}")),
    );
    assert_eq!(found, ["a=1", "b=2", "c=3", "e=x\"ü😀"]);
}
