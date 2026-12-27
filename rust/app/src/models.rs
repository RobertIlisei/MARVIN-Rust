//! The part of the original's `models.ts` that `/api/health` needs: which
//! model a turn would use, asked from the provider, else from a short list.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::Config;
use crate::health::{host_login_blocked, is_oauth, output};

const CACHE: Duration = Duration::from_secs(600);
const TOKEN_CACHE: Duration = Duration::from_secs(300);

pub enum AuthConfig {
    Cli,
    ApiKey { key: String, provider: &'static str },
}

impl AuthConfig {
    /// `auth-config.json`, written by the settings window.
    pub fn read(data_dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(data_dir.join("auth-config.json")).ok()?;
        let raw: Value = serde_json::from_slice(&bytes).ok()?;
        match raw["mode"].as_str()? {
            "cli" => Some(Self::Cli),
            "api-key" => Some(Self::ApiKey {
                key: raw["apiKey"]
                    .as_str()
                    .filter(|k| !k.is_empty())?
                    .to_string(),
                provider: if raw["provider"] == "openrouter" {
                    "openrouter"
                } else {
                    "anthropic"
                },
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub created_at: String,
}

#[derive(Default)]
pub struct ModelState {
    live: Mutex<Option<(Instant, Vec<Model>)>>,
    token: Mutex<Option<(Instant, String)>>,
}

fn openrouter(config: &Config) -> bool {
    matches!(
        AuthConfig::read(&config.data_dir),
        Some(AuthConfig::ApiKey {
            provider: "openrouter",
            ..
        })
    )
}

fn fallback_opus(openrouter: bool) -> &'static str {
    if openrouter {
        "anthropic/claude-opus-4.1"
    } else {
        "claude-opus-5"
    }
}

/// The newest model of the opus tier; equal dates go by id.
pub fn newest_opus<'a>(models: impl IntoIterator<Item = &'a Model>) -> Option<&'a str> {
    models
        .into_iter()
        .filter(|m| m.id.to_lowercase().contains("opus"))
        .max_by(|a, b| a.created_at.cmp(&b.created_at).then(b.id.cmp(&a.id)))
        .map(|m| m.id.as_str())
}

/// Never hand a bare Anthropic id to OpenRouter.
pub fn for_provider(id: &str, live: &[Model], openrouter: bool) -> String {
    let bare = id.to_lowercase().starts_with("claude-") && !id.contains('/');
    if !openrouter || !bare || !id.to_lowercase().contains("opus") {
        return id.to_string();
    }
    newest_opus(live.iter().filter(|m| m.id.contains('/')))
        .unwrap_or(fallback_opus(true))
        .to_string()
}

async fn keychain_token(config: &Config, state: &ModelState) -> Option<String> {
    if !cfg!(target_os = "macos") || host_login_blocked(config) {
        return None;
    }
    if let Some((at, token)) = state.token.lock().ok()?.as_ref()
        && at.elapsed() < TOKEN_CACHE
    {
        return Some(token.clone());
    }
    let raw = output(
        "security",
        &[
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ],
        &config.search_path,
    )
    .await?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    let oauth = &parsed["claudeAiOauth"];
    let token = oauth["accessToken"].as_str()?.trim().to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as f64;
    let expired = oauth["expiresAt"]
        .as_f64()
        .is_some_and(|at| at > 0.0 && at < now);
    if token.is_empty() || expired {
        return None;
    }
    *state.token.lock().ok()? = Some((Instant::now(), token.clone()));
    Some(token)
}

/// The credential for the models list, in the original's order.
async fn credential(config: &Config, state: &ModelState) -> Option<String> {
    if let Some(AuthConfig::ApiKey { key, .. }) = AuthConfig::read(&config.data_dir) {
        return Some(key.trim().to_string());
    }
    let env = |name: &str| std::env::var(name).unwrap_or_default().trim().to_string();
    let oauth = env("CLAUDE_CODE_OAUTH_TOKEN");
    if is_oauth(&oauth) {
        return Some(oauth);
    }
    let key = env("ANTHROPIC_API_KEY");
    if !key.is_empty() {
        return Some(key);
    }
    keychain_token(config, state).await
}

async fn fetch(credential: &str, openrouter: bool) -> Option<Vec<Model>> {
    let client = reqwest::Client::new();
    let mut models = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..10 {
        let mut url = reqwest::Url::parse(if openrouter {
            "https://openrouter.ai/api/v1/models"
        } else {
            "https://api.anthropic.com/v1/models"
        })
        .ok()?;
        if !openrouter {
            url.query_pairs_mut().append_pair("limit", "100");
            if let Some(after) = &after {
                url.query_pairs_mut().append_pair("after_id", after);
            }
        }
        let mut request = client.get(url);
        request = if openrouter || is_oauth(credential) {
            request.bearer_auth(credential)
        } else {
            request.header("x-api-key", credential)
        };
        if !openrouter {
            request = request.header("anthropic-version", "2023-06-01");
        }
        let response = request.send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body: Value = response.json().await.ok()?;
        models.extend(parse(&body)?);
        match (body["has_more"].as_bool(), body["last_id"].as_str()) {
            (Some(true), Some(last)) => after = Some(last.to_string()),
            _ => break,
        }
    }
    Some(models)
}

/// One page of the models list.
pub fn parse(body: &Value) -> Option<Vec<Model>> {
    let entries = body["data"].as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|m| {
                let created_at = m["created_at"].as_str().map_or_else(
                    || m["created"].as_i64().map(iso).unwrap_or_default(),
                    str::to_string,
                );
                Some(Model {
                    id: m["id"].as_str()?.to_string(),
                    created_at,
                })
            })
            .collect(),
    )
}

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SS.000Z`.
fn iso(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The live list, or nothing. Only a live answer is kept.
async fn live(config: &Config, state: &ModelState) -> Vec<Model> {
    if let Ok(cache) = state.live.lock()
        && let Some((at, models)) = cache.as_ref()
        && at.elapsed() < CACHE
    {
        return models.clone();
    }
    let Some(credential) = credential(config, state).await else {
        return Vec::new();
    };
    let ask = fetch(&credential, openrouter(config));
    let models = tokio::time::timeout(Duration::from_secs(6), ask)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    if !models.is_empty()
        && let Ok(mut cache) = state.live.lock()
    {
        *cache = Some((Instant::now(), models.clone()));
    }
    models
}

/// The model a turn would use, and whether the original would call it live.
pub async fn default_model(config: &Config, state: &ModelState) -> (String, bool) {
    let chosen = std::env::var("MARVIN_MODEL").unwrap_or_default();
    if !chosen.trim().is_empty() {
        return (chosen.trim().to_string(), false);
    }
    let live = live(config, state).await;
    let openrouter = openrouter(config);
    let listed = newest_opus(&live);
    let newest = listed.unwrap_or(fallback_opus(openrouter));
    // Live only when the list came from the provider, not from the built-in one.
    (for_provider(newest, &live, openrouter), listed.is_some())
}
