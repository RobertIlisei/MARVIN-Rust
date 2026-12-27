//! The generated texts are the ones in `sidecar/`, while that exists.

use std::path::Path;
use std::process::Command;

#[test]
fn texts_match_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join("../../sidecar/packages/runtime/src").exists() {
        return;
    }
    let out = Command::new("python3")
        .args(["-I", "-B"])
        .arg(root.join("gen_texts.py"))
        .arg("--check")
        .output()
        .expect("python3");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
