//! A throwaway project and the calls a turn makes on it.
//!
//! Cases of the original that live elsewhere: the project's skill lists and
//! profiles (`marvin-settings`); seeding and ticking a plan (`marvin-notes`);
//! settling own-change items, job and permission gates (the runner and
//! `marvin-policy`); practice runs, extractors, scoring, drafting and row
//! editing (the practice loop); the SDK wiring checks of the original (there
//! is no SDK hook object here). Not ported yet: reading a brief's `Skills:`
//! list, seeding it on the session and the reminder line (`skill-brief.ts`).

#![allow(dead_code, clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use marvin_hooks::*;
use marvin_practice::Rules;
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth};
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
        panic!("a hook made a request")
    }
}

pub struct Project {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
    pub data: PathBuf,
    pub rules: Arc<Rules>,
    pub marks: Marks,
    nested: Arc<Nested>,
    env: HashMap<String, String>,
    cache: Cache,
    turn: std::cell::Cell<u32>,
}

#[derive(Debug, Default)]
pub struct Said {
    pub deny: Option<String>,
    pub context: Option<String>,
    pub output: Value,
    pub effects: Vec<Effect>,
}

impl Said {
    pub fn kinds(&self) -> Vec<String> {
        kinds(&self.effects)
    }
}

pub fn kinds(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Telemetry(t) => t["kind"].as_str().map(str::to_string),
            _ => None,
        })
        .collect()
}

pub fn said(answer: PreAnswer) -> Said {
    let h = &answer.output["hookSpecificOutput"];
    let deny = (h["permissionDecision"] == "deny")
        .then(|| h["permissionDecisionReason"].as_str().unwrap().to_string());
    Said {
        deny,
        context: h["additionalContext"].as_str().map(str::to_string),
        output: answer.output,
        effects: answer.effects,
    }
}

impl Project {
    pub fn new() -> Project {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (root, data) = (base.join("project"), base.join("data"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&data).unwrap();
        Project {
            _dir: dir,
            rules: Arc::new(Rules::new(&data)),
            root,
            data,
            marks: Marks::default(),
            nested: Arc::default(),
            env: HashMap::new(),
            cache: Cache::default(),
            turn: 0.into(),
        }
    }

    pub fn path(&self, rel: &str) -> String {
        self.root.join(rel).to_str().unwrap().to_string()
    }

    pub fn cwd(&self) -> String {
        self.root.to_str().unwrap().to_string()
    }

    pub fn write(&self, rel: &str, text: &str) {
        write(&self.root.join(rel), text);
    }

    pub fn graph(&self) {
        self.write("graphify-out/graph.json", r#"{"nodes":[],"edges":[]}"#);
    }

    pub fn git(&self, args: &[&str]) {
        git(&self.root, args);
    }

    /// A repository with one commit.
    pub fn repo(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.write("seed.txt", "seed\n");
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "init"]);
    }

    /// The practice table: the built-in rows as `tiers` says, then `rows`.
    pub fn rows(&self, rows: Vec<Value>) {
        let file = self.data.join("practice/rules.json");
        write(&file, &json!({"version": 1, "rules": rows}).to_string());
    }

    /// The user lets one of MARVIN's rules give way.
    pub fn gives_way(&self, id: &str) {
        let twice = marvin_practice::sets::Change {
            brake: Some("twice"),
            ..Default::default()
        };
        let project = marvin_base::projects::slugify_work_dir(&self.cwd());
        self.rules.change(&project, id, &twice).unwrap().unwrap();
    }

    pub fn counter(&self, id: &str, name: &str) -> u64 {
        let text = fs::read_to_string(self.data.join("practice/rules.json")).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        let row = file["rules"].as_array().unwrap();
        let row = row.iter().find(|r| r["id"] == id).unwrap();
        row["metrics"][name].as_u64().unwrap()
    }

    pub fn setup(&self) -> TurnSetup {
        self.turn.set(self.turn.get() + 1);
        TurnSetup {
            turn_id: format!("turn-{}", self.turn.get()),
            cwd: self.cwd(),
            session_cwd: self.cwd(),
            spine_session: None,
            oriented_earlier: false,
            rules: self.rules.clone(),
            mode: Mode::Enforce,
            data_dir: self.data.clone(),
            session_id: Some("s1".into()),
            advisor_model: None,
            governor: true,
            nested: self.nested.clone(),
        }
    }

    pub fn ctx(&self) -> DesignCtx {
        DesignCtx::new(self.setup())
    }

    pub fn settings(&self) -> Ctx<'_> {
        Ctx {
            data_dir: &self.data,
            home: &self.data,
            cwd: &self.root,
            env: &self.env,
            macos: true,
            keychain: &NoKeychain,
            http: &NoHttp,
            cache: &self.cache,
        }
    }

    pub async fn pre_with(
        &self,
        ctx: &mut DesignCtx,
        tool: &str,
        input: Value,
        meta: Option<Value>,
        seeded_open: &[&str],
    ) -> Said {
        let settings = self.settings();
        let facts = SessionFacts {
            meta,
            seeded_open: seeded_open.iter().map(|s| s.to_string()).collect(),
            settings: &settings,
        };
        let event = json!({"hook_event_name": "PreToolUse", "tool_name": tool,
            "tool_input": input, "tool_use_id": "tu-1"});
        said(pre_tool_use(ctx, &self.marks, &facts, &event).await)
    }

    pub async fn pre(&self, ctx: &mut DesignCtx, tool: &str, input: Value) -> Said {
        self.pre_with(ctx, tool, input, None, &[]).await
    }

    /// The call as an allowed one, past the rules.
    pub async fn allowed(&self, ctx: &mut DesignCtx, tool: &str, input: Value) -> Vec<Effect> {
        record_allowed_tool(ctx, &self.marks, tool, &input).await
    }

    /// A skill as it ends: it is asked for, runs, and `ok` says how that went.
    pub async fn skill(&self, ctx: &mut DesignCtx, name: &str, ok: bool) -> Vec<Effect> {
        let input = json!({"skill": name});
        let mut effects = self.pre(ctx, "Skill", input.clone()).await.effects;
        effects.extend(self.after(ctx, "Skill", input, ok).await);
        effects
    }

    /// What is looked at once the last call has run.
    pub async fn after(
        &self,
        ctx: &mut DesignCtx,
        tool: &str,
        input: Value,
        ok: bool,
    ) -> Vec<Effect> {
        let event = if ok {
            "PostToolUse"
        } else {
            "PostToolUseFailure"
        };
        let event = json!({"hook_event_name": event, "tool_name": tool,
            "tool_input": input, "tool_use_id": "tu-1"});
        after_call(ctx, &self.marks, &event).await
    }

    /// A command with what goes on around it: the rules, the command itself,
    /// and what is looked at afterwards.
    pub async fn ran(
        &self,
        ctx: &mut DesignCtx,
        command: &str,
        meta: Option<Value>,
    ) -> Vec<Effect> {
        let input = json!({"command": command});
        let said = self.pre_with(ctx, "Bash", input.clone(), meta, &[]).await;
        assert_eq!(said.deny, None, "{command}");
        let run = Command::new("/bin/sh")
            .args(["-c", command])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_NAME"), "t")))
            .envs(
                ["AUTHOR", "COMMITTER"]
                    .map(|who| (format!("GIT_{who}_EMAIL"), "t@example.invalid")),
            )
            .current_dir(&self.root)
            .output()
            .unwrap();
        let mut effects = said.effects;
        effects.extend(self.after(ctx, "Bash", input, run.status.success()).await);
        effects
    }

    pub fn head(&self) -> String {
        let out = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&self.root)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    pub async fn read(&self, ctx: &mut DesignCtx, rel: &str) -> Said {
        self.pre(ctx, "Read", json!({"file_path": self.path(rel)}))
            .await
    }

    pub async fn edit(&self, ctx: &mut DesignCtx, rel: &str) -> Said {
        self.pre(ctx, "Edit", json!({"file_path": self.path(rel)}))
            .await
    }

    pub async fn bash(&self, ctx: &mut DesignCtx, command: &str) -> Said {
        self.pre(ctx, "Bash", json!({"command": command})).await
    }
}

pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn git(dir: &Path, args: &[&str]) {
    let run = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(run.status.success(), "git {args:?}: {run:?}");
}

/// A practice row.
pub fn row(id: &str, tier: &str, extra: Value) -> Value {
    let now = "2026-01-01T00:00:00.000Z";
    let mut row = json!({"id": id, "fingerprint": id, "title": id, "tier": tier, "trigger": null,
        "message": "", "status": "active", "scope": {"projectId": null},
        "provenance": {"findingId": "f", "distinctSessions": 3, "costTotal": 1, "value": 1},
        "metrics": {"fired": 0, "lastFiredAt": null, "bypasses": 0},
        "createdAt": now, "acceptedAt": now, "updatedAt": now});
    for (k, v) in extra.as_object().unwrap() {
        row[k] = v.clone();
    }
    row
}

impl Project {
    /// What a compaction does.
    pub fn nested_reset(&self) {
        self.nested.reset("s1");
    }
}
