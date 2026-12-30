//! Models, sign-in, Honeycomb, skills, plugins and slash commands, as the
//! TypeScript engine does them. Every environment value, the home folder, the
//! keychain and the network are handed in through [`Ctx`].

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use marvin_base::{js, paths};
use serde_json::{Map, Value};

pub mod auth;
pub mod brief;
pub mod copy;
pub mod fingerprint;
pub mod frontmatter;
pub mod git;
pub mod honeycomb;
pub mod library;
pub mod models;
pub mod plugin_installer;
pub mod plugin_loader;
mod plugin_parts;
pub mod profiles;
pub mod project_write;
pub mod provenance;
pub mod registry;
pub mod roles;
pub mod routes;
pub mod safety;
pub mod skill_installer;
pub mod skills;
pub mod slash;
pub mod tables;

/// The macOS keychain item of the Claude CLI. Behind a trait so that no test
/// ever runs `security`.
pub trait Keychain: Send + Sync {
    /// The raw stored value, or nothing for any failure.
    fn read(&self) -> Option<auth::Secret>;
}

/// The real keychain, read as the original reads it.
pub struct SystemKeychain {
    pub search_path: String,
}

impl Keychain for SystemKeychain {
    fn read(&self) -> Option<auth::Secret> {
        let mut command = marvin_base::spawn::command("security", Some(&self.search_path));
        command
            .args([
                "find-generic-password",
                "-s",
                "Claude Code-credentials",
                "-w",
            ])
            .env("PATH", &self.search_path);
        marvin_base::proc::output(command, std::time::Duration::from_secs(5), 1 << 20)
            .ok()
            .map(auth::Secret::new)
    }
}

/// Why a request did not get an answer, without anything that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpError {
    Timeout,
    Failed,
}

/// The two places the original calls out to (the model list, Honeycomb).
pub trait Http: Send + Sync {
    fn get(
        &self,
        url: &str,
        headers: &[(&'static str, auth::Secret)],
        timeout_ms: u64,
    ) -> Result<(u16, Vec<u8>), HttpError>;

    /// Starts [`models::refresh_models`] with a copy of `ctx` on another
    /// thread. `false` where there is no such way.
    fn refresh_elsewhere(&self, _ctx: &Ctx, _asked: models::SignIn) -> bool {
        false
    }
}

/// An `Http` for tests and places without a network.
pub struct NoHttp;

impl Http for NoHttp {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, auth::Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        Err(HttpError::Failed)
    }
}

/// What the original keeps in module variables for the two reads that move.
#[derive(Default)]
pub struct Cache {
    pub(crate) host_token: Mutex<Option<(auth::Secret, i64)>>,
    pub(crate) models: Mutex<models::Catalogue>,
    pub(crate) tracked: Mutex<HashMap<PathBuf, (String, bool)>>,
}

/// The original's process as the port has to see it.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    /// `MARVIN_DATA_DIR`, else `~/.marvin`.
    pub data_dir: &'a Path,
    pub home: &'a Path,
    /// Working folder of the original: what a relative path resolves against.
    pub cwd: &'a Path,
    pub env: &'a HashMap<String, String>,
    pub macos: bool,
    pub keychain: &'a dyn Keychain,
    pub http: &'a dyn Http,
    pub cache: &'a Cache,
}

impl Ctx<'_> {
    pub fn var(&self, name: &str) -> Option<&str> {
        self.env.get(name).map(String::as_str)
    }
    pub fn data_file(&self, name: &str) -> PathBuf {
        self.data_dir.join(name)
    }
    pub fn claude_dir(&self) -> PathBuf {
        self.home.join(".claude")
    }
}

/// `path.join(base, ...rest)` for an absolute base: an absolute part does not
/// replace what came before, and `..` is resolved as text.
pub fn njoin(base: &Path, rest: &[&str]) -> PathBuf {
    let mut text = base.as_os_str().to_os_string();
    for part in rest {
        if !part.is_empty() {
            text.push("/");
            text.push(part);
        }
    }
    paths::resolve(Path::new(&text))
}

/// A path as the original's strings carry it.
pub fn show(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `path.relative(from, to)` of two resolved absolute paths.
pub fn relative(from: &Path, to: &Path) -> String {
    let (from, to) = (paths::resolve(from), paths::resolve(to));
    let (a, b): (Vec<_>, Vec<_>) = (from.components().collect(), to.components().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out: Vec<String> = a[same..].iter().map(|_| "..".to_string()).collect();
    out.extend(
        b[same..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    out.join("/")
}

/// `${value}` in a template string; `None` is `undefined`.
pub fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                other => js_string(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// `Object.entries`: array indexes first in number order, then as written.
pub fn entries(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |k: &str| {
        (k == "0"
            || (!k.starts_with('0') && !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())))
        .then(|| k.parse::<u32>().ok())
        .flatten()
        .filter(|n| *n < u32::MAX)
    };
    let mut all: Vec<_> = map.iter().collect();
    all.sort_by_key(|(k, _)| index(k).map_or((1, 0), |n| (0, n)));
    all
}

/// `.slice(-units)`.
pub fn tail(s: &str, units: usize) -> String {
    let all: Vec<u16> = s.encode_utf16().collect();
    let from = all.len().saturating_sub(units);
    String::from_utf16_lossy(&all[from..])
}

/// A stored document, told apart three ways so that a file JavaScript could
/// read is never rewritten as if it were damaged.
pub enum Stored {
    Read(Value),
    /// Valid JSON that this reader cannot hold (a lone surrogate, very deep
    /// nesting, a number beyond `f64`).
    Unholdable,
    Damaged,
}

pub fn parse_stored(text: &str) -> Stored {
    if let Ok(value) = serde_json::from_str(text) {
        return Stored::Read(value);
    }
    if serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() {
        Stored::Unholdable
    } else {
        Stored::Damaged
    }
}

pub const UNHOLDABLE: &str =
    "holds JSON that MARVIN Rust cannot rewrite without losing something; nothing was changed";

/// `JSON.parse(readFileSync(path, "utf-8"))`, or nothing.
pub fn read_json(path: &Path) -> Option<Value> {
    marvin_base::json::parse(&marvin_base::fsx::read_text(path).ok()?)
}

/// `mkdirSync(dir, { recursive: true })`, with Node's error text.
pub fn mkdirs(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| marvin_base::fsx::node_error(&e, "mkdir", dir))
}

/// `writeFileSync(path, text)`: in place, through a link, mode kept.
pub fn write_file(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| marvin_base::fsx::node_error(&e, "open", path))
}
