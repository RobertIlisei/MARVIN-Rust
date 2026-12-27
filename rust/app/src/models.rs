//! What the program environment needs to know of the stored sign-in.

use std::path::Path;

use serde_json::Value;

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
