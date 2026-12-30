//! `POST /api/git/commit-message` and the part of `claude-cli.ts` it uses: a
//! draft of a message for what is staged. It runs `git diff` and `git log` and
//! never commits.
//!
//! The model is offered no tools, no MCP server and no hook, as in the
//! original since 1.4.4: the prompt holds a diff from the repository.

use marvin_base::spawn::StartAsync as _;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use marvin_base::{js, json};
use marvin_files::reply::Reply;
use marvin_policy::exec::{RunGitError, RunGitOptions, run_git};
use regex::Regex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};

use crate::model::Host;

const DIFF_CAP: usize = 60_000;
const OUTPUT_CAP: u64 = 4 * 1024 * 1024;

async fn git(
    root: &str,
    args: &[&str],
    timeout_ms: f64,
) -> Result<String, marvin_policy::exec::RunGitErr> {
    let options = RunGitOptions {
        timeout_ms: Some(timeout_ms),
        ..RunGitOptions::default()
    };
    run_git(root, args, options).await.map(|o| o.stdout)
}

fn prompt(recent: &str, excerpt: &str, stat_only: bool, truncated: bool) -> String {
    let recent = if recent.is_empty() {
        String::new()
    } else {
        format!("Recent subjects in this repo:\n{recent}")
    };
    let note = if stat_only {
        "- Only the --stat summary is shown; the patch was too large."
    } else if truncated {
        "- The diff below is truncated; the --stat header is complete."
    } else {
        ""
    };
    [
        "Write a git commit message for the staged diff below.",
        "Rules:",
        "- Match the style of the recent subjects shown, including any",
        "  conventional-commit prefix they use.",
        "- Subject line: imperative mood, no trailing period, <= 72 chars.",
        "- Add a body ONLY if the change needs one; separate it with a",
        "  blank line and wrap at 72 columns.",
        "- Describe what the change does and why, not which files moved.",
        "- Output the message and nothing else — no preamble, no code",
        "  fence, no commentary.",
        note,
        &recent,
        "Staged diff:",
        excerpt,
    ]
    .into_iter()
    .filter(|l| !l.is_empty())
    .collect::<Vec<_>>()
    .join("\n")
}

/// Strips a wrapping fence and a leading "Here is…" line.
pub fn cleanup(raw: &str) -> String {
    static FENCE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?s)^```[a-zA-Z]*\n(.*?)\n?```$").ok());
    static CHAT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"^(?i-u:here'?s?|sure|okay)(?-u:\b)").ok());
    let mut text = js::trim(raw);
    if let Some(inner) = FENCE
        .as_ref()
        .and_then(|f| f.captures(text)?.get(1))
        .filter(|g| !g.as_str().is_empty())
    {
        text = js::trim(inner.as_str());
    }
    match text.split_once('\n') {
        Some((first, rest)) if CHAT.as_ref().is_some_and(|c| c.is_match(first)) => {
            js::trim(rest).to_string()
        }
        _ => text.to_string(),
    }
}

pub(crate) fn cli_args(prompt: &str, model: &str) -> Vec<String> {
    let mut settings = serde_json::Map::new();
    settings.insert("disableAllHooks".into(), true.into());
    settings.extend(marvin_claude::isolation());
    let settings = json::stringify(&Value::Object(settings));
    [
        "-p",
        prompt,
        "--output-format",
        "stream-json",
        "--verbose",
        "--model",
        model,
        "--tools",
        "",
        "--strict-mcp-config",
        "--settings",
        &settings,
        "--setting-sources",
        "user",
    ]
    .map(String::from)
    .into()
}

#[derive(Debug, Default)]
struct Ran {
    ok: bool,
    text: String,
    cost: Option<f64>,
    error: Option<String>,
}

fn timeout_of(host: &Host) -> Duration {
    let ms = host
        .ctx
        .var("MARVIN_TIMEOUT_MS")
        .map(js::number)
        .filter(|n| n.is_finite() && *n > 0.0)
        .map_or(600_000.0, |n| n.min(900_000.0));
    Duration::from_millis(ms as u64)
}

async fn run_cli(host: &Host<'_>, root: &str, prompt: &str, model: &str) -> Ran {
    marvin_claude::refuse_real_program_under_test(&host.executable);
    let mut claude =
        tokio::process::Command::from(marvin_base::spawn::command(&host.executable, None));
    let spawned = claude
        .args(cli_args(prompt, model))
        .current_dir(root)
        .env_clear()
        .envs(&host.env)
        // The prompt quotes the diff: an `@path` in it must attach no file.
        .env("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .start();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            return Ran {
                error: Some(format!("Failed to spawn Claude CLI: {e}")),
                ..Ran::default()
            };
        }
    };
    let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Ran::default();
    };
    let mut ran = Ran::default();
    let errors = async {
        let mut bytes = Vec::new();
        let _ = (&mut stderr).take(64 * 1024).read_to_end(&mut bytes).await;
        let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let events = async {
        let mut lines = BufReader::new(stdout.take(OUTPUT_CAP)).split(b'\n');
        while let Ok(Some(line)) = lines.next_segment().await {
            let line = String::from_utf8_lossy(&line);
            let Some(event) = json::parse(js::trim(&line)) else {
                continue;
            };
            if event["type"] == "result" {
                if let Some(result) = event["result"].as_str() {
                    ran.text = result.into();
                }
                if let Some(cost) = event["total_cost_usd"].as_f64() {
                    ran.cost = Some(cost);
                }
            }
        }
    };
    let finished = tokio::time::timeout(timeout_of(host), async {
        let (said, ()) = tokio::join!(errors, events);
        (child.wait().await, said)
    })
    .await;
    let (status, said, killed) = match finished {
        Ok((status, said)) => (status.ok(), said, false),
        Err(_) => {
            if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok())
                && let Some(pid) = rustix::process::Pid::from_raw(pid)
            {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            }
            let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            (status.ok().and_then(Result::ok), String::new(), true)
        }
    };
    let code = status.and_then(|s| s.code());
    ran.ok = !killed && (code == Some(0) || (code == Some(143) && !ran.text.is_empty()));
    if !ran.ok {
        let said = js::trim(&said);
        let said = if said.is_empty() {
            let code = code.map_or_else(|| "null".into(), |c| c.to_string());
            format!("Claude CLI exited with code {code}")
        } else {
            said.to_string()
        };
        ran.error = Some(js::slice_to(&said, 4000));
    }
    ran
}

/// The model of the draft: the override, the user's pick, the newest Haiku.
fn model(host: &Host) -> Option<String> {
    host.ctx
        .var("MARVIN_COMMIT_MESSAGE_MODEL")
        .map(js::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| host.role("commitMessage"))
        .or_else(|| marvin_settings::models::fallback_newest_of_tier(host.ctx, "haiku"))
}

fn default_model(host: &Host) -> String {
    host.ctx
        .var("MARVIN_MODEL")
        .map(js::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| marvin_settings::models::fallback_newest_of_tier(host.ctx, "opus"))
        .or_else(|| host.provider_id(Some("claude-opus-5-6".into())))
        .unwrap_or_else(|| "claude-opus-5-6".into())
}

/// The request after the CSRF guard. `files` is the sandbox's context.
pub async fn route(host: &Host<'_>, files: &marvin_files::ctx::Ctx, body: &[u8]) -> Reply {
    let Some(body) = marvin_files::routes::json_body(body) else {
        return Reply::error(400, "invalid JSON body");
    };
    if body.is_null() {
        return Reply::thrown();
    }
    let Some(cwd) = body["cwd"].as_str().filter(|c| !c.is_empty()) else {
        return Reply::error(400, "cwd required");
    };
    let amend = body["amend"] == true;
    let checked = match marvin_files::fs_sandbox::check_fs_path(files, cwd, cwd, true, true) {
        Err(why) => return *Box::<Reply>::from(why),
        Ok(c) => c,
    };
    let root = match checked {
        Err(e) => return marvin_files::fs_sandbox::refused(400, e.error, cwd),
        Ok(ok) if !ok.is_directory => {
            return Reply::error(400, marvin_base::projects::NOT_A_FOLDER);
        }
        Ok(ok) => ok.absolute_path,
    };
    let range = if amend { "HEAD~1" } else { "--cached" };
    let argv = [
        "diff",
        range,
        "--no-color",
        "--stat",
        "-p",
        "--no-ext-diff",
        "--no-textconv",
    ];
    let (mut diff, subjects) = tokio::join!(
        git(&root, &argv, 15_000.0),
        git(&root, &["log", "-5", "--pretty=format:%s"], 5_000.0)
    );
    let mut stat_only = false;
    if matches!(&diff, Err(e) if e.error == RunGitError::BufferOverflow) {
        diff = git(&root, &argv[..4], 15_000.0).await;
        stat_only = true;
    }
    let diff = match diff {
        Ok(d) => d,
        Err(e) => {
            return Reply::json(502, &json!({ "error": "diff-failed", "detail": e.stderr }));
        }
    };
    let staged = js::trim(&diff);
    if staged.is_empty() {
        return Reply::error(409, "nothing-staged");
    }
    let truncated = stat_only || js::len(staged) > DIFF_CAP;
    let excerpt = if truncated {
        js::slice_to(staged, DIFF_CAP)
    } else {
        staged.to_string()
    };
    let recent = subjects.unwrap_or_default();
    let prompt = prompt(js::trim(&recent), &excerpt, stat_only, truncated);
    let picked = model(host);
    let used = picked.clone().unwrap_or_else(|| default_model(host));
    let ran = run_cli(host, &root, &prompt, &used).await;
    if !ran.ok || js::trim(&ran.text).is_empty() {
        return Reply::json(
            502,
            &json!({ "error": "generate-failed", "detail": ran.error }),
        );
    }
    Reply::ok(&json!({
        "ok": true,
        "message": cleanup(&ran.text),
        "truncated": truncated,
        "model": picked,
        "costUsd": ran.cost.map_or(Value::Null, crate::num),
    }))
}
