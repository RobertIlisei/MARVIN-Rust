//! `friendlyError`: what the chat shows for a failure of the program.

use regex::Regex;

fn matches(pattern: &str, raw: &str) -> bool {
    Regex::new(pattern).is_ok_and(|r| r.is_match(raw))
}

pub fn error(raw: &str, engine_stopping: bool) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if matches(r"(?i)updated our Consumer Terms", raw) {
        return "Anthropic account needs to accept the updated Consumer Terms. Open https://claude.ai with the email shown in `claude /status`, accept the banner, then retry. (Original error: see logs.)".into();
    }
    if matches(r"ENOENT.*claude(?-u:\b)", raw) || matches(r"spawn claude ENOENT", raw) {
        return "Claude Code CLI not found on PATH. Install with `npm install -g @anthropic-ai/claude-code`, or point MARVIN at it via MARVIN_CLAUDE_BIN.".into();
    }
    if matches(
        r"(?i)API key not found|invalid x-api-key|401.*authentication",
        raw,
    ) {
        return "Anthropic credentials missing or invalid. Set ANTHROPIC_API_KEY in your shell, or run `claude auth login`. Then restart MARVIN.".into();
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
