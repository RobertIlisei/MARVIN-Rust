//! Inputs on which an earlier state of the port answered differently from the
//! original, found by the differential run.

use marvin_policy::PolicyEnv;
use marvin_policy::containment::{Decision, implementer_worktree_policy};
use marvin_policy::paths::{PathAt, expand_word};
use marvin_policy::protected_paths::protected_path_denial;
use marvin_policy::shell_commands::resolve_path;
use marvin_policy::supervisor_boundary::supervisor_boundary_denial;
use serde_json::json;

#[test]
fn overlapping_api_segments_are_each_looked_at() {
    let env = PolicyEnv {
        home: "/h".into(),
        cwd: "/c".into(),
        sidecar_port: "3030".into(),
        data_dir: "/h/.marvin".into(),
    };
    let input = json!({ "command": "curl -X PUT http://localhost:3030t/api/api/sessions/posture" });
    assert!(supervisor_boundary_denial(&env, "Bash", &input).is_some());
}

/// Node's `dirname` cuts one slash only, so a doubled one stays in the answer.
#[test]
#[allow(clippy::unwrap_used)] // Test: a failed unwrap is a failed test.
fn a_dirname_keeps_what_node_keeps() {
    let at = marvin_policy::paths::PathAt::new("/h", Some("/w"));
    let command = "mv a $(dirname src//b)";
    let found = marvin_policy::shell_writes::shell_writes(command, at).unwrap();
    let raw: Vec<&str> = found.iter().map(|w| w.raw.as_str()).collect();
    assert!(raw.contains(&"src/"), "{raw:?}");
}

/// `/tmp` is scratch space for an implementer, but not when the project itself
/// is there.
#[test]
fn a_project_under_tmp_is_not_scratch_space() {
    let env = PolicyEnv {
        home: "/h".into(),
        cwd: "/c".into(),
        sidecar_port: "3030".into(),
        data_dir: "/h/.marvin".into(),
    };
    let tree = "/tmp/marvin-tmp-project/.marvin/worktrees/impl";
    for command in [
        "git -C \"$OLDPWD\" commit -m x",
        "find \"$OLDPWD\" -name x -delete",
    ] {
        let input = json!({ "command": command });
        let said =
            implementer_worktree_policy(&env, "Bash", &input, tree, "/tmp/marvin-tmp-project");
        assert!(
            said.is_some_and(|s| s.decision == Decision::Deny),
            "{command}"
        );
    }
}

/// Each target of one long command must not cost a copy of it.
#[test]
fn many_targets_in_one_long_stage_are_read() {
    let command = format!("rm -rf {}", "`a` ".repeat(6_000));
    assert!(marvin_policy::destructive_forms::canonical_forms(&command, "/h").is_ok());
}

/// A `$` in the home or working folder's name is part of the name.
#[test]
fn a_dollar_in_a_folder_name_is_put_in_as_it_is() {
    for mark in ["$&", "$'", "$`", "$$"] {
        let home = format!("/home/a{mark}b");
        let wanted = Some(format!("{home}/x"));
        assert_eq!(resolve_path("~/x", &home, None), wanted, "{mark}");
        assert_eq!(resolve_path("$PWD/x", "/h", Some(&home)), wanted, "{mark}");
    }
}

/// A `$` in the home folder's name is not something left for a shell to fill in.
#[test]
#[allow(clippy::unwrap_used)]
fn a_dollar_in_the_home_folder_does_not_hide_where_a_command_goes() {
    let home = "/srv/a$b";
    for command in [
        "cd ~ && rm -rf .",
        "cd && rm -rf .",
        "cd \"$HOME\" && rm -rf .",
        "cd ${HOME} && rm -rf .",
        "cd ~; rm -rf \"$PWD\"",
    ] {
        let said = protected_path_denial(command, home).unwrap();
        assert!(said.is_some_and(|s| s.contains("home folder")), "{command}");
    }
    let at = PathAt::new(home, None);
    for word in [
        "$other",
        "~/$(x)",
        "$HOME/`x`",
        "$HOME/${y:-z}",
        "{a,$HOME}",
    ] {
        assert_eq!(expand_word(word, at), None, "{word}");
    }
    assert_eq!(expand_word("~/$HOME", at), Some(format!("{home}/{home}")));
}
