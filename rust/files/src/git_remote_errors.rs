//! `git-remote-errors.ts`: what a failed remote command meant.

use serde_json::json;

use crate::reply::Reply;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Classified {
    pub code: &'static str,
    pub remedy: &'static str,
    pub http_status: u16,
}

pub fn classify_remote_stderr(stderr: &str) -> Classified {
    let lower = stderr.to_lowercase();
    let has = |text: &str| lower.contains(text);
    let (code, remedy, http_status) = if has("permission denied (publickey)") {
        (
            "auth-publickey",
            "check your SSH key is loaded (`ssh-add -l`) and authorised for the remote",
            502,
        )
    } else if has("could not read username")
        || has("authentication failed")
        || has("invalid credentials")
        || has("support for password authentication")
    {
        (
            "auth-failed",
            "configure a git credential helper (osxkeychain / gh auth / 1password-cli)",
            502,
        )
    } else if has("could not resolve host")
        || has("network is unreachable")
        || has("connection refused")
        || has("connection timed out")
    {
        (
            "network",
            "check network connectivity to the remote host",
            502,
        )
    } else if has("rejected") || has("non-fast-forward") {
        (
            "non-fast-forward",
            "pull first, or push with --force-with-lease if you truly need to overwrite",
            409,
        )
    } else if has("no upstream") {
        (
            "no-upstream",
            "set an upstream with `git push -u <remote> <branch>` in the terminal",
            409,
        )
    } else if has("does not appear to be a git repository") {
        (
            "no-remote",
            "check the remote URL or run `git remote -v`",
            502,
        )
    } else if has("conflict") && (has("merge") || has("automatic")) {
        (
            "merge-conflict",
            "resolve the conflicts in the editor, stage the fix, and commit (or run `git merge --abort` to back out)",
            409,
        )
    } else {
        ("git-failed", "inspect the stderr below for details", 502)
    };
    Classified {
        code,
        remedy,
        http_status,
    }
}

pub fn remote_error_response(stderr: &str) -> Reply {
    let c = classify_remote_stderr(stderr);
    Reply::json(
        c.http_status,
        &json!({ "error": c.code, "stderr": stderr, "remedy": c.remedy }),
    )
}
