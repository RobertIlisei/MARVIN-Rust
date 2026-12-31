//! `worktree-setup.ts`: what a fresh tab tree is given so that it works
//! (ADR-0107, ADR-0110). `.marvin/worktree.json` is written by whoever wrote
//! the repository: it is validated here, where it is read.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::time::Duration;

use marvin_base::{disk, fsx, js, json};
use marvin_files::nodefs;
use serde_json::{Map, Value, json};

use crate::clone::is_disk_full;
use crate::git::Opts;
use crate::paths::{self, exists, is_link, join, leaves_tree};
use crate::worktrees::{PORT_BLOCK_SIZE, Record, SessionInput, symlink_exclude_pattern};
use crate::{BoxFuture, Trees, lock};

#[derive(Debug, Clone, PartialEq)]
pub struct SetupConfig {
    pub symlink_directories: Vec<String>,
    pub copy_ignored: Vec<String>,
    pub honor_worktree_include: bool,
    /// In the file's order.
    pub env: Vec<(String, String)>,
    pub sparse_exclude: Vec<String>,
    pub min_free_gb: Option<f64>,
    pub deferred_headings: Option<Vec<String>>,
}

impl Default for SetupConfig {
    fn default() -> Self {
        Self {
            symlink_directories: Vec::new(),
            copy_ignored: Vec::new(),
            honor_worktree_include: true,
            env: Vec::new(),
            sparse_exclude: Vec::new(),
            min_free_gb: None,
            deferred_headings: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupReport {
    pub not_applied: Vec<String>,
    /// Git did not say which files are ignored, so what depends on that was
    /// left out.
    pub git_unanswered: bool,
    pub symlinked: Vec<String>,
    pub copied: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

impl SetupReport {
    pub fn value(&self) -> Value {
        let skipped: Vec<Value> = self
            .skipped
            .iter()
            .map(|(path, reason)| json!({"path": path, "reason": reason}))
            .collect();
        let mut out =
            json!({"symlinked": self.symlinked, "copied": self.copied, "skipped": skipped});
        if !self.not_applied.is_empty() {
            out["notApplied"] = json!(self.not_applied);
        }
        if self.git_unanswered {
            out["gitUnanswered"] = json!(true);
        }
        out
    }
}

pub struct Prepared {
    pub record: Record,
    pub setup: SetupReport,
    pub detected: bool,
    pub sparse_exclude: Vec<String>,
}

const MAX_COPY_FILES: usize = 500;
const MAX_COPY_BYTES: u64 = 50 * 1024 * 1024;
/// Both configuration files are part of the repository.
const MAX_CONFIG: u64 = 256 * 1024;
const MAX_ENV_ENTRIES: usize = 64;
const MAX_ENV_VALUE: usize = 4096;
const MAX_SPARSE_ENTRIES: usize = 64;
const MAX_SPARSE_LENGTH: usize = 200;
const MAX_DEFERRED_HEADINGS: usize = 32;
const MAX_HEADING_LENGTH: usize = 200;

pub const DEPENDENCY_DIRS: [&str; 7] = [
    "node_modules",
    ".venv",
    "venv",
    ".pnpm-store",
    "vendor",
    ".yarn/cache",
    ".gradle",
];
/// Never linked: a graph update in the tab would write into the project's
/// graph. The tab gets its own copy.
const GRAPH_DIR: &str = "graphify-out";
pub const COPY_PATTERNS: [&str; 4] = [".env", ".env.*", ".envrc", "*.local"];

// `toolchain-env.ts`.
const PROGRAM_CHOOSING_ENV: &str = "DEVELOPER_DIR SDKROOT TOOLCHAINS";
const PROGRAM_CHOOSING_PREFIXES: [&str; 6] =
    ["PYENV_", "VOLTA_", "ASDF_", "MISE_", "NODENV_", "FNM_"];

const RESERVED_PREFIXES: [&str; 8] = [
    "DYLD_",
    "LD_",
    "CLAUDE_",
    "MARVIN_",
    "ANTHROPIC_",
    "AWS_",
    "OTEL_",
    "GIT_",
];
const RESERVED_NAMES: &str = concat!(
    "PATH NODE_OPTIONS NODE_PATH NODE_REPL_EXTERNAL_MODULE PERL5OPT PERL5LIB PERL5DB ",
    "PYTHONPATH PYTHONSTARTUP PYTHONHOME PYTHONUSERBASE PYTHONEXECUTABLE PYTHONPYCACHEPREFIX PYTHONBREAKPOINT PYTHONWARNINGS UV_PYTHON ",
    "RUBYOPT RUBYLIB RUBYGEMS_GEMDEPS BUN_OPTIONS BUN_INSPECT_PRELOAD ",
    "_JAVA_OPTIONS JDK_JAVA_OPTIONS GRADLE_OPTS GOFLAGS MAKEFLAGS GNUMAKEFLAGS PHPRC PHP_INI_SCAN_DIR KUBECONFIG ",
    "RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER ",
    "RIPGREP_CONFIG_PATH GREP_OPTIONS CDPATH IFS JQ_LIBRARY_PATH ",
    "SHELL BASH_ENV ENV ZDOTDIR SHELLOPTS BASHOPTS PS4 PROMPT_COMMAND FPATH XDG_CONFIG_HOME CURL_HOME ",
    "EDITOR VISUAL PAGER MANPAGER BROWSER LESSOPEN LESSCLOSE GEMRC PIP_CONFIG_FILE UV_CONFIG_FILE ",
    "YARN_YARN_PATH YARN_RC_FILENAME COREPACK_HOME ",
    "HOME CFFIXED_USER_HOME USER LOGNAME TMPDIR SSH_AUTH_SOCK SSH_ASKPASS ",
    "HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY SSL_CERT_FILE SSL_CERT_DIR SSLKEYLOGFILE REQUESTS_CA_BUNDLE CURL_CA_BUNDLE ",
    "NODE_TLS_REJECT_UNAUTHORIZED NODE_EXTRA_CA_CERTS DENO_CERT BUN_CONFIG_REGISTRY COREPACK_NPM_REGISTRY YARN_NPM_REGISTRY_SERVER ",
    "PIP_INDEX_URL PIP_EXTRA_INDEX_URL PIP_TRUSTED_HOST PIP_CERT PIP_PROXY UV_INDEX UV_INDEX_URL UV_DEFAULT_INDEX UV_EXTRA_INDEX_URL",
);
const PACKAGE_MANAGER_SETTINGS: &str = "SCRIPT_SHELL SHELL USERCONFIG GLOBALCONFIG NODE_OPTIONS PREFIX REGISTRY GIT EDITOR VIEWER BROWSER INIT_MODULE NODE_GYP PYTHON PNPMFILE GLOBAL_PNPMFILE ONLOAD_SCRIPT PROXY HTTPS_PROXY NOPROXY STRICT_SSL CA CAFILE";

/// A name a project may not set: it chooses what runs, or is MARVIN's own.
pub fn is_reserved_env_name(name: &str) -> bool {
    let upper = name.to_uppercase();
    let listed = |all: &str, n: &str| all.split(' ').any(|x| x == n);
    let setting = upper
        .strip_prefix("PNPM_CONFIG_")
        .or_else(|| upper.strip_prefix("NPM_CONFIG_"));
    if listed(RESERVED_NAMES, &upper)
        || listed(PROGRAM_CHOOSING_ENV, &upper)
        || setting.is_some_and(|s| listed(PACKAGE_MANAGER_SETTINGS, s))
    {
        return true;
    }
    let authorship = upper.starts_with("GIT_AUTHOR_") || upper.starts_with("GIT_COMMITTER_");
    !authorship
        && RESERVED_PREFIXES
            .iter()
            .chain(&PROGRAM_CHOOSING_PREFIXES)
            .any(|p| upper.starts_with(p))
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A relative path that stays inside, or nothing.
fn safe_relative(entry: &Value) -> Option<String> {
    let s = js::trim(entry.as_str()?).replace('\\', "/");
    let outside = s.is_empty()
        || s.contains('\0')
        || s.starts_with('/')
        || s == ".."
        || s.starts_with("../")
        || s.contains("/../")
        || s.ends_with("/..");
    (!outside).then(|| s.trim_end_matches('/').to_string())
}

/// A directory to leave out of a sparse checkout: no pattern or path syntax.
pub fn safe_sparse_path(entry: &Value) -> Option<String> {
    let s = entry.as_str()?.trim_end_matches('/');
    if s.is_empty() || js::len(s) > MAX_SPARSE_LENGTH || s.starts_with('/') {
        return None;
    }
    let fine = s.split('/').all(|seg| {
        !matches!(seg, "" | "." | "..")
            && !seg.eq_ignore_ascii_case(".git")
            && seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._@+ -".contains(c))
            && seg == js::trim(seg)
    });
    fine.then(|| s.to_string())
}

fn capped_unique(found: impl Iterator<Item = String>, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in found {
        if !out.contains(&item) {
            out.push(item);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

/// `${MARVIN_PORT_BASE}` or `${MARVIN_PORT_BASE+n}` at `at`: the offset and
/// the length.
fn port_ref(value: &str) -> Option<(u64, usize)> {
    let rest = value.strip_prefix("${MARVIN_PORT_BASE")?;
    let head = value.len() - rest.len();
    if rest.starts_with('}') {
        return Some((0, head + 1));
    }
    let b = rest.as_bytes();
    (b.len() >= 3 && b[0] == b'+' && b[1].is_ascii_digit() && b[2] == b'}')
        .then(|| (u64::from(b[1] - b'0'), head + 3))
}

/// The value with every port reference replaced; `None` when it has none.
fn replace_port_refs(value: &str, with: impl Fn(u64) -> String) -> Option<String> {
    let mut out = String::new();
    let mut found = false;
    let mut rest = value;
    while let Some(at) = rest.find("${MARVIN_PORT_BASE") {
        out.push_str(&rest[..at]);
        match port_ref(&rest[at..]) {
            Some((offset, len)) => {
                found = true;
                out.push_str(&with(offset));
                rest = &rest[at + len..];
            }
            None => {
                out.push('$');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    found.then_some(out)
}

fn read_env_map(raw: Option<&Value>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in raw.and_then(Value::as_object).into_iter().flatten() {
        if out.len() >= MAX_ENV_ENTRIES {
            break;
        }
        if !is_env_name(k) || is_reserved_env_name(k) {
            continue;
        }
        let value = match v {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
            _ => continue,
        };
        if js::len(&value) > MAX_ENV_VALUE || value.contains('\0') {
            continue;
        }
        let rest = replace_port_refs(&value, |_| String::new()).unwrap_or_else(|| value.clone());
        if !rest.contains("${MARVIN_") {
            out.push((k.clone(), value));
        }
    }
    out
}

fn read_headings(raw: Option<&Value>) -> Option<Vec<String>> {
    let found = raw?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|e| {
            let trimmed = js::trim(e);
            let without = if trimmed.starts_with('#') {
                js::trim(trimmed.trim_start_matches('#'))
            } else {
                trimmed
            };
            let fine = !without.is_empty()
                && js::len(without) <= MAX_HEADING_LENGTH
                && !without.chars().any(|c| (c as u32) < 32);
            fine.then(|| without.to_string())
        });
    let out = capped_unique(found, MAX_DEFERRED_HEADINGS);
    (!out.is_empty()).then_some(out)
}

fn setup_file(work_dir: &str) -> String {
    join(&join(work_dir, ".marvin"), "worktree.json")
}

fn read_json(path: &str) -> Option<Value> {
    paths::read_small(path, MAX_CONFIG).and_then(|raw| json::parse(&raw))
}

/// The defaults for anything missing, damaged or too large.
pub fn read_setup_config(work_dir: &str) -> SetupConfig {
    let Some(raw) = read_json(&setup_file(work_dir)).filter(|v| !v.is_null()) else {
        return SetupConfig::default();
    };
    let list = |key: &str| raw.get(key).and_then(Value::as_array).into_iter().flatten();
    SetupConfig {
        symlink_directories: capped_unique(
            list("symlinkDirectories")
                .filter_map(safe_relative)
                .filter(|d| !d.is_empty()),
            usize::MAX,
        ),
        copy_ignored: capped_unique(
            list("copyIgnored")
                .filter_map(Value::as_str)
                .map(|c| js::trim(c).to_string())
                .filter(|c| !c.is_empty()),
            usize::MAX,
        ),
        honor_worktree_include: raw.get("honorWorktreeInclude") != Some(&Value::Bool(false)),
        env: read_env_map(raw.get("env")),
        sparse_exclude: capped_unique(
            list("sparseExclude").filter_map(safe_sparse_path),
            MAX_SPARSE_ENTRIES,
        ),
        min_free_gb: disk::min_free_gb(&raw),
        deferred_headings: read_headings(raw.get("deferredHeadings")),
    }
}

/// The map with `${MARVIN_PORT_BASE…}` filled in; without a block, an entry
/// that needs one is left out.
pub fn expand_port_refs(env: &[(String, String)], port_base: Option<u64>) -> Vec<(String, String)> {
    env.iter()
        .filter_map(|(k, v)| {
            let filled = replace_port_refs(v, |n| {
                port_base.map_or(String::new(), |b| (b + n).to_string())
            });
            match (filled, port_base) {
                (None, _) => Some((k.clone(), v.clone())),
                (Some(filled), Some(_)) => Some((k.clone(), filled)),
                (Some(_), None) => None,
            }
        })
        .collect()
}

/// `MARVIN_PORT_BASE` and `MARVIN_PORT_COUNT`; `None` removes them.
pub fn port_env(port_base: Option<u64>) -> [(&'static str, Option<String>); 2] {
    [
        ("MARVIN_PORT_BASE", port_base.map(|b| b.to_string())),
        (
            "MARVIN_PORT_COUNT",
            port_base.map(|_| PORT_BLOCK_SIZE.to_string()),
        ),
    ]
}

/// The names of the project's map that are not applied.
pub fn reserved_env_names(work_dir: &str) -> Vec<String> {
    let Some(raw) = read_json(&setup_file(work_dir)) else {
        return Vec::new();
    };
    raw.get("env")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::keys)
        .filter(|k| is_env_name(k) && is_reserved_env_name(k))
        .take(MAX_ENV_ENTRIES)
        .cloned()
        .collect()
}

pub fn read_worktree_include(work_dir: &str) -> Vec<String> {
    paths::read_small(&join(work_dir, ".worktreeinclude"), MAX_CONFIG)
        .unwrap_or_default()
        .split('\n')
        .map(js::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

struct Pattern {
    text: String,
    dir_only: bool,
    anchored: bool,
    regex: Option<regex::Regex>,
}

impl Pattern {
    fn new(pattern: &str) -> Option<Self> {
        let mut pat = js::trim(pattern).replace('\\', "/");
        if pat.is_empty() || pat.starts_with('#') {
            return None;
        }
        let dir_only = pat.ends_with('/');
        if dir_only {
            pat.pop();
        }
        let anchored = pat.starts_with('/');
        if anchored {
            pat.remove(0);
        }
        let body = pat
            .split("**")
            .map(|part| {
                part.split('*')
                    .map(regex::escape)
                    .collect::<Vec<_>>()
                    .join("[^/]*")
            })
            .collect::<Vec<_>>()
            .join(".*");
        let head = if anchored || pat.contains('/') {
            "^"
        } else {
            "(?:^|/)"
        };
        let regex = regex::Regex::new(&format!("{head}{body}(?:/.*)?$")).ok();
        Some(Self {
            text: pat,
            dir_only,
            anchored,
            regex,
        })
    }

    fn matches(&self, rel: &str) -> bool {
        let rel = rel.replace('\\', "/");
        let rel = rel.strip_prefix("./").unwrap_or(&rel);
        if !self.regex.as_ref().is_some_and(|r| r.is_match(rel)) {
            return false;
        }
        !self.dir_only
            || rel == self.text
            || rel.starts_with(&format!("{}/", self.text))
            || !self.anchored
    }
}

/// One `.worktreeinclude` or `copyIgnored` line against a relative path.
pub fn matches_include(pattern: &str, rel: &str) -> bool {
    Pattern::new(pattern).is_some_and(|p| p.matches(rel))
}

fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

/// The regular files below `root`, links left out.
fn walk_files(root: &str, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_string()];
    while let Some(dir) = stack.pop() {
        if out.len() >= cap {
            break;
        }
        let Ok(names) = fsx::read_dir_names(dir.as_ref()) else {
            continue;
        };
        for name in names {
            let p = join(&dir, &name);
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                out.push(p);
                if out.len() >= cap {
                    break;
                }
            }
        }
    }
    out
}

/// The configuration as it is written when it was detected.
fn detected_text(written: &Value) -> String {
    format!("{}\n", json::stringify_pretty(written))
}

/// An empty detection as MARVIN wrote it before it could tell a failed git from
/// an empty answer, untouched: the exact bytes, in a regular file never written
/// again after it was made.
fn is_unchecked_empty_detection(path: &str) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let written_once = match (meta.modified(), meta.created()) {
        (Ok(written), Ok(made)) => written
            .duration_since(made)
            .is_ok_and(|later| later < Duration::from_secs(1)),
        _ => false,
    };
    if !meta.is_file() || !written_once {
        return false;
    }
    let Some(text) = paths::read_small(path, MAX_CONFIG) else {
        return false;
    };
    let env: &[(&str, Value)] = &[("env", json!({})), ("sparseExclude", json!([]))];
    (0..=env.len()).any(|later| {
        let mut shape = json!({"symlinkDirectories": [], "copyIgnored": [],
            "honorWorktreeInclude": true});
        for (key, value) in &env[..later] {
            shape[*key] = value.clone();
        }
        shape["detected"] = json!(true);
        text == detected_text(&shape)
    })
}

impl Trees {
    /// Nothing when git did not answer.
    async fn ignored_candidates(&self, work_dir: &str) -> Option<Vec<String>> {
        let args = [
            "-C",
            work_dir,
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ];
        let opts = Opts {
            timeout: Some(self.probe_timeout(Duration::from_secs(5))),
            ..Opts::default()
        };
        match self.git().raw(work_dir, &args, opts).await {
            Ok(out) => Some(
                String::from_utf8_lossy(&out.stdout)
                    .split('\0')
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect(),
            ),
            Err(_) => None,
        }
    }

    /// What a project that says nothing is given; nothing when git did not
    /// answer.
    pub async fn detect_setup(&self, work_dir: &str) -> Option<SetupConfig> {
        let found = self.ignored_candidates(work_dir).await?;
        Some(Self::setup_of(work_dir, &found))
    }

    fn setup_of(work_dir: &str, found: &[String]) -> SetupConfig {
        let ignored: Vec<String> = found
            .iter()
            .map(|c| c.strip_suffix('/').unwrap_or(c).to_string())
            .collect();
        let set: HashSet<&str> = ignored.iter().map(String::as_str).collect();
        let mut links: Vec<String> = DEPENDENCY_DIRS
            .iter()
            .filter(|d| set.contains(*d) && is_dir(&join(work_dir, d)))
            .map(|d| (*d).to_string())
            .collect();
        for rel in &ignored {
            let parts: Vec<&str> = rel.split('/').collect();
            let last = parts.last().copied().unwrap_or("");
            if (2..=3).contains(&parts.len())
                && DEPENDENCY_DIRS.contains(&last)
                && is_dir(&join(work_dir, rel))
                && !links.contains(rel)
            {
                links.push(rel.clone());
            }
        }
        let copy = COPY_PATTERNS
            .iter()
            .filter(|p| Pattern::new(p).is_some_and(|p| ignored.iter().any(|rel| p.matches(rel))))
            .map(|p| (*p).to_string())
            .collect();
        SetupConfig {
            symlink_directories: links,
            copy_ignored: copy,
            ..SetupConfig::default()
        }
    }

    /// The project's configuration, or one detected and written for the user
    /// to edit, then whether it was detected and whether git gave no answer.
    /// What git did not say is not "nothing is ignored": nothing is written,
    /// this tab gets the defaults, and the next one asks again.
    pub async fn read_or_detect_setup(&self, work_dir: &str) -> (SetupConfig, bool, bool) {
        let file = setup_file(work_dir);
        let stale = is_unchecked_empty_detection(&file);
        let existing = |unanswered| (read_setup_config(work_dir), false, unanswered);
        if exists(&file) && !stale {
            return existing(false);
        }
        let Some(config) = self.detect_setup(work_dir).await else {
            return existing(true);
        };
        // Written while git was read (another tab, the user): that one wins.
        if exists(&file) && !(stale && is_unchecked_empty_detection(&file)) {
            return existing(false);
        }
        // A link in its place is not ours to write through.
        if !is_link(&file) && !is_link(&join(work_dir, ".marvin")) {
            let written = json!({"symlinkDirectories": config.symlink_directories,
                "copyIgnored": config.copy_ignored, "honorWorktreeInclude": true,
                "env": {}, "sparseExclude": [], "detected": true, "gitAnswered": true});
            if fs::create_dir_all(paths::dirname(&file)).is_ok() {
                // The detected configuration applies to this tree either way.
                let _ = fsx::write_atomic(file.as_ref(), detected_text(&written));
            }
        }
        (config, true, false)
    }

    /// Links and copies into a new tree. Nothing is overwritten; only a full
    /// disk fails it.
    pub async fn prepare_setup(
        &self,
        work_dir: &str,
        tree: &str,
        config: &SetupConfig,
    ) -> Result<SetupReport, String> {
        let mut report = SetupReport {
            not_applied: reserved_env_names(work_dir),
            ..SetupReport::default()
        };
        if !report.not_applied.is_empty() {
            eprintln!(
                "[marvin] .marvin/worktree.json env not applied (reserved): {}",
                report.not_applied.join(", ")
            );
        }
        let cwd = std::env::current_dir()
            .map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
        let root = nodefs::resolve(&cwd, work_dir);
        let wt = nodefs::resolve(&cwd, tree);
        let outside = "a link there leaves the worktree";

        let mut linked: Vec<String> = Vec::new();
        for dir in &config.symlink_directories {
            if dir.split('/').any(|p| p.eq_ignore_ascii_case(GRAPH_DIR)) {
                report
                    .skipped
                    .push((dir.clone(), "the tab gets its own copy of the graph".into()));
                continue;
            }
            let (source, target) = (join(&root, dir), join(&wt, dir));
            if !is_dir(&source) {
                report
                    .skipped
                    .push((dir.clone(), "not a directory in the main checkout".into()));
                continue;
            }
            if exists(&target) || is_link(&target) {
                report
                    .skipped
                    .push((dir.clone(), "already present in the worktree".into()));
                linked.push(dir.clone());
                continue;
            }
            if leaves_tree(&wt, &target) {
                report
                    .skipped
                    .push((dir.clone(), format!("symlink failed: {outside}")));
                continue;
            }
            let made = fs::create_dir_all(paths::dirname(&target))
                .and_then(|()| std::os::unix::fs::symlink(&source, &target));
            match made {
                Ok(()) => {
                    report.symlinked.push(dir.clone());
                    linked.push(dir.clone());
                }
                Err(e) => {
                    disk_full(&e)?;
                    let why = nodefs::message(&e, "symlink", &[&source, &target]);
                    report
                        .skipped
                        .push((dir.clone(), format!("symlink failed: {why}")));
                }
            }
        }
        if !linked.is_empty() {
            let patterns: Vec<String> = linked.iter().map(|d| symlink_exclude_pattern(d)).collect();
            self.exclude_from_status(&root, &patterns).await;
        }

        let mut patterns = config.copy_ignored.clone();
        if config.honor_worktree_include {
            patterns.extend(read_worktree_include(&root));
        }
        let patterns: Vec<Pattern> = patterns.iter().filter_map(|p| Pattern::new(p)).collect();
        if patterns.is_empty() {
            return Ok(report);
        }
        let (mut files, mut bytes) = (0, 0u64);
        let candidates = self.ignored_candidates(&root).await;
        report.git_unanswered = candidates.is_none();
        for candidate in candidates.unwrap_or_default() {
            let rel = candidate.strip_suffix('/').unwrap_or(&candidate);
            if linked
                .iter()
                .any(|l| rel == l || rel.starts_with(&format!("{l}/")))
            {
                continue;
            }
            if !patterns.iter().any(|p| p.matches(rel)) {
                continue;
            }
            let abs = join(&root, rel);
            let Ok(meta) = fs::metadata(&abs) else {
                continue;
            };
            let mut sources: VecDeque<String> = if meta.is_dir() {
                walk_files(&abs, MAX_COPY_FILES - files).into()
            } else {
                VecDeque::from([abs])
            };
            while let Some(src) = sources.pop_front() {
                let rel = nodefs::relative(&root, &src);
                if files >= MAX_COPY_FILES {
                    report
                        .skipped
                        .push((rel, format!("cap of {MAX_COPY_FILES} files reached")));
                    return Ok(report);
                }
                let dest = join(&wt, &rel);
                match copy_one(&wt, &src, &dest, MAX_COPY_BYTES - bytes) {
                    Ok(Copied::Done(size)) => {
                        files += 1;
                        bytes += size;
                        report.copied.push(rel);
                    }
                    Ok(Copied::TooLarge) => {
                        report
                            .skipped
                            .push((rel, format!("cap of {MAX_COPY_BYTES} bytes reached")));
                    }
                    Ok(Copied::Present) => {
                        report
                            .skipped
                            .push((rel, "already present in the worktree".into()));
                    }
                    Ok(Copied::Outside) => report
                        .skipped
                        .push((rel, format!("copy failed: {outside}"))),
                    Err(e) => {
                        disk_full(&e)?;
                        let why = nodefs::message(&e, "copyfile", &[&src, &dest]);
                        report.skipped.push((rel, format!("copy failed: {why}")));
                    }
                }
            }
        }
        Ok(report)
    }

    /// The tab's tree, made and prepared, or nothing at all.
    pub async fn create_prepared_session_worktree(
        &self,
        work_dir: &str,
        session_id: &str,
        title: Option<&str>,
        replace: bool,
    ) -> Result<Prepared, String> {
        self.prepared(work_dir, session_id, title, replace, None)
            .await
    }

    /// A closed tab's own branch, checked out again where it was and prepared
    /// like a new tab's. `tree` is what the tab's record says of it.
    pub async fn check_out_prepared_again(
        &self,
        work_dir: &str,
        session_id: &str,
        tree: &Value,
    ) -> Result<Prepared, String> {
        self.prepared(work_dir, session_id, None, false, Some(tree))
            .await
    }

    async fn prepared(
        &self,
        work_dir: &str,
        session_id: &str,
        title: Option<&str>,
        replace: bool,
        again: Option<&Value>,
    ) -> Result<Prepared, String> {
        let (config, detected, unanswered) = self.read_or_detect_setup(work_dir).await;
        let report: std::sync::Mutex<SetupReport> = std::sync::Mutex::default();
        let prepare = |path: String| -> BoxFuture<'_, Result<(), String>> {
            let (config, report) = (&config, &report);
            Box::pin(async move {
                let made = self.prepare_setup(work_dir, &path, config).await?;
                *lock(report) = made;
                Ok(())
            })
        };
        let record = self
            .create_session_worktree(
                work_dir,
                SessionInput {
                    session_id,
                    title,
                    replace,
                    again,
                    min_free_bytes: Some(self.min_free_bytes(config.min_free_gb)),
                    sparse_exclude: config.sparse_exclude.clone(),
                    prepare: Some(Box::new(prepare)),
                },
            )
            .await?;
        let mut setup = lock(&report).clone();
        setup.git_unanswered |= unanswered;
        Ok(Prepared {
            record,
            setup,
            detected,
            sparse_exclude: config.sparse_exclude.clone(),
        })
    }
}

enum Copied {
    Done(u64),
    TooLarge,
    Present,
    Outside,
}

fn copy_one(tree: &str, src: &str, dest: &str, room: u64) -> std::io::Result<Copied> {
    let size = fs::metadata(src)?.len();
    if size > room {
        return Ok(Copied::TooLarge);
    }
    if leaves_tree(tree, dest) {
        return Ok(Copied::Outside);
    }
    // A dangling link counts as present: a copy would write through it.
    if exists(dest) || is_link(dest) {
        return Ok(Copied::Present);
    }
    fs::create_dir_all(paths::dirname(dest))?;
    fs::copy(src, dest)?;
    Ok(Copied::Done(size))
}

/// The project's folder has the same at this place: a copy that still equals
/// its source, or a link to it. Nothing is lost with this one.
pub(crate) fn is_the_projects(work_dir: &str, tree: &str, rel: &str) -> bool {
    let (own, source) = (join(tree, rel), join(work_dir, rel));
    let Ok(meta) = fs::symlink_metadata(&own) else {
        return false;
    };
    if meta.is_symlink() {
        let ends = (fs::canonicalize(&own), fs::canonicalize(&source));
        return matches!(ends, (Ok(a), Ok(b)) if a == b);
    }
    let len = |m: fs::Metadata| m.is_file().then_some(m.len());
    meta.is_file()
        && meta.len() <= MAX_COPY_BYTES
        && fs::metadata(&source).ok().and_then(len) == Some(meta.len())
        && matches!((fs::read(&own), fs::read(&source)), (Ok(a), Ok(b)) if a == b)
}

fn disk_full(e: &std::io::Error) -> Result<(), String> {
    let full = matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) || is_disk_full(&e.to_string());
    if full {
        Err(format!("ENOSPC: {e}"))
    } else {
        Ok(())
    }
}
