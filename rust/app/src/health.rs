//! `GET /api/health`, ported: auth, the installed `claude`, the default model.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, StatusCode, header, request};
use bytes::Bytes;
use marvin_claude::installed::{Found, Needed, dotted};
use serde_json::{Value, json};

use crate::config::Config;
use crate::models::AuthConfig;
use crate::proxy;
use crate::routes::{Answer, App, Behind, NEXT_VARY, json_response};

const HOST_LOGIN_BLOCKED: &str = "No API key, and MARVIN_USE_HOST_CREDENTIALS=0 keeps MARVIN off \
    the Claude CLI login. Add a key in Settings → Authentication, or set ANTHROPIC_API_KEY.";
const LOOK: Duration = Duration::from_secs(3);
const LOOKING: &str = "MARVIN is waiting for Claude Code to tell its version.";
const NO_HOST_LOGIN: &str = "UI selected 'Claude CLI', but no host credentials found. Run \
    `claude auth login`, or switch to 'Anthropic API key' in Settings.";
const NO_CREDENTIALS: &str = "No credentials configured. Run `claude auth login`, or set \
    ANTHROPIC_API_KEY / CLAUDE_CODE_OAUTH_TOKEN / MARVIN_USE_HOST_CREDENTIALS=1.";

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

/// What a turn would run now. An answer that takes long is left to the next
/// question: the app waits five seconds for this one.
async fn claude(config: &Config) -> Option<Result<Found, Needed>> {
    let claude = config.claude.clone();
    let look = tokio::task::spawn_blocking(move || claude.find());
    tokio::time::timeout(LOOK, look).await.ok()?.ok()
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
        let claude = claude(config).await;
        let found = claude.as_ref().and_then(|c| c.as_ref().ok());
        let note = match &claude {
            Some(Ok(_)) => None,
            Some(Err(needed)) => Some(needed.to_string()),
            None => Some(LOOKING.to_string()),
        };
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
            "claudeBinary": found.map(|f| &f.shown),
            "claudeVersion": found.map(|f| dotted(f.version)),
            // Not said while it is being asked.
            "claudeNeeded": claude.as_ref().map(Result::is_err),
            "binaryNote": note,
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
