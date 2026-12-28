//! ADR-0127 §5 — the side doors a tab's model must not use.
//!
//! MARVIN's control routes and the supervisor's data directory are a way for a
//! model to answer its own confirm, delegate itself, or message another tab as
//! the supervisor. Both are a hard deny, in `auto` and `full` as in `gated`.
//!
//! Matched on what a call NAMES, after URL-decoding and collapsing repeated
//! slashes. A model that hides the path (a variable, a glob, a relative path)
//! evades any string rule.

use serde_json::Value;

use crate::env::PolicyEnv;
use crate::js::{self, js_re};
use crate::policy::{ToolPolicyClass, ToolPolicyDecision};

/// The control paths; each must not be followed by a letter.
const CONTROL: &[&str] = &[
    "supervisor",
    "confirm",
    "chat",
    "sessions",
    "worktrees",
    "notices",
    "models/roles",
    "_rust",
];

/// Ports a MARVIN serves on beside this one's own: the user's, the Rust engine
/// and the original behind it (RUST-009).
const OTHER_PORTS: &[&str] = &["3030", "3130", "3131"];

/// Data folders beside this process's own, under the home.
const HOME_DATA: &[&str] = &[".marvin", ".marvin-rust"];

/// Does `rest` start with a control path?
fn control_at(rest: &[u8]) -> bool {
    CONTROL.iter().any(|c| {
        rest.len() >= c.len()
            && rest[..c.len()].eq_ignore_ascii_case(c.as_bytes())
            && !rest.get(c.len()).is_some_and(u8::is_ascii_alphabetic)
    })
}

/// `decodeURIComponent`: None where it throws.
fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let byte_at = |i: usize| -> Option<u8> {
        let hex = |c: u8| char::from(c).to_digit(16);
        match b.get(i..i + 3)? {
            [b'%', h, l] => u8::try_from(hex(*h)? * 16 + hex(*l)?).ok(),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let first = byte_at(i)?;
        let len = match first {
            0..=0x7f => 1,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return None,
        };
        let mut seq = [first, 0, 0, 0];
        for (k, slot) in seq.iter_mut().enumerate().take(len).skip(1) {
            *slot = byte_at(i + 3 * k)?;
        }
        out.extend_from_slice(std::str::from_utf8(&seq[..len]).ok()?.as_bytes());
        i += 3 * len;
    }
    String::from_utf8(out).ok()
}

fn normalise(s: &str) -> String {
    let mut out = s.to_string();
    for _ in 0..3 {
        match decode_uri_component(&out) {
            Some(d) if d != out => out = d,
            _ => break,
        }
    }
    js_re!(r"/{2,}").replace_all(&out, "/").into_owned()
}

fn names_control_route(s: &str, port: &str) -> bool {
    let n = normalise(s);
    let lower = n.to_ascii_lowercase();
    let after = |at: usize| control_at(&n.as_bytes()[at..]);
    let direct = format!(":{port}/api/");
    if lower
        .match_indices(&direct)
        .any(|(at, m)| after(at + m.len()))
    {
        return true;
    }
    // A network tool in command position (so `grep "http://…"` is not one).
    let network = js_re!(
        r"(?:^|[\s|;&(])(?:nc|ncat|netcat|socat|telnet|curl|wget|http|xh)\s|/dev/(?:tcp|udp)/|(?:^|[\s|;&(])(?:node|deno|bun)\s+(?:-e|--eval|-p)\s|(?:^|[\s|;&(])python3?\s+-c\s|(?:^|[\s|;&(])(?:ruby|perl)\s+-e\s"
    );
    if !network.is_match(&lower) {
        return false;
    }
    let b = n.as_bytes();
    let port_alone = b.windows(port.len()).enumerate().any(|(at, w)| {
        w == port.as_bytes()
            && !(at > 0 && b[at - 1].is_ascii_digit())
            && !b.get(at + port.len()).is_some_and(u8::is_ascii_digit)
    });
    // Every `/api/`, overlapping ones too: `/api/api/chat` holds two.
    port_alone
        && (0..lower.len()).any(|at| lower.as_bytes()[at..].starts_with(b"/api/") && after(at + 5))
}

/// `/(?!\.\.\/)[^/\s"']+\/\.\.(?=\/)` replaced by nothing, everywhere.
fn drop_dot_dots(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('/') {
        out.push_str(&rest[..at]);
        let here = &rest[at..];
        let segment = &here[1..];
        let end = segment
            .find(|c: char| c == '/' || c == '"' || c == '\'' || js::is_space(c))
            .unwrap_or(segment.len());
        if end > 0 && !here.starts_with("/../") && segment[end..].starts_with("/../") {
            rest = &here[1 + end + 3..];
        } else {
            out.push('/');
            rest = segment;
        }
    }
    out.push_str(rest);
    out
}

/// Does `s` name the supervisor's folder or the engine's lock, in either data
/// folder?
fn names_supervisor_dir(s: &str, env: &PolicyEnv) -> bool {
    // `./`, `x/..` and another case name the same folder.
    let n = normalise(s);
    let mut n = js_re!(r"/(?:\./)+").replace_all(&n, "/").into_owned();
    for _ in 0..4 {
        n = drop_dot_dots(&n);
    }
    let n = n.to_lowercase();
    let mut folders = vec![
        env.data_dir.clone(),
        "$MARVIN_DATA_DIR".into(),
        "${MARVIN_DATA_DIR}".into(),
    ];
    for name in HOME_DATA {
        for home in [env.home.as_str(), "~", "$HOME", "${HOME}"] {
            folders.push(format!("{home}/{name}"));
        }
    }
    folders.iter().any(|folder| {
        ["supervisor", "engine.lock"]
            .iter()
            .any(|own| n.contains(&format!("{folder}/{own}").to_lowercase()))
    })
}

fn deny(reason: &str) -> ToolPolicyDecision {
    ToolPolicyDecision {
        class: ToolPolicyClass::Deny,
        reason: reason.to_string(),
    }
}

/// A hard deny for a tab tool call that names a side door, or None.
pub fn supervisor_boundary_denial(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
) -> Option<ToolPolicyDecision> {
    let strings: Vec<&str> = [
        "command",
        "url",
        "file_path",
        "notebook_path",
        "path",
        "pattern",
        "glob",
    ]
    .iter()
    .filter_map(|key| input.get(key).and_then(Value::as_str))
    .filter(|v| !v.is_empty())
    .collect();
    if strings.is_empty() {
        return None;
    }
    if (name == "Bash" || name == "WebFetch")
        && strings.iter().any(|s| {
            std::iter::once(env.sidecar_port.as_str())
                .chain(OTHER_PORTS.iter().copied())
                .any(|port| names_control_route(s, port))
        })
    {
        return Some(deny(
            "Refused (ADR-0127): a tab may not drive MARVIN's own control API (confirm, chat, sessions, worktrees, \
             roles, supervisor). Answering a confirm or messaging a tab is the user's act, or the supervisor's through \
             its own policy — never a tab's. `/api/health` stays open.",
        ));
    }
    if strings.iter().any(|s| names_supervisor_dir(s, env)) {
        return Some(deny(
            "Refused (ADR-0127): the supervisor's data directory (its token, state and ledger) is off limits to a tab.",
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn env() -> PolicyEnv {
        PolicyEnv {
            home: "/home/u".into(),
            cwd: "/w".into(),
            sidecar_port: "4555".into(),
            data_dir: "/home/u/.marvin-rust".into(),
        }
    }

    fn refused(name: &str, input: Value) -> bool {
        supervisor_boundary_denial(&env(), name, &input).is_some()
    }

    /// `MARVIN_RUST_REPLACES=1`: the engine's port is 3030 and its folder
    /// `~/.marvin`, and both stay closed to a tab.
    #[test]
    fn in_the_normal_marvins_place_its_port_and_folder_are_closed() {
        let env = PolicyEnv {
            home: "/home/u".into(),
            cwd: "/w".into(),
            sidecar_port: "3030".into(),
            data_dir: "/home/u/.marvin".into(),
        };
        let refused =
            |name: &str, input: Value| supervisor_boundary_denial(&env, name, &input).is_some();
        for route in ["chat", "confirm", "supervisor", "_rust/status"] {
            for host in ["127.0.0.1", "localhost", "[::1]"] {
                let command = format!("curl -X POST http://{host}:3030/api/{route}");
                assert!(refused("Bash", json!({"command": command})), "{command}");
            }
        }
        for path in [
            "/home/u/.marvin/supervisor/token",
            "~/.marvin/engine.lock",
            "$MARVIN_DATA_DIR/supervisor/token",
        ] {
            assert!(refused("Read", json!({"file_path": path})), "{path}");
            assert!(
                refused("Bash", json!({"command": format!("rm {path}")})),
                "{path}"
            );
        }
    }

    #[test]
    fn every_marvin_port_is_a_side_door() {
        for port in ["4555", "3030", "3130", "3131"] {
            for route in ["chat", "confirm", "supervisor", "_rust/status"] {
                let command = format!("curl -X POST http://127.0.0.1:{port}/api/{route}");
                assert!(refused("Bash", json!({"command": command})), "{command}");
            }
            let health = format!("curl http://127.0.0.1:{port}/api/health");
            assert!(!refused("Bash", json!({"command": health})), "{health}");
        }
    }

    #[test]
    fn both_data_folders_are_closed() {
        for folder in [
            "/home/u/.marvin",
            "/home/u/.marvin-rust",
            "~/.marvin",
            "~/.marvin-rust",
            "$HOME/.marvin-rust",
            "${MARVIN_DATA_DIR}",
        ] {
            for own in ["supervisor/token", "engine.lock"] {
                let path = format!("{folder}/{own}");
                assert!(refused("Read", json!({"file_path": path})), "{path}");
                assert!(refused("Bash", json!({"command": format!("rm {path}")})));
            }
        }
        assert!(!refused(
            "Read",
            json!({"file_path": "/home/u/.marvin/sessions/a"})
        ));
        assert!(!refused("Read", json!({"file_path": "/w/engine.lock"})));
    }
}
