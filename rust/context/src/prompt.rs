//! The text appended to the program's system prompt, built the same way for
//! every way a turn starts (`buildTurnSystemPrompt`). It is the prefix of the
//! prompt cache: nothing in it may change between the turns of a session.

use std::path::Path;

use marvin_base::paths::DataDir;
use marvin_base::projects::slugify_work_dir;
use marvin_notes::backlog::derive::derive_backlog_from_git;
use marvin_practice::Rules;
use marvin_settings::{Ctx, skills};

use crate::personality::{Personality, system_prompt_without};
use crate::project::{ContextOptions, project_context};

pub struct PromptInput<'a> {
    /// The project's folder, never a session's worktree.
    pub work_dir: &'a str,
    pub personality: Personality,
    pub skip_project_context: bool,
    /// The environment the graph is read with.
    pub env: Vec<(String, String)>,
}

/// Personality, project context, active skills, practice rules.
pub async fn append_system_prompt(settings: &Ctx<'_>, input: PromptInput<'_>) -> String {
    let work_dir = input.work_dir;
    let data = settings.data_dir;
    let rules = Rules::new(data);
    let project = slugify_work_dir(work_dir);
    let off: Vec<String> = rules.off(&project).into_iter().map(Into::into).collect();
    let mut parts = vec![system_prompt_without(input.personality, &off)];
    if !input.skip_project_context {
        // The backlog listed below must not name work that git shows as done.
        let (dir, folder) = (DataDir(data.to_path_buf()), work_dir.to_string());
        let _ = tokio::task::spawn_blocking(move || {
            derive_backlog_from_git(&dir, &folder, false, None)
        })
        .await;
        let options = ContextOptions {
            first_message: true,
            env: input.env,
            off,
        };
        parts.push(project_context(Path::new(work_dir), options).await.text);
    }
    parts.push(skills::active_block(settings, Path::new(work_dir)));
    parts.push(rules.prompt_block(&project));
    parts.retain(|p| !p.is_empty());
    parts.join("\n\n")
}
