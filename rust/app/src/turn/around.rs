//! What surrounds a turn and is ported: models, money, the project list.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use marvin_base::paths::DataDir;
use marvin_context::{
    CoreSkills, NavInput, Personality, PromptInput, append_system_prompt, code_nav_plugin,
    core_skills_plugin_with, project_skills_plugin,
};
use marvin_graph::{Graph, Refresh};
use marvin_runner::parts::Extras;
use marvin_sessions::posture::ModelCost;
use marvin_settings::Ctx;
use marvin_settings::models;
use marvin_turns::host::{BoxFuture, Prompts, Surroundings};
use serde_json::Value;

use super::chat::default_model;
use crate::config::Config;
use crate::settings::with_ctx;

pub struct Around(pub Arc<Config>, pub Arc<Graph>);

/// `marvin-settings` off the async threads. Nothing when it failed.
pub async fn settings<T: Send + 'static>(
    config: &Arc<Config>,
    work: impl FnOnce(&Ctx) -> T + Send + 'static,
) -> Option<T> {
    let (config, handle) = (config.clone(), tokio::runtime::Handle::current());
    tokio::task::spawn_blocking(move || with_ctx(&config, handle, work))
        .await
        .ok()
}

impl Surroundings for Around {
    fn model_costs(&self) -> BoxFuture<'_, Vec<(String, ModelCost)>> {
        Box::pin(async {
            settings(&self.0, |ctx| {
                models::list_models_cached(ctx)
                    .models
                    .iter()
                    .map(|m| {
                        let entry = m.to_json();
                        let cost = ModelCost {
                            tier: entry["tier"].as_str().map(Into::into),
                            prompt: entry["pricing"].get("prompt").cloned(),
                        };
                        (m.id.clone(), cost)
                    })
                    .collect()
            })
            .await
            .unwrap_or_default()
        })
    }

    fn default_model(&self) -> BoxFuture<'_, String> {
        Box::pin(async {
            settings(&self.0, |ctx| {
                default_model(ctx, &models::list_models_cached(ctx), "opus")
            })
            .await
            .unwrap_or_default()
        })
    }

    fn provider_is_openrouter(&self) -> bool {
        provider(&self.0) == "openrouter"
    }

    fn estimated_cost<'a>(
        &'a self,
        model: &'a str,
        usage: Option<&'a Value>,
    ) -> BoxFuture<'a, Option<f64>> {
        let (model, usage) = (model.to_string(), usage.cloned());
        Box::pin(async move {
            settings(&self.0, move |ctx| {
                let list = models::list_models_cached(ctx);
                models::calculate_estimated_cost(&list, &model, usage.as_ref()?)
            })
            .await
            .flatten()
        })
    }

    fn refresh_tab_graph(&self, work_dir: &str, cwd: &str, source: &'static str) {
        self.1.refresh(
            Refresh::Worktree {
                work_dir: work_dir.into(),
                cwd: cwd.into(),
            },
            source,
        );
    }

    fn prose_question_off(&self, project: &str) -> bool {
        let rules = marvin_practice::Rules::new(&self.0.data_dir);
        rules.gate(project, "builtin:prose-question").off
    }

    fn touch_project(&self, project: &str) {
        // Bookkeeping: a turn does not fail on it.
        let data = DataDir(self.0.data_dir.clone());
        let _ = marvin_files::projects::touch_project(&data, project);
    }
}

/// The process as `marvin-settings` sees it, for the runner.
pub struct Process(pub Arc<Config>, pub tokio::runtime::Handle);

impl marvin_runner::Surroundings for Process {
    fn with(&self, work: &mut dyn FnMut(&Ctx<'_>)) {
        with_ctx(&self.0, self.1.clone(), |ctx| work(ctx));
    }
}

/// The user's Claude folder.
pub fn claude_dir(home: &Path) -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".claude"), PathBuf::from)
}

/// The engine's environment, as the context reads it.
fn environment() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// The system prompt's append: personality, project context, skills, rules.
pub struct ContextPrompts(pub Arc<Process>);

impl Prompts for ContextPrompts {
    fn system_prompt<'a>(
        &'a self,
        work_dir: &'a str,
        personality: &'a str,
        skip_project_context: bool,
    ) -> BoxFuture<'a, String> {
        let (process, work_dir) = (self.0.clone(), work_dir.to_string());
        let personality = Personality::parse(Some(personality));
        Box::pin(async move {
            let handle = process.1.clone();
            let built = tokio::task::spawn_blocking(move || {
                let mut out = String::new();
                marvin_runner::Surroundings::with(&*process, &mut |ctx| {
                    let input = PromptInput {
                        work_dir: &work_dir,
                        personality,
                        skip_project_context,
                        env: environment(),
                    };
                    out = handle.block_on(append_system_prompt(ctx, input));
                });
                out
            });
            built.await.unwrap_or_default()
        })
    }
}

/// MARVIN's core skills, the project's own and the code navigation servers.
pub struct ContextPlugins {
    pub data: PathBuf,
    pub home: PathBuf,
    /// Found from where the original engine runs.
    pub adopted: Option<PathBuf>,
    /// The `node` the original engine is started with.
    pub node: Option<String>,
}

impl Extras for ContextPlugins {
    fn plugins(&self, work_dir: &str, cwd: &str) -> Vec<PathBuf> {
        let root = Path::new(work_dir);
        let nav = NavInput {
            work_dir,
            cwd,
            env: &environment(),
            data_dir: &self.data,
            node: self.node.as_deref(),
            well_known_dirs: None,
        };
        let off = marvin_practice::Rules::new(&self.data)
            .off(&marvin_base::projects::slugify_work_dir(work_dir));
        let off: Vec<String> = off.into_iter().map(Into::into).collect();
        [
            core_skills_plugin_with(&CoreSkills {
                data: &self.data,
                root: Some(root),
                claude_dir: &claude_dir(&self.home),
                adopted: self.adopted.as_deref(),
                off: &off,
            }),
            project_skills_plugin(root),
            code_nav_plugin(nav),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// The provider is in a file: no network, so it is read in place.
fn provider(config: &Config) -> &'static str {
    match crate::models::AuthConfig::read(&config.data_dir) {
        Some(crate::models::AuthConfig::ApiKey {
            provider: "openrouter",
            ..
        }) => "openrouter",
        _ => "anthropic",
    }
}
