//! Settings from the environment, and the start-up refusals of RUST-002.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
    /// `PATH` for the child and for finding `claude`, as the Mac app builds it.
    pub search_path: String,
    pub guard: Guard,
    /// RUST-009: off unless `MARVIN_RUST_ALLOW_TURNS=1`.
    pub allow_turns: bool,
    /// The separate app "MARVIN Rust" (`MARVIN_RUST_APP=1`): folders are
    /// judged by their mark and `~/.claude` is only read.
    pub app: bool,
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
        let listen = port("MARVIN_PORT", 3130)?;
        let original_port = port("MARVIN_ORIGINAL_PORT", 3131)?;
        if listen == original_port {
            return Err("MARVIN_PORT and MARVIN_ORIGINAL_PORT must differ".into());
        }

        let data_dir = env::var_os("MARVIN_RUST_DATA_DIR")
            .filter(|d| !d.is_empty())
            .map_or_else(|| home.join(".marvin-rust"), PathBuf::from);
        let data_dir = absolute(data_dir)?;
        check_data_dir(&data_dir, &home)?;

        let rust_turns = rust_turns()?;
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

        let app = env::var("MARVIN_RUST_APP").is_ok_and(|v| v == "1");
        let guard = Guard::new(&home, &data_dir, child_cwd);
        let guard = if app { guard.in_app(&home) } else { guard };
        guard.check_own_registry()?;

        let allow_turns = env::var("MARVIN_RUST_ALLOW_TURNS").is_ok_and(|v| v == "1");
        if rust_turns {
            if !allow_turns {
                turns::check_supervisor(&data_dir)?;
            }
        } else if !allow_turns {
            turns::check_data_dir(&data_dir)?;
        }

        create_private_dir(&data_dir)?;
        Ok(Self {
            port: listen,
            original_port,
            search_path: merged_path(&home),
            node: env::var_os("MARVIN_NODE").unwrap_or_else(|| "node".into()),
            home,
            data_dir,
            server_js,
            guard,
            allow_turns,
            app,
            rust_turns,
        })
    }
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("Cannot create the data folder {}: {e}", dir.display()))
}
