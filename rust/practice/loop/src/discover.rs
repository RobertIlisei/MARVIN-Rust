//! `project-skill-discoverer.ts`: one model call, when the user asks, that
//! proposes skills for a project. It has no tools and writes one cache file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use marvin_base::{fsx, js, json};
use marvin_files::links::leaves_project;
use marvin_policy::exec::{RunGitOptions, run_git};
use regex::Regex;
use serde_json::{Value, json};

use crate::model::Host;
use crate::{num, round, texts};

/// A backstop against a wedged program, not a latency budget.
pub const TIMEOUT: Duration = Duration::from_secs(600);
const SKIP: [&str; 13] = [
    ".git",
    "node_modules",
    ".next",
    ".turbo",
    "dist",
    "build",
    "target",
    "graphify-out",
    "vendor",
    ".cache",
    ".swiftpm",
    ".build",
    "DerivedData",
];

fn top_level(work_dir: &Path) -> Vec<String> {
    let mut names = fsx::read_dir_names(work_dir).unwrap_or_default();
    names.retain(|n| !SKIP.contains(&n.as_str()) && !n.starts_with('.'));
    names.sort_by(|a, b| js::cmp_utf16(a, b));
    names.truncate(60);
    names
}

fn memory(work_dir: &Path) -> String {
    let path = work_dir.join(".marvin/memory.md");
    let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024);
    if !small || leaves_project(work_dir, &path) {
        return String::new();
    }
    fsx::read_text(&path)
        .map(|t| js::slice_to(&t, 32 * 1024))
        .unwrap_or_default()
}

async fn recent_commits(work_dir: &str) -> Vec<String> {
    // The folder is `cwd`, not `-C`, which `run_git` refuses.
    let args = ["log", "-20", "--pretty=format:%s"];
    let options = RunGitOptions {
        timeout_ms: Some(5000.0),
        ..RunGitOptions::default()
    };
    match run_git(work_dir, &args, options).await {
        Ok(out) => out
            .stdout
            .split('\n')
            .map(js::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn list(rows: &[String], none: &str) -> String {
    if rows.is_empty() {
        return none.into();
    }
    let rows: Vec<String> = rows.iter().map(|r| format!("  - {r}")).collect();
    rows.join("\n")
}

/// Fills the markers in one pass, so what is filled in is never read again.
pub fn prompt(
    work_dir: &str,
    tags: &[String],
    structure: &[String],
    memory: &str,
    commits: &[String],
) -> String {
    let count = commits.len().to_string();
    let memory = if memory.is_empty() {
        "(no .marvin/memory.md yet)".to_string()
    } else {
        format!("Project memory (`.marvin/memory.md`):\n```\n{memory}\n```\n")
    };
    let values: HashMap<&str, String> = [
        ("{workDir}", work_dir.to_string()),
        ("{tags}", list(tags, "(none detected)").to_string()),
        ("{structure}", list(structure, "(empty)")),
        ("{memory}", memory),
        ("{count}", count),
        ("{commits}", list(commits, "(no commits)")),
    ]
    .into();
    let mut out = String::new();
    let mut rest = texts::get().discover_prompt.as_str();
    while let Some(at) = rest.find('{') {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        match values.iter().find(|(k, _)| from.starts_with(**k)) {
            Some((marker, value)) => {
                // The "none" rows carry the list's indent.
                if value.starts_with('(')
                    && matches!(*marker, "{tags}" | "{structure}" | "{commits}")
                {
                    out.push_str("  ");
                }
                out.push_str(value);
                rest = from.get(marker.len()..).unwrap_or_default();
            }
            None => {
                out.push('{');
                rest = from.get(1..).unwrap_or_default();
            }
        }
    }
    out + rest
}

pub fn parse_suggestions(answer: &str) -> Vec<Value> {
    static BLOCK: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?s)<suggestion>(.*?)</suggestion>").ok());
    static FIELDS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        ["name", "description", "rationale", "suggestedBody"]
            .iter()
            .filter_map(|tag| Regex::new(&format!(r"(?s)<{tag}>(.*?)</{tag}>")).ok())
            .collect()
    });
    let Some(block) = BLOCK.as_ref() else {
        return Vec::new();
    };
    block
        .captures_iter(answer)
        .filter_map(|m| {
            let body = m.get(1)?.as_str();
            let field: Vec<&str> = FIELDS
                .iter()
                .filter_map(|r| r.captures(body)?.get(1).map(|g| js::trim(g.as_str())))
                .filter(|v| !v.is_empty())
                .collect();
            let [name, description, rationale, skill] = field.as_slice() else {
                return None;
            };
            // Runs of other characters become one dash.
            let mut clean = String::new();
            for c in name.to_lowercase().chars() {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
                    clean.push(c);
                } else if !clean.ends_with('\u{0}') {
                    clean.push('\u{0}');
                }
            }
            let clean = js::slice_to(clean.replace('\u{0}', "-").trim_matches('-'), 80);
            (!clean.is_empty()).then(|| {
                json!({
                    "name": clean,
                    "description": js::slice_to(description, 300),
                    "rationale": js::slice_to(rationale, 600),
                    "suggestedBody": js::slice_to(skill, 12000),
                })
            })
        })
        .take(4)
        .collect()
}

/// The options of the one call: one turn, no tool offered to any model.
pub fn options(host: &Host, model: String, cwd: PathBuf) -> marvin_claude::Options {
    let mut options = host.options(cwd, Some(model));
    options.max_turns = Some(1);
    options.tools = Some(Vec::new());
    options.permission_mode = Some("bypassPermissions".into());
    options
}

/// Runs the discovery and caches it at `<workDir>/.marvin/discovered-skills.json`.
pub async fn discover(
    host: &Host<'_>,
    work_dir: &str,
    model: Option<&str>,
) -> Result<Value, String> {
    let dir = Path::new(work_dir);
    let fingerprint = marvin_settings::fingerprint::detect(dir)?;
    let structure = top_level(dir);
    let memory = memory(dir);
    let commits = recent_commits(work_dir).await;
    let prompt = prompt(work_dir, &fingerprint.tags, &structure, &memory, &commits);
    let model = model
        .map(js::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| host.role("skillDiscoverer"))
        .or_else(|| marvin_settings::models::fallback_newest_of_tier(host.ctx, "sonnet"));
    let Some(model) = host.provider_id(model) else {
        return Err(
            "no model available for skill discovery — the live catalogue returned nothing \
and no executor model was supplied. Check the provider credentials in Settings."
                .into(),
        );
    };
    let asked = host
        .model
        .ask(prompt, options(host, model, dir.to_path_buf()));
    let answered = tokio::time::timeout(TIMEOUT, asked)
        .await
        .map_err(|_| "Claude Code process aborted by user".to_string())??;
    let said: String = answered
        .messages
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let payload = json!({
        "discoveredAt": js::now_iso(),
        "workDir": work_dir,
        "fingerprintMarker": fingerprint.tags.join("|"),
        "suggestions": parse_suggestions(&said),
        "costCents": answered.total_cost_usd.map_or(Value::Null, |c| num(round(c * 100.0))),
    });
    let cache = dir.join(".marvin/discovered-skills.json");
    if leaves_project(dir, &cache) {
        return Err("the cache file leads outside the project".into());
    }
    std::fs::create_dir_all(dir.join(".marvin")).map_err(|e| e.to_string())?;
    fsx::write_atomic(&cache, json::stringify_pretty(&payload))?;
    Ok(payload)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_memory_file_above_64_kib_is_still_read_to_its_cap() {
        let dir = tempfile::tempdir().expect("temp");
        std::fs::create_dir_all(dir.path().join(".marvin")).expect("dir");
        std::fs::write(dir.path().join(".marvin/memory.md"), "m".repeat(100 * 1024)).expect("file");
        assert_eq!(super::memory(dir.path()).len(), 32 * 1024);
    }
}
