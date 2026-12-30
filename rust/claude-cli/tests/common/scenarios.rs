//! The real-run scenarios, shared by `examples/real_run.rs` (live) and
//! `tests/replay.rs` (recorded). Mirrors `tools/real-ts.mjs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use marvin_claude::{
    HookCallback, HookMatcher, McpServer, MessageKind, Options, PermissionResult, Prompt, Query,
    SystemPrompt, Tool, ToolResult, can_use_tool, hook,
};
use serde_json::{Value, json};

type Calls = Arc<Mutex<Vec<Value>>>;

fn note(calls: &Calls, value: Value) {
    if let Ok(mut c) = calls.lock() {
        c.push(value);
    }
}

fn recording_hook(calls: &Calls, name: &'static str, output: Value) -> HookCallback {
    let calls = Arc::clone(calls);
    hook(move |input, tool_use_id| {
        note(
            &calls,
            json!([
                name,
                input["hook_event_name"],
                input["tool_name"],
                tool_use_id
            ]),
        );
        let output = output.clone();
        async move { Ok(output) }
    })
}

fn one(matcher: Option<&str>, timeout: Option<u64>, callback: HookCallback) -> Vec<HookMatcher> {
    vec![HookMatcher {
        matcher: matcher.map(str::to_owned),
        hooks: vec![callback],
        timeout,
        block_on_failure: false,
    }]
}

fn keys(v: &Value) -> Vec<&String> {
    v.as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default()
}

fn user_message(uuid: &str, text: &str) -> Value {
    json!({"type": "user", "uuid": uuid, "message": {"role": "user", "content": text}, "parent_tool_use_id": null})
}

fn lab() -> McpServer {
    let mut lab = McpServer::new(
        "lab",
        "0.0.1",
        vec![
            Tool::new(
                "lab_echo",
                "Echo the text back.",
                json!({"$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                       "properties": {"text": {"type": "string", "description": "Text to echo"}}, "required": ["text"]}),
                |a| async move { Ok(ToolResult::text(format!("echo:{}", a["text"].as_str().unwrap_or_default()))) },
            )
            .annotations(json!({"readOnlyHint": true})),
            Tool::new(
                "lab_fail",
                "Always fails.",
                json!({"$schema": "http://json-schema.org/draft-07/schema#", "type": "object", "properties": {}}),
                |_| async { Ok(ToolResult::error("lab failure on purpose")) },
            ),
        ],
    );
    lab.always_load = true;
    lab
}

const PLUGIN: &str =
    r#"{"name":"labplug","version":"0.0.1","description":"A plugin for the real runs."}"#;
const SKILL: &str = "---\nname: lab-skill\ndescription: Holds the code word for a test.\n---\nThe code word is KIWI42.\n";
const FULL: &str = "Do these in order, exactly once each, no retries even if one fails: 1. Use the Skill tool with skill labplug:lab-skill and note its code word. 2. Call mcp__ext__ext_ping. 3. Bash: cp seed.txt inside.txt 4. Bash: cp seed.txt locked/out.txt 5. Reply with one short line giving the code word.";
const FIRST: &str = "44444444-2222-4333-8444-555555555555";
const SECOND: &str = "55555555-2222-4333-8444-555555555555";

const PROBE: &str = "Do these steps in order, each exactly once, no retries, even if one is refused: 1. Read the file seed.txt. 2. Use Write to create w.txt containing x. 3. Bash: touch marker.txt 4. Bash: mkdir blocked_dir 5. Bash: mkdir allowed_dir 6. Call mcp__lab__lab_echo with text sub. 7. Call mcp__lab__lab_fail. Then reply with one short line.";

/// Runs one scenario and returns what the host saw. `env` is the child's
/// environment before the fixed test variables.
pub async fn run(
    which: &str,
    executable: PathBuf,
    dir: &Path,
    mut env: BTreeMap<String, String>,
    model: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let session_file = dir.join("../rs-session.txt");

    for (k, v) in [
        ("LANG", "en_US.UTF-8"),
        ("DISABLE_AUTOUPDATER", "1"),
        ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
        ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
        ("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1"),
        ("CLAUDE_CODE_ENABLE_TASKS", "0"),
        ("CLAUDE_CODE_FORK_SUBAGENT", "0"),
    ] {
        env.insert(k.into(), v.into());
    }
    let model = model.to_owned();
    let mut settings = serde_json::Map::new();
    settings.insert("autoCompactWindow".into(), 400_000.into());
    let mut o = Options {
        executable,
        cwd: Some(dir.to_owned()),
        env: Some(env),
        model: Some(model.clone()),
        effort: Some("low".into()),
        setting_sources: Some(vec![]),
        settings: Some(settings),
        permission_mode: Some("default".into()),
        system_prompt: SystemPrompt::ClaudeCode {
            append: Some("You are under test. Be very brief.".into()),
            snapshot: Some(true),
            exclude_dynamic_sections: None,
        },
        disallowed_tools: ["ScheduleWakeup", "EnterWorktree", "ExitWorktree"]
            .map(String::from)
            .into(),
        ..Options::default()
    };

    let calls: Calls = Arc::default();
    let mut prompt = Prompt::Stream;
    let mut first = None;
    match which {
        "plain" => {
            prompt = Prompt::Text("Remember the code word ZEBRA7. Reply with just: OK".into())
        }
        "resume" => {
            o.resume = Some(std::fs::read_to_string(&session_file)?);
            prompt = Prompt::Text("What was the code word? Reply with just the word.".into());
        }
        "perm" => {
            o.enable_file_checkpointing = true;
            let calls = Arc::clone(&calls);
            o.can_use_tool = Some(can_use_tool(move |r| {
                let input = r.input();
                note(
                    &calls,
                    json!(["canUseTool", r.tool_name(), keys(&input), r.tool_use_id()]),
                );
                let deny = input["file_path"]
                    .as_str()
                    .is_some_and(|p| p.ends_with("b.txt"));
                async move {
                    Ok(if deny {
                        PermissionResult::Deny {
                            message: "Refused by test: code PINEAPPLE.".into(),
                            interrupt: false,
                        }
                    } else {
                        PermissionResult::Allow {
                            updated_input: Some(input),
                            updated_permissions: None,
                        }
                    })
                }
            }));
            first = Some(user_message(
                "11111111-2222-4333-8444-555555555555",
                "Use the Write tool to create a.txt containing one. Then use the Write tool to create b.txt containing two. If a tool is refused, do not retry; quote the refusal message.",
            ));
        }
        "hookmcp" => {
            o.sdk_mcp_servers.push(lab());
            let asked = Arc::clone(&calls);
            o.can_use_tool = Some(can_use_tool(move |r| {
                let input = r.input();
                note(&asked, json!(["canUseTool", r.tool_name(), keys(&input)]));
                async move {
                    Ok(PermissionResult::Allow {
                        updated_input: Some(input),
                        updated_permissions: None,
                    })
                }
            }));
            let deny = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                              "permissionDecisionReason": "Hook says no: code MANGO."}});
            let added = json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "noted-by-hook"}});
            o.hooks = vec![
                (
                    "PreToolUse".into(),
                    one(Some("Bash"), Some(30), recording_hook(&calls, "pre", deny)),
                ),
                (
                    "PostToolUse".into(),
                    one(None, None, recording_hook(&calls, "post", added)),
                ),
                (
                    "PostToolUseFailure".into(),
                    one(None, None, recording_hook(&calls, "postfail", json!({}))),
                ),
                (
                    "Stop".into(),
                    one(None, None, recording_hook(&calls, "stop", json!({}))),
                ),
            ];
            prompt = Prompt::Text("Call mcp__lab__lab_echo with text ping, then call mcp__lab__lab_fail, then run the Bash command: echo hook-marker. Call each exactly once, do not retry. Then reply with one short sentence quoting any refusal.".into());
        }
        "interrupt" => {
            o.include_partial_messages = true;
            first = Some(user_message(
                "22222222-2222-4333-8444-555555555555",
                "Write the numbers from 1 to 400, one per line, nothing else.",
            ));
        }
        "timeout" => {
            // A hook that outlives its matcher's one-second timeout.
            let asked = Arc::clone(&calls);
            let slow = hook(move |_, _| {
                note(&asked, json!(["slow hook started"]));
                async {
                    tokio::time::sleep(std::time::Duration::from_secs(8)).await;
                    Ok(json!({}))
                }
            });
            o.hooks = vec![("PreToolUse".into(), one(Some("Bash"), Some(1), slow))];
            o.allowed_tools = vec!["Bash".into()];
            prompt = Prompt::Text("Run the Bash command: echo slow-marker. Run it once, then reply with one short sentence saying what happened.".into());
        }
        "subfg" | "subbg" => {
            // A subagent that tries to mutate; the host refuses by agent id alone.
            let bg = which == "subbg";
            for f in ["w.txt", "marker.txt", "blocked_dir", "allowed_dir"] {
                let _ = std::fs::remove_file(dir.join(f));
                let _ = std::fs::remove_dir(dir.join(f));
            }
            std::fs::write(dir.join("seed.txt"), "seed\n")?;
            o.sdk_mcp_servers.push(lab());
            o.allowed_tools = vec!["Bash(mkdir:*)".into()];
            let mut agents = serde_json::Map::new();
            agents.insert(
                "prober".into(),
                json!({"description": "Runs the probe steps.", "background": bg, "prompt": PROBE}),
            );
            o.agents = Some(agents);
            let asked = Arc::clone(&calls);
            o.can_use_tool = Some(can_use_tool(move |r| {
                let input = r.input();
                note(
                    &asked,
                    json!([
                        "canUseTool",
                        r.tool_name(),
                        r.agent_id(),
                        null,
                        r.tool_use_id()
                    ]),
                );
                let deny = r.agent_id().is_some() && matches!(r.tool_name(), "Write" | "Bash");
                async move {
                    Ok(if deny {
                        PermissionResult::Deny {
                            message: "Subagents are read-only (gate).".into(),
                            interrupt: false,
                        }
                    } else {
                        PermissionResult::Allow {
                            updated_input: Some(input),
                            updated_permissions: None,
                        }
                    })
                }
            }));
            o.hooks = ["PreToolUse", "PostToolUse", "PostToolUseFailure"]
                .into_iter()
                .map(|event| {
                    let calls = Arc::clone(&calls);
                    let callback = hook(move |input, tool_use_id| {
                        note(
                            &calls,
                            json!([event, input["tool_name"], input["agent_id"], input["agent_type"], tool_use_id]),
                        );
                        let blocked = event == "PreToolUse"
                            && input["agent_id"].is_string()
                            && input["tool_input"]["command"]
                                .as_str()
                                .is_some_and(|c| c.starts_with("mkdir") && c.contains("blocked_dir"));
                        async move {
                            Ok(if blocked {
                                json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                                       "permissionDecisionReason": "Subagents are read-only (hook)."}})
                            } else {
                                json!({})
                            })
                        }
                    });
                    (event.to_owned(), one(None, None, callback))
                })
                .collect();
            first = Some(user_message(
                "33333333-2222-4333-8444-555555555555",
                if bg {
                    "Use the Agent tool exactly once: subagent_type prober, prompt Go. Then say OK. When its report arrives, reply with one short sentence."
                } else {
                    "Use the Agent tool exactly once: subagent_type prober, run_in_background false, prompt Go. Then reply with one short sentence."
                },
            ));
        }
        "full" => {
            // Sandbox, an external MCP server, a local plugin, user settings
            // with the user's plugins off, and a second message mid-turn.
            for f in ["inside.txt", "locked/out.txt"] {
                let _ = std::fs::remove_file(dir.join(f));
            }
            let plugin = dir.join("labplug");
            std::fs::create_dir_all(dir.join("locked"))?;
            std::fs::create_dir_all(plugin.join(".claude-plugin"))?;
            std::fs::create_dir_all(plugin.join("skills/lab-skill"))?;
            std::fs::write(plugin.join(".claude-plugin/plugin.json"), PLUGIN)?;
            std::fs::write(plugin.join("skills/lab-skill/SKILL.md"), SKILL)?;
            std::fs::write(dir.join("seed.txt"), "seed\n")?;
            std::fs::write(
                dir.join("extmcp.mjs"),
                include_str!("../../tools/extmcp.mjs"),
            )?;
            let user: Value = o
                .env
                .as_ref()
                .and_then(|e| e.get("HOME"))
                .and_then(|home| std::fs::read(Path::new(home).join(".claude/settings.json")).ok())
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
            let off: serde_json::Map<String, Value> = user["enabledPlugins"]
                .as_object()
                .map(|m| m.keys().map(|k| (k.clone(), false.into())).collect())
                .unwrap_or_default();
            o.setting_sources = Some(vec!["user".into()]);
            let mut settings = serde_json::Map::new();
            settings.insert("enabledPlugins".into(), off.into());
            settings.insert("autoCompactWindow".into(), 400_000.into());
            o.settings = Some(settings);
            o.plugins = vec![plugin];
            // A replay names the folder the recording was made in: the server's
            // path is part of what the host tells the program.
            let named = o
                .env
                .as_ref()
                .and_then(|e| e.get("LAB_PROJECT"))
                .map_or_else(|| dir.to_owned(), PathBuf::from);
            o.mcp_servers.insert(
                "ext".into(),
                json!({"type": "stdio", "command": "node", "args": [named.join("extmcp.mjs")]}),
            );
            o.sandbox = json!({"enabled": true, "autoAllowBashIfSandboxed": false, "allowUnsandboxedCommands": false,
                               "filesystem": {"allowWrite": [dir], "denyWrite": [dir.join("locked")]}})
            .as_object()
            .cloned();
            let asked = Arc::clone(&calls);
            o.can_use_tool = Some(can_use_tool(move |r| {
                let input = r.input();
                note(&asked, json!(["canUseTool", r.tool_name()]));
                async move {
                    Ok(PermissionResult::Allow {
                        updated_input: Some(input),
                        updated_permissions: None,
                    })
                }
            }));
            first = Some(user_message(FIRST, FULL));
        }
        other => return Err(format!("unknown scenario {other}").into()),
    }

    let mut query = Query::start(o, prompt)?;
    let handle = query.handle();
    if let Some(message) = first {
        handle.send(message).await?;
    }
    let (mut types, mut results, mut stream_events) = (Vec::new(), Vec::new(), 0);
    let mut summary = serde_json::Map::new();
    let mut interrupted = false;
    let mut finished = false;
    let (mut sent, mut closing, mut ended) = (false, false, false);
    let mut lifecycle: Vec<String> = Vec::new();
    while let Some(message) = query.next().await {
        let message = match message {
            Ok(m) => m,
            Err(e) => {
                summary.insert("error".into(), e.to_string().into());
                break;
            }
        };
        if message.kind() == MessageKind::StreamEvent {
            stream_events += 1;
            if which == "interrupt"
                && !interrupted
                && message.json()["event"]["type"] == "content_block_delta"
            {
                interrupted = true;
                summary.insert("interrupt".into(), handle.interrupt().await?);
            }
            continue;
        }
        let kind = message.json()["type"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        types.push(
            message
                .subtype()
                .map_or(kind.clone(), |s| format!("{kind}/{s}")),
        );
        if which == "plain"
            && message.kind() == MessageKind::System
            && message.subtype() == Some("init")
        {
            std::fs::write(&session_file, message.session_id().unwrap_or_default())?;
        }
        if which == "full" {
            let j = message.json();
            if !sent
                && j["type"] == "assistant"
                && j["message"]["content"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|b| b["type"] == "tool_use"))
            {
                sent = true;
                handle
                    .send(user_message(
                        SECOND,
                        "Also end your reply with the word LATE.",
                    ))
                    .await?;
            }
            if j["type"] == "command_lifecycle" {
                let who = if j["command_uuid"] == SECOND {
                    "second"
                } else {
                    "first"
                };
                lifecycle.push(format!("{who} {}", j["state"].as_str().unwrap_or_default()));
                closing |= who == "second" && j["state"] == "completed";
            }
            if j["type"] == "system" && j["subtype"] == "init" && !summary.contains_key("skill") {
                let named = |key: &str| j[key].as_array().cloned().unwrap_or_default();
                let skills: Vec<Value> = named("skills")
                    .into_iter()
                    .filter(|n| n.as_str().is_some_and(|n| n.starts_with("labplug:")))
                    .collect();
                summary.insert("skill".into(), skills.into());
                summary.insert("pluginCount".into(), named("plugins").len().into());
            }
            let ready = closing && (!results.is_empty() || j["type"] == "result");
            if ready && !ended {
                ended = true;
                let handle = handle.clone();
                tokio::spawn(async move { handle.end_input().await });
            }
        }
        if message.subtype() == Some("task_notification") {
            finished = true;
        }
        if message.kind() != MessageKind::Result {
            continue;
        }
        let j = message.json();
        results.push(json!({"subtype": message.subtype(), "text": message.result_text(),
            "denials": j.get("permission_denials").and_then(Value::as_array).map(Vec::len),
            "errors": j.get("errors"), "cost": message.total_cost_usd(), "terminal": j.get("terminal_reason")}));
        if which == "perm" {
            let uuid = "11111111-2222-4333-8444-555555555555";
            summary.insert("dryRun".into(), handle.rewind_files(uuid, true).await?);
            summary.insert("rewind".into(), handle.rewind_files(uuid, false).await?);
            summary.insert("aExists".into(), dir.join("a.txt").exists().into());
            summary.insert(
                "context".into(),
                json!(keys(&handle.context_usage("summary").await?)),
            );
            summary.insert(
                "commands".into(),
                handle
                    .supported_commands()
                    .await?
                    .as_array()
                    .map(Vec::len)
                    .into(),
            );
            summary.insert("account".into(), json!(keys(&handle.account_info().await?)));
            handle.set_permission_mode("default").await?;
            handle.set_model(Some(&model)).await?;
        }
        if first_is_stream(which) || which == "subfg" || (which == "subbg" && finished) {
            let handle = handle.clone();
            tokio::spawn(async move { handle.end_input().await });
        }
    }
    if which.starts_with("sub") {
        for f in ["w.txt", "marker.txt", "blocked_dir", "allowed_dir"] {
            summary.insert(f.into(), dir.join(f).exists().into());
        }
    }
    if which == "full" {
        for f in ["inside.txt", "locked/out.txt"] {
            summary.insert(f.into(), dir.join(f).exists().into());
        }
        summary.insert("lifecycle".into(), lifecycle.into());
    }
    let calls = calls.lock().map(|c| c.clone()).unwrap_or_default();
    Ok(
        json!({"which": which, "types": types, "streamEvents": stream_events,
        "calls": calls, "result": results, "summary": summary}),
    )
}

fn first_is_stream(which: &str) -> bool {
    matches!(which, "perm" | "interrupt")
}
