//! `auth.ts` and `auth-config.ts`. A credential is only ever held in a
//! [`Secret`], which does not print.

use std::fmt;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use marvin_base::{fsx, js, json};
use serde_json::{Map, Value, json};

use crate::{Ctx, show, tail};

/// A credential. `Debug` says nothing about it and there is no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }
    /// The value itself: for a request header, a file of mode 0600 or a
    /// subprocess environment, never for a message.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthConfig {
    /// `cli` or `api-key`.
    pub mode: &'static str,
    /// `anthropic` or `openrouter`.
    pub provider: &'static str,
    pub api_key: Option<Secret>,
    pub saved_at: Option<String>,
}

pub fn config_path(ctx: &Ctx) -> PathBuf {
    ctx.data_file("auth-config.json")
}

/// The stored choice; nothing when absent or malformed.
pub fn read_config(ctx: &Ctx) -> Option<AuthConfig> {
    let raw = crate::read_json(&config_path(ctx))?;
    let mode = match raw.get("mode").and_then(Value::as_str)? {
        "cli" => "cli",
        "api-key" => "api-key",
        _ => return None,
    };
    let api_key = raw.get("apiKey").and_then(Value::as_str).map(Secret::new);
    if mode == "api-key" && api_key.as_ref().is_none_or(|k| k.0.is_empty()) {
        return None;
    }
    Some(AuthConfig {
        mode,
        provider: if raw.get("provider").and_then(Value::as_str) == Some("openrouter") {
            "openrouter"
        } else {
            "anthropic"
        },
        api_key,
        saved_at: raw
            .get("savedAt")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

fn key_hint(key: Option<&Secret>) -> Option<String> {
    let key = key.map(Secret::expose).filter(|k| !k.is_empty())?;
    Some(if js::len(key) < 4 {
        "…".into()
    } else {
        format!("…{}", tail(key, 4))
    })
}

/// `maskKey`.
pub fn mask_key(key: &str) -> String {
    if key.is_empty() {
        String::new()
    } else if js::len(key) < 12 {
        "***".into()
    } else {
        format!("{}…{}", js::slice_to(key, 10), tail(key, 4))
    }
}

/// `writeAuthConfig`. `Err` is a refusal or a failed write (the route answers
/// 400); `Ok(false)` is a throw before the write (500).
pub fn write_config(
    ctx: &Ctx,
    mode: &str,
    provider: Option<&str>,
    api_key: Option<&str>,
    now: &str,
) -> Result<(), WriteError> {
    if mode != "cli" && mode != "api-key" {
        return Err(WriteError::Refused(format!("invalid mode: {mode}")));
    }
    let path = config_path(ctx);
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        crate::mkdirs(dir).map_err(|_| WriteError::Thrown)?;
    }
    let mut key = None;
    if mode == "api-key" {
        let trimmed = api_key.map(js::trim).unwrap_or_default();
        if trimmed.is_empty() {
            return Err(WriteError::Refused(
                "apiKey is required when mode is api-key".into(),
            ));
        }
        key = Some(trimmed.to_string());
    }
    let mut next = Map::new();
    next.insert("mode".into(), mode.into());
    if let Some(provider) = provider.filter(|p| !p.is_empty()) {
        next.insert("provider".into(), provider.into());
    }
    if let Some(key) = key {
        next.insert("apiKey".into(), key.into());
    }
    next.insert("savedAt".into(), now.into());
    fsx::keep_unreadable(&path, Value::is_object).map_err(WriteError::Refused)?;
    write_private(&path, &json::stringify_pretty(&Value::Object(next))).map_err(WriteError::Refused)
}

#[derive(Debug, PartialEq)]
pub enum WriteError {
    Refused(String),
    Thrown,
}

/// Temporary file, mode 0600, rename over the target. The temporary is created
/// with 0600, so the key is at no moment readable by others.
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let chmod = |p: &Path| {
        fs::set_permissions(p, fs::Permissions::from_mode(0o600))
            .map_err(|e| fsx::node_error(&e, "chmod", p))
    };
    // Made new and private: an older file or a link at this name is not reused.
    let _ = fs::remove_file(&tmp);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| fsx::node_error(&e, "open", &tmp))?;
    chmod(&tmp)?;
    fs::rename(&tmp, path).map_err(|e| {
        format!(
            "{} -> '{}'",
            fsx::node_error(&e, "rename", &tmp),
            path.display()
        )
    })?;
    chmod(path)
}

/// `deleteAuthConfig`: `Err` when the unlink throws.
/// Nothing to add where it fails: the original throws.
#[allow(clippy::result_unit_err)]
pub fn delete_config(ctx: &Ctx) -> Result<bool, ()> {
    let path = config_path(ctx);
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(path).map(|()| true).map_err(|_| ())
}

/// `authConfigStatus`: never the key.
pub fn config_status(ctx: &Ctx) -> Value {
    let path = show(&config_path(ctx));
    match read_config(ctx) {
        None => {
            json!({ "mode": null, "provider": null, "keyHint": null, "savedAt": null, "path": path })
        }
        Some(cfg) => json!({
            "mode": cfg.mode,
            "provider": cfg.provider,
            "keyHint": if cfg.mode == "api-key" { key_hint(cfg.api_key.as_ref()) } else { None },
            "savedAt": cfg.saved_at,
            "path": path,
        }),
    }
}

/// `authConfigFileMode`.
pub fn config_file_mode(ctx: &Ctx) -> Value {
    let path = config_path(ctx);
    if !path.exists() {
        return json!({ "exists": false, "mode": null });
    }
    match fs::metadata(path) {
        Ok(meta) => json!({ "exists": true, "mode": meta.permissions().mode() & 0o777 }),
        Err(_) => json!({ "exists": true, "mode": null }),
    }
}

/// An environment value trimmed, with one pair of surrounding quotes removed.
pub fn trim_env(ctx: &Ctx, name: &str) -> String {
    let Some(raw) = ctx.var(name) else {
        return String::new();
    };
    let mut s = js::trim(raw);
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            s = js::trim(&s[1..s.len() - 1]);
            break;
        }
    }
    s.to_string()
}

pub fn host_login_blocked(ctx: &Ctx) -> bool {
    trim_env(ctx, "MARVIN_USE_HOST_CREDENTIALS") == "0"
        && read_config(ctx).is_none_or(|c| c.mode != "cli")
}

pub const HOST_LOGIN_BLOCKED_ERROR: &str = "No API key, and MARVIN_USE_HOST_CREDENTIALS=0 keeps MARVIN off the Claude CLI login. \
     Add a key in Settings → Authentication, or set ANTHROPIC_API_KEY.";

pub fn is_oauth_token(key: &str) -> bool {
    key.get(..10)
        .is_some_and(|p| p.eq_ignore_ascii_case("sk-ant-oat"))
}

/// Only sizes are looked at, never contents.
fn has_host_credentials(ctx: &Ctx) -> bool {
    let filled = |p: PathBuf| fs::metadata(p).is_ok_and(|m| m.len() > 0);
    let files = [
        ctx.claude_dir().join(".credentials.json"),
        ctx.claude_dir().join("auth.json"),
        ctx.home.join(".config/claude-code/auth.json"),
    ];
    files.into_iter().any(filled) || (ctx.macos && filled(ctx.claude_dir().join("history.jsonl")))
}

const HOST_TOKEN_TTL_MS: i64 = 5 * 60 * 1000;

pub(crate) fn forget_host_token(ctx: &Ctx) {
    *ctx.cache
        .host_token
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
}

/// The CLI's own token from the keychain, cached five minutes.
pub fn read_host_token(ctx: &Ctx, now_ms: i64) -> Option<Secret> {
    if !ctx.macos || host_login_blocked(ctx) {
        return None;
    }
    let cache = || {
        ctx.cache
            .host_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    };
    if let Some((token, read_at)) = cache().as_ref()
        && now_ms - read_at < HOST_TOKEN_TTL_MS
    {
        return Some(token.clone());
    }
    // Not under the lock: the keychain can take seconds.
    let raw = ctx.keychain.read()?;
    let parsed: Value = serde_json::from_str(js::trim(raw.expose())).ok()?;
    let oauth = parsed.get("claudeAiOauth")?;
    let token = js::trim(oauth.get("accessToken")?.as_str()?);
    if token.is_empty() {
        return None;
    }
    if let Some(expires) = oauth.get("expiresAt").and_then(Value::as_f64)
        && expires > 0.0
        && expires < now_ms as f64
    {
        return None;
    }
    let token = Secret::new(token);
    *cache() = Some((token.clone(), now_ms));
    Some(token)
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthStatus {
    /// `host-credentials`, `oauth`, `api-key` or `none`.
    pub mode: &'static str,
    pub provider: Option<&'static str>,
    pub credential_hint: Option<String>,
    pub error: Option<&'static str>,
}

impl AuthStatus {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("mode".into(), self.mode.into());
        if let Some(provider) = self.provider {
            map.insert("provider".into(), provider.into());
        }
        map.insert("credentialHint".into(), self.credential_hint.clone().into());
        map.insert("error".into(), self.error.into());
        Value::Object(map)
    }
}

pub fn anthropic_auth(ctx: &Ctx) -> AuthStatus {
    let plain = |mode, hint: String| AuthStatus {
        mode,
        provider: None,
        credential_hint: Some(hint),
        error: None,
    };
    let none = |error| AuthStatus {
        mode: "none",
        provider: None,
        credential_hint: None,
        error: Some(error),
    };
    if let Some(cfg) = read_config(ctx) {
        if cfg.mode == "api-key"
            && let Some(key) = &cfg.api_key
        {
            let key = key.expose();
            return AuthStatus {
                mode: if is_oauth_token(key) {
                    "oauth"
                } else {
                    "api-key"
                },
                provider: Some(cfg.provider),
                credential_hint: Some(mask_key(key)),
                error: None,
            };
        }
        if cfg.mode == "cli" {
            return if has_host_credentials(ctx) {
                plain(
                    "host-credentials",
                    "~/.claude (CLI-managed · selected in UI)".into(),
                )
            } else {
                none(
                    "UI selected 'Claude CLI', but no host credentials found. \
                      Run `claude auth login`, or switch to 'Anthropic API key' in Settings.",
                )
            };
        }
    }
    if trim_env(ctx, "MARVIN_USE_HOST_CREDENTIALS") == "1" {
        return plain(
            "host-credentials",
            "~/.claude (CLI-managed · opt-in)".into(),
        );
    }
    let oauth = trim_env(ctx, "CLAUDE_CODE_OAUTH_TOKEN");
    if !oauth.is_empty() && is_oauth_token(&oauth) {
        return plain("oauth", mask_key(&oauth));
    }
    let api = trim_env(ctx, "ANTHROPIC_API_KEY");
    if !api.is_empty() {
        let mode = if is_oauth_token(&api) {
            "oauth"
        } else {
            "api-key"
        };
        return plain(mode, mask_key(&api));
    }
    if host_login_blocked(ctx) {
        return none(HOST_LOGIN_BLOCKED_ERROR);
    }
    if has_host_credentials(ctx) {
        return plain(
            "host-credentials",
            "~/.claude (CLI-managed · auto-detected)".into(),
        );
    }
    none(
        "No credentials configured. Run `claude auth login`, or set \
          ANTHROPIC_API_KEY / CLAUDE_CODE_OAUTH_TOKEN / MARVIN_USE_HOST_CREDENTIALS=1.",
    )
}

pub const PROXY_TOKEN_HEADER: &str = "X-Marvin-Proxy";

/// What `buildSubprocessEnv` hands a `claude` subprocess, as changes to the
/// inherited environment: `None` removes a name. `engine_child` is the
/// ADR-0142 marker and `proxy_token` the per-process secret of the OpenRouter
/// proxy, both owned by the turn engine. `Err` is a blocked login.
pub fn subprocess_env(
    ctx: &Ctx,
    overlay: &[(String, String)],
    engine_child: (&str, &str),
    proxy_token: &Secret,
) -> Result<Vec<(String, Option<String>)>, &'static str> {
    let mut out: Vec<(String, Option<String>)> = overlay
        .iter()
        .map(|(k, v)| (k.clone(), Some(v.clone())))
        .collect();
    let set = |out: &mut Vec<(String, Option<String>)>, k: &str, v: Option<String>| {
        out.retain(|(name, _)| name != k);
        out.push((k.to_string(), v));
    };
    set(&mut out, "CLAUDECODE", None);
    set(&mut out, "CLAUDE_CODE", None);
    set(&mut out, engine_child.0, Some(engine_child.1.to_string()));
    let cfg = read_config(ctx);
    let cfg_key = cfg
        .as_ref()
        .filter(|c| c.mode == "api-key")
        .and_then(|c| c.api_key.as_ref())
        .map(|k| k.expose().to_string())
        .filter(|k| !k.is_empty());
    let env_or = |name: &str| Some(trim_env(ctx, name)).filter(|v| !v.is_empty());
    match anthropic_auth(ctx).mode {
        "host-credentials" => {
            if cfg.as_ref().is_some_and(|c| c.mode == "cli") {
                set(&mut out, "ANTHROPIC_API_KEY", None);
                set(&mut out, "CLAUDE_CODE_OAUTH_TOKEN", None);
            }
        }
        "oauth" => {
            let token = cfg_key
                .or_else(|| env_or("CLAUDE_CODE_OAUTH_TOKEN"))
                .unwrap_or_else(|| trim_env(ctx, "ANTHROPIC_API_KEY"));
            set(&mut out, "ANTHROPIC_API_KEY", None);
            set(&mut out, "CLAUDE_CODE_OAUTH_TOKEN", Some(token));
        }
        "api-key" => {
            let key = cfg_key.unwrap_or_else(|| trim_env(ctx, "ANTHROPIC_API_KEY"));
            set(&mut out, "CLAUDE_CODE_OAUTH_TOKEN", None);
            if cfg
                .as_ref()
                .is_some_and(|c| c.mode == "api-key" && c.provider == "openrouter")
            {
                let key = (!key.is_empty()).then(|| format!("sk-ant-api03-{key}"));
                set(&mut out, "ANTHROPIC_API_KEY", key);
                let port = ctx.var("PORT").filter(|p| !p.is_empty()).unwrap_or("3030");
                set(
                    &mut out,
                    "ANTHROPIC_BASE_URL",
                    Some(format!("http://localhost:{port}/api/proxy/openrouter")),
                );
                set(
                    &mut out,
                    "ANTHROPIC_CUSTOM_HEADERS",
                    Some(format!("{PROXY_TOKEN_HEADER}: {}", proxy_token.expose())),
                );
            } else {
                set(&mut out, "ANTHROPIC_API_KEY", Some(key));
            }
        }
        _ => {
            if host_login_blocked(ctx) {
                return Err(HOST_LOGIN_BLOCKED_ERROR);
            }
        }
    }
    Ok(out)
}

/// The body of the three `/api/auth/config` answers.
pub fn payload(ctx: &Ctx) -> Value {
    json!({
        "config": config_status(ctx),
        "file": config_file_mode(ctx),
        "effective": anthropic_auth(ctx).to_json(),
    })
}
