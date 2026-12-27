//! Differential driver: one JSON request per line on stdin, one answer per line.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use marvin_base::paths::DataDir;
use marvin_context::*;
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth, models};
use serde_json::{Value, json};

struct NoKeychain;
impl Keychain for NoKeychain {
    fn read(&self) -> Option<auth::Secret> {
        None
    }
}

struct NoHttp;
impl Http for NoHttp {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, auth::Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        std::process::abort()
    }
}

fn text<'a>(q: &'a Value, key: &str) -> &'a str {
    q[key].as_str().unwrap_or_default()
}

#[tokio::main]
async fn main() {
    let env: HashMap<String, String> = std::env::vars().collect();
    let pairs: Vec<(String, String)> = std::env::vars().collect();
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let data = PathBuf::from(std::env::var("MARVIN_DATA_DIR").unwrap_or_default());
    let cwd = std::env::current_dir().unwrap_or_default();
    let claude = home.join(".claude");
    let cache = Cache::default();
    let settings = Ctx {
        data_dir: &data,
        home: &home,
        cwd: &cwd,
        env: &env,
        macos: true,
        keychain: &NoKeychain,
        http: &NoHttp,
        cache: &cache,
    };
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let q: Value = serde_json::from_str(&line).unwrap_or_default();
        let root = Path::new(text(&q, "workDir"));
        let answer = match text(&q, "op") {
            "prompt" => {
                let input = PromptInput {
                    work_dir: text(&q, "workDir"),
                    personality: Personality::parse(q["personality"].as_str()),
                    skip_project_context: q["skip"] == true,
                    env: pairs.clone(),
                };
                json!(append_system_prompt(&settings, input).await)
            }
            "context" => {
                let options = ContextOptions {
                    first_message: q["first"] == true,
                    env: pairs.clone(),
                };
                let found = project_context(root, options).await;
                let breakdown: Vec<Value> = found
                    .breakdown
                    .iter()
                    .map(|s| json!({"label": s.label, "approxTokens": s.approx_tokens}))
                    .collect();
                json!({"text": found.text, "breakdown": breakdown})
            }
            "route" => {
                let files = marvin_files::ctx::Ctx {
                    data_dir: DataDir(data.clone()),
                    server_dir: cwd.to_string_lossy().into_owned(),
                    home: home.to_string_lossy().into_owned(),
                    env: pairs.clone(),
                    trash: "/usr/bin/false".into(),
                };
                let list = models::list_models_cached(&settings);
                let reply = context(&files, &list, text(&q, "query")).await;
                json!({"status": reply.status, "body": String::from_utf8_lossy(&reply.body)})
            }
            "core" => json!(core_skills_plugin_with(&CoreSkills {
                data: &data,
                root: q["workDir"].as_str().map(Path::new),
                claude_dir: &claude,
                adopted: adopted_skills_dir(&cwd).as_deref(),
            })),
            "nav" => {
                let env: Vec<(String, String)> = q["env"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                    .collect();
                json!(code_nav_plugin(NavInput {
                    work_dir: text(&q, "workDir"),
                    cwd: text(&q, "cwd"),
                    env: &env,
                    data_dir: &data,
                    node: q["node"].as_str(),
                    well_known_dirs: Some(
                        q["wellKnown"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    ),
                }))
            }
            "skillsPlugin" => json!(project_skills_plugin(root)),
            "mcp" => {
                let mut pairs = pairs.clone();
                pairs.retain(|(k, _)| k != "GRAPHIFY_BIN");
                pairs.push(("GRAPHIFY_BIN".into(), text(&q, "graphify").into()));
                let server = obsidian_server_with(
                    root.to_path_buf(),
                    pairs,
                    home.to_string_lossy().into_owned(),
                );
                server.handle(&q["message"]).await
            }
            other => json!({"unknown": other}),
        };
        if writeln!(out, "{}", json!({ "answer": answer })).is_err() {
            break;
        }
        let _ = out.flush();
    }
}
