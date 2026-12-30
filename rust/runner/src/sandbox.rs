//! `command-sandbox.ts` (ADR-0150): the opt-in sandbox for the model's shell
//! commands. Off unless `<dataDir>/sandbox.json` says otherwise.

use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub allow_write: Vec<String>,
}

/// No file means off. A file that cannot be understood means on.
pub fn read(data: &Path, home: &str) -> Config {
    let off = |enabled| Config {
        enabled,
        allow_write: Vec::new(),
    };
    let raw: Value = match fs::read(data.join("sandbox.json")) {
        Err(e) => return off(e.kind() != io::ErrorKind::NotFound),
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => return off(true),
        },
    };
    Config {
        enabled: raw["enabled"] != false,
        allow_write: raw["allowWrite"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let s = marvin_base::js::trim(p.as_str()?);
                match s.strip_prefix("~/") {
                    Some(rest) => Some(join(home, rest)),
                    None => s.starts_with('/').then(|| s.to_string()),
                }
            })
            .collect(),
    }
}

const DEFAULT_CACHE_DIRS: [&str; 11] = [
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

#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub cwd: String,
    pub work_dir: String,
    pub data_dir: String,
    pub home: String,
    pub tmp_dir: String,
    pub session: Option<String>,
    /// The dependency folders linked into this tab's tree, as its record
    /// names them.
    pub linked: Vec<String>,
    /// The folder of MARVIN's own skills this turn loads.
    pub skills: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Paths {
    pub write: Vec<String>,
    pub deny_write: Vec<String>,
    pub deny_read: Vec<String>,
    pub allow_read: Vec<String>,
}

const DEPENDENCY_DIRS: [&str; 7] = [
    "node_modules",
    ".venv",
    "venv",
    ".pnpm-store",
    "vendor",
    ".yarn/cache",
    ".gradle",
];

fn join(base: &str, rest: &str) -> String {
    Path::new(base).join(rest).display().to_string()
}

fn real(path: &str) -> String {
    fs::canonicalize(path).map_or_else(|_| path.to_string(), |p| p.display().to_string())
}

/// A known dependency folder that really is inside the project: the list comes
/// from a file the repository controls.
fn linked_dirs(scope: &Scope) -> Vec<String> {
    if scope.cwd == scope.work_dir || scope.session.is_none() {
        return Vec::new();
    }
    let root = real(&scope.work_dir);
    scope
        .linked
        .iter()
        .filter(|rel| {
            DEPENDENCY_DIRS
                .iter()
                .any(|d| rel.as_str() == *d || rel.ends_with(&format!("/{d}")))
        })
        .map(|rel| real(&join(&root, rel)))
        .filter(|p| {
            p.strip_prefix(&format!("{root}/"))
                .is_some_and(|inside| !inside.split('/').any(|c| c == ".git" || c == ".marvin"))
        })
        .collect()
}

pub fn paths(scope: &Scope, extra: &[String]) -> Paths {
    let data = real(&scope.data_dir);
    let pointer = join(&scope.cwd, ".git");
    let mut write = vec!["/private/tmp".to_string(), real(&scope.tmp_dir)];
    write.extend(DEFAULT_CACHE_DIRS.map(|d| join(&scope.home, d)));
    write.extend(linked_dirs(scope));
    write.extend_from_slice(extra);
    let mut deny_write = vec![data.clone()];
    if scope.cwd == scope.work_dir {
        deny_write.push(join(&scope.work_dir, ".marvin/worktrees"));
    }
    if fs::symlink_metadata(&pointer).is_ok_and(|m| m.is_file()) {
        deny_write.push(pointer);
    }
    let mut allow_read: Vec<String> = scope.skills.iter().map(|dir| real(dir)).collect();
    if let Some(session) = &scope.session {
        allow_read.push(join(&data, &format!("tool-output/{session}")));
    }
    Paths {
        write,
        deny_write,
        deny_read: vec![data, join(&scope.home, "Library/Keychains")],
        allow_read,
    }
}

/// What a turn adds when the sandbox is on.
pub struct Turn {
    pub sdk: Map<String, Value>,
    pub deny_rules: Vec<String>,
    pub env: (&'static str, &'static str),
}

pub fn turn(scope: &Scope) -> Option<Turn> {
    let config = read(Path::new(&scope.data_dir), &scope.home);
    if !config.enabled {
        return None;
    }
    let paths = paths(scope, &config.allow_write);
    let sdk = json!({
        "enabled": true,
        "failIfUnavailable": true,
        "autoAllowBashIfSandboxed": false,
        "allowUnsandboxedCommands": false,
        "filesystem": {
            "disabled": false,
            "allowWrite": paths.write,
            "denyWrite": paths.deny_write,
            "denyRead": paths.deny_read,
            "allowRead": paths.allow_read,
        },
        "network": {
            "allowLocalBinding": true,
            "allowMachLookup": ["com.apple.TrustEvaluationAgent", "com.apple.trustd.agent"],
        },
        "credentials": {"preset": "standard"},
    });
    let Value::Object(sdk) = sdk else { return None };
    Some(Turn {
        sdk,
        deny_rules: vec![
            format!("Edit(/{}/**)", real(&scope.data_dir)),
            "Edit(~/.claude/settings.json)".into(),
            "Edit(~/.claude/settings.local.json)".into(),
        ],
        env: ("NODE_USE_ENV_PROXY", "1"),
    })
}

/// `jsonStringify` of a string, as the profile quotes a path.
fn quoted(path: &str) -> String {
    Value::from(path).to_string()
}

/// The argv of a background job under the sandbox, or nothing when it is off.
pub fn job_argv(command: &str, scope: &Scope) -> Option<(&'static str, Vec<String>)> {
    let config = read(Path::new(&scope.data_dir), &scope.home);
    if !config.enabled {
        return None;
    }
    let paths = paths(scope, &config.allow_write);
    let git = join(&scope.work_dir, ".git");
    let list = |ps: &[String]| {
        let each: Vec<String> = ps
            .iter()
            .map(|p| format!("(subpath {})", quoted(&real(p))))
            .collect();
        each.join(" ")
    };
    let mut writable = vec![scope.cwd.clone()];
    writable.extend(paths.write.clone());
    if fs::symlink_metadata(&git).is_ok_and(|m| m.is_dir()) {
        writable.push(git.clone());
    }
    let mut denied = paths.deny_write.clone();
    denied.extend([
        join(&git, "hooks"),
        join(&git, "config"),
        join(&scope.cwd, ".claude/settings.json"),
        join(&scope.cwd, ".claude/settings.local.json"),
        join(&scope.cwd, ".mcp.json"),
    ]);
    let mut hidden = paths.deny_read.clone();
    hidden.extend(CREDENTIAL_PATHS.map(|p| join(&scope.home, p)));
    let mut shown = paths.allow_read.clone();
    shown.push(join(&scope.home, ".ssh/known_hosts"));
    let profile = [
        "(version 1)".to_string(),
        "(allow default)".into(),
        "(deny file-write*)".into(),
        format!(
            "(allow file-write* {} (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (subpath \"/dev/fd\") (regex #\"^/dev/(tty|pty)\"))",
            list(&writable)
        ),
        format!("(deny file-write* {})", list(&denied)),
        format!("(deny file-read* {})", list(&hidden)),
        format!("(allow file-read* {})", list(&shown)),
        "(deny appleevent-send)".into(),
        "(deny lsopen)".into(),
        "(deny job-creation)".into(),
        "(deny user-preference-write)".into(),
        "(deny network-outbound (remote unix-socket (path-regex #\"docker[.]sock$\")) (remote unix-socket (path-regex #\"com[.]apple[.]launchd[.][^/]*/Listeners$\")))".into(),
    ]
    .join("\n");
    Some((
        "/usr/bin/sandbox-exec",
        ["-p", &profile, "/bin/bash", "-lc", command]
            .map(String::from)
            .to_vec(),
    ))
}
