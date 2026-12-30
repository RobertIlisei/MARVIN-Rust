//! Same options, same argv, environment and first messages as the TypeScript SDK.
//!
//! Compares against `tests/fixtures/parity.json`, which was captured from the
//! SDK with `fake-claude`. With `MARVIN_SDK_DIR` set to the SDK package folder
//! (and `node` on PATH) the SDK is run again and must still match the fixture.
//! `MARVIN_PARITY_WRITE=1` rewrites the fixture from that run.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use marvin_claude::{
    McpServer, Options, PermissionResult, Prompt, Query, SystemPrompt, Tool, ToolResult,
    can_use_tool, hook,
};
use serde_json::{Map, Value, json};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-claude");

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The JSON schema the TypeScript side derives from the same zod shape.
fn schema(params: &Map<String, Value>) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();
    for (name, p) in params {
        let mut s = Map::new();
        // zod writes the description of an optional field first.
        if p["optional"] == true
            && let Some(d) = p.get("describe")
        {
            s.insert("description".into(), d.clone());
        }
        match p["type"].as_str() {
            Some("enum") => {
                s.insert("type".into(), "string".into());
                s.insert("enum".into(), p["values"].clone());
            }
            other => {
                s.insert("type".into(), other.unwrap_or("string").into());
            }
        }
        if let Some(d) = p.get("describe") {
            s.insert("description".into(), d.clone());
        }
        properties.insert(name.clone(), Value::Object(s));
        if p["optional"] != true {
            required.push(Value::from(name.clone()));
        }
    }
    let mut out = Map::new();
    out.insert(
        "$schema".into(),
        "http://json-schema.org/draft-07/schema#".into(),
    );
    out.insert("type".into(), "object".into());
    out.insert("properties".into(), properties.into());
    if !required.is_empty() {
        out.insert("required".into(), required.into());
    }
    out.into()
}

fn options(spec: &Value, cwd: &Path, capture: &Path) -> Options {
    let text = |k: &str| spec[k].as_str().map(str::to_owned);
    let mut env: BTreeMap<String, String> = spec["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
        .collect();
    env.insert("FAKE_CLAUDE_CAPTURE".into(), capture.display().to_string());
    let mut o = Options {
        executable: FAKE.into(),
        cwd: Some(cwd.to_owned()),
        env: Some(env),
        model: text("model"),
        effort: text("effort"),
        max_turns: spec["maxTurns"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        allowed_tools: strings(&spec["allowedTools"]),
        disallowed_tools: strings(&spec["disallowedTools"]),
        tools: spec.get("tools").map(strings),
        permission_mode: text("permissionMode"),
        include_partial_messages: spec["includePartialMessages"] == true,
        setting_sources: spec.get("settingSources").map(strings),
        settings: spec["settings"].as_object().cloned(),
        sandbox: spec["sandbox"].as_object().cloned(),
        resume: text("resume"),
        resume_session_at: text("resumeSessionAt"),
        fork_session: spec["forkSession"] == true,
        verbatim_prompts: spec["verbatimPrompts"] == true,
        session_id: text("sessionId"),
        persist_session: spec["persistSession"].as_bool(),
        enable_file_checkpointing: spec["enableFileCheckpointing"] == true,
        plugins: spec["plugins"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["path"].as_str().map(PathBuf::from))
            .collect(),
        agents: spec["agents"].as_object().cloned(),
        ..Options::default()
    };
    o.system_prompt = match &spec["systemPrompt"] {
        Value::Null => SystemPrompt::Empty,
        Value::String(s) => SystemPrompt::Text(s.clone()),
        preset => SystemPrompt::ClaudeCode {
            append: preset["append"].as_str().map(str::to_owned),
            snapshot: preset["snapshot"].as_bool(),
            exclude_dynamic_sections: preset["excludeDynamicSections"].as_bool(),
        },
    };
    if spec["canUseTool"] == true {
        o.can_use_tool = Some(can_use_tool(|r| async move {
            Ok(PermissionResult::Allow {
                updated_input: Some(r.input()),
                updated_permissions: None,
            })
        }));
    }
    for (event, matchers) in spec["hooks"].as_object().into_iter().flatten() {
        let matchers = matchers
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| marvin_claude::HookMatcher {
                matcher: m["matcher"].as_str().map(str::to_owned),
                timeout: m["timeout"].as_u64(),
                hooks: (0..m["count"].as_u64().unwrap_or(0))
                    .map(|_| hook(|_, _| async { Ok(json!({})) }))
                    .collect(),
                block_on_failure: false,
            })
            .collect();
        o.hooks.push((event.clone(), matchers));
    }
    for (name, s) in spec["mcpServers"].as_object().into_iter().flatten() {
        if s["sdk"] != true {
            o.mcp_servers.insert(name.clone(), s.clone());
            continue;
        }
        let tools = s["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                let params = t["params"].as_object().cloned().unwrap_or_default();
                let mut tool = Tool::new(
                    t["name"].as_str().unwrap_or_default(),
                    t["description"].as_str().unwrap_or_default(),
                    schema(&params),
                    |_| async { Ok(ToolResult::default()) },
                );
                if let Some(a) = t.get("annotations") {
                    tool = tool.annotations(a.clone());
                }
                if let Some(on) = t["meta"]["anthropic/alwaysLoad"].as_bool() {
                    tool = tool.always_load(on);
                }
                tool
            })
            .collect();
        let mut server = McpServer::new(
            name.clone(),
            s["version"].as_str().unwrap_or_default(),
            tools,
        );
        server.always_load = s["alwaysLoad"] == true;
        o.sdk_mcp_servers.push(server);
    }
    o
}

async fn run(spec: &Value, cwd: &Path, capture: &Path) -> Vec<Value> {
    let o = options(&spec["options"], cwd, capture);
    let stream = spec["prompt"] != "text";
    let prompt = if stream {
        Prompt::Stream
    } else {
        Prompt::Text("hello".into())
    };
    let mut query = Query::start(o, prompt).expect("start");
    let handle = query.handle();
    if stream {
        let message = json!({"type": "user", "message": {"role": "user", "content": "hello"}, "parent_tool_use_id": null});
        handle.send(message).await.expect("send");
    }
    while let Some(message) = query.next().await {
        let message = message.expect("message");
        if message.kind() == marvin_claude::MessageKind::Result && stream {
            let handle = handle.clone();
            tokio::spawn(async move { handle.end_input().await });
        }
    }
    common::json_lines(capture)
}

/// Drops what differs for reasons outside the SDK: random request ids, the
/// capture path, the temp folder, variables the OS or Node add.
fn normalise(lines: &[Value], cwd: &Path) -> Vec<String> {
    let cwd = cwd.display().to_string();
    lines
        .iter()
        .map(|line| {
            if let Some(stdin) = line["stdin"].as_str() {
                let mut m: Value = serde_json::from_str(stdin).expect("stdin is JSON");
                if m.get("request_id").is_some() {
                    m["request_id"] = "<id>".into();
                }
                return format!("stdin {m}").replace(&cwd, "<CWD>");
            }
            let mut env = line["env"].as_object().cloned().unwrap_or_default();
            env.retain(|k, _| {
                !matches!(
                    k.as_str(),
                    "FAKE_CLAUDE_CAPTURE" | "__CF_USER_TEXT_ENCODING"
                )
            });
            let mut names: Vec<&String> = env.keys().collect();
            names.sort();
            let env: Map<String, Value> = names
                .into_iter()
                .map(|k| (k.clone(), env[k].clone()))
                .collect();
            format!("start {}", json!({"argv": line["argv"], "env": env})).replace(&cwd, "<CWD>")
        })
        .collect()
}

fn typescript(sdk: &str, tmp: &Path) -> Map<String, Value> {
    let out = std::process::Command::new("node")
        .arg(manifest_dir().join("tools/capture-ts.mjs"))
        .args([sdk, FAKE])
        .arg(tmp)
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "capture-ts failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("capture-ts prints JSON")
}

#[tokio::test]
async fn argv_env_and_messages_match_the_typescript_sdk() {
    let tmp = common::TempDir::new("parity");
    let cases: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(manifest_dir().join("tools/cases.json")).unwrap_or_default(),
    )
    .expect("cases.json");
    let fixture_path = manifest_dir().join("tests/fixtures/parity.json");
    let live = std::env::var("MARVIN_SDK_DIR").ok().map(|sdk| {
        let mut out = Map::new();
        for (name, lines) in typescript(&sdk, tmp.path()) {
            let lines = lines.as_array().cloned().unwrap_or_default();
            out.insert(
                name.clone(),
                normalise(&lines, &tmp.path().join(&name)).into(),
            );
        }
        out
    });
    if let Some(live) = &live
        && std::env::var_os("MARVIN_PARITY_WRITE").is_some()
    {
        std::fs::write(
            &fixture_path,
            format!("{:#}\n", Value::Object(live.clone())),
        )
        .expect("write fixture");
    }
    let fixture: Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(&fixture_path).unwrap_or_default())
            .expect("fixture");
    if let Some(live) = &live {
        assert_eq!(live, &fixture, "the SDK no longer produces the fixture");
        println!("compared against a live SDK run");
    }
    assert_eq!(cases.len(), fixture.len());
    for case in &cases {
        let name = case["name"].as_str().expect("case name");
        let cwd = tmp.path().join(name);
        std::fs::create_dir_all(&cwd).expect("cwd");
        let capture = tmp.path().join(format!("{name}.rs.jsonl"));
        let lines = run(case, &cwd, &capture).await;
        assert_eq!(
            Value::from(normalise(&lines, &cwd)),
            fixture[name],
            "case {name}"
        );
    }
}
