//! Settings from the environment, and the start-up refusals of RUST-002.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use marvin_base::paths::DataDir;
use marvin_claude::installed::{ClaudeCode, Places};

use crate::guard::Guard;
use crate::{paths, turns};

/// The original's port. Never ours.
const FORBIDDEN_PORT: u16 = 3030;

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub original_port: u16,
    pub home: PathBuf,
    pub data_dir: PathBuf,
    /// Standalone `server.js` of the original engine.
    pub server_js: PathBuf,
    pub node: OsString,
    /// `PATH` for the child, as the Mac app builds it.
    pub search_path: String,
    /// The user's Claude Code, looked for anew at each start of it.
    pub claude: Arc<ClaudeCode>,
    pub guard: Guard,
    /// RUST-009: off unless `MARVIN_RUST_ALLOW_TURNS=1`.
    pub allow_turns: bool,
    /// The separate app "MARVIN Rust" (`MARVIN_RUST_APP=1`): folders are
    /// judged by their mark and `~/.claude` is only read.
    pub app: bool,
    /// `MARVIN_RUST_REPLACES=1`: this app is MARVIN itself, with its port and
    /// data folder, and there is no other version to keep out of the way of.
    pub replaces: bool,
    /// RUST-011: `MARVIN_RUST_TURNS=rust` runs the turn engine here and starts
    /// no original.
    pub rust_turns: bool,
}

fn rust_turns() -> Result<bool, String> {
    match env::var("MARVIN_RUST_TURNS").as_deref() {
        Err(env::VarError::NotPresent) | Ok("" | "original") => Ok(false),
        Ok("rust") => Ok(true),
        _ => Err("MARVIN_RUST_TURNS is `rust` or `original`".into()),
    }
}

fn port(name: &str, default: u16) -> Result<u16, String> {
    let port = match env::var(name) {
        Ok(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("{name} is not a port number: {raw}"))?,
        _ => default,
    };
    if port == FORBIDDEN_PORT {
        return Err(format!(
            "{name} is 3030, the port of the original MARVIN. MARVIN Rust refuses to use it."
        ));
    }
    if port == 0 {
        return Err(format!("{name} must not be 0"));
    }
    Ok(port)
}

/// The data folder may not be, hold or lie in `~/.marvin`, by any route.
pub fn check_data_dir(data_dir: &Path, home: &Path) -> Result<(), String> {
    let original = home.join(".marvin");
    let refuse = || {
        Err(format!(
            "The data folder {} resolves to the original MARVIN's folder ~/.marvin. \
             MARVIN Rust refuses to use it. Set MARVIN_RUST_DATA_DIR to another folder.",
            data_dir.display()
        ))
    };
    if paths::overlaps(data_dir, &original) {
        return refuse();
    }
    // A link inside the folder would let writes land there all the same.
    if let Ok(entries) = std::fs::read_dir(data_dir) {
        for entry in entries.flatten() {
            let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
            if is_link && paths::within(&entry.path(), &original) {
                return refuse();
            }
        }
    }
    Ok(())
}

/// The one port of the engine that takes the normal MARVIN's place. A test of a
/// debug build names a free one instead; a release build refuses to be told.
fn replacing_port(test: Option<String>, release: bool, standins: bool) -> Result<u16, String> {
    let port = match test {
        Some(_) if release => {
            return Err(
                "MARVIN_RUST_TEST_PORT is for the tests of a debug build, and this \
                        one refuses it."
                    .into(),
            );
        }
        Some(raw) => match raw.trim().parse::<u16>() {
            Ok(port) if port != 0 && port != FORBIDDEN_PORT => port,
            _ => return Err(format!("MARVIN_RUST_TEST_PORT is not a test port: {raw}")),
        },
        None if standins => {
            return Err(
                "Under MARVIN_TEST_STANDINS_ONLY the port 3030 is not used: set \
                        MARVIN_RUST_TEST_PORT."
                    .into(),
            );
        }
        None => FORBIDDEN_PORT,
    };
    match env::var("MARVIN_PORT") {
        Ok(raw) if !raw.trim().is_empty() && raw.trim().parse() != Ok(port) => Err(format!(
            "MARVIN_PORT is {raw}, and with MARVIN_RUST_REPLACES=1 the port is {port}."
        )),
        _ => Ok(port),
    }
}

/// The normal MARVIN's folder, as it finds it: `MARVIN_DATA_DIR`, else
/// `~/.marvin`. `MARVIN_RUST_DATA_DIR` belongs to the separate app; one that
/// names another folder is refused, not passed over.
fn replacing_data_dir(home: &Path) -> Result<PathBuf, String> {
    let named = env::var("MARVIN_DATA_DIR").unwrap_or_default();
    let own = match named.trim() {
        "" => home.join(".marvin"),
        named if Path::new(named).is_absolute() => PathBuf::from(named),
        named => return Err(format!("MARVIN_DATA_DIR is not a full path: {named}")),
    };
    let own = absolute(own)?;
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if let Some(other) = env::var_os("MARVIN_RUST_DATA_DIR").filter(|d| !d.is_empty())
        && real(&absolute(PathBuf::from(&other))?) != real(&own)
    {
        return Err(format!(
            "MARVIN_RUST_DATA_DIR is {}, and with MARVIN_RUST_REPLACES=1 the data folder is {}.",
            Path::new(&other).display(),
            own.display()
        ));
    }
    Ok(own)
}

/// Homebrew, /usr/local and ~/.local/bin in front, as `SidecarManager.swift` does.
fn merged_path(home: &Path) -> String {
    let current = env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    let user_bin = home.join(".local/bin").display().to_string();
    let mut merged: Vec<&str> = Vec::new();
    for part in ["/opt/homebrew/bin", "/usr/local/bin", user_bin.as_str()]
        .into_iter()
        .chain(current.split(':'))
    {
        if !part.is_empty() && !merged.contains(&part) {
            merged.push(part);
        }
    }
    merged.join(":")
}

/// The `node` the original would run on.
fn node_path(node: &OsString, search_path: &str) -> Option<PathBuf> {
    let node = Path::new(node);
    let full = if node.is_absolute() {
        node.to_path_buf()
    } else {
        env::split_paths(search_path)
            .map(|dir| dir.join(node))
            .find(|p| p.is_file())?
    };
    // As `process.execPath`: the real file, not a link to it.
    Some(full.canonicalize().unwrap_or(full))
}

fn absolute(path: PathBuf) -> Result<PathBuf, String> {
    let path = std::path::absolute(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(paths::lexical(&path))
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let home = env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .ok_or("HOME is not set")?;
        let switch = |name: &str| env::var(name).is_ok_and(|v| v == "1");
        let app = switch("MARVIN_RUST_APP");
        let rust_turns = rust_turns()?;
        let replaces = switch("MARVIN_RUST_REPLACES");
        if replaces && !(app && rust_turns) {
            return Err(
                "MARVIN_RUST_REPLACES=1 needs MARVIN_RUST_APP=1 and MARVIN_RUST_TURNS=rust.".into(),
            );
        }
        let listen = if replaces {
            replacing_port(
                env::var("MARVIN_RUST_TEST_PORT")
                    .ok()
                    .filter(|p| !p.is_empty()),
                !cfg!(debug_assertions),
                switch("MARVIN_TEST_STANDINS_ONLY"),
            )?
        } else {
            port("MARVIN_PORT", 3130)?
        };
        let original_port = port("MARVIN_ORIGINAL_PORT", 3131)?;
        if listen == original_port {
            return Err("MARVIN_PORT and MARVIN_ORIGINAL_PORT must differ".into());
        }

        let data_dir = if replaces {
            replacing_data_dir(&home)?
        } else {
            let named = env::var_os("MARVIN_RUST_DATA_DIR")
                .filter(|d| !d.is_empty())
                .map_or_else(|| home.join(".marvin-rust"), PathBuf::from);
            let data_dir = absolute(named)?;
            check_data_dir(&data_dir, &home)?;
            data_dir
        };

        let server_js = env::var_os("MARVIN_ORIGINAL_SERVER")
            .filter(|s| !s.is_empty())
            .map_or_else(
                || PathBuf::from("sidecar/.next/standalone/sidecar/server.js"),
                PathBuf::from,
            );
        let server_js = if rust_turns {
            // No original: only its folder is read, as the working folder.
            absolute(PathBuf::from("server.js"))?
        } else {
            absolute(server_js)?
        };
        if !rust_turns && !server_js.is_file() {
            return Err(format!(
                "The original engine is not at {}. Build it (next build in sidecar/) or set \
                 MARVIN_ORIGINAL_SERVER to its server.js.",
                server_js.display()
            ));
        }
        let child_cwd = server_js.parent().unwrap_or(Path::new("/")).to_path_buf();

        let guard = Guard::new(&home, &data_dir, child_cwd);
        let guard = match (replaces, app) {
            (true, _) => guard.off(),
            (false, true) => guard.in_app(&home),
            (false, false) => guard,
        };
        guard.check_own_registry()?;

        let allow_turns = env::var("MARVIN_RUST_ALLOW_TURNS").is_ok_and(|v| v == "1");
        if rust_turns {
            if !allow_turns {
                turns::check_supervisor(&data_dir)?;
            }
        } else if !allow_turns {
            turns::check_data_dir(&data_dir)?;
        }

        let search_path = merged_path(&home);
        let node = env::var_os("MARVIN_NODE").unwrap_or_else(|| "node".into());
        let named = |name: &str| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let claude = Arc::new(ClaudeCode::new(Places {
            named: named("MARVIN_RUST_CLAUDE"),
            home: home.clone(),
            search_path: search_path.clone(),
            node_dir: node_path(&node, &search_path)
                .and_then(|n| Some(n.parent()?.display().to_string())),
            shell: named("SHELL"),
            data: DataDir(data_dir.clone()),
        }));

        Ok(Self {
            port: listen,
            original_port,
            search_path,
            claude,
            node,
            home,
            data_dir,
            server_js,
            guard,
            allow_turns,
            app,
            replaces,
            rust_turns,
        })
    }

    pub fn node_path(&self) -> Option<PathBuf> {
        node_path(&self.node, &self.search_path)
    }
}

/// Made by `run`, once the port is this engine's: nothing is written before.
pub fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("Cannot create the data folder {}: {e}", dir.display()))
}

#[cfg(test)]
mod replacing {
    use super::replacing_port;

    #[test]
    fn a_release_build_refuses_the_test_port() {
        let refused = replacing_port(Some("4000".into()), true, false);
        assert!(refused.is_err_and(|e| e.contains("refuses it")));
    }

    #[test]
    fn the_test_port_is_never_3030() {
        assert!(replacing_port(Some("3030".into()), false, false).is_err());
        assert!(replacing_port(Some("0".into()), false, false).is_err());
    }
}
