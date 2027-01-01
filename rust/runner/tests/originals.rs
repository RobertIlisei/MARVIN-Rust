//! The original's cases for the modules that do not decide a call: effort,
//! what the program is started with, the error texts, the context line, the
//! graph orientation and the command sandbox.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use marvin_base::paths::DataDir;
use marvin_claude::{Options, PermissionResult, SystemPrompt, can_use_tool};
use marvin_graph::SearchHit;
use marvin_policy::PolicyEnv;
use marvin_runner::options::{self, EnvParts, Start};
use marvin_runner::prompt::{Reminders, turn_prompt};
use marvin_runner::{baseline, friendly_error, orient, sandbox};
use marvin_turns::effort::{clamp, resolve};
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};
use marvin_turns::registry::{Kind, NewTurn};
use marvin_turns::turn_input::TurnInput;
use serde_json::{Map, Value, json};

const OPUS: &str = "claude-opus-4-8";
const SONNET: &str = "claude-sonnet-4-6";

#[test]
fn effort_and_thinking_mode() {
    for model in [OPUS, SONNET] {
        for rung in ["low", "medium", "high"] {
            assert_eq!(resolve(Some(rung), model), rung);
        }
        assert_eq!(resolve(Some("fast"), model), "low");
        assert_eq!(resolve(Some("thinking"), model), "high");
    }
    for rung in ["xhigh", "max"] {
        assert_eq!(resolve(Some(rung), OPUS), rung);
        assert_eq!(resolve(Some(rung), "claude-opus-4-7"), rung);
        assert_eq!(resolve(Some(rung), "CLAUDE-OPUS-4-8"), rung);
        assert_eq!(resolve(Some(rung), "claude-haiku-4-5-20251001"), "high");
    }
    assert_eq!(resolve(Some("xhigh"), SONNET), "high");
    assert_eq!(resolve(Some("max"), SONNET), "max");
    assert_eq!(resolve(Some("XHIGH"), OPUS), "xhigh");
    assert_eq!(resolve(Some("Max"), OPUS), "max");
    for unknown in [None, Some("bogus"), Some(""), Some("nonsense")] {
        assert_eq!(resolve(unknown, OPUS), "high");
    }
    assert_eq!(clamp(None, Some("max"), OPUS), "max");
    assert_eq!(clamp(Some("low"), Some("max"), OPUS), "low");
    assert_eq!(clamp(Some("medium"), Some("high"), OPUS), "medium");
    assert_eq!(clamp(Some("max"), Some("medium"), OPUS), "medium");
    assert_eq!(clamp(Some("xhigh"), Some("low"), OPUS), "low");
}

#[test]
fn the_tool_path() {
    let path = options::tool_path(
        Some("/opt/claude/bin"),
        Some("/opt/node/bin"),
        "/home/x",
        "::/usr/bin:/opt/homebrew/bin:",
    );
    let parts: Vec<&str> = path.split(':').collect();
    assert_eq!(
        parts,
        [
            "/opt/claude/bin",
            "/opt/node/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/home/x/.local/bin",
            "/usr/bin",
        ]
    );
    let bare = options::tool_path(None, None, "/home/x", "/usr/bin:/bin");
    assert!(bare.starts_with("/opt/homebrew/bin:/usr/local/bin:"));
}

#[test]
fn the_agents() {
    let none = serde_json::Map::new();
    let agents = options::agents(None, "claude-opus-4-8", "medium", None, &none).unwrap();
    let denied = |name: &str| agents[name]["disallowedTools"].as_array().unwrap().clone();
    for tool in ["Edit", "Write", "Bash", "NotebookEdit", "WebFetch"] {
        assert!(denied("advisor").contains(&tool.into()), "{tool}");
    }
    for tool in ["Edit", "Write", "Bash", "NotebookEdit"] {
        assert!(denied("scout").contains(&tool.into()), "{tool}");
    }
    assert_eq!(agents["advisor"]["model"], "claude-opus-4-8");
    assert_eq!(agents["advisor"]["effort"], "medium");
    let prompt = agents["advisor"]["prompt"].as_str().unwrap().to_lowercase();
    assert!(prompt.contains("risks the plan misses") && prompt.contains("verdict"));

    let scout = &agents["scout"];
    assert_eq!(scout["model"], "inherit");
    assert_eq!(scout["mcpServers"], json!(["marvin-graph"]));
    let prompt = scout["prompt"].as_str().unwrap().to_lowercase();
    for words in ["graph-first", "marvin-graph", "user does not see you"] {
        assert!(prompt.contains(words), "{words}");
    }
    let description = scout["description"].as_str().unwrap().to_lowercase();
    assert!(description.len() > 40 && description.contains("read-only"));
    // The original's "no advisor model" case has no counterpart: the runner
    // always resolves one before it builds the agents.
    assert_eq!(agents["graph-extractor"]["model"], "inherit");
}

/// ADR-0098 addendum: they get `Grep` and `Glob` only when named.
#[test]
fn the_scout_and_the_advisor_can_search() {
    let servers = json!({"marvin-control": {}, "plugin docs.v2": {}});
    let servers = servers.as_object().unwrap();
    let agents = options::agents(None, "claude-opus-4-8", "medium", None, servers).unwrap();
    for name in ["scout", "advisor"] {
        let tools = agents[name]["tools"].as_array().unwrap();
        for tool in [
            "Read",
            "Grep",
            "Glob",
            "ToolSearch",
            "mcp__marvin-graph",
            "mcp__plugin_docs_v2",
        ] {
            assert!(tools.contains(&tool.into()), "{name} {tool}");
        }
        for tool in ["Bash", "Agent", "Write", "WebSearch", "mcp__marvin-control"] {
            assert!(!tools.contains(&tool.into()), "{name} {tool}");
        }
        assert!(!agents[name]["prompt"].as_str().unwrap().contains("`rg`"));
    }
    let scout = agents["scout"]["prompt"].as_str().unwrap();
    assert!(scout.contains("`Grep`") && scout.contains("`Glob`"));
}

#[test]
fn the_environment_pins() {
    let inherited: HashMap<String, String> = [
        ("CLAUDE_CODE_ENABLE_TASKS", "1"),
        ("CLAUDE_CODE_FORK_SUBAGENT", "1"),
        ("CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH", "3"),
        ("KEPT", "yes"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let env = options::turn_env(EnvParts {
        inherited,
        tree: vec![("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "0".into())],
        path: "/usr/bin".into(),
        ..EnvParts::default()
    });
    for (name, value) in [
        ("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1"),
        ("CLAUDE_CODE_ENABLE_TASKS", "0"),
        ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
        ("CLAUDE_CODE_FORK_SUBAGENT", "0"),
        ("CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH", "3"),
        ("CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS", "8"),
        ("KEPT", "yes"),
    ] {
        assert_eq!(env[name], value, "{name}");
    }
}

#[test]
fn the_compaction_window_and_the_flag_layer() {
    assert_eq!(options::auto_compact_window(None), 400_000);
    assert_eq!(options::auto_compact_window(Some(" 600000 ")), 600_000);
    for bad in ["", "199999", "1000001", "4e5", "-400000", "lots"] {
        assert_eq!(options::auto_compact_window(Some(bad)), 400_000, "{bad}");
    }
    // Nothing laid on before it can switch the inline shell back on.
    let mut role = Map::new();
    role.insert("disableSkillShellExecution".into(), false.into());
    role.insert("crossSessionInbound".into(), "accept".into());
    role.insert("syncClaudeAiSkills".into(), true.into());
    let mut off = Map::new();
    off.insert("a@b".into(), false.into());
    let settings = options::settings(off, 400_000, None, role, None);
    assert_eq!(settings["disableSkillShellExecution"], true);
    for (key, value) in marvin_claude::isolation() {
        assert_eq!(settings[&key], value, "{key}");
    }
    assert_eq!(settings["autoCompactWindow"], 400_000);
    assert_eq!(settings["enabledPlugins"], json!({"a@b": false}));
}

struct NoRunner;

impl Runner for NoRunner {
    fn run(&self, _: RunInput, _: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        Box::pin(std::future::ready(RunResult::failed("no runner")))
    }
}

fn built(mode: &str) -> Options {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        DataDir(dir.path().into()),
        PolicyEnv::from_process(),
        Parts::with_runner(Arc::new(NoRunner)),
        None,
    );
    let turn = engine.turns.register(NewTurn {
        turn: "t".into(),
        session: "session-0001".into(),
        project: "p".into(),
        kind: Kind::Human,
        by_supervisor: false,
        external: false,
    });
    let input = RunInput {
        message: "hello".into(),
        input: Arc::new(TurnInput::default()),
        turn,
        plan_context: None,
        session_context: None,
        cwd: "/tmp".into(),
        session_tree: None,
        work_dir: None,
        model: OPUS.into(),
        advisor_model: None,
        advisor_thinking_mode: None,
        turn_id: "t".into(),
        session_id: None,
        permission_strategy: "auto".into(),
        playwright_enabled: None,
        mode: Some(mode.into()),
        thinking_mode: "max".into(),
        append_system_prompt: "APPEND".into(),
        marvin_session_id: "session-0001".into(),
        project_id: "p".into(),
        personality: "neutral".into(),
        wakeup_depth: None,
    };
    let start = Start {
        program: PathBuf::from("/bin/false"),
        model: OPUS.into(),
        env: Default::default(),
        settings: Map::new(),
        sandbox: None,
        agents: Map::new(),
        mcp_servers: Map::new(),
        own_servers: Vec::new(),
        plugins: Vec::new(),
    };
    let gate = can_use_tool(|_| async {
        Ok(PermissionResult::Deny {
            message: "no".into(),
            interrupt: false,
        })
    });
    options::options(
        &input,
        start,
        Vec::new(),
        gate,
        Arc::new(|_, _, _, _| false),
    )
}

#[test]
fn the_option_pins() {
    let options = built("agent");
    assert_eq!(options.permission_mode.as_deref(), Some("default"));
    assert_eq!(options.setting_sources, Some(vec!["user".to_string()]));
    assert!(options.can_use_tool.is_some());
    assert!(options.allowed_tools.is_empty() && !options.allow_dangerously_skip_permissions);
    assert_eq!(options.effort.as_deref(), Some("max"));
    let SystemPrompt::ClaudeCode {
        append, snapshot, ..
    } = &options.system_prompt
    else {
        panic!("the preset prompt");
    };
    assert_eq!(append.as_deref(), Some("APPEND"));
    assert_eq!(*snapshot, Some(true));
    assert!(!options.disallowed_tools.contains(&"Edit".to_string()));
    for mode in ["ask", "plan"] {
        let denied = built(mode).disallowed_tools;
        for tool in ["Edit", "Write", "NotebookEdit"] {
            assert!(denied.contains(&tool.to_string()), "{mode} {tool}");
        }
    }
}

#[test]
fn the_error_texts() {
    let terms = "API Error: 400 We've updated our Consumer Terms and Privacy Policy.";
    assert!(friendly_error(terms, false).contains("Consumer Terms"));
    let gone = friendly_error("spawn claude ENOENT", false);
    assert!(
        gone.contains("Get the Claude Program")
            && gone.contains("install it again")
            && !gone.contains("MARVIN_CLAUDE_BIN")
    );
    for raw in ["API key not found in environment", "401 invalid x-api-key"] {
        assert!(
            friendly_error(raw, false).contains("credentials missing"),
            "{raw}"
        );
    }
    for raw in [
        "This session was started with an API key, and this run would send its history using your \
         Claude account. To continue on the current sign-in, add --allow-account-switch",
        "This session belongs to another account, so nothing was sent.",
        "Nothing was sent: this session can't continue on your current sign-in.",
    ] {
        let told = friendly_error(raw, false);
        for words in ["another account", "Nothing was sent", "new tab", "sign in"] {
            assert!(told.contains(words), "{words} in {told}");
        }
        assert!(!told.contains("--allow"), "{told}");
    }
    let other = "EHOSTUNREACH: cannot reach api.anthropic.com";
    assert_eq!(friendly_error(other, false), other);
    assert_eq!(friendly_error("", false), "");
    let killed = friendly_error("Claude Code process exited with code 137", false);
    assert!(killed.contains("SIGKILL"), "{killed}");
}

#[test]
fn the_context_line() {
    let usage = json!({
        "categories": [
            {"name": "MCP tools", "tokens": 12000, "kind": "used"},
            {"name": "System prompt", "tokens": 94158, "kind": "used"},
            {"name": "System tools (deferred)", "tokens": 13798, "kind": "deferred"},
            {"name": "Autocompact buffer", "tokens": 33000, "kind": "buffer"},
            {"name": "Free space", "tokens": 50000, "kind": "free"},
        ],
        "totalTokens": 106158,
        "maxTokens": 200000,
        "model": "claude-fable-5-1",
        "mcpTools": [
            {"serverName": "marvin-graph", "tokens": 700, "isLoaded": true},
            {"serverName": "marvin-graph", "tokens": 900, "isLoaded": true},
            {"serverName": "playwright", "tokens": 300, "isLoaded": false},
        ],
    });
    let line = baseline::of(&usage).unwrap();
    assert_eq!(
        line["used"],
        json!([
            {"name": "System prompt", "tokens": 94158},
            {"name": "MCP tools", "tokens": 12000},
        ])
    );
    assert!((line["share"].as_f64().unwrap() - 0.53).abs() < 0.005);
    assert_eq!(line["mcpServers"], json!({"marvin-graph": 1600}));
    let bare = baseline::of(&json!({"categories": [], "totalTokens": 0, "maxTokens": 0})).unwrap();
    assert_eq!(bare["used"], json!([]));
    assert_eq!(bare["share"].as_f64(), Some(0.0));
}

#[test]
fn the_graph_orientation() {
    assert_eq!(
        orient::query("fix the login flow in AuthService so the session token refreshes")
            .as_deref(),
        Some("AuthService login flow session token refreshes")
    );
    // One name written as code is a question on its own.
    assert_eq!(orient::query("fix `retry`").as_deref(), Some("retry"));
    for message in [
        "continue",
        "please proceed now",
        "/groom",
        "[scheduled wakeup \u{2014} poll the pipeline]",
        "@/x/att.png  look at this",
    ] {
        assert_eq!(orient::query(message), None, "{message}");
    }
    let many: Vec<String> = (0..30).map(|i| format!("symbol{i}")).collect();
    let query = orient::query(&many.join(" ")).unwrap();
    assert_eq!(query.split(' ').count(), 12);

    let hit = |label: &str, file: Option<&str>, degree| SearchHit {
        id: None,
        label: label.into(),
        source_file: file.map(Into::into),
        line: Some(7),
        degree,
        community: Some(1.0),
    };
    let hits = [
        hit("AuthService", Some("src/auth.ts"), 12),
        hit("refreshToken()", None, 1),
    ];
    let on = orient::Habits {
        graph_first: true,
        reach_first: true,
    };
    let block = orient::format("login token", &hits, &on).unwrap();
    assert!(block.contains("it counts as your first graph call). `graph_search` for"));
    assert!(block.contains("`graph_affected` on a symbol before you change it. The graph tools"));
    assert!(block.contains("**AuthService** \u{2014} `src/auth.ts:L7` (12 edges)"));
    assert!(block.contains("**refreshToken()** (1 edge)"));
    assert_eq!(orient::format("x", &[], &on), None);
    // ADR-0158: without the two rules the hits are still there.
    let off = orient::Habits {
        graph_first: false,
        reach_first: false,
    };
    let bare = orient::format("login token", &hits, &off).unwrap();
    assert!(bare.contains("**AuthService**") && bare.contains("search again with other words"));
    assert!(!bare.contains("first graph call") && !bare.contains("before you change it"));
}

/// A repository with a tab's tree, outside every folder the sandbox opens.
struct Place {
    _base: tempfile::TempDir,
    base: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("marvin-sbx-")
            .tempdir_in("/var/tmp")
            .unwrap();
        let base = dir.path().canonicalize().unwrap();
        for name in ["data", "home/.ssh", "repo", "tmp", "outside"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        let place = Self { _base: dir, base };
        let repo = place.base.join("repo");
        place.git(&repo, &["init", "-q"]);
        place.git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let tree = place.path("repo/.marvin/worktrees/tab-a");
        place.git(
            &repo,
            &["worktree", "add", "-q", &tree, "-b", "marvin/tab/a"],
        );
        place
    }

    fn path(&self, rest: &str) -> String {
        self.base.join(rest).to_string_lossy().into_owned()
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(cwd)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("HOME", self.base.join("home"))
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn setting(&self, value: &str) {
        std::fs::write(self.base.join("data/sandbox.json"), value).unwrap();
    }

    fn scope(&self) -> sandbox::Scope {
        sandbox::Scope {
            cwd: self.path("repo/.marvin/worktrees/tab-a"),
            work_dir: self.path("repo"),
            data_dir: self.path("data"),
            home: self.path("home"),
            tmp_dir: self.path("tmp"),
            session: Some("sess".into()),
            linked: Vec::new(),
            skills: None,
        }
    }

    fn run(&self, command: &str) -> bool {
        let scope = self.scope();
        let (program, args) = sandbox::job_argv(command, &scope).unwrap();
        Command::new(program)
            .args(args)
            .current_dir(&scope.cwd)
            .env("HOME", &scope.home)
            .env("TMPDIR", &scope.tmp_dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }
}

#[test]
fn the_sandbox_setting() {
    let place = Place::new();
    let read = || sandbox::read(&place.base.join("data"), &place.path("home"));
    assert!(!read().enabled);
    assert!(sandbox::turn(&place.scope()).is_none());
    assert!(sandbox::job_argv("true", &place.scope()).is_none());
    for (text, on) in [
        ("{ not json", true),
        (r#"{"allowWrite":[]}"#, true),
        (r#"{"enabled":false}"#, false),
    ] {
        place.setting(text);
        assert_eq!(read().enabled, on, "{text}");
    }
    place.setting(r#"{"enabled":true,"allowWrite":["/opt/x","~/y","relative","../up",3]}"#);
    assert_eq!(
        read().allow_write,
        ["/opt/x".to_string(), place.path("home/y")]
    );
}

#[test]
fn what_a_sandboxed_turn_gets() {
    let place = Place::new();
    place.setting(r#"{"enabled":true}"#);
    let turn = sandbox::turn(&place.scope()).unwrap();
    let sdk = Value::Object(turn.sdk);
    assert_eq!(sdk["failIfUnavailable"], true);
    assert_eq!(sdk["autoAllowBashIfSandboxed"], false);
    assert_eq!(sdk["allowUnsandboxedCommands"], false);

    let tree = sandbox::paths(&place.scope(), &[]);
    assert!(
        tree.deny_write
            .contains(&place.path("repo/.marvin/worktrees/tab-a/.git"))
    );
    let mut shared = place.scope();
    shared.cwd = shared.work_dir.clone();
    let shared = sandbox::paths(&shared, &[]);
    assert!(
        shared
            .deny_write
            .contains(&place.path("repo/.marvin/worktrees"))
    );

    std::fs::create_dir(place.base.join("repo/node_modules")).unwrap();
    std::fs::create_dir(place.base.join("repo/src")).unwrap();
    std::os::unix::fs::symlink(place.base.join("outside"), place.base.join("repo/vendor")).unwrap();
    let mut scope = place.scope();
    scope.linked = [
        "node_modules",
        "src",
        "vendor",
        "../outside",
        ".git/node_modules",
    ]
    .map(String::from)
    .into();
    let write = sandbox::paths(&scope, &[]).write;
    assert!(write.contains(&place.path("repo/node_modules")));
    for closed in ["repo/src", "outside", "repo/vendor"] {
        assert!(!write.contains(&place.path(closed)), "{closed}");
    }
}

#[test]
fn a_sandboxed_job_writes_in_its_tree_and_nowhere_else() {
    let place = Place::new();
    place.setting(r#"{"enabled":true}"#);
    assert!(place.run(
        "echo a > a.txt && echo t > $TMPDIR/t && git add a.txt && git -c user.email=t@t -c user.name=t commit -qm a"
    ));
    for command in [
        format!("echo x > {}", place.path("outside/marker")),
        format!("echo x > {}", place.path("repo/marker")),
        format!("echo x >> {}", place.path("repo/.git/config")),
        "echo x > .git".to_string(),
    ] {
        assert!(!place.run(&command), "{command}");
    }
    assert!(!place.base.join("outside/marker").exists());

    std::fs::write(place.base.join("home/.ssh/id_dummy"), "secret").unwrap();
    std::fs::write(place.base.join("data/token"), "secret").unwrap();
    std::fs::create_dir_all(place.base.join("data/tool-output/sess")).unwrap();
    std::fs::write(place.base.join("data/tool-output/sess/long.txt"), "out").unwrap();
    assert!(!place.run(&format!("cat {}", place.path("home/.ssh/id_dummy"))));
    assert!(!place.run(&format!("cat {}", place.path("data/token"))));
    assert!(place.run(&format!(
        "cat {}",
        place.path("data/tool-output/sess/long.txt")
    )));
}

/// `system-prompt-snapshot.test.ts` and `compaction-survivors.test.ts`: what
/// rides each message, in order, so that compaction cannot lose it.
#[test]
fn the_reminders_of_a_turn() {
    for (mode, heading) in [("agent", "AGENT"), ("ask", "ASK"), ("plan", "PLAN")] {
        let sent = turn_prompt("go", mode, Reminders::default());
        assert!(sent.starts_with("go\n\n<system-reminder>\n"), "{sent}");
        assert!(sent.contains(&format!("## Mode: {heading}")), "{sent}");
        assert_eq!(sent.matches("<system-reminder>").count(), 1);
    }
    let some = |s: &str| Some(s.to_string());
    let sent = turn_prompt(
        "go",
        "agent",
        Reminders {
            orientation: some("R-orientation"),
            session: some("R-session"),
            plan: some("R-plan"),
            spine: some("R-spine"),
            skills: some("R-skills"),
            notices: some(""),
        },
    );
    let order = [
        "R-orientation",
        "## Mode: AGENT",
        "R-session",
        "R-plan",
        "R-spine",
        "R-skills",
    ];
    let at: Vec<usize> = order.iter().map(|m| sent.find(m).expect(m)).collect();
    assert!(at.is_sorted(), "{sent}");
    assert_eq!(sent.matches("<system-reminder>").count(), 6);
}

/// An engine started from inside a tab inherits that tab's ports.
#[test]
fn an_inherited_port_block_does_not_reach_a_turn() {
    let inherited = [("MARVIN_PORT_BASE", "20000"), ("MARVIN_PORT_COUNT", "10")]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let env = options::turn_env(EnvParts {
        inherited,
        ..EnvParts::default()
    });
    assert!(!env.contains_key("MARVIN_PORT_BASE"));
    assert!(!env.contains_key("MARVIN_PORT_COUNT"));
}
