//! Language servers already installed on the machine, named in a generated
//! plugin so the program's `LSP` tool works (`code-nav.ts`).
//!
//! The user's repository never chooses which program runs, its arguments or its
//! environment.

use std::fs;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use marvin_base::{js, json};
use marvin_files::nodefs::{self, dirname};
use marvin_policy::reserved_env::{BUILD_TOOLCHAIN_ENV, PROGRAM_CHOOSING_ENV};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{PluginRef, plugin_dir, texts};

const LAUNCHER: &str = include_str!("texts/launcher.mjs");
const DEFAULT_MAX_SERVERS: u64 = 4;
const DEFAULT_IDLE_MS: u64 = 10 * 60 * 1000;
const PASSED_ENV: [&str; 8] = [
    "HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE",
];

pub struct NavInput<'a> {
    /// The project's folder. Nothing inside it is ever run.
    pub work_dir: &'a str,
    /// The tree this turn works in.
    pub cwd: &'a str,
    /// The engine's environment, never the turn's.
    pub env: &'a [(String, String)],
    pub data_dir: &'a Path,
    /// The Node that runs the launcher; without one there is no plugin.
    pub node: Option<&'a str>,
    /// Looked in after `PATH`; `None` for the usual places.
    pub well_known_dirs: Option<Vec<String>>,
}

struct Spec {
    id: &'static str,
    binary: &'static str,
    args: &'static [&'static str],
    languages: &'static [(&'static str, &'static str)],
    env: &'static [(&'static str, &'static str)],
    /// Offered only when `MARVIN_CODE_NAV` names it.
    opt_in: bool,
}

const SERVERS: [Spec; 7] = [
    Spec {
        id: "sourcekit-lsp",
        binary: "sourcekit-lsp",
        args: &[],
        languages: &[(".swift", "swift")],
        env: &[],
        opt_in: false,
    },
    Spec {
        id: "typescript-language-server",
        binary: "typescript-language-server",
        args: &["--stdio"],
        languages: &[
            (".ts", "typescript"),
            (".tsx", "typescriptreact"),
            (".mts", "typescript"),
            (".cts", "typescript"),
            (".js", "javascript"),
            (".jsx", "javascriptreact"),
            (".mjs", "javascript"),
            (".cjs", "javascript"),
        ],
        env: &[],
        opt_in: false,
    },
    Spec {
        id: "pyright",
        binary: "pyright-langserver",
        args: &["--stdio"],
        languages: &[(".py", "python"), (".pyi", "python")],
        env: &[("PYTHONSAFEPATH", "1"), ("PYTHONDONTWRITEBYTECODE", "1")],
        opt_in: false,
    },
    Spec {
        id: "gopls",
        binary: "gopls",
        args: &[],
        languages: &[(".go", "go")],
        env: &[
            ("GOTOOLCHAIN", "local"),
            ("GOPROXY", "off"),
            ("GOFLAGS", ""),
            ("CGO_ENABLED", "0"),
        ],
        opt_in: false,
    },
    Spec {
        id: "rust-analyzer",
        binary: "rust-analyzer",
        args: &[],
        languages: &[(".rs", "rust")],
        env: &[
            ("RUSTC", "rustc"),
            ("RUSTC_WRAPPER", ""),
            ("RUSTC_WORKSPACE_WRAPPER", ""),
            ("CARGO_NET_OFFLINE", "true"),
            ("RUSTUP_AUTO_INSTALL", "0"),
        ],
        opt_in: false,
    },
    Spec {
        id: "clangd",
        binary: "clangd",
        args: &["--enable-config=false", "-j=2"],
        languages: &[
            (".c", "c"),
            (".h", "c"),
            (".cc", "cpp"),
            (".cpp", "cpp"),
            (".cxx", "cpp"),
            (".hpp", "cpp"),
            (".m", "objective-c"),
            (".mm", "objective-cpp"),
        ],
        env: &[],
        opt_in: false,
    },
    Spec {
        id: "jdtls",
        binary: "jdtls",
        args: &["--jvm-arg=-Xmx1G"],
        languages: &[(".java", "java")],
        env: &[],
        opt_in: true,
    },
];

/// What the launcher checks in the project before it starts a server.
fn guard(id: &str) -> Option<Value> {
    match id {
        "sourcekit-lsp" => {
            Some(json!({"files": ["buildServer.json"], "bsp": true, "compileDb": true}))
        }
        "rust-analyzer" => Some(json!({
            "files": ["rust-analyzer.toml", ".rust-analyzer.toml"],
            "toolchain": true,
        })),
        _ => None,
    }
}

fn var<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn enabled(env: &[(String, String)]) -> Vec<&'static str> {
    let raw = js::trim(var(env, "MARVIN_CODE_NAV").unwrap_or_default()).to_lowercase();
    if ["off", "0", "false"].contains(&raw.as_str()) {
        return Vec::new();
    }
    let named: Vec<&str> = raw
        .split(',')
        .map(js::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let usual = named.is_empty() || ["on", "1", "true"].contains(&raw.as_str());
    SERVERS
        .iter()
        .filter(|s| {
            if usual {
                !s.opt_in
            } else {
                named.contains(&s.id)
            }
        })
        .map(|s| s.id)
        .collect()
}

/// `fs.realpathSync.native`, else the path resolved as text.
fn real(path: &str) -> String {
    fs::canonicalize(path).map_or_else(
        |_| nodefs::normalize(path),
        |p| p.to_string_lossy().into_owned(),
    )
}

/// As written and as linked, without regard to case.
fn inside_any(path: &str, roots: &[&str]) -> bool {
    let forms = [nodefs::normalize(path), real(path)].map(|p| p.to_lowercase());
    roots
        .iter()
        .flat_map(|r| [nodefs::normalize(r), real(r)])
        .map(|r| r.to_lowercase())
        .any(|root| {
            let under = if root.ends_with('/') {
                root.clone()
            } else {
                format!("{root}/")
            };
            forms.iter().any(|p| *p == root || p.starts_with(&under))
        })
}

fn search_dirs(path: &str, well_known: &[String], roots: &[&str]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for dir in path.split(':').chain(well_known.iter().map(String::as_str)) {
        if seen.iter().any(|d| d == dir) {
            continue;
        }
        seen.push(dir.to_string());
    }
    seen.retain(|dir| {
        let mut parts = dir.split('/').filter(|p| !p.is_empty()).rev();
        let in_modules = parts.next() == Some(".bin") && parts.next() == Some("node_modules");
        dir.starts_with('/') && !in_modules && !inside_any(dir, roots)
    });
    seen
}

fn find_binary(name: &str, dirs: &[String], roots: &[&str]) -> Option<String> {
    dirs.iter().find_map(|dir| {
        let path = nodefs::normalize(&format!("{dir}/{name}"));
        let runs = rustix::fs::access(&path, rustix::fs::Access::EXEC_OK).is_ok()
            && fs::metadata(&path).is_ok_and(|m| m.is_file());
        (runs && !inside_any(&path, roots)).then_some(path)
    })
}

/// The TypeScript server would take the project's own `typescript`, which is
/// project code run as the server. One installed outside is named instead.
fn find_tsserver(server: &str, dirs: &[String], roots: &[&str]) -> Option<String> {
    let mut candidates = Vec::new();
    let mut dir = dirname(&real(server)).to_string();
    while dir != "/" {
        let modules = if dir.ends_with("/node_modules") {
            dir.clone()
        } else {
            format!("{dir}/node_modules")
        };
        candidates.push(format!("{modules}/typescript/lib/tsserver.js"));
        dir = dirname(&dir).to_string();
    }
    for name in ["tsc", "tsserver"] {
        if let Some(bin) = find_binary(name, dirs, roots) {
            let at = format!("{}/../lib/tsserver.js", dirname(&real(&bin)));
            candidates.push(nodefs::normalize(&at));
        }
    }
    candidates
        .into_iter()
        .find(|c| Path::new(c).exists() && !inside_any(c, roots))
}

fn well_known(env: &[(String, String)], node: &str) -> Vec<String> {
    let home = var(env, "HOME")
        .filter(|h| !h.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("HOME").ok())
        .unwrap_or_default();
    let mut dirs: Vec<String> = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
        .map(str::to_string)
        .into();
    for rest in [".local/bin", ".cargo/bin", "go/bin"] {
        dirs.push(nodefs::normalize(&format!("{home}/{rest}")));
    }
    // Node's own folder last, for servers that are `#!/usr/bin/env node`.
    dirs.push(dirname(node).to_string());
    dirs
}

/// The servers that may run for this project, as the launcher's file has them.
fn servers(input: &NavInput, node: &str) -> Vec<Map<String, Value>> {
    let env = input.env;
    let ids = enabled(env);
    if ids.is_empty() {
        return Vec::new();
    }
    let roots: Vec<&str> = [input.work_dir, input.cwd]
        .into_iter()
        .filter(|p| p.starts_with('/'))
        .collect();
    let extra = match &input.well_known_dirs {
        Some(dirs) => dirs.clone(),
        None => well_known(env, node),
    };
    let dirs = search_dirs(var(env, "PATH").unwrap_or_default(), &extra, &roots);

    let mut base = Map::new();
    base.insert("PATH".into(), dirs.join(":").into());
    let passed = PASSED_ENV
        .iter()
        .chain(PROGRAM_CHOOSING_ENV)
        .chain(BUILD_TOOLCHAIN_ENV);
    for key in passed {
        let Some(value) = var(env, key) else { continue };
        // HOME is needed even when the project is the home folder itself.
        if *key != "HOME" && value.starts_with('/') && inside_any(value, &roots) {
            continue;
        }
        base.insert((*key).into(), value.into());
    }

    let mut found = Vec::new();
    for spec in SERVERS.iter().filter(|s| ids.contains(&s.id)) {
        let Some(command) = find_binary(spec.binary, &dirs, &roots) else {
            continue;
        };
        let mut options = (spec.id == "rust-analyzer").then(|| {
            json!({
                "cargo": {"buildScripts": {"enable": false}},
                "procMacro": {"enable": false},
                "checkOnSave": false,
            })
        });
        if spec.id == "typescript-language-server" {
            let Some(tsserver) = find_tsserver(&command, &dirs, &roots) else {
                continue;
            };
            options = Some(json!({
                "tsserver": {"path": tsserver},
                "disableAutomaticTypingAcquisition": true,
            }));
        }
        let languages: Map<String, Value> = spec
            .languages
            .iter()
            .map(|(k, v)| (k.to_string(), json!(v)))
            .collect();
        let mut own = base.clone();
        for (k, v) in spec.env {
            own.insert((*k).into(), (*v).into());
        }
        let mut server = Map::new();
        server.insert("id".into(), spec.id.into());
        server.insert("command".into(), command.into());
        server.insert("args".into(), json!(spec.args));
        server.insert("extensionToLanguage".into(), Value::Object(languages));
        if let Some(options) = options {
            server.insert("initializationOptions".into(), options);
        }
        server.insert("env".into(), Value::Object(own));
        if let Some(guard) = guard(spec.id) {
            server.insert("guard".into(), guard);
        }
        found.push(server);
    }
    found
}

fn bounded(raw: Option<&str>, fallback: u64, min: u64, max: u64) -> u64 {
    raw.filter(|r| !r.is_empty())
        .map(js::number)
        .filter(|n| n.fract() == 0.0 && *n >= min as f64 && *n <= max as f64)
        .map_or(fallback, |n| n as u64)
}

/// The plugin for this project's servers, or nothing when none applies. The
/// folder is named by what it holds, so turns share it.
pub fn code_nav_plugin(input: NavInput) -> Option<PluginRef> {
    let node = input.node?;
    let servers = servers(&input, node);
    if servers.is_empty() {
        return None;
    }
    let home = input.data_dir.join("code-nav");
    let max = var(input.env, "MARVIN_CODE_NAV_MAX");
    let idle = var(input.env, "MARVIN_CODE_NAV_IDLE_MS");
    let shared = json!({
        "roots": [nodefs::normalize(input.work_dir)],
        "slotsDir": home.join("slots").to_string_lossy(),
        "max": bounded(max, DEFAULT_MAX_SERVERS, 1, 16),
        "idleMs": bounded(idle, DEFAULT_IDLE_MS, 100, 24 * 3600 * 1000),
    });
    let named = json!([LAUNCHER, node, shared, servers]);
    let hash: String = Sha256::digest(json::stringify(&named).as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let plugins = plugin_dir::folder(input.data_dir, &["code-nav", "plugins"])?;
    let root = plugins.join(hash);
    if plugin_dir::is_folder(&root) && root.join(".lsp.json").exists() {
        return Some(root);
    }
    let staged = plugin_dir::staging(&root);
    let written = write(&staged, &root, node, &shared, &servers);
    if written.is_some() {
        // Another turn that wrote the same content first has the same folder.
        plugin_dir::publish(&staged, &root);
    } else {
        let _ = fs::remove_dir_all(&staged);
    }
    (written.is_some() && root.join(".lsp.json").exists()).then_some(root)
}

fn write(
    staged: &Path,
    root: &Path,
    node: &str,
    shared: &Value,
    servers: &[Map<String, Value>],
) -> Option<()> {
    fs::create_dir(staged).ok()?;
    fs::create_dir(staged.join(".claude-plugin")).ok()?;
    let manifest = json!({
        "name": "marvin-code-nav",
        "version": "1.0.0",
        "description": texts::NAV_PLUGIN_DESCRIPTION,
    });
    let manifest = format!("{}\n", json::stringify_pretty(&manifest));
    fs::write(staged.join(".claude-plugin/plugin.json"), manifest).ok()?;
    fs::write(staged.join("launcher.mjs"), LAUNCHER).ok()?;
    let launcher = root.join("launcher.mjs");
    let mut lsp = Map::new();
    for server in servers {
        let mut spec = shared.as_object()?.clone();
        for key in ["id", "command", "args", "env", "guard"] {
            if let Some(value) = server.get(key) {
                spec.insert(key.into(), value.clone());
            }
        }
        let spec = URL_SAFE_NO_PAD.encode(json::stringify(&Value::Object(spec)));
        let mut entry = Map::new();
        entry.insert("command".into(), node.into());
        entry.insert("args".into(), json!([launcher.to_string_lossy(), spec]));
        entry.insert(
            "extensionToLanguage".into(),
            server.get("extensionToLanguage")?.clone(),
        );
        if let Some(options) = server.get("initializationOptions") {
            entry.insert("initializationOptions".into(), options.clone());
        }
        entry.insert("startupTimeout".into(), 60_000.into());
        entry.insert("maxRestarts".into(), 10.into());
        lsp.insert(server.get("id")?.as_str()?.into(), Value::Object(entry));
    }
    let lsp = format!("{}\n", json::stringify_pretty(&Value::Object(lsp)));
    fs::write(staged.join(".lsp.json"), lsp).ok()
}
