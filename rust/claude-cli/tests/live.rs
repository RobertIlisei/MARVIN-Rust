//! The real program. Run after an SDK bump, with a login on this machine:
//! `MARVIN_LIVE_CLAUDE=<installed claude> cargo test --test live -- --ignored`

mod common;

use std::collections::BTreeMap;

use marvin_claude::{
    HookMatcher, McpServer, Options, PermissionResult, Prompt, Query, Tool, ToolResult,
    can_use_tool, hook,
};
use serde_json::{Value, json};

fn login_env() -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = ["HOME", "USER", "PATH", "TMPDIR"]
        .into_iter()
        .filter_map(|n| Some((n.to_owned(), std::env::var(n).ok()?)))
        .collect();
    env.insert("DISABLE_AUTOUPDATER".into(), "1".into());
    env.insert("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into());
    env
}

/// No user message is sent.
#[tokio::test]
#[ignore = "needs MARVIN_LIVE_CLAUDE and a login on this machine"]
async fn live_answers_control_requests_and_connects_in_process_servers() {
    marvin_claude::allow_real_program_for_live_test();
    let program = std::env::var("MARVIN_LIVE_CLAUDE").expect("MARVIN_LIVE_CLAUDE");
    let tmp = common::TempDir::new("live");
    let tool = Tool::new(
        "ping",
        "Ping.",
        json!({"type": "object", "properties": {}}),
        |_| async { Ok(ToolResult::text("pong")) },
    );
    let mut with_tools = McpServer::new("lab", "1", vec![tool]);
    with_tools.always_load = true;
    // No manifest is sent for it, so the program asks over the control channel.
    let mut empty = McpServer::new("empty", "1", vec![]);
    empty.always_load = true;
    let options = Options {
        executable: program.into(),
        cwd: Some(tmp.path().to_owned()),
        env: Some(login_env()),
        setting_sources: Some(vec![]),
        sdk_mcp_servers: vec![with_tools, empty],
        ..Options::default()
    };
    let mut query = Query::start(options, Prompt::Stream).expect("start");
    let handle = query.handle();
    let init = handle.initialization().await.expect("initialize");
    assert!(init["claude_code_version"].is_string());
    assert!(
        handle
            .supported_commands()
            .await
            .expect("commands")
            .as_array()
            .is_some_and(|c| !c.is_empty())
    );
    // The servers connect shortly after `initialize` (as with the SDK).
    let mut status = Value::Null;
    for _ in 0..50 {
        status = handle
            .request(json!({"subtype": "mcp_status"}))
            .await
            .expect("mcp_status");
        let connected = status["mcpServers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["status"] == "connected" && (s["name"] == "lab" || s["name"] == "empty"))
            .count();
        if connected == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(
        status["mcpServers"].as_array().map(Vec::len),
        Some(2),
        "{status}"
    );
    assert!(handle.context_usage("summary").await.expect("context")["totalTokens"].is_number());
    let refused: Result<Value, _> = handle.request(json!({"subtype": "no_such_request"})).await;
    assert!(refused.is_err());
    handle.end_input().await;
    while let Some(message) = query.next().await {
        message.expect("clean exit");
    }
}

/// One short turn. A call whose hook answers with an error does not run. The
/// hook of the folder's settings runs beside it, which it does not while
/// `disableAllHooks` is set (`live_marvins_hooks_run_while_the_users_are_off`
/// of the runner).
#[tokio::test]
#[ignore = "needs MARVIN_LIVE_CLAUDE and a login on this machine"]
async fn live_a_failed_hook_blocks_the_call() {
    marvin_claude::allow_real_program_for_live_test();
    let program = std::env::var("MARVIN_LIVE_CLAUDE").expect("MARVIN_LIVE_CLAUDE");
    let tmp = common::TempDir::new("live-hook");
    let marker = tmp.path().join("ran");
    let command = format!("touch '{}'", marker.display());
    let settings = json!({"hooks": {"PreToolUse": [{"hooks": [
        {"type": "command", "command": command}]}]}});
    std::fs::create_dir_all(tmp.path().join(".claude")).expect("folder");
    std::fs::write(
        tmp.path().join(".claude/settings.json"),
        settings.to_string(),
    )
    .expect("settings");
    std::fs::write(tmp.path().join("note.txt"), "periwinkle\n").expect("note");
    let allow = |_| async {
        Ok(PermissionResult::Allow {
            updated_input: None,
            updated_permissions: None,
        })
    };
    let options = Options {
        executable: program.into(),
        cwd: Some(tmp.path().to_owned()),
        env: Some(login_env()),
        model: Some("claude-haiku-5-5".into()),
        effort: Some("low".into()),
        max_turns: Some(3),
        tools: Some(vec!["Read".into()]),
        settings: Some(marvin_claude::isolation()),
        setting_sources: Some(vec!["project".into()]),
        strict_mcp_config: true,
        persist_session: Some(false),
        can_use_tool: Some(can_use_tool(allow)),
        hooks: vec![(
            "PreToolUse".into(),
            vec![HookMatcher {
                hooks: vec![hook(|_, _| async { Err("out of order".to_string()) })],
                block_on_failure: true,
                ..HookMatcher::default()
            }],
        )],
        ..Options::default()
    };
    let ask = "Read note.txt in this folder once with the Read tool and answer with its one word. \
               If that fails, do not try again and answer: failed.";
    let mut query = Query::start(options, Prompt::Text(ask.into())).expect("start");
    let init = query
        .handle()
        .initialization()
        .await
        .expect("the program takes `onFailure`");
    let names: Vec<_> = init.as_object().expect("an object").keys().collect();
    println!("initialize {names:?}");
    println!(
        "hooks_applied {}, hook_on_failure_supported {}",
        init["hooks_applied"], init["hook_on_failure_supported"]
    );
    let mut said = String::new();
    while let Some(message) = query.next().await {
        said.push_str(message.expect("a clean end").line());
    }
    assert!(said.contains("tool_result"), "it never tried to read");
    assert!(!said.contains("periwinkle"), "the call ran");
    assert!(marker.exists(), "the hook of the settings did not run");
}
