//! `GET /api/context`: the estimate behind the status bar's context panel.

use std::path::Path;

use marvin_files::ctx::Ctx;
use marvin_files::projects::validate_project_cwd;
use marvin_files::reply::Reply;
use marvin_settings::models::{ModelList, context_window_for};
use serde_json::{Value, json};

use crate::personality::{Personality, system_prompt_without};
use crate::project::{ContextOptions, approx_tokens, project_context};

/// What the program's own tools take, as a fixed figure.
const TOOLS_ESTIMATE: u64 = 11_000;

/// `query` as it stands in the URL. `models` is the cached model list.
pub async fn context(ctx: &Ctx, models: &ModelList, query: &str) -> Reply {
    let params: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let get = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let work_dir = get("workDir").map(marvin_base::js::trim);
    let model = get("model")
        .map(marvin_base::js::trim)
        .filter(|m| !m.is_empty());
    let personality = Personality::parse(get("personality"));
    let Some(work_dir) = work_dir.filter(|w| !w.is_empty()) else {
        return Reply::error(400, "workDir is required");
    };
    let work_dir = match validate_project_cwd(ctx, Some(work_dir)) {
        Ok(Ok(dir)) => dir,
        Ok(Err((status, why))) => return Reply::error(status, why),
        Err(why) => return *Box::<Reply>::from(why),
    };
    let project = marvin_base::projects::slugify_work_dir(&work_dir);
    let off = marvin_practice::Rules::new(&ctx.data_dir.0).off(&project);
    let off: Vec<String> = off.into_iter().map(Into::into).collect();
    let prompt = system_prompt_without(personality, &off);
    let options = ContextOptions {
        first_message: true,
        env: ctx.env.clone(),
        off,
    };
    let found = project_context(Path::new(&work_dir), options).await;
    let sections: Vec<Value> = found
        .breakdown
        .iter()
        .map(|s| json!({"label": s.label, "approxTokens": s.approx_tokens}))
        .collect();
    Reply::ok(&json!({
        "model": model,
        "contextWindow": context_window_for(models, model.unwrap_or_default()),
        "estimate": {
            "systemPrompt": approx_tokens(&prompt),
            "tools": TOOLS_ESTIMATE,
            "projectContext": {"total": approx_tokens(&found.text), "sections": sections},
        },
    }))
    .header("cache-control", "no-store")
}
