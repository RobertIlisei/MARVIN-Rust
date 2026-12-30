//! What the original reads from the process: the home folder, the working
//! directory, the sidecar's port and MARVIN's data folder.

use std::sync::{Mutex, PoisonError};

use crate::{js, posix};

/// Everything the rules read from outside a call. Build it once per call with
/// [`PolicyEnv::from_process`], or by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyEnv {
    /// `os.homedir()`.
    pub home: String,
    /// Where a relative path starts: the engine's own folder, or the session's
    /// for the rules that ask about one call.
    pub cwd: String,
    /// The port the sidecar serves on (see [`sidecar_port`]).
    pub sidecar_port: String,
    /// MARVIN's data folder, absolute.
    pub data_dir: String,
}

fn var(name: &str) -> Option<String> {
    std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())
}

/// `os.homedir()`: `$HOME` when set, else the account's home.
pub fn home_dir() -> String {
    var("HOME")
        .or_else(|| std::env::home_dir().map(|p| p.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

fn working_dir() -> String {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".into())
}

static NOTED_PORT: Mutex<Option<String>> = Mutex::new(None);

fn is_port(s: &str) -> bool {
    (2..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// The port the sidecar actually serves on, as the first request saw it —
/// preferred over the environment. First wins: a later request carrying a
/// forged `Host` header cannot move the port this rule protects.
pub fn note_sidecar_port(port: Option<&str>) {
    let mut noted = NOTED_PORT.lock().unwrap_or_else(PoisonError::into_inner);
    if noted.is_none()
        && let Some(p) = port.filter(|p| is_port(p))
    {
        *noted = Some(p.to_string());
    }
}

/// The noted port, else `PORT`, else `MARVIN_PORT`, else 3030.
pub fn sidecar_port() -> String {
    if let Some(p) = NOTED_PORT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        return p;
    }
    port_from(var("PORT").or_else(|| var("MARVIN_PORT")).as_deref())
}

fn port_from(raw: Option<&str>) -> String {
    let p = js::trim(raw.unwrap_or("3030"));
    if is_port(p) {
        p.to_string()
    } else {
        "3030".to_string()
    }
}

/// Test seam: forget a port noted by an earlier request.
pub fn reset_noted_sidecar_port_for_tests() {
    *NOTED_PORT.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// `MARVIN_DATA_DIR` resolved, else `<HOME>/.marvin`.
pub fn data_dir_from(data_dir: Option<&str>, home: &str, cwd: &str) -> String {
    match data_dir.map(js::trim).filter(|r| !r.is_empty()) {
        Some(raw) => posix::resolve(cwd, &[raw]),
        None => posix::resolve(cwd, &[home, ".marvin"]),
    }
}

impl PolicyEnv {
    pub fn from_process() -> Self {
        let home = home_dir();
        let cwd = working_dir();
        let data_dir = data_dir_from(var("MARVIN_DATA_DIR").as_deref(), &home, &cwd);
        PolicyEnv {
            home,
            cwd,
            sidecar_port: sidecar_port(),
            data_dir,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `follows the sidecar's port when it is not 3030`: the environment half.
    #[test]
    fn the_port_comes_from_the_environment_or_is_3030() {
        assert_eq!(port_from(Some("4040")), "4040");
        assert_eq!(port_from(Some(" 4040\n")), "4040");
        assert_eq!(port_from(Some("1")), "3030");
        assert_eq!(port_from(Some("123456")), "3030");
        assert_eq!(port_from(Some("")), "3030");
        assert_eq!(port_from(None), "3030");
    }

    // `prefers the port a request arrived on` and `the first noted port wins`.
    // One test: the noted port is one value for the whole process.
    #[test]
    fn a_noted_port_wins_and_the_first_one_stays() {
        reset_noted_sidecar_port_for_tests();
        note_sidecar_port(Some("x1"));
        note_sidecar_port(None);
        note_sidecar_port(Some("8181"));
        note_sidecar_port(Some("9999"));
        assert_eq!(sidecar_port(), "8181");
        reset_noted_sidecar_port_for_tests();
    }

    #[test]
    fn the_data_dir_is_resolved_or_under_home() {
        assert_eq!(
            data_dir_from(Some(" /tmp/marvin-data-x "), "/h", "/c"),
            "/tmp/marvin-data-x"
        );
        assert_eq!(data_dir_from(Some("rel/../d"), "/h", "/c"), "/c/d");
        assert_eq!(data_dir_from(Some("  "), "/h", "/c"), "/h/.marvin");
        assert_eq!(data_dir_from(None, "/h", "/c"), "/h/.marvin");
    }
}
