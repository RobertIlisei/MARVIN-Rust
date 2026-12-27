//! `GET /api/health`, ported: auth, the installed `claude`, the default model.

use marvin_base::spawn::StartAsync as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{HeaderValue, StatusCode, header, request};
use bytes::Bytes;
use marvin_policy::exec::command_on;
use serde_json::{Value, json};

use crate::config::Config;
use crate::models::AuthConfig;
use crate::proxy;
use crate::routes::{Answer, App, Behind, NEXT_VARY, json_response};

const HOST_LOGIN_BLOCKED: &str = "No API key, and MARVIN_USE_HOST_CREDENTIALS=0 keeps MARVIN off \
    the Claude CLI login. Add a key in Settings → Authentication, or set ANTHROPIC_API_KEY.";
const NO_CLI_NOTE: &str = "No `claude` command installed. Optional: chat uses the CLI bundled \
    with MARVIN; only drafting a commit message needs an installed one.";
const NO_HOST_LOGIN: &str = "UI selected 'Claude CLI', but no host credentials found. Run \
    `claude auth login`, or switch to 'Anthropic API key' in Settings.";
const NO_CREDENTIALS: &str = "No credentials configured. Run `claude auth login`, or set \
    ANTHROPIC_API_KEY / CLAUDE_CODE_OAUTH_TOKEN / MARVIN_USE_HOST_CREDENTIALS=1.";

#[derive(Default)]
pub struct HealthState {
    claude: Mutex<Option<String>>,
}

/// Trimmed, and one pair of surrounding quotes removed.
pub fn trim_env(name: &str) -> String {
    let raw = std::env::var(name).unwrap_or_default();
    let s = raw.trim();
    let quoted = s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')));
    if quoted {
        s[1..s.len() - 1].trim().to_string()
    } else {
        s.to_string()
    }
}

pub fn is_oauth(key: &str) -> bool {
    key.get(..10)
        .is_some_and(|p| p.eq_ignore_ascii_case("sk-ant-oat"))
}

fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.is_empty() {
        String::new()
    } else if chars.len() < 12 {
        "***".into()
    } else {
        let head: String = chars[..10].iter().collect();
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("{head}…{tail}")
    }
}

pub fn host_login_blocked(config: &Config) -> bool {
    trim_env("MARVIN_USE_HOST_CREDENTIALS") == "0"
        && !matches!(AuthConfig::read(&config.data_dir), Some(AuthConfig::Cli))
}

fn has_host_credentials(config: &Config) -> bool {
    let non_empty = |p: PathBuf| std::fs::metadata(p).is_ok_and(|m| m.len() > 0);
    let home = &config.home;
    [
        ".claude/.credentials.json",
        ".claude/auth.json",
        ".config/claude-code/auth.json",
    ]
    .iter()
    .any(|f| non_empty(home.join(f)))
        || (cfg!(target_os = "macos") && non_empty(home.join(".claude/history.jsonl")))
}

fn status(mode: &str, hint: Option<String>, error: Option<&str>) -> Value {
    json!({ "mode": mode, "credentialHint": hint, "error": error })
}

/// The original's `getAnthropicAuth`.
pub fn auth(config: &Config) -> Value {
    let key_mode = |key: &str| if is_oauth(key) { "oauth" } else { "api-key" };
    let cli = |how: &str| {
        let hint = format!("~/.claude (CLI-managed · {how})");
        status("host-credentials", Some(hint), None)
    };
    match AuthConfig::read(&config.data_dir) {
        Some(AuthConfig::ApiKey { key, provider }) => {
            return json!({
                "mode": key_mode(&key),
                "provider": provider,
                "credentialHint": mask(&key),
                "error": null,
            });
        }
        Some(AuthConfig::Cli) if has_host_credentials(config) => return cli("selected in UI"),
        Some(AuthConfig::Cli) => return status("none", None, Some(NO_HOST_LOGIN)),
        None => {}
    }
    if trim_env("MARVIN_USE_HOST_CREDENTIALS") == "1" {
        return cli("opt-in");
    }
    let oauth = trim_env("CLAUDE_CODE_OAUTH_TOKEN");
    if is_oauth(&oauth) {
        return status("oauth", Some(mask(&oauth)), None);
    }
    let key = trim_env("ANTHROPIC_API_KEY");
    if !key.is_empty() {
        return status(key_mode(&key), Some(mask(&key)), None);
    }
    if host_login_blocked(config) {
        return status("none", None, Some(HOST_LOGIN_BLOCKED));
    }
    if has_host_credentials(config) {
        return cli("auto-detected");
    }
    status("none", None, Some(NO_CREDENTIALS))
}

/// Run a short program; its output if it succeeds within five seconds.
pub async fn output(program: &str, args: &[&str], path: &str) -> Option<String> {
    let mut command = command_on(program, Some(path));
    command
        .args(args)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), command.start_output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The first `n.n.n` in the text.
pub fn version(text: &str) -> Option<[u64; 3]> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find_map(|word| {
            let parts: Vec<&str> = word.split('.').collect();
            parts
                .windows(3)
                .find_map(|w| Some([w[0].parse().ok()?, w[1].parse().ok()?, w[2].parse().ok()?]))
        })
}

/// The newest `claude` installed; `MARVIN_CLAUDE_BIN` wins. A find is kept.
async fn claude_binary(config: &Config, cache: &Mutex<Option<String>>) -> Option<String> {
    if let Some(found) = cache.lock().ok().and_then(|c| c.clone()) {
        return Some(found);
    }
    let exists = |p: &str| std::path::Path::new(p).exists();
    // The separate app runs only the program in its bundle (RUST-013).
    if config.app {
        return std::env::var("MARVIN_RUST_CLAUDE")
            .ok()
            .filter(|p| exists(p));
    }
    let pinned = std::env::var("MARVIN_CLAUDE_BIN").unwrap_or_default();
    let pinned = pinned.trim();
    let mut best: Option<(String, Option<[u64; 3]>)> = None;
    if !pinned.is_empty() && exists(pinned) {
        best = Some((pinned.to_string(), None));
    } else {
        let home = config.home.display();
        let mut candidates = vec![
            "/opt/homebrew/bin/claude".to_string(),
            "/usr/local/bin/claude".to_string(),
            format!("{home}/.local/bin/claude"),
            format!("{home}/.claude/local/claude"),
        ];
        candidates
            .extend(output("/bin/sh", &["-c", "command -v claude"], &config.search_path).await);
        let mut seen: Vec<String> = Vec::new();
        for path in candidates {
            if path.is_empty() || seen.contains(&path) || !exists(&path) {
                continue;
            }
            let found = output(&path, &["--version"], &config.search_path).await;
            let found = found.as_deref().and_then(version);
            // An unreadable version never beats a known one.
            if best
                .as_ref()
                .is_none_or(|(_, v)| found.is_some() && found > *v)
            {
                best = Some((path.clone(), found));
            }
            seen.push(path);
        }
    }
    let found = best.map(|(path, _)| path);
    if let Ok(mut cache) = cache.lock() {
        cache.clone_from(&found);
    }
    found
}

/// The model a turn would use, and whether the provider's list names it.
async fn default_model(config: &Config) -> (String, bool) {
    let (config, handle) = (config.clone(), tokio::runtime::Handle::current());
    tokio::task::spawn_blocking(move || {
        crate::settings::with_ctx(&config, handle, |ctx| {
            (
                marvin_settings::models::resolve_default_model(ctx),
                marvin_settings::models::default_model_is_live(ctx),
            )
        })
    })
    .await
    .unwrap_or_default()
}

pub fn route(app: Arc<App>, _: request::Parts, _: Bytes) -> Answer {
    Box::pin(async move {
        let config = &app.config;
        let auth = auth(config);
        let binary = claude_binary(config, &app.health.claude).await;
        let (model, live) = default_model(config).await;
        // Where the turns run. The original's heap is the one that can run out.
        let memory = match (&app.behind, app.child()) {
            (Behind::Rust(service), _) => Some(service.memory.state()),
            (_, Some(child)) if child.ended().is_none() => {
                proxy::child_health(config.original_port)
                    .await
                    .and_then(|h| h.get("memory").cloned())
            }
            _ => None,
        };
        let body = json!({
            "ok": auth["mode"] != "none",
            "auth": auth,
            "claudeBinary": binary,
            "binaryNote": binary.is_none().then_some(NO_CLI_NOTE),
            "model": model,
            "modelIsLive": live,
            "dataDir": config.data_dir,
            "version": std::env::var("MARVIN_APP_VERSION").ok(),
            "memory": memory,
        });
        let mut response = json_response(StatusCode::OK, &body);
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        // Next.js puts this on every route answer.
        headers.insert(header::VARY, HeaderValue::from_static(NEXT_VARY));
        response
    })
}
