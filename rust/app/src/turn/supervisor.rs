//! The `/api/supervisor` routes and what else the app owes `marvin-supervisor`.
//! Each route asks for the capability token inside; a change also wants the
//! client header, checked here as in each of the original's route files.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Response, request};
use bytes::Bytes;
use marvin_base::paths::DataDir;
use marvin_claude::installed::Found;
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_followups::Followups;
use marvin_followups::supervisor::state::TOKEN_HEADER;
use marvin_graph::Graph;
use marvin_runner::{AgentRunner, Surroundings, program_env};
use marvin_settings::auth::{self, Secret};
use marvin_settings::{Ctx, roles};
use marvin_supervisor::dispatch::{Host, Launch};
use marvin_supervisor::runtime::Runtime;
use marvin_supervisor::send::Message;
use marvin_supervisor::{Loop, NoLoop, Supervisor, status};
use marvin_turns::answer::Hand;
use marvin_turns::reaper;
use serde_json::{Map, Value, json};

use super::TurnService;
use crate::config::Config;
use crate::csrf;
use crate::files::response;
use crate::routes::{App, Behind};
use crate::user_key::hand;

const GROUND_KINDS: [&str; 6] = ["plan", "dod", "adr", "memory", "charter", "file"];

pub fn token(parts: &request::Parts) -> Option<String> {
    parts
        .headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// The environment of the program the engine runs a model with.
pub fn program_environment(
    ctx: &Ctx<'_>,
    config: &Config,
    claude: &Found,
    token: &Secret,
) -> Result<BTreeMap<String, String>, String> {
    let marker = reaper::marker(&DataDir(config.data_dir.clone()));
    let mut env = program_env(ctx, config.port);
    env.insert("PATH".into(), config.claude.path_with(&claude.folder));
    let ctx = Ctx { env: &env, ..*ctx };
    let changes = auth::subprocess_env(&ctx, &[], (reaper::ENGINE_CHILD_ENV, &marker), token)
        .map_err(String::from)?;
    let mut env: BTreeMap<String, String> = env.clone().into_iter().collect();
    for (name, value) in changes {
        match value {
            Some(value) => env.insert(name, value),
            None => env.remove(&name),
        };
    }
    Ok(env)
}

/// What a wake runs: the program and environment of this engine.
struct Machine {
    config: Arc<Config>,
    surroundings: Arc<dyn Surroundings>,
    graph: Arc<Graph>,
    token: Secret,
}

impl Host for Machine {
    fn launch(&self) -> Result<Launch, String> {
        // A program that is new here is asked for its version first.
        let found = tokio::task::block_in_place(|| self.config.claude.find());
        let found = found.map_err(|e| e.to_string())?;
        let mut built = Err(String::new());
        self.with_ctx(&mut |ctx| {
            built = program_environment(ctx, &self.config, &found, &self.token);
        });
        Ok(Launch {
            executable: found.program,
            env: built?,
            graph: self.graph.clone(),
        })
    }

    fn with_ctx(&self, read: &mut dyn FnMut(&Ctx<'_>)) {
        // Reading the settings may wait on the network or the keychain.
        tokio::task::block_in_place(|| self.surroundings.with(read));
    }
}

/// The supervisor, off until the user starts it for a project, and what wakes
/// it. With turns not allowed there is no loop: nothing of it can start.
pub fn assemble(
    config: &Arc<Config>,
    followups: &Arc<Followups>,
    runner: &AgentRunner,
    graph: Arc<Graph>,
) -> (Arc<Supervisor>, Option<Arc<Runtime>>) {
    let surroundings = runner.surroundings.clone();
    if !config.allow_turns {
        let model = Box::new(move || {
            let mut info = Value::Null;
            surroundings.with(&mut |ctx| info = status::model_info(ctx));
            info
        });
        let supervisor = Supervisor::new(followups.clone(), Arc::new(NoLoop), model);
        return (supervisor, None);
    }
    let machine = Machine {
        config: config.clone(),
        surroundings,
        graph,
        token: runner.standing_token(),
    };
    let (supervisor, runtime) = Runtime::assemble(followups.clone(), Arc::new(machine));
    (supervisor, Some(runtime))
}

impl TurnService {
    /// The loop, the queue's opener and the merge pass listen from here on.
    pub fn ensure_supervisor(&self) {
        if let Some(runtime) = &self.wakes {
            runtime.ensure();
        }
    }

    pub fn stop_supervisor(&self) {
        if let Some(runtime) = &self.wakes {
            runtime.stop();
        }
    }
}

/// `POST /api/sessions/close`, with what closing a tab ends here.
pub async fn close_post(
    service: Arc<TurnService>,
    parts: request::Parts,
    body: Bytes,
) -> Response<Body> {
    if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
        return refusal;
    }
    let work = async move { service.supervisor.close_tab(&body).await };
    response(tokio::spawn(work).await.unwrap_or_else(|_| Reply::thrown()))
}

/// The routes read files and may ask for the models list: off the runtime.
async fn blocking(work: impl FnOnce() -> Reply + Send + 'static) -> Response<Body> {
    response(
        tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|_| Reply::thrown()),
    )
}

macro_rules! read {
    ($name:ident) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            _: Bytes,
        ) -> Response<Body> {
            blocking(move || {
                let query = Query::of(parts.uri.query());
                service.supervisor.$name(token(&parts).as_deref(), &query)
            })
            .await
        }
    };
}

macro_rules! change {
    ($name:ident) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            body: Bytes,
        ) -> Response<Body> {
            if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
                return refusal;
            }
            blocking(move || {
                service
                    .supervisor
                    .$name(token(&parts).as_deref(), hand(&parts), &body)
            })
            .await
        }
    };
}

/// As `change`, for a handler that waits. On its own task: a click is acted on
/// whole even when the window goes away.
macro_rules! act {
    ($name:ident) => {
        pub async fn $name(
            service: Arc<TurnService>,
            parts: request::Parts,
            body: Bytes,
        ) -> Response<Body> {
            if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
                return refusal;
            }
            let work = async move {
                let supervisor = &service.supervisor;
                supervisor
                    .$name(token(&parts).as_deref(), hand(&parts), &body)
                    .await
            };
            response(tokio::spawn(work).await.unwrap_or_else(|_| Reply::thrown()))
        }
    };
}

/// As `read`, for an answer that waits for git.
pub async fn report_get(
    service: Arc<TurnService>,
    parts: request::Parts,
    _: Bytes,
) -> Response<Body> {
    let work = async move {
        let query = Query::of(parts.uri.query());
        let supervisor = &service.supervisor;
        supervisor
            .report_get(token(&parts).as_deref(), &query)
            .await
    };
    response(tokio::spawn(work).await.unwrap_or_else(|_| Reply::thrown()))
}

read!(status_get);
read!(stats_get);
read!(ledger_get);
read!(follows_get);
read!(notes_get);
read!(inbox_get);
read!(message_get);
read!(queue_get);
read!(pull_get);
read!(templates_get);
read!(merge_get);
read!(mandates_get);
read!(decided_get);
read!(grants_get);
read!(commands_get);
read!(machine_get);
read!(reminders_get);
read!(web_get);
change!(status_post);
change!(reveal_post);
change!(follows_post);
change!(notes_post);
change!(message_post);
change!(queue_post);
change!(pull_post);
change!(templates_post);
change!(mandates_post);
change!(grants_post);
change!(commands_post);
change!(machine_post);
change!(reminders_post);
change!(web_post);
change!(report_post);
act!(inbox_post);
act!(decided_post);
act!(merge_post);

/// The supervisor role's stored model and effort, when its turns run here.
pub async fn supervisor_role(app: &App) -> Option<(Value, Value)> {
    let Behind::Rust(service) = &app.behind else {
        return None;
    };
    let surroundings = service.runner.surroundings.clone();
    tokio::task::spawn_blocking(move || {
        let mut held = None;
        surroundings.with(&mut |ctx| {
            let of = |map: Map<String, Value>| map.get("supervisor").cloned().unwrap_or_default();
            held = Some((of(roles::read_models(ctx)), of(roles::read_efforts(ctx))));
        });
        held
    })
    .await
    .ok()
    .flatten()
}

/// Every enabled supervisor's ledger says who changed its role.
pub async fn tell_supervisor(app: &App, before: Option<(Value, Value)>, hand: Hand) {
    let (Some(before), Some(after), Behind::Rust(service)) =
        (before, supervisor_role(app).await, &app.behind)
    else {
        return;
    };
    let supervisor = service.supervisor.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if before.0 != after.0 {
            supervisor.note_role_change("model", after.0.as_str(), hand);
        }
        if before.1 != after.1 {
            supervisor.note_role_change("effort", after.1.as_str(), hand);
        }
    })
    .await;
}

/// `supervisorSend` of the chat route: a message the token's holder sends into
/// a tab as the supervisor.
pub async fn send(supervisor: &Supervisor, body: &Map<String, Value>) -> (u16, Value) {
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map_or("", marvin_base::js::trim)
    };
    let (project, session) = (text("projectId"), text("marvinSessionId"));
    if project.is_empty() || session.is_empty() {
        let error = "a supervisor message names an existing tab: projectId and marvinSessionId";
        return (400, json!({ "error": error }));
    }
    let asked = body.get("supervisor").unwrap_or(&Value::Null);
    // Grounds are recorded as given: they cannot be resolved without the tab.
    let grounds: Vec<Value> = asked["grounds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let kind = g["kind"].as_str().filter(|k| GROUND_KINDS.contains(k))?;
            let found = g["ref"].as_str()?;
            Some(
                json!({"kind": kind, "ref": marvin_base::js::slice_to(found, 500),
                        "provenance": "unresolved"}),
            )
        })
        .take(10)
        .collect();
    let message = Message {
        project,
        session,
        text: body.get("message").and_then(Value::as_str).unwrap_or(""),
        kind: if asked["kind"] == "nudge" {
            "nudge"
        } else {
            "instruction"
        },
        grounds: grounds.into(),
        ledger_id: None,
        edited_by_user: false,
        bound: None,
    };
    match supervisor.send_to_tab(message).await {
        Ok(queued) => (202, json!({"ok": true, "queued": queued})),
        Err(why) => (409, json!({"error": why.code, "detail": why.reason})),
    }
}
