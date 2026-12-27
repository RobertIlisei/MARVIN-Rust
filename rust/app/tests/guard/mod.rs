//! The engine a test starts finds `gh` and `glab` ahead of any `PATH` the test
//! gives it, so it runs where the installed ones cannot be started and nothing
//! outside this machine can be reached. A test's own stand-ins, which live in
//! temporary folders, run.

use std::process::Command;

const PROFILE: &str = concat!(
    r#"(version 1)(allow default)"#,
    r#"(deny network-outbound (remote ip))(allow network-outbound (remote ip "localhost:*"))"#,
    r#"(deny process-exec (regex #"/(gh|glab|claude)$"))"#,
    r#"(deny process-exec (regex #"/share/claude/versions/"))"#,
    r#"(allow process-exec (regex #"^/private/(var/folders|tmp)/"))"#,
    r#"(allow process-exec (literal "/bin/ps") (with no-sandbox))"#,
);

pub fn engine() -> Command {
    let stand_ins = concat!(env!("CARGO_MANIFEST_DIR"), "/../guard/bin");
    let stand_ins = std::fs::canonicalize(stand_ins).expect("rust/guard/bin");
    let profile = format!(
        "{PROFILE}(allow process-exec (subpath \"{}\"))",
        stand_ins.display()
    );
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", &profile, env!("CARGO_BIN_EXE_marvin-engine")]);
    command
}

#[test]
fn the_installed_programs_do_not_start_in_the_engines_sandbox() {
    let mut command = engine();
    // The same profile, around a shell that looks for them.
    let profile = command.get_args().nth(1).expect("profile").to_owned();
    command = Command::new("/usr/bin/sandbox-exec");
    command.arg("-p").arg(profile).args(["/bin/sh", "-c"]);
    let looked = "for p in /opt/homebrew/bin/gh /opt/homebrew/bin/glab \"$HOME/.local/bin/claude\"; \
                  do [ -e \"$p\" ] && \"$p\" --version; done; true";
    let out = command.arg(looked).output().expect("sandbox-exec");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
}

#[test]
fn a_test_binary_finds_the_stand_ins_first() {
    let out = Command::new("/bin/sh")
        .args(["-c", "command -v gh glab claude; echo $GIT_ALLOW_PROTOCOL"])
        .output()
        .expect("sh");
    let said = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(lines.len(), 4, "{said}");
    assert!(
        lines[..3].iter().all(|l| l.contains("/guard/bin/")),
        "{said}"
    );
    assert_eq!(lines[3], "file", "{said}");
}
