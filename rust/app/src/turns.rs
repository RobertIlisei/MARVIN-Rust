//! RUST-009: until the gate knows every ported part, no request may start,
//! resume or answer into a turn, or run a model, and the original behind the
//! door may not start one by itself. `MARVIN_RUST_ALLOW_TURNS=1` lifts both.

use std::path::Path;

use axum::http::Method;
use serde_json::Value;

pub const REFUSAL: &str = "MARVIN Rust does not start, resume or answer into a turn, and runs no \
    model, while its gate does not know every ported part (RUST-009). Set \
    MARVIN_RUST_ALLOW_TURNS=1 to allow it.";

/// Every route of the original that can do one of these, for any method that
/// is not a read. A trailing `/*` covers what lies below.
const TURN_ROUTES: &[&str] = &[
    "/api/chat",
    "/api/confirm",
    "/api/confirm/answer",
    "/api/sessions/continue",
    "/api/sessions/resume",
    "/api/sessions/sync",
    "/api/audit",
    "/api/practice/draft",
    "/api/skills/discover",
    "/api/git/commit-message",
    "/api/proxy/openrouter/*",
    "/api/supervisor",
    "/api/supervisor/inbox",
    "/api/supervisor/decided",
    "/api/supervisor/commands",
    "/api/supervisor/grants",
    "/api/supervisor/machine",
    "/api/supervisor/reminders",
    "/api/supervisor/report",
    "/api/supervisor/mandates",
    "/api/supervisor/merge",
    "/api/supervisor/message",
    "/api/supervisor/pull",
    "/api/supervisor/queue",
    "/api/supervisor/templates",
    "/api/supervisor/web",
];

/// What installs, updates, moves or removes something under `~/.claude`.
const SHARED_WRITES: [&str; 11] = [
    "/api/skills/park",
    "/api/skills/scaffold",
    "/api/skills/add",
    "/api/plugins/install",
    "/api/library/check",
    "/api/library/preview",
    "/api/library/apply",
    "/api/library/back",
    "/api/library/remove",
    "/api/library/source",
    "/api/library/prefs",
];
pub const SHARED_REFUSAL: &str = "Skills and plugins are shared with the normal MARVIN. Manage \
    these in MARVIN.";

/// Refused in the separate app, which only reads `~/.claude`.
pub fn is_shared_write(method: &Method, path: &str) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && SHARED_WRITES.contains(&normalise(path).as_str())
}

fn hex(byte: Option<&u8>) -> Option<u8> {
    match byte? {
        b @ b'0'..=b'9' => Some(b - b'0'),
        b @ b'a'..=b'f' => Some(b - b'a' + 10),
        b @ b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Every spelling the original might route to the same handler reads alike.
fn normalise(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let escaped = (b == b'%')
            .then(|| Some(hex(bytes.get(i + 1))? * 16 + hex(bytes.get(i + 2))?))
            .flatten();
        decoded.push(escaped.unwrap_or(b));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    let text = String::from_utf8_lossy(&decoded)
        .to_ascii_lowercase()
        .replace('\\', "/");
    let joined: Vec<&str> = text.split('/').filter(|s| !s.is_empty()).collect();
    let joined = format!("/{}", joined.join("/"));
    joined.strip_suffix(".rsc").unwrap_or(&joined).to_string()
}

/// Would this request start, resume or answer into a turn, or run a model?
pub fn is_turn_request(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    let path = normalise(path);
    TURN_ROUTES
        .iter()
        .any(|route| match route.strip_suffix("/*") {
            Some(base) => path == base || path.starts_with(&format!("{base}/")),
            None => path == *route,
        })
}

/// What the original would record as the user's own answer or setting whoever
/// sent it, because it knows of no key.
pub fn is_the_users(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    let path = format!("{}/", normalise(path));
    ["/api/confirm/", "/api/supervisor/"]
        .iter()
        .any(|base| path.starts_with(base))
}

fn read(file: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// A file that is there but cannot be judged counts.
fn pending(file: &Path, idle: impl Fn(&Value) -> bool) -> bool {
    file.exists() && !read(file).is_some_and(|v| idle(&v))
}

fn empty_list(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
}

fn entries(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}

/// What the original would act on by itself once it runs: it has no switch for
/// any of these (`instrumentation.ts`, the supervisor loop), so their presence
/// is what gets refused.
pub fn self_starting(data_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut add = |file: &Path, what: &str| found.push(format!("{what} ({})", file.display()));
    for file in entries(&data_dir.join("wakeups")) {
        if file.extension().is_some_and(|e| e == "json")
            && pending(&file, |v| empty_list(v, "wakeups"))
        {
            add(&file, "a scheduled wakeup");
        }
    }
    let jobs = data_dir.join("background-jobs.json");
    if pending(&jobs, |v| empty_list(v, "jobs")) {
        add(&jobs, "an interrupted background job");
    }
    for project in entries(&data_dir.join("supervisor")) {
        let state = project.join("state.json");
        if pending(&state, |v| {
            v.get("mode").and_then(Value::as_str) == Some("off")
        }) {
            add(&state, "a supervisor that is on");
        }
        let queue = project.join("queue.json");
        let waiting = |v: &Value| {
            v.get("entries")
                .and_then(Value::as_array)
                .is_some_and(|all| {
                    all.iter().all(|e| {
                        !matches!(
                            e.get("status").and_then(Value::as_str),
                            Some("queued" | "opening")
                        )
                    })
                })
        };
        if pending(&queue, waiting) {
            add(&queue, "a queued tab");
        }
    }
    found.sort();
    found
}

/// Why the engine does not start, if turns are off and the data folder holds
/// something that would start one.
pub fn check_data_dir(data_dir: &Path) -> Result<(), String> {
    let found = self_starting(data_dir);
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The data folder holds what the original engine would turn into a turn on its own: {}. \
         {REFUSAL} Or remove those files to start.",
        found.join("; ")
    ))
}

/// With turns not allowed the Rust engine builds no supervisor loop: one that is
/// on, or a tab queued for it, is not left to stand still without a word.
pub fn check_supervisor(data_dir: &Path) -> Result<(), String> {
    let found: Vec<String> = self_starting(data_dir)
        .into_iter()
        .filter(|f| f.starts_with("a supervisor") || f.starts_with("a queued tab"))
        .collect();
    if found.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The data folder has work for the supervisor: {}. {REFUSAL} Or switch it off with \
         MARVIN_RUST_TURNS=original, or remove those files.",
        found.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_route_and_its_other_spellings_are_refused_for_writes() {
        for route in TURN_ROUTES {
            let route = route.replace("/*", "/v1/messages");
            for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
                assert!(is_turn_request(&method, &route), "{route}");
            }
            assert!(!is_turn_request(&Method::GET, &route), "{route}");
        }
        for spelling in [
            "/api/chat/",
            "//api///chat",
            "/API/Chat",
            "/api/%63hat",
            "/api%2Fchat",
            "/api\\chat",
            "/api/chat.rsc",
        ] {
            assert!(is_turn_request(&Method::POST, spelling), "{spelling}");
        }
    }

    #[test]
    fn other_writes_pass() {
        for path in [
            "/api/chat/cancel",
            "/api/backlog",
            "/api/sessions/plans",
            "/api/supervisor/follows",
            "/api/chatter",
            "/api/proxy/openrouterx",
            "/%",
            "/%zz",
        ] {
            assert!(!is_turn_request(&Method::POST, path), "{path}");
        }
    }

    fn put(dir: &Path, rel: &str, text: &str) {
        let file = dir.join(rel);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dirs");
        std::fs::write(file, text).expect("write");
    }

    #[test]
    fn an_empty_or_idle_data_folder_starts() {
        let dir = tempfile::tempdir().expect("temp");
        assert_eq!(
            self_starting(&dir.path().join("none")),
            Vec::<String>::new()
        );
        put(dir.path(), "wakeups/a.json", r#"{"wakeups":[]}"#);
        put(dir.path(), "background-jobs.json", r#"{"jobs":[]}"#);
        put(dir.path(), "supervisor/p/state.json", r#"{"mode":"off"}"#);
        put(
            dir.path(),
            "supervisor/p/queue.json",
            r#"{"entries":[{"status":"opened"}]}"#,
        );
        put(dir.path(), "supervisor/token", "x");
        assert_eq!(check_data_dir(dir.path()), Ok(()));
    }

    #[test]
    fn the_rust_engine_refuses_only_the_supervisors_work() {
        let dir = tempfile::tempdir().expect("temp");
        put(dir.path(), "wakeups/a.json", r#"{"wakeups":[{"id":"w"}]}"#);
        put(
            dir.path(),
            "background-jobs.json",
            r#"{"jobs":[{"id":"j"}]}"#,
        );
        assert_eq!(check_supervisor(dir.path()), Ok(()));
        put(
            dir.path(),
            "supervisor/p/state.json",
            r#"{"mode":"shadow"}"#,
        );
        assert!(check_supervisor(dir.path()).is_err());
    }

    #[test]
    fn each_thing_that_starts_by_itself_is_named() {
        for (rel, text) in [
            ("wakeups/a.json", r#"{"wakeups":[{"id":"w"}]}"#),
            ("wakeups/b.json", "{broken"),
            ("background-jobs.json", r#"{"jobs":[{"id":"j"}]}"#),
            ("supervisor/p/state.json", r#"{"mode":"shadow"}"#),
            ("supervisor/p/state.json", "{broken"),
            (
                "supervisor/p/queue.json",
                r#"{"entries":[{"status":"queued"}]}"#,
            ),
        ] {
            let dir = tempfile::tempdir().expect("temp");
            put(dir.path(), rel, text);
            let why = check_data_dir(dir.path()).expect_err(rel);
            assert!(why.contains(rel), "{why}");
        }
    }
}
