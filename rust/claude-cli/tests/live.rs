//! The real program, without a model turn: no user message is ever sent.
//! Run after an SDK bump:
//! `MARVIN_CLAUDE_BIN=<bundled claude> cargo test --test live -- --ignored`

mod common;

use std::collections::BTreeMap;

use marvin_claude::{McpServer, Options, Prompt, Query, Tool, ToolResult};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "needs MARVIN_CLAUDE_BIN and a login on this machine"]
async fn live_answers_control_requests_and_connects_in_process_servers() {
    marvin_claude::allow_real_program_for_live_test();
    let program = std::env::var("MARVIN_CLAUDE_BIN").expect("MARVIN_CLAUDE_BIN");
    let tmp = common::TempDir::new("live");
    let mut env: BTreeMap<String, String> = ["HOME", "USER", "PATH", "TMPDIR"]
        .into_iter()
        .filter_map(|n| Some((n.to_owned(), std::env::var(n).ok()?)))
        .collect();
    env.insert("DISABLE_AUTOUPDATER".into(), "1".into());
    env.insert("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "false".into());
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
        env: Some(env),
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
