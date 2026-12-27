//! Guards for user-supplied values that travel into `git` argv (ADR-0012). A
//! ref named `--upload-pack=/bin/sh` would still be read by git as a flag.

use crate::js::{self, js_re};

/// Letters, digits, `.`, `_`, `/`, `-`, 1..250, and none of the shapes git
/// reads as something else.
pub fn is_safe_ref(name: &str) -> bool {
    !name.is_empty()
        && js::len16(name) <= 250
        && js_re!(r"^[A-Za-z0-9._/-]+$").is_match(name)
        && !name.starts_with('-')
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
}

/// Pathspec guard: never a flag, never pathspec magic.
pub fn is_safe_pathspec(p: &str) -> bool {
    !p.is_empty()
        && js::len16(p) <= 1024
        && !p.contains('\0')
        && !p.starts_with('-')
        && !p.starts_with(':')
}

pub fn is_safe_remote(name: &str) -> bool {
    !name.is_empty()
        && js::len16(name) <= 100
        && js_re!(r"^[A-Za-z0-9][A-Za-z0-9._-]*$").is_match(name)
}

/// Messages travel via stdin, so only NUL and runaway length are refused.
pub fn is_safe_commit_message(msg: &str) -> bool {
    !js::trim(msg).is_empty() && js::len16(msg) <= 16_384 && !msg.contains('\0')
}

/// Each one is an RCE or sandbox-escape vector.
const FORBIDDEN_FLAG_PREFIXES: &[&str] = &[
    "-c",
    "-C",
    "--exec-path",
    "--git-dir",
    "--work-tree",
    "--upload-pack",
    "--receive-pack",
    "--config-env",
    "--super-prefix",
];

/// The first forbidden flag in `argv`, if any.
pub fn contains_forbidden_flag<S: AsRef<str>>(argv: &[S]) -> Option<&'static str> {
    argv.iter().find_map(|arg| {
        let arg = arg.as_ref();
        FORBIDDEN_FLAG_PREFIXES.iter().copied().find(|bad| {
            arg.strip_prefix(bad)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
        })
    })
}
