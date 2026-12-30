//! The one seam through which this crate runs a model. Tests put a fake there.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use marvin_claude::{MessageKind, Options, Prompt, Query};
use marvin_policy::fs_constants::secret_read_deny;
use marvin_settings::{Ctx, roles};
use serde_json::Value;

use crate::extract::MAX_LINE_BYTES;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answered {
    /// The text blocks of each assistant message that had any.
    pub messages: Vec<Vec<String>>,
    pub total_cost_usd: Option<f64>,
    /// The subtype of the last result.
    pub subtype: Option<String>,
}

impl Answered {
    /// The last message's text, as the auditor and the drafter keep it.
    pub fn last_text(&self) -> String {
        self.messages
            .last()
            .map(|m| m.join("\n"))
            .unwrap_or_default()
    }
}

pub type Answer<'a> = Pin<Box<dyn Future<Output = Result<Answered, String>> + Send + 'a>>;

pub trait Model: Send + Sync {
    fn ask(&self, prompt: String, options: Options) -> Answer<'_>;
}

/// The `claude` program, over the SDK's protocol.
pub struct Claude;

impl Model for Claude {
    fn ask(&self, prompt: String, options: Options) -> Answer<'_> {
        Box::pin(async move {
            let mut query =
                Query::start(options, Prompt::Text(prompt)).map_err(|e| e.to_string())?;
            let mut out = Answered::default();
            while let Some(message) = query.next().await {
                let message = message.map_err(|e| e.to_string())?;
                match message.kind() {
                    MessageKind::Assistant => {
                        let parts: Vec<String> = message
                            .content()
                            .iter()
                            .filter(|b| crate::text(b, "type") == "text")
                            .filter_map(|b| b["text"].as_str().map(str::to_string))
                            .collect();
                        if !parts.is_empty() {
                            out.messages.push(parts);
                        }
                    }
                    MessageKind::Result => {
                        out.total_cost_usd = message.total_cost_usd();
                        out.subtype = message.subtype().map(str::to_string);
                    }
                    _ => {}
                }
            }
            Ok(out)
        })
    }
}

/// What the application knows and this crate needs to start a model.
pub struct Host<'a> {
    pub ctx: &'a Ctx<'a>,
    /// The `claude` program turns run on.
    pub executable: PathBuf,
    /// The environment of a `claude` subprocess, as turns build it.
    pub env: BTreeMap<String, String>,
    pub model: &'a dyn Model,
}

impl Host<'_> {
    /// The model the user picked for a role; `inherit` is none.
    pub(crate) fn role(&self, role: &str) -> Option<String> {
        let stored = roles::read_models(self.ctx);
        roles::resolve(self.ctx, role, &stored, &mut None)
            .filter(|m| m != "inherit" && !m.is_empty())
    }

    /// `ensureProviderModelId`.
    pub(crate) fn provider_id(&self, id: Option<String>) -> Option<String> {
        let provider = marvin_settings::models::active_provider(self.ctx);
        id.map(|id| marvin_settings::models::ensure_provider_model_id(&id, &[], provider))
            .filter(|id| !id.is_empty())
    }

    /// The options every one-shot side query shares: a fresh session with no
    /// Claude Code settings and no auto memory.
    pub(crate) fn options(&self, cwd: PathBuf, model: Option<String>) -> Options {
        let mut env = self.env.clone();
        env.insert("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into());
        Options {
            executable: self.executable.clone(),
            cwd: Some(cwd),
            env: Some(env),
            model,
            setting_sources: Some(Vec::new()),
            settings: Some(marvin_claude::isolation()),
            // These prompts quote transcripts and project files: an `@path` in
            // them must attach nothing.
            verbatim_prompts: true,
            max_line_bytes: Some(MAX_LINE_BYTES),
            ..Options::default()
        }
    }
}

pub(crate) fn cost(x: Option<f64>) -> Option<Value> {
    x.map(crate::num)
}

/// For the two auditors: the report is stored, so no secret reaches it, by a
/// search either.
pub(crate) fn no_secret_reads() -> Option<serde_json::Map<String, Value>> {
    let mut settings = marvin_claude::isolation();
    settings.insert(
        "permissions".into(),
        serde_json::json!({ "deny": secret_read_deny() }),
    );
    Some(settings)
}
