//! `command-sandbox.ts` (ADR-0150), the part a background job needs: it starts
//! outside the Agent SDK, so it gets a profile of its own. Off unless
//! `<data>/sandbox.json` says otherwise.

use std::fs;
use std::path::Path;

use marvin_base::paths::DataDir;
use marvin_base::{fsx, json};
use marvin_sessions::meta::read_session_meta;
use marvin_trees::setup::DEPENDENCY_DIRS;
use serde_json::Value;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SandboxConfig {
    pub enabled: bool,
    pub allow_write: Vec<String>,
}

/// No file means off. A file that cannot be understood means on: someone set
/// this up, and a damaged setting must not run commands unconfined.
pub fn read_config(data: &DataDir, home: &str) -> SandboxConfig {
    let text = match fsx::read_text(&data.0.join("sandbox.json")) {
        Ok(text) => text,
        Err(e) => {
            return SandboxConfig {
                enabled: e.kind() != std::io::ErrorKind::NotFound,
                allow_write: Vec::new(),
            };
        }
    };
    let Some(raw) = json::parse(&text) else {
        return SandboxConfig {
            enabled: true,
            allow_write: Vec::new(),
        };
    };
    let allow_write = raw
        .get("allowWrite")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|p| {
            let s = marvin_base::js::trim(p);
            if let Some(rest) = s.strip_prefix("~/") {
                return Some(joined(home, rest));
            }
            s.starts_with('/').then(|| s.to_string())
        })
        .collect();
    SandboxConfig {
        enabled: raw.get("enabled") != Some(&Value::Bool(false)),
        allow_write,
    }
}

const CACHE_DIRS: [&str; 11] = [
    ".npm/_cacache",
    ".npm/_logs",
    "Library/pnpm/store",
    "Library/Caches/pnpm",
    ".cargo/registry",
    ".cargo/git",
    "Library/Caches/org.swift.swiftpm",
    ".gradle/caches",
    ".gradle/wrapper",
    ".gradle/daemon",
    ".m2/repository",
];

const CREDENTIAL_PATHS: [&str; 10] = [
    ".ssh",
    ".aws",
    ".azure",
    ".okta",
    ".gnupg",
    ".config/gcloud",
    ".vault-token",
    ".terraformrc",
    ".terraform.d/credentials.tfrc.json",
    ".claude/.credentials.json",
];

fn joined(base: &str, rest: &str) -> String {
    Path::new(base)
        .join(rest)
        .components()
        .collect::<std::path::PathBuf>()
        .to_string_lossy()
        .into_owned()
}

fn real(path: &str) -> String {
    fs::canonicalize(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

pub struct Scope<'a> {
    pub cwd: &'a str,
    pub work_dir: &'a str,
    pub project: &'a str,
    pub session: &'a str,
    /// The folder of MARVIN's own skills the turn loads.
    pub skills: Option<&'a str>,
}

pub struct Paths {
    pub write: Vec<String>,
    pub deny_write: Vec<String>,
    pub deny_read: Vec<String>,
    pub allow_read: Vec<String>,
}

/// The dependency folders linked into the tab's tree. The list starts from a
/// file the repository controls, so only a known folder that really is inside
/// the project is opened.
fn linked_dependency_dirs(data: &DataDir, scope: &Scope) -> Vec<String> {
    if scope.cwd == scope.work_dir || scope.project.is_empty() || scope.session.is_empty() {
        return Vec::new();
    }
    let Ok(Some(meta)) = read_session_meta(data, scope.project, scope.session) else {
        return Vec::new();
    };
    let linked = meta
        .get("setup")
        .and_then(|s| s.get("symlinked"))
        .and_then(Value::as_array);
    let root = real(scope.work_dir);
    linked
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|rel| {
            DEPENDENCY_DIRS
                .iter()
                .any(|d| rel == d || rel.ends_with(&format!("/{d}")))
        })
        .map(|rel| real(&joined(&root, rel)))
        .filter(|p| {
            p.strip_prefix(&format!("{root}/")).is_some_and(|rest| {
                !rest
                    .split('/')
                    .any(|part| part == ".git" || part == ".marvin")
            })
        })
        .collect()
}

pub fn paths(data: &DataDir, home: &str, scope: &Scope, extra: &[String]) -> Paths {
    let data_dir = real(&data.0.to_string_lossy());
    let pointer = joined(scope.cwd, ".git");
    let tmp = std::env::temp_dir().to_string_lossy().into_owned();
    let mut write = vec![
        "/private/tmp".to_string(),
        real(tmp.strip_suffix('/').unwrap_or(&tmp)),
    ];
    write.extend(CACHE_DIRS.iter().map(|d| joined(home, d)));
    write.extend(linked_dependency_dirs(data, scope));
    write.extend(extra.iter().cloned());
    let mut deny_write = vec![data_dir.clone()];
    if scope.cwd == scope.work_dir {
        deny_write.push(joined(scope.work_dir, ".marvin/worktrees"));
    }
    if fs::symlink_metadata(&pointer).is_ok_and(|m| m.is_file()) {
        deny_write.push(pointer);
    }
    let mut allow_read: Vec<String> = scope.skills.map(real).into_iter().collect();
    if !scope.session.is_empty() {
        allow_read.push(joined(&data_dir, &format!("tool-output/{}", scope.session)));
    }
    Paths {
        write,
        deny_write,
        deny_read: vec![data_dir, joined(home, "Library/Keychains")],
        allow_read,
    }
}

/// The program and arguments of a job under the sandbox, or none when it is off.
pub fn job_argv(
    data: &DataDir,
    home: &str,
    command: &str,
    scope: &Scope,
) -> Option<(String, Vec<String>)> {
    let config = read_config(data, home);
    if !config.enabled {
        return None;
    }
    let p = paths(data, home, scope, &config.allow_write);
    let git = joined(scope.work_dir, ".git");
    let quoted = |s: &str| json::stringify(&Value::String(s.to_string()));
    let list = |all: &[String]| {
        all.iter()
            .map(|p| format!("(subpath {})", quoted(&real(p))))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut writable = vec![scope.cwd.to_string()];
    writable.extend(p.write.clone());
    if fs::symlink_metadata(&git).is_ok_and(|m| m.is_dir()) {
        writable.push(git.clone());
    }
    let mut kept = p.deny_write.clone();
    kept.extend([
        joined(&git, "hooks"),
        joined(&git, "config"),
        joined(scope.cwd, ".claude/settings.json"),
        joined(scope.cwd, ".claude/settings.local.json"),
        joined(scope.cwd, ".mcp.json"),
    ]);
    let mut hidden = p.deny_read.clone();
    hidden.extend(CREDENTIAL_PATHS.iter().map(|c| joined(home, c)));
    let mut shown = p.allow_read.clone();
    shown.push(joined(home, ".ssh/known_hosts"));
    let profile = [
        "(version 1)".to_string(),
        "(allow default)".to_string(),
        "(deny file-write*)".to_string(),
        format!(
            r##"(allow file-write* {} (literal "/dev/null") (literal "/dev/zero") (literal "/dev/dtracehelper") (subpath "/dev/fd") (regex #"^/dev/(tty|pty)"))"##,
            list(&writable)
        ),
        format!("(deny file-write* {})", list(&kept)),
        format!("(deny file-read* {})", list(&hidden)),
        format!("(allow file-read* {})", list(&shown)),
        "(deny appleevent-send)".to_string(),
        "(deny lsopen)".to_string(),
        "(deny job-creation)".to_string(),
        "(deny user-preference-write)".to_string(),
        r##"(deny network-outbound (remote unix-socket (path-regex #"docker[.]sock$")) (remote unix-socket (path-regex #"com[.]apple[.]launchd[.][^/]*/Listeners$")))"##.to_string(),
    ]
    .join("\n");
    let argv = ["-p", &profile, "/bin/bash", "-lc", command]
        .map(str::to_string)
        .to_vec();
    Some(("/usr/bin/sandbox-exec".into(), argv))
}
