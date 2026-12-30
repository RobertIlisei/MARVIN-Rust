//! `graphify-bin.test.ts`, with a home of its own.

mod common;

use std::path::Path;

use common::*;
use marvin_graph::graphify::{
    EXTRAS_HINT, MIN_VERSION, below_minimum, candidates, extras_hint, graphify_env, max_workers,
    python, resolve_bin, version,
};

const LAUNCHD_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// Versions of 9.9.x beat any graphify installed on the machine.
fn fake(dir: &Path, output: &str, code: i32) -> String {
    script(
        &dir.join("graphify"),
        &format!("echo '{output}'\nexit {code}"),
    )
}

fn env(path: &str) -> Vec<(String, String)> {
    vec![("PATH".into(), path.into())]
}

fn resolved(home: &Path, env: &[(String, String)]) -> String {
    resolve_bin(env, &home.display().to_string(), &mut None)
}

#[test]
fn finds_a_uv_install_that_path_leaves_out() {
    let home = tempfile::tempdir().expect("home");
    let uv = fake(&home.path().join(".local/bin"), "graphify 9.9.65", 0);
    assert_eq!(resolved(home.path(), &env(LAUNCHD_PATH)), uv);
}

#[test]
fn picks_the_newest_install() {
    let home = tempfile::tempdir().expect("home");
    fake(&home.path().join(".local/bin"), "graphify 9.9.53", 0);
    let other = home.path().join("elsewhere");
    let on_path = fake(&other, "graphify 9.9.65", 0);
    let path = format!("{}:{LAUNCHD_PATH}", other.display());
    assert_eq!(resolved(home.path(), &env(&path)), on_path);
}

#[test]
fn finds_a_pip_user_install() {
    let home = tempfile::tempdir().expect("home");
    let pip = fake(
        &home.path().join("Library/Python/3.14/bin"),
        "graphify 9.9.70",
        0,
    );
    let at = home.path().display().to_string();
    assert!(candidates(&env(""), &at).contains(&pip));
    assert_eq!(resolved(home.path(), &env(LAUNCHD_PATH)), pip);
}

#[test]
fn graphify_bin_wins() {
    let home = tempfile::tempdir().expect("home");
    fake(&home.path().join(".local/bin"), "graphify 9.9.99", 0);
    let pinned = home.path().join("pinned/graphify").display().to_string();
    let mut env = env(LAUNCHD_PATH);
    env.push(("GRAPHIFY_BIN".into(), pinned.clone()));
    assert_eq!(resolved(home.path(), &env), pinned);
}

#[test]
fn falls_back_to_the_bare_name() {
    let installed = ["/opt/homebrew/bin/graphify", "/usr/local/bin/graphify"];
    if installed.iter().any(|p| Path::new(p).exists()) {
        return;
    }
    let home = tempfile::tempdir().expect("home");
    assert_eq!(resolved(home.path(), &env(LAUNCHD_PATH)), "graphify");
}

#[test]
fn reads_the_version() {
    let d = tempfile::tempdir().expect("dir");
    let env = env(LAUNCHD_PATH);
    assert_eq!(
        version(&fake(&d.path().join("a"), "graphify 0.9.65", 0), &env),
        Some([0, 9, 65])
    );
    assert_eq!(version(&fake(&d.path().join("b"), "boom", 1), &env), None);
    assert_eq!(
        version(&d.path().join("missing").display().to_string(), &env),
        None
    );
}

#[tokio::test]
async fn a_missing_program_gets_the_install_hint() {
    let mut p = project();
    let gone = p.base().join("no-such-graphify").display().to_string();
    p.set("GRAPHIFY_BIN", &gone);
    let r = p
        .call("graph_query", serde_json::json!({"question": "x"}))
        .await;
    assert!(r.text.contains("graphify CLI not found"), "{}", r.text);
}

#[test]
fn takes_the_interpreter_from_the_shebang() {
    let d = tempfile::tempdir().expect("dir");
    let interpreter = script(&d.path().join("python"), "");
    let bin = write(
        &d.path().join("graphify"),
        &format!("#!{interpreter}\nfrom graphify.__main__ import main\n"),
    );
    assert_eq!(python(&bin), interpreter);
}

#[test]
fn falls_back_to_python3() {
    let d = tempfile::tempdir().expect("dir");
    let env_shebang = write(&d.path().join("graphify-env"), "#!/usr/bin/env python3\n");
    let gone = write(
        &d.path().join("graphify-gone"),
        &format!("#!{}\n", d.path().join("no-such-python").display()),
    );
    let absent = d.path().join("absent").display().to_string();
    for bin in [env_shebang, gone, absent] {
        assert_eq!(python(&bin), "python3", "{bin}");
    }
}

fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn turns_the_skill_refresh_off_and_keeps_the_rest() {
    let base = vec![
        ("PATH".to_string(), "/bin".to_string()),
        ("HOME".into(), "/h".into()),
    ];
    let out = graphify_env(&base, 8);
    assert_eq!(get(&out, "GRAPHIFY_NO_AUTO_REFRESH"), Some("1"));
    assert_eq!(get(&out, "GRAPHIFY_BACKEND"), Some("none"));
    assert_eq!(get(&out, "GRAPHIFY_NO_TIPS"), Some("1"));
    assert_eq!(
        (get(&out, "PATH"), get(&out, "HOME")),
        (Some("/bin"), Some("/h"))
    );
}

#[test]
fn caps_the_workers_and_an_explicit_value_wins() {
    let set = |v: &str| vec![("GRAPHIFY_MAX_WORKERS".to_string(), v.to_string())];
    let workers = |env: &[(String, String)]| {
        get(&graphify_env(env, 18), "GRAPHIFY_MAX_WORKERS").map(str::to_string)
    };
    assert_eq!(workers(&[]).as_deref(), Some("6"));
    assert_eq!(workers(&set("3")).as_deref(), Some("3"));
    assert_eq!(workers(&set("  ")).as_deref(), Some("6"));
}

#[test]
fn scales_the_cap_with_the_machine() {
    assert_eq!(
        [1, 2, 4, 8, 12, 18, 64].map(max_workers),
        [2, 2, 2, 4, 6, 6, 6]
    );
}

#[test]
fn names_the_reinstall_for_a_missing_module() {
    let stderr = "Traceback (most recent call last):\nModuleNotFoundError: No module named 'anyio'. Did you mean: '_pyio'?";
    assert_eq!(
        extras_hint("Command failed: graphify query x", stderr),
        Some(EXTRAS_HINT)
    );
    assert!(EXTRAS_HINT.contains("graphifyy[mcp]"));
    assert_eq!(extras_hint("exit 3", ""), None);
    assert_eq!(extras_hint("x", "No module named 'numpy'"), None);
}

#[test]
fn flags_versions_under_the_floor() {
    assert_eq!(MIN_VERSION, [0, 9, 68]);
    assert!(below_minimum(Some([0, 9, 65])));
    for v in [Some([0, 9, 68]), Some([0, 10, 0]), None] {
        assert!(!below_minimum(v), "{v:?}");
    }
}
