//! A made-up world for the verbs and the cards: tabs, pending cards and
//! worktrees are what the test says they are, and an act is only written down.

#![allow(clippy::unwrap_used)]
#![allow(dead_code)]

pub mod scenes;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use marvin_base::async_lock::Locks;
use marvin_base::paths::DataDir;
use marvin_followups::Followups;
use marvin_followups::clock::Clock;
use marvin_sessions::posture::{ModelCost, Patch};
use marvin_supervisor::perform::{Act, Done, Perform, Performed, Under};
use marvin_supervisor::policy::Said;
use marvin_supervisor::verbs::{
    Answered, Confirmed, Context, Deps, Outgoing, Pending, Verbs, WakeCount,
};
use marvin_supervisor::{NoLoop, Supervisor};
use marvin_trees::{Trees, World as TreeWorld};
use marvin_turns::confirms::Rule;
use marvin_turns::host::BoxFuture;
use serde_json::{Value, json};

pub const EPOCH: i64 = 1_800_000_000_000;
pub const PROJECT: &str = "proj";

pub struct Manual(pub AtomicI64);

impl Clock for Manual {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct Idle;

impl TreeWorld for Idle {
    fn session_busy(&self, _: &str) -> bool {
        false
    }
    fn job_running(&self, _: &str) -> Option<String> {
        None
    }
    fn foreign_job_dirs(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

pub type Witness = Box<dyn Fn(&Value) + std::marker::Send>;

#[derive(Default)]
pub struct Scene {
    pub world: Mutex<Value>,
    pub performed: Mutex<Vec<Value>>,
    /// Runs inside every act, before it is written down.
    pub witness: Mutex<Option<Witness>>,
}

impl Scene {
    fn at(&self, key: &str) -> Value {
        self.world.lock().unwrap()[key].clone()
    }
    fn of(&self, key: &str, id: &str) -> Value {
        self.world.lock().unwrap()[key][id].clone()
    }
    fn did(&self, what: Value) {
        if let Some(witness) = self.witness.lock().unwrap().as_ref() {
            witness(&what);
        }
        self.performed.lock().unwrap().push(what);
    }
}

pub fn costs() -> HashMap<String, ModelCost> {
    ["haiku", "sonnet", "opus"]
        .into_iter()
        .map(|tier| {
            let cost = ModelCost {
                tier: Some(tier.to_string()),
                prompt: None,
            };
            (format!("claude-{tier}-5"), cost)
        })
        .collect()
}

pub fn owned(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

pub struct Fake {
    pub scene: Arc<Scene>,
    pub supervisor: Arc<Supervisor>,
    pub wake_id: Option<String>,
    pub conversation: Option<Vec<String>>,
}

impl Deps for Fake {
    fn list_rows(&self) -> BoxFuture<'_, Vec<Value>> {
        let rows = self
            .scene
            .at("rows")
            .as_array()
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { rows })
    }
    fn pending(&self, turn: &str, tool_use: &str) -> Option<Pending> {
        let p = self.scene.of("pending", &format!("{turn}|{tool_use}"));
        p.is_object().then(|| Pending {
            tool: p["tool"].as_str().unwrap().to_string(),
            rule: p["rule"].as_str().map(|r| {
                [
                    Rule::AskUserQuestion,
                    Rule::SharedTree,
                    Rule::MeteredCi,
                    Rule::Lane,
                    Rule::SessionWorktree,
                    Rule::Gated,
                    Rule::SupervisorTouched,
                    Rule::Discard,
                    Rule::WorktreeMerge,
                    Rule::UnknownTool,
                ]
                .into_iter()
                .find(|x| x.as_str() == r)
                .unwrap()
            }),
            input: p["input"].clone(),
            // As the engine marks it.
            user_only: p["foreign"] == true,
            foreign: p["foreign"] == true,
        })
    }
    fn transcript_tail(&self, session: &str) -> String {
        owned(&self.scene.of("transcripts", session)).unwrap_or_default()
    }
    fn brief(&self, session: &str) -> Option<Said> {
        // The words alone, or with whose they are.
        let brief = self.scene.of("briefs", session);
        let text = owned(&brief).or_else(|| owned(&brief["text"]))?;
        let external = brief["author"] == "external";
        Some(Said {
            at: String::new(),
            text,
            external,
        })
    }
    fn tab_started_at(&self, session: &str) -> Option<i64> {
        self.scene.of("started", session).as_i64()
    }
    fn last_message(&self, session: &str) -> String {
        owned(&self.scene.of("lastMessage", session)).unwrap_or_default()
    }
    fn plan_text(&self, session: &str) -> String {
        owned(&self.scene.of("plans", session)).unwrap_or_default()
    }
    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>> {
        Box::pin(async { costs() })
    }
    fn send_refusal(&self, session: &str) -> Option<(String, String)> {
        let r = self.scene.of("refusal", session);
        Some((owned(&r["code"])?, owned(&r["reason"])?))
    }
    fn queued_duplicate(&self, session: &str, _: &str) -> bool {
        self.scene.of("duplicate", session) == true
    }
    fn cold_tab(&self, session: &str) -> (Option<i64>, Option<u64>) {
        let c = self.scene.of("cold", session);
        (c["idleMs"].as_i64(), c["transcriptBytes"].as_u64())
    }
    fn scope_met_at(&self, session: &str) -> Option<String> {
        owned(&self.scene.of("scopeMetAt", session))
    }
    fn failed_turns_in_a_row(&self, session: &str) -> u64 {
        self.scene.of("failed", session).as_u64().unwrap_or(0)
    }
    fn last_user_turn_at(&self, session: &str) -> Option<String> {
        owned(&self.scene.of("lastUser", session))
    }
    fn model_label(&self, model: &str) -> BoxFuture<'_, String> {
        let label = model.to_string();
        Box::pin(async move { label })
    }
    fn worktrees(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let all = self.scene.at("worktrees").as_array().cloned();
        Box::pin(async move { Ok(all.unwrap_or_default()) })
    }
    fn preview(&self, _: Option<Vec<String>>) -> BoxFuture<'_, Value> {
        let preview = self.scene.at("preview");
        Box::pin(async move { preview })
    }
    fn seen(&self, _: Value) -> BoxFuture<'_, Value> {
        Box::pin(async { Value::Null })
    }
    fn sweep(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        self.scene.did(json!({"sweep": true}));
        let all = self.scene.at("sweep").as_array().cloned();
        Box::pin(async move { Ok(all.unwrap_or_default()) })
    }
    fn message(&self, id: &str) -> Option<Said> {
        let m = self.supervisor.get_user_message(PROJECT, id)?;
        let external = m["author"] == "external";
        Some(Said {
            at: owned(&m["at"])?,
            text: owned(&m["text"])?,
            external,
        })
    }
    fn new_tab_base(&self) -> BoxFuture<'_, Option<Value>> {
        let base = self.scene.at("base");
        Box::pin(async move { base.is_object().then_some(base) })
    }
    fn post_reply(
        &self,
        text: &str,
        items: &[String],
        refs: &[Value],
        follow: Option<&str>,
    ) -> Result<String, String> {
        let origin = match (&self.conversation, follow) {
            (Some(ids), _) => json!({"kind": "message", "messageIds": ids}),
            (None, Some(id)) => json!({"kind": "follow", "followId": id}),
            (None, None) => return Err("a report names one of this wake's follows".into()),
        };
        let wake = self.wake_id.clone().unwrap_or_default();
        let m = self.supervisor.add_supervisor_reply(
            PROJECT,
            text,
            Some((&wake, &origin)),
            items,
            refs,
        )?;
        Ok(owned(&m["id"]).unwrap_or_default())
    }
    fn tabs(&self) -> Vec<(String, Option<String>)> {
        self.scene
            .at("tabs")
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| (owned(&t["id"]).unwrap_or_default(), owned(&t["title"])))
            .collect()
    }
    fn answer(&self, a: Answered) -> Result<(), String> {
        self.scene
            .did(json!({"answer": {"turnId": a.turn, "toolUseId": a.tool_use,
            "answers": a.answers, "other": a.other}}));
        owned(&self.scene.at("answerError")).map_or(Ok(()), Err)
    }
    fn send(&self, m: Outgoing) -> BoxFuture<'_, Result<bool, (String, String)>> {
        self.scene
            .did(json!({"send": {"session": m.session, "text": m.text, "kind": m.kind}}));
        let error = owned(&self.scene.at("sendError"));
        Box::pin(async move { error.map_or(Ok(false), |e| Err(("busy".to_string(), e))) })
    }
    fn cancel(&self, session: &str) -> bool {
        self.scene.did(json!({"cancel": session}));
        true
    }
    fn set_posture(
        &self,
        session: &str,
        patch: Patch,
    ) -> BoxFuture<'_, Result<(), (String, String)>> {
        let patch = serde_json::to_value(&patch).unwrap();
        self.scene
            .did(json!({"posture": {"session": session, "patch": patch}}));
        Box::pin(async { Ok(()) })
    }
    fn confirm(&self, c: Confirmed) -> Result<(), String> {
        self.scene.did(
            json!({"confirm": {"turnId": c.turn, "toolUseId": c.tool_use,
            "allow": c.allow, "message": c.message}}),
        );
        Ok(())
    }
    fn perform(&self, act: Act, under: Under) -> BoxFuture<'_, Performed> {
        Box::pin(async move {
            let done = Perform::perform(self, act).await?;
            if let Some(last) = self.scene.performed.lock().unwrap().last_mut() {
                last["mandate"] = under.mandate.into();
            }
            Ok(done)
        })
    }
}

impl Perform for Fake {
    fn perform(&self, act: Act) -> BoxFuture<'_, Performed> {
        let what = match act {
            Act::Answer {
                turn,
                tool_use,
                answers,
                other,
            } => json!({"answer": {"turnId": turn, "toolUseId": tool_use,
                "answers": answers, "other": other}}),
            Act::Confirm {
                turn,
                tool_use,
                allow,
                ..
            } => json!({"confirm": {"turnId": turn, "toolUseId": tool_use, "allow": allow}}),
            Act::Posture { session, patch } => {
                json!({"posture": {"session": session, "patch": patch}})
            }
            Act::Send {
                session,
                text,
                kind,
                edited_by_user,
                reopens_scope,
                ..
            } => json!({"send": {"session": session, "text": text, "kind": kind,
                "edited": edited_by_user, "reopens": reopens_scope}}),
            Act::Notice { text, .. } => json!({"notice": text}),
            Act::ApproveEntries(entries) => json!({"entries": entries.len()}),
            Act::ApproveGuard(command) => json!({"guard": command}),
            Act::ApproveMerge(_) => json!({"merge": true}),
            Act::GiveMandate { .. } => json!({"mandate": true}),
            Act::GiveGrant { .. } => json!({"grant": true}),
            Act::GiveCommand { .. } => json!({"command": true}),
            Act::ApprovePlan { session, .. } => json!({"plan": session}),
            Act::Cancel(session) => json!({"cancel": session}),
            Act::Worktrees {
                op,
                slugs,
                push,
                open_merge_request,
                ..
            } => json!({"worktrees": {"op": op, "slugs": slugs, "push": push,
                "mr": open_merge_request}}),
            Act::Close {
                session, worktree, ..
            } => {
                json!({"close": {"session": session, "worktree": worktree}})
            }
            Act::OpenTab(tab) => json!({"openTab": {"first": tab.first_message,
                "title": tab.title, "posture": tab.posture, "delegation": tab.delegation,
                "edited": tab.edited_by_user, "ledger": tab.ledger_id,
                "follow": tab.follow.map(|f| f.0)}}),
            Act::Cap(cap) => json!({"cap": cap}),
            Act::Resume => json!({"resume": true}),
        };
        let session = what.get("openTab").map(|_| "new-tab".to_string());
        // A string fails as a 500; an object says the status and the code.
        let said = self.scene.at("performError");
        let fails = said
            .as_str()
            .or_else(|| said["error"].as_str())
            .map(str::to_string);
        let status = said["status"].as_u64().map_or(500, |n| n as u16);
        let code = said["code"].as_str().map(str::to_string);
        if fails.is_none() {
            self.scene.did(what);
        }
        Box::pin(async move {
            if let Some(error) = fails {
                return Err(marvin_supervisor::perform::Failed {
                    status,
                    error,
                    code,
                });
            }
            Ok(Done {
                session,
                ..Done::default()
            })
        })
    }
    fn model_costs(&self) -> BoxFuture<'_, HashMap<String, ModelCost>> {
        Box::pin(async { costs() })
    }
}

pub struct World {
    pub dir: tempfile::TempDir,
    pub clock: Arc<Manual>,
    pub scene: Arc<Scene>,
    pub supervisor: Arc<Supervisor>,
    pub token: String,
}

pub fn open(root: &Path, clock: Arc<Manual>) -> (Arc<Supervisor>, String) {
    let data = DataDir(root.join("data"));
    let trees = Trees::new(data.clone(), Vec::new(), Arc::new(Idle), Locks::default());
    let home = root.join("home").to_string_lossy().into_owned();
    let followups = Followups::new(data.clone(), home, clock, trees);
    followups.supervisor.boot(&followups.ledger).unwrap();
    let token = std::fs::read_to_string(data.0.join("supervisor/token")).unwrap();
    let supervisor = Supervisor::new(followups, Arc::new(NoLoop), Box::new(|| json!({})));
    (supervisor, token.trim().to_string())
}

pub fn card(tool: &str, rule: &str, input: Value) -> Value {
    json!({"tool": tool, "rule": rule, "input": input})
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/a.ts"), "a\n").unwrap();
        std::fs::write(repo.join("README.md"), "hi\n").unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::write(
            dir.path().join("data/projects.json"),
            json!({"projects": [{"id": PROJECT, "name": "p", "workDir": repo}]}).to_string(),
        )
        .unwrap();
        let clock = Arc::new(Manual(AtomicI64::new(EPOCH)));
        let (supervisor, token) = open(dir.path(), clock.clone());
        Self {
            dir,
            clock,
            scene: Arc::new(Scene::default()),
            supervisor,
            token,
        }
    }

    pub fn repo(&self) -> String {
        self.dir.path().join("repo").to_string_lossy().into_owned()
    }

    pub fn act(&self, body: Value) {
        let mut body = body;
        body["projectId"] = PROJECT.into();
        self.supervisor
            .apply_action(&body, Some(&self.token))
            .unwrap();
    }

    /// On, autonomous in every category, `tab` delegated at `level`.
    pub fn start(&self, level: &str) {
        self.act(json!({"action": "start"}));
        self.act(json!({"action": "charter", "text": "Postgres, not SQLite."}));
        self.act(json!({"action": "delegate", "marvinSessionId": "tab", "level": level}));
        for category in ["questions", "posture", "nudges", "confirms"] {
            self.act(json!({"action": "autonomy", "category": category, "value": "autonomous"}));
        }
    }

    pub fn tab(&self, pending: &[(&str, Value)]) {
        let mut cards = json!({});
        for (id, c) in pending {
            cards[format!("turn|{id}")] = c.clone();
        }
        *self.scene.world.lock().unwrap() = json!({
            "rows": [{"marvinSessionId": "tab", "projectId": PROJECT, "title": "t",
                "turn": {"turnId": "turn", "kind": "machine", "mutated": false},
                "pending": pending.iter().map(|(id, c)| json!({"toolUseId": id, "toolName": c["tool"]})).collect::<Vec<_>>(),
                "tree": {"mode": "shared", "cwd": self.repo()},
                "plan": {"done": 1, "total": 2, "open": 1},
                "posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated", "thinkingMode": "high"}}],
            "pending": cards,
            "tabs": [{"id": "tab", "title": "t"}],
        });
    }

    pub fn verbs(&self) -> Verbs {
        self.verbs_for(None)
    }

    /// The verbs of a wake the user's messages started.
    pub fn verbs_for(&self, conversation: Option<Vec<String>>) -> Verbs {
        let fake = Arc::new(Fake {
            scene: self.scene.clone(),
            supervisor: self.supervisor.clone(),
            wake_id: Some("wake".into()),
            conversation: conversation.clone(),
        });
        Verbs {
            supervisor: self.supervisor.clone(),
            cx: Context {
                project: PROJECT.into(),
                work_dir: self.repo(),
                wake_id: Some("wake".into()),
                wake: Mutex::new(WakeCount::default()),
                conversation,
                follows: Vec::new(),
                news: None,
                deps: fake,
            },
        }
    }

    pub fn performed(&self) -> Vec<Value> {
        self.scene.performed.lock().unwrap().clone()
    }

    pub fn ledger_path(&self) -> PathBuf {
        self.dir.path().join("data/supervisor/proj/ledger.jsonl")
    }
}
