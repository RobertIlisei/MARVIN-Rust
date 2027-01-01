//! `friendlyError`: what the chat shows for a failure of the program.

use regex::Regex;

/// The program comes with the app, or the app gets it from Anthropic and has a
/// menu item for that.
pub const NO_PROGRAM: &str = "The claude program that belongs to MARVIN is missing, so nothing was sent. \
    Choose MARVIN > Get the Claude Program. If the menu does not have it, quit MARVIN and install it again. \
    A claude that you installed yourself is not used in its place. \
    (An engine that was started by hand takes the program from MARVIN_RUST_CLAUDE.)";

fn matches(pattern: &str, raw: &str) -> bool {
    Regex::new(pattern).is_ok_and(|r| r.is_match(raw))
}

/// The program refused to send a session's history on another sign-in.
fn account_changed(raw: &str) -> bool {
    matches(
        r"--allow-account-switch|this run would send its history|belongs to another account|can't continue on your current sign-in",
        raw,
    )
}

/// A failure that the app offers a way out of.
pub fn code(raw: &str) -> Option<&'static str> {
    account_changed(raw).then_some("account-changed")
}

pub fn error(raw: &str, engine_stopping: bool) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if matches(r"(?i)updated our Consumer Terms", raw) {
        return "Anthropic account needs to accept the updated Consumer Terms. Open https://claude.ai with the email shown in `claude /status`, accept the banner, then retry. (Original error: see logs.)".into();
    }
    if matches(r"ENOENT.*claude(?-u:\b)", raw) || matches(r"spawn claude ENOENT", raw) {
        return NO_PROGRAM.into();
    }
    if matches(
        r"(?i)API key not found|invalid x-api-key|401.*authentication",
        raw,
    ) {
        return "Anthropic credentials missing or invalid. Set ANTHROPIC_API_KEY in your shell, or run `claude auth login`. Then restart MARVIN.".into();
    }
    if account_changed(raw) {
        return "This session was started with another account or key than the one you use now. Nothing was sent. To go on here, sign in again with the one it was started with. To use the one you have now, start a new tab.".into();
    }
    if matches(r"exited with code 143(?-u:\b)", raw) {
        return "Turn cancelled (subprocess received SIGTERM — usually Stop / ⌘.).".into();
    }
    let killed = matches(
        r"Claude Code process terminated by signal SIGKILL(?-u:\b)",
        raw,
    );
    if matches(r"exited with code 137(?-u:\b)", raw) || (killed && !engine_stopping) {
        return "Turn killed (subprocess received SIGKILL — likely out-of-memory).".into();
    }
    raw.into()
}
