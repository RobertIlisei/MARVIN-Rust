//! Where the graphify program is, what it is given, and the gates on its version
//! (`graphify-bin.ts`, `lookup.ts`, `cycles.ts`).

use marvin_base::spawn::Start as _;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use marvin_base::js;
use regex::Regex;

pub const MISSING_HINT: &str = "graphify CLI not found. Install it with `uv tool install \"graphifyy[mcp]\"` (or `pipx install \"graphifyy[mcp]\"`), \
or set GRAPHIFY_BIN to its absolute path, then restart MARVIN.";

pub const EXTRAS_HINT: &str = "This graphify is installed without its `mcp` extra, which query / explain / benchmark need. \
Reinstall with `uv tool install --force \"graphifyy[mcp]\"` (or `pipx install --force \"graphifyy[mcp]\"`), then retry.";

pub const MIN_VERSION: [u64; 3] = [0, 9, 68];
pub const LOOKUP_MIN_VERSION: [u64; 3] = [0, 9, 127];
pub const CYCLES_MIN_VERSION: [u64; 3] = [0, 9, 123];
pub const CYCLES_DEFAULT_LIMIT: i64 = 20;
pub const CYCLES_MAX_LIMIT: i64 = 50;
const CYCLES_MAX_CHARS: usize = 6000;

pub type Version = [u64; 3];

pub fn var<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

pub fn extras_hint(message: &str, stderr: &str) -> Option<&'static str> {
    static RE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"No module named '(?:anyio|mcp|starlette)'").ok());
    let text = format!("{message}\n{stderr}");
    RE.as_ref()?.is_match(&text).then_some(EXTRAS_HINT)
}

/// `graphify --version`, for at most five seconds.
pub fn version(bin: &str, env: &[(String, String)]) -> Option<Version> {
    static RE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"([0-9]+)\.([0-9]+)\.([0-9]+)").ok());
    let mut child = marvin_base::spawn::command(bin, None)
        .arg("--version")
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .start()
        .ok()?;
    let mut pipe = child.stdout.take()?;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = pipe.read_to_end(&mut out);
        let _ = send.send(out);
    });
    let started = Instant::now();
    let limit = Duration::from_secs(5);
    let out = receive.recv_timeout(limit).ok();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if out.is_some() && started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(2));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    if !status?.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out?).into_owned();
    let found = RE.as_ref()?.captures(&text)?;
    let part = |i: usize| found.get(i).and_then(|m| m.as_str().parse().ok());
    Some([part(1)?, part(2)?, part(3)?])
}

fn newer(a: Option<Version>, b: Option<Version>) -> bool {
    match (a, b) {
        (None, _) => false,
        (_, None) => true,
        (Some(a), Some(b)) => a > b,
    }
}

pub fn below_minimum(found: Option<Version>) -> bool {
    found.is_some_and(|v| v < MIN_VERSION)
}

pub fn dotted(v: Version) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

pub fn lookup_version_message(found: Option<Version>) -> String {
    let installed = found.map_or(String::new(), |v| format!(" (installed: {})", dotted(v)));
    format!(
        "graph_lookup needs graphify {} or newer{installed}. Upgrade with `uv tool install --force \"graphifyy[mcp]\"`, or use graph_query / graph_affected.",
        dotted(LOOKUP_MIN_VERSION)
    )
}

pub fn cycles_version_message(found: Option<Version>) -> String {
    let installed = found.map_or(String::new(), |v| format!(" (installed: {})", dotted(v)));
    format!(
        "The list of import cycles needs graphify {} or newer{installed}. Upgrade with `uv tool install --force \"graphifyy[mcp]\"`.",
        dotted(CYCLES_MIN_VERSION)
    )
}

fn is_executable(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

fn join(base: &str, rest: &[&str]) -> String {
    let mut path = Path::new(base).to_path_buf();
    for part in rest {
        path.push(part);
    }
    marvin_base::paths::resolve(&path).display().to_string()
}

/// Every place graphify is commonly installed, without repeats, in search order.
pub fn candidates(env: &[(String, String)], home: &str) -> Vec<String> {
    let mut out = vec![
        join(home, &[".local", "bin", "graphify"]),
        "/opt/homebrew/bin/graphify".to_string(),
        "/usr/local/bin/graphify".to_string(),
    ];
    // `pip install --user` on macOS.
    let user_site = join(home, &["Library", "Python"]);
    if let Ok(versions) = marvin_base::fsx::read_dir_names(Path::new(&user_site)) {
        for v in versions {
            out.push(join(&user_site, &[&v, "bin", "graphify"]));
        }
    }
    for dir in var(env, "PATH").unwrap_or_default().split(':') {
        if !dir.is_empty() {
            out.push(join(dir, &["graphify"]));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// `GRAPHIFY_BIN`, else the newest install found, else bare `graphify`.
/// `cached` holds the last answer and is reused while it can be run.
pub fn resolve_bin(env: &[(String, String)], home: &str, cached: &mut Option<String>) -> String {
    if let Some(pinned) = var(env, "GRAPHIFY_BIN")
        .map(js::trim)
        .filter(|v| !v.is_empty())
    {
        return pinned.to_string();
    }
    if let Some(known) = cached
        && is_executable(Path::new(known))
    {
        return known.clone();
    }
    let mut best: Option<(String, Option<Version>)> = None;
    for p in candidates(env, home) {
        if !is_executable(Path::new(&p)) {
            continue;
        }
        let v = version(&p, env);
        // An unreadable version never beats a known one.
        if best.as_ref().is_none_or(|(_, held)| newer(v, *held)) {
            best = Some((p, v));
        }
    }
    match best {
        Some((path, _)) => {
            *cached = Some(path.clone());
            path
        }
        None => "graphify".to_string(),
    }
}

/// The interpreter that has the `graphify` package: the CLI's shebang.
pub fn python(bin: &str) -> String {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^#!{ws}*([^\t\n\x0B\x0C\r ]*python[0-9.]*){ws}*$",
            ws = js::WS
        ))
        .ok()
    });
    let first = marvin_base::fsx::read_text(Path::new(bin))
        .ok()
        .and_then(|t| t.split('\n').next().map(str::to_string));
    if let (Some(line), Some(re)) = (first, RE.as_ref())
        && let Some(found) = re.captures(&line)
        && let Some(path) = found.get(1)
        && is_executable(Path::new(path.as_str()))
    {
        return path.as_str().to_string();
    }
    "python3".to_string()
}

pub fn max_workers(cpus: usize) -> usize {
    (cpus / 2).clamp(2, 6)
}

fn set(env: &mut Vec<(String, String)>, name: &str, value: &str) {
    match env.iter_mut().find(|(k, _)| k == name) {
        Some(entry) => entry.1 = value.to_string(),
        None => env.push((name.to_string(), value.to_string())),
    }
}

/// graphify's largest `graph.html`, in nodes; `0` makes none.
pub(crate) const VIZ_LIMIT: &str = "GRAPHIFY_VIZ_NODE_LIMIT";

/// The environment of every graphify MARVIN starts: no refresh of its skill
/// files, no model behind the user's back, no advice printed, and a cap on its
/// workers unless one is already set. MARVIN never runs `graphify label`, the
/// one command that needs a model.
pub fn graphify_env(base: &[(String, String)], cpus: usize) -> Vec<(String, String)> {
    let mut env = base.to_vec();
    set(&mut env, "GRAPHIFY_NO_AUTO_REFRESH", "1");
    set(&mut env, "GRAPHIFY_BACKEND", "none");
    set(&mut env, "GRAPHIFY_NO_TIPS", "1");
    if var(&env, "GRAPHIFY_MAX_WORKERS").is_none_or(|v| js::trim(v).is_empty()) {
        let workers = max_workers(cpus).to_string();
        set(&mut env, "GRAPHIFY_MAX_WORKERS", &workers);
    }
    env
}

pub fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

pub const LOOKUP_KINDS: &[&str] = &[
    "def",
    "callers",
    "callees",
    "chain",
    "importers",
    "tests",
    "outline",
    "section",
    "implements",
    "depends_on",
    "neighbors",
];

/// The arguments of one lookup graphify answers, or why they do not fit.
pub fn lookup_args(
    kind: &str,
    target: &str,
    target2: Option<&str>,
    graph_path: &str,
) -> Result<Vec<String>, String> {
    let target = js::trim(target);
    if target.is_empty() {
        return Err(format!("graph_lookup {kind} needs a target."));
    }
    let dashed = "graph_lookup targets cannot start with '-'.";
    // graphify would read it as an option.
    if target.starts_with('-') {
        return Err(dashed.into());
    }
    let mut args = vec![kind.to_string(), target.to_string()];
    if kind == "chain" {
        let to = target2.map(js::trim).unwrap_or_default();
        if to.is_empty() {
            return Err(
                "graph_lookup chain needs `target2`: the symbol the path should end at.".into(),
            );
        }
        if to.starts_with('-') {
            return Err(dashed.into());
        }
        args.push(to.to_string());
    }
    args.extend(["--graph".to_string(), graph_path.to_string()]);
    Ok(args)
}

pub fn is_unknown_command(text: &str) -> bool {
    text.to_ascii_lowercase().contains("unknown command")
}

pub fn cycles_args(limit: Option<i64>, graph_path: &str) -> Vec<String> {
    let top = limit
        .unwrap_or(CYCLES_DEFAULT_LIMIT)
        .clamp(1, CYCLES_MAX_LIMIT);
    ["cycles", "--top", &top.to_string(), "--graph", graph_path]
        .map(String::from)
        .to_vec()
}

/// The directory every file shares printed once, cut at a line boundary.
pub fn format_cycles(raw: &str) -> String {
    static ONE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r"[^\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}>]+\.[A-Za-z0-9]+",
        )
        .ok()
    });
    let lines: Vec<&str> = raw
        .split('\n')
        .map(js::trim_end)
        .filter(|l| !l.is_empty())
        .collect();
    let Some((header, rows)) = lines.split_first() else {
        return "No import cycles found.".into();
    };
    let paths: Vec<&str> = rows
        .iter()
        .flat_map(|r| {
            ONE.iter()
                .flat_map(move |re| re.find_iter(r).map(|m| m.as_str()))
        })
        .collect();
    let mut prefix = String::new();
    if paths.len() > 1 {
        let parts: Vec<&str> = paths[0].split('/').collect();
        let mut n = parts.len() - 1;
        for p in &paths {
            let q: Vec<&str> = p.split('/').collect();
            let mut i = 0;
            while i < n && q.get(i) == Some(&parts[i]) {
                i += 1;
            }
            n = i;
        }
        if n > 0 {
            prefix = format!("{}/", parts[..n].join("/"));
        }
    }
    let first = if prefix.is_empty() {
        (*header).to_string()
    } else {
        format!("{header} — paths relative to {prefix}")
    };
    let mut size = js::len(&first);
    let mut out = vec![first];
    let mut shown = 0;
    for row in rows {
        let line = if prefix.is_empty() {
            (*row).to_string()
        } else {
            row.replace(&prefix, "")
        };
        let length = js::len(&line);
        if size + length + 1 > CYCLES_MAX_CHARS {
            break;
        }
        out.push(line);
        size += length + 1;
        shown += 1;
    }
    if shown < rows.len() {
        out.push(format!(
            "... {} more cycle(s) not shown; pass a smaller `limit` or fix the first ones.",
            rows.len() - shown
        ));
    }
    out.join("\n")
}
