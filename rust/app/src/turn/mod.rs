//! The turn engine inside the front door (`MARVIN_RUST_TURNS=rust`): its start
//! in the original's order, its routes and its stop.

mod after;
mod around;
mod chat;
mod extra;
mod followups;
mod owned;
mod practice;
mod proxy;
mod routes;
mod sse;
mod supervisor;
pub use supervisor::{supervisor_role, tell_supervisor};
mod trees;

use marvin_base::spawn::Start as _;
use std::io::Write;
use std::path::PathBuf;
use std::process::{ChildStdin, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Response, StatusCode, request};
use bytes::Bytes;
use marvin_base::async_lock::Locks;
use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_context::adopted_skills_dir;
use marvin_context::memory::Memory;
use marvin_followups::Followups;
use marvin_followups::clock::SystemClock;
use marvin_graph::Graph;
use marvin_policy::PolicyEnv;
use marvin_practice_loop::Store;
use marvin_runner::AgentRunner;
use marvin_runner::design::Design;
use marvin_runner::options;
use marvin_sessions::context_load::Contexts;
use marvin_sessions::keep_awake::{KeepAwake, Settings};
use marvin_sessions::recovery::mark_interrupted_at_boot;
use marvin_trees::Trees;
use marvin_turns::confirms;
use marvin_turns::engine::{Engine, Parts};
use marvin_turns::reaper;
use marvin_turns::telemetry;
use serde_json::Value;

use crate::config::Config;
use crate::routes::{Answer, next_json};

/// Each turn's time to write its end after the programs were told to go.
const STOP_GRACE: Duration = Duration::from_secs(2);
const REMEMBER: Duration = Duration::from_secs(1);
/// The argument that makes this executable the watchdog.
pub const WATCHDOG_ARGUMENT: &str = "__reap";

pub struct TurnService {
    pub config: Arc<Config>,
    pub engine: Arc<Engine>,
    pub graph: Arc<Graph>,
    pub trees: Trees,
    pub memory: Arc<Memory>,
    pub followups: Arc<Followups>,
    pub supervisor: Arc<marvin_supervisor::Supervisor>,
    wakes: Option<Arc<marvin_supervisor::runtime::Runtime>>,
    runner: Arc<AgentRunner>,
    practice: Arc<Store>,
    /// Where the proxy sends on to; a test points it at itself.
    openrouter: String,
    program: Option<PathBuf>,
    /// Closes when this process ends, however it ends.
    watchdog: Mutex<Option<ChildStdin>>,
}

type Handler = fn(Arc<TurnService>, request::Parts, Bytes) -> Answer;

macro_rules! handler {
    ($f:path) => {
        |service, parts, body| Box::pin($f(service, parts, body))
    };
}

/// The routes of the turn engine that are ported.
const ROUTES: &[(Method, &str, Handler)] = &[
    (
        Method::POST,
        "/api/proxy/openrouter/*",
        handler!(proxy::post),
    ),
    (
        Method::GET,
        "/api/worktrees",
        handler!(trees::get_worktrees),
    ),
    (
        Method::POST,
        "/api/worktrees",
        handler!(trees::post_worktrees),
    ),
    (Method::GET, "/api/worktrees/job", handler!(trees::get_job)),
    (Method::GET, "/api/changes", handler!(trees::get_changes)),
    (Method::GET, "/api/changes/diff", handler!(trees::get_diff)),
    (
        Method::POST,
        "/api/changes/resolve",
        handler!(trees::post_resolve),
    ),
    (
        Method::POST,
        "/api/sessions/rewind",
        handler!(trees::post_rewind),
    ),
    (
        Method::POST,
        "/api/sessions/sync",
        handler!(followups::sync_post),
    ),
    (
        Method::POST,
        "/api/sessions/resume",
        handler!(followups::resume_post),
    ),
    (
        Method::POST,
        "/api/sessions/continue",
        handler!(chat::continue_post),
    ),
    (
        Method::POST,
        "/api/sessions/close",
        handler!(supervisor::close_post),
    ),
    (
        Method::PUT,
        "/api/sessions/meta",
        handler!(followups::meta_put),
    ),
    (
        Method::PUT,
        "/api/sessions/plans",
        handler!(followups::plans_put),
    ),
    (
        Method::PUT,
        "/api/sessions/posture",
        handler!(followups::posture_put),
    ),
    (
        Method::POST,
        "/api/sessions/attention",
        handler!(followups::attention_post),
    ),
    (
        Method::GET,
        "/api/sessions/interrupted",
        handler!(followups::interrupted_get),
    ),
    (
        Method::GET,
        "/api/sessions/watch",
        handler!(followups::watch_get),
    ),
    (
        Method::GET,
        "/api/session/stop-all",
        handler!(followups::stop_all_get),
    ),
    (
        Method::POST,
        "/api/session/stop-all",
        handler!(followups::stop_all_post),
    ),
    (
        Method::GET,
        "/api/wakeups",
        handler!(followups::wakeups_get),
    ),
    (
        Method::DELETE,
        "/api/wakeups",
        handler!(followups::wakeups_delete),
    ),
    (
        Method::GET,
        "/api/background-jobs",
        handler!(followups::jobs_get),
    ),
    (
        Method::DELETE,
        "/api/background-jobs",
        handler!(followups::jobs_delete),
    ),
    (
        Method::POST,
        "/api/notices",
        handler!(followups::notices_post),
    ),
    (
        Method::DELETE,
        "/api/notices",
        handler!(followups::notices_delete),
    ),
    (
        Method::GET,
        "/api/backlog/counts",
        handler!(followups::backlog_counts),
    ),
    (
        Method::GET,
        "/api/audit/auto",
        handler!(followups::audit_auto),
    ),
    (
        Method::GET,
        "/api/supervisor",
        handler!(supervisor::status_get),
    ),
    (
        Method::POST,
        "/api/supervisor",
        handler!(supervisor::status_post),
    ),
    (
        Method::GET,
        "/api/supervisor/stats",
        handler!(supervisor::stats_get),
    ),
    (
        Method::GET,
        "/api/supervisor/ledger",
        handler!(supervisor::ledger_get),
    ),
    (
        Method::POST,
        "/api/supervisor/reveal",
        handler!(supervisor::reveal_post),
    ),
    (
        Method::GET,
        "/api/supervisor/follows",
        handler!(supervisor::follows_get),
    ),
    (
        Method::POST,
        "/api/supervisor/follows",
        handler!(supervisor::follows_post),
    ),
    (
        Method::GET,
        "/api/supervisor/notes",
        handler!(supervisor::notes_get),
    ),
    (
        Method::POST,
        "/api/supervisor/notes",
        handler!(supervisor::notes_post),
    ),
    (
        Method::GET,
        "/api/supervisor/inbox",
        handler!(supervisor::inbox_get),
    ),
    (
        Method::POST,
        "/api/supervisor/inbox",
        handler!(supervisor::inbox_post),
    ),
    (
        Method::GET,
        "/api/supervisor/message",
        handler!(supervisor::message_get),
    ),
    (
        Method::POST,
        "/api/supervisor/message",
        handler!(supervisor::message_post),
    ),
    (
        Method::GET,
        "/api/supervisor/queue",
        handler!(supervisor::queue_get),
    ),
    (
        Method::POST,
        "/api/supervisor/queue",
        handler!(supervisor::queue_post),
    ),
    (
        Method::GET,
        "/api/supervisor/pull",
        handler!(supervisor::pull_get),
    ),
    (
        Method::POST,
        "/api/supervisor/pull",
        handler!(supervisor::pull_post),
    ),
    (
        Method::GET,
        "/api/supervisor/templates",
        handler!(supervisor::templates_get),
    ),
    (
        Method::POST,
        "/api/supervisor/templates",
        handler!(supervisor::templates_post),
    ),
    (
        Method::GET,
        "/api/supervisor/merge",
        handler!(supervisor::merge_get),
    ),
    (
        Method::POST,
        "/api/supervisor/merge",
        handler!(supervisor::merge_post),
    ),
    (
        Method::GET,
        "/api/supervisor/decided",
        handler!(supervisor::decided_get),
    ),
    (
        Method::POST,
        "/api/supervisor/decided",
        handler!(supervisor::decided_post),
    ),
    (
        Method::GET,
        "/api/supervisor/commands",
        handler!(supervisor::commands_get),
    ),
    (
        Method::POST,
        "/api/supervisor/commands",
        handler!(supervisor::commands_post),
    ),
    (
        Method::GET,
        "/api/supervisor/web",
        handler!(supervisor::web_get),
    ),
    (
        Method::POST,
        "/api/supervisor/web",
        handler!(supervisor::web_post),
    ),
    (
        Method::GET,
        "/api/supervisor/report",
        handler!(supervisor::report_get),
    ),
    (
        Method::POST,
        "/api/supervisor/report",
        handler!(supervisor::report_post),
    ),
    (
        Method::GET,
        "/api/supervisor/reminders",
        handler!(supervisor::reminders_get),
    ),
    (
        Method::POST,
        "/api/supervisor/reminders",
        handler!(supervisor::reminders_post),
    ),
    (
        Method::GET,
        "/api/supervisor/machine",
        handler!(supervisor::machine_get),
    ),
    (
        Method::POST,
        "/api/supervisor/machine",
        handler!(supervisor::machine_post),
    ),
    (
        Method::GET,
        "/api/supervisor/grants",
        handler!(supervisor::grants_get),
    ),
    (
        Method::POST,
        "/api/supervisor/grants",
        handler!(supervisor::grants_post),
    ),
    (
        Method::GET,
        "/api/supervisor/mandates",
        handler!(supervisor::mandates_get),
    ),
    (
        Method::POST,
        "/api/supervisor/mandates",
        handler!(supervisor::mandates_post),
    ),
    (
        Method::GET,
        "/api/practice",
        handler!(practice::get_practice),
    ),
    (
        Method::POST,
        "/api/practice",
        handler!(practice::post_practice),
    ),
    (
        Method::POST,
        "/api/practice/findings",
        handler!(practice::post_findings),
    ),
    (
        Method::POST,
        "/api/practice/rules",
        handler!(practice::post_rules),
    ),
    (
        Method::POST,
        "/api/practice/set",
        handler!(practice::post_set),
    ),
    (
        Method::POST,
        "/api/practice/try",
        handler!(practice::post_try),
    ),
    (
        Method::POST,
        "/api/practice/project-line",
        handler!(practice::post_line),
    ),
    (
        Method::POST,
        "/api/practice/fit",
        handler!(practice::post_fit),
    ),
    (
        Method::POST,
        "/api/practice/run",
        handler!(practice::post_run),
    ),
    (
        Method::POST,
        "/api/practice/draft",
        handler!(practice::post_draft),
    ),
    (
        Method::POST,
        "/api/skills/discover",
        handler!(practice::post_discover),
    ),
    (Method::GET, "/api/audit", handler!(practice::get_audit)),
    (Method::POST, "/api/audit", handler!(practice::post_audit)),
    (
        Method::POST,
        "/api/git/commit-message",
        handler!(practice::commit_message),
    ),
    (Method::GET, "/api/context", handler!(extra::get_context)),
    (
        Method::GET,
        "/api/honeycomb/config",
        handler!(extra::get_honeycomb),
    ),
    (
        Method::POST,
        "/api/honeycomb/config",
        handler!(extra::post_honeycomb),
    ),
    (
        Method::DELETE,
        "/api/honeycomb/config",
        handler!(extra::delete_honeycomb),
    ),
    (Method::POST, "/api/chat", handler!(chat::post)),
    (Method::GET, "/api/chat/resume", handler!(routes::resume)),
    (
        Method::GET,
        "/api/chat/announce",
        handler!(routes::announce),
    ),
    (Method::POST, "/api/chat/cancel", handler!(routes::cancel)),
    (Method::POST, "/api/confirm", handler!(routes::confirm)),
    (
        Method::POST,
        "/api/confirm/answer",
        handler!(routes::confirm_answer),
    ),
];

pub fn route(method: &Method, path: &str) -> Option<Handler> {
    ROUTES
        .iter()
        .find(|(m, p, _)| m == method && takes(p, path))
        .map(|(_, _, handler)| *handler)
}

/// Whether the path is here under any method.
pub fn serves(path: &str) -> bool {
    ROUTES.iter().any(|(_, p, _)| takes(p, path))
}

fn takes(pattern: &str, path: &str) -> bool {
    pattern.strip_suffix("/*").map_or(pattern == path, |base| {
        path.strip_prefix(base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn answer(status: u16, body: Value) -> Response<Body> {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    next_json(status, &body)
}

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Every project the list names, as `(id, workDir)`.
fn projects(data: &DataDir) -> Vec<(String, String)> {
    marvin_files::projects::list_projects(data)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?.into(), p["workDir"].as_str()?.into())))
        .collect()
}

/// The `node` the original would run on.
fn node_path(config: &Config) -> Option<PathBuf> {
    let node = std::path::Path::new(&config.node);
    let full = if node.is_absolute() {
        node.to_path_buf()
    } else {
        std::env::split_paths(&config.search_path)
            .map(|dir| dir.join(node))
            .find(|p| p.is_file())?
    };
    // As `process.execPath`: the real file, not a link to it.
    Some(full.canonicalize().unwrap_or(full))
}

fn node_dir(config: &Config) -> Option<String> {
    Some(node_path(config)?.parent()?.display().to_string())
}

fn watchdog(data: &DataDir) -> Result<ChildStdin, String> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = marvin_base::spawn::command(exe, None)
        .arg(WATCHDOG_ARGUMENT)
        .arg(&data.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        // A group of its own: a signal for the engine's group passes it by.
        .process_group(0)
        .start()
        .map_err(|e| format!("Cannot start the watchdog of the programs: {e}"))?;
    child
        .stdin
        .take()
        .ok_or_else(|| "the watchdog has no input".into())
}

impl TurnService {
    /// Start the engine as `instrumentation.ts` starts the original's.
    pub async fn start(config: &Config) -> Result<Arc<Self>, String> {
        let config = Arc::new(config.clone());
        let data = DataDir(config.data_dir.clone());
        let program = std::env::var_os("MARVIN_RUST_CLAUDE")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .and_then(|p| std::fs::canonicalize(p).ok());
        let graph = crate::graph::engine(&config);
        let surroundings = Arc::new(around::Process(
            config.clone(),
            tokio::runtime::Handle::current(),
        ));
        let home = config.home.display().to_string();
        let policy = PolicyEnv {
            home,
            cwd: std::env::current_dir()
                .map_err(|e| e.to_string())?
                .display()
                .to_string(),
            sidecar_port: config.port.to_string(),
            data_dir: data.0.display().to_string(),
        };
        let design = Arc::new(Design::new(data.clone(), surroundings.clone()));
        let locks = Locks::default();
        let engine_slot: Arc<OnceLock<std::sync::Weak<Engine>>> = Arc::default();
        let followups_slot: Arc<OnceLock<std::sync::Weak<Followups>>> = Arc::default();
        let world = trees::World {
            engine: engine_slot.clone(),
            design: design.clone(),
            followups: followups_slot.clone(),
            config_dir: around::claude_dir(&config.home),
            allow_turns: config.allow_turns,
        };
        let worktrees = Trees::new(
            data.clone(),
            std::env::vars().collect(),
            Arc::new(world),
            locks.clone(),
        );
        let followups = Followups::new(
            data.clone(),
            config.home.display().to_string(),
            Arc::new(SystemClock),
            worktrees.clone(),
        );
        let _ = followups_slot.set(Arc::downgrade(&followups));
        let prompts = Arc::new(around::ContextPrompts(surroundings.clone()));
        let plugins = around::ContextPlugins {
            data: data.0.clone(),
            home: config.home.clone(),
            adopted: config.server_js.parent().and_then(adopted_skills_dir),
            node: node_path(&config).map(|n| n.display().to_string()),
        };
        let runner = Arc::new(AgentRunner::new(
            program.clone(),
            node_dir(&config),
            config.port,
            surroundings,
            graph.clone(),
            marvin_runner::Parts {
                hooks: design,
                snapshots: Arc::new(trees::Registry(worktrees.clone())),
                extras: Arc::new(plugins),
                after: Arc::new(after::Arms(followups.clone())),
            },
        ));
        let mut parts = Parts::with_runner(match config.app && !config.replaces {
            true => Arc::new(owned::Owned {
                runner: runner.clone(),
                guard: config.guard.clone(),
            }),
            false => runner.clone(),
        });
        parts.prompts = prompts;
        parts.trees = Arc::new(worktrees.clone());
        parts.followups = followups.clone();
        let (supervisor, wakes) =
            supervisor::assemble(&config, &followups, &runner, program.clone(), graph.clone());
        parts.oversight = supervisor.clone();
        parts.around = Arc::new(around::Around(config.clone(), graph.clone()));
        let keep_awake = Arc::new(KeepAwake::new(
            Settings::new(
                cfg!(target_os = "macos"),
                variable("MARVIN_KEEP_AWAKE").as_deref(),
            ),
            telemetry::log,
        ));
        let mut engine = Engine::new(data.clone(), policy, parts, Some(keep_awake));
        engine.confirm_timeout =
            confirms::timeout_from(variable("MARVIN_CONFIRM_TIMEOUT_MS").as_deref());
        engine.contexts = Mutex::new(Contexts::new(options::auto_compact_window(
            variable("MARVIN_AUTO_COMPACT_WINDOW").as_deref(),
        )));
        engine.locks = locks;
        let engine = Arc::new(engine);
        let _ = engine_slot.set(Arc::downgrade(&engine));
        let _ = runner.engine.set(Arc::downgrade(&engine));
        followups.attach(&engine);

        let marker = reaper::marker(&data);
        let (stopped, signalled) = tokio::task::spawn_blocking(move || {
            reaper::stop_leftovers(&marker, &reaper::Remembered::default())
        })
        .await
        .map_err(|e| e.to_string())?;
        tokio::task::spawn_blocking(move || signalled.finish(reaper::TERM_WAIT));
        let mut sessions = reaper::take_stopped_note(&data);
        sessions.extend(stopped.into_iter().filter_map(|s| s.session));
        match mark_interrupted_at_boot(&data, &projects(&data), js::now_ms(), &sessions) {
            Ok(0) => {}
            Ok(marked) => crate::log(&format!(
                "marked {marked} interrupted turn(s) from the previous process"
            )),
            Err(e) => crate::log(&format!("the boot scan of the sessions failed: {e:?}")),
        }

        let service = Arc::new(Self {
            watchdog: Mutex::new(Some(watchdog(&data)?)),
            config,
            engine,
            graph,
            trees: worktrees,
            memory: Memory::new(),
            followups,
            supervisor,
            wakes,
            runner,
            practice: Arc::new(Store::new(data.clone())),
            openrouter: marvin_runner::proxy::UPSTREAM.into(),
            program,
        });
        service.remember_descendants();
        // The window's first watch needs the cost ledger: tens of megabytes
        // are read before it asks.
        let (cost, folder) = (service.engine.cost.clone(), data.clone());
        tokio::task::spawn_blocking(move || drop(cost.read(&folder)));
        let data_dir = service.config.data_dir.clone();
        tokio::spawn(service.memory.clone().run(data_dir, telemetry::log));
        // RUST-009: nothing starts by itself while turns are not allowed.
        if service.config.allow_turns {
            let work_dirs = projects(&data).into_iter().map(|p| p.1).collect();
            tokio::spawn(trees::sweep(service.trees.clone(), work_dirs));
            service.engine.start_messages_left_by_restart().await;
            tokio::spawn(practice::nightly(&service));
            // The separate app only reads the shared skills and plugins.
            if !service.config.app || service.config.replaces {
                tokio::spawn(crate::settings::look_for_updates(service.config.clone()));
            }
            if let Err(e) = service.followups.start().await {
                crate::log(&format!("the follow-ups did not start: {e}"));
            }
            // A supervisor that is on goes on without a window being opened.
            if !service.supervisor.enabled_projects().is_empty() {
                service.ensure_supervisor();
            }
        } else if let Err(e) = service.followups.supervisor.boot(&service.followups.ledger) {
            crate::log(&format!("no capability token, rewind is refused: {e}"));
        }
        Ok(service)
    }

    /// Tells the watchdog what the programs start, while their parent lives.
    fn remember_descendants(self: &Arc<Self>) {
        let service = Arc::downgrade(self);
        let Some(program) = self.program.clone() else {
            return;
        };
        tokio::spawn(async move {
            let mut remembered = reaper::Remembered::default();
            loop {
                tokio::time::sleep(REMEMBER).await;
                let Some(service) = service.upgrade() else {
                    return;
                };
                if service.engine.turns.running().is_empty() {
                    continue;
                }
                let program = program.clone();
                let Ok((back, lines)) = tokio::task::spawn_blocking(move || {
                    let rows = reaper::list();
                    let programs = reaper::own_programs(&rows, &[program.as_path()]);
                    let lines = remembered.note(&rows, &programs);
                    (remembered, lines)
                })
                .await
                else {
                    return;
                };
                remembered = back;
                let mut pipe = service
                    .watchdog
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(pipe) = pipe.as_mut() {
                    let _ = pipe.write_all(lines.concat().as_bytes());
                }
            }
        });
    }

    /// New turns are refused, the programs are told to go at once, and each
    /// turn has a moment to write that it was interrupted.
    pub async fn stop(&self) {
        self.engine.begin_stop();
        self.stop_supervisor();
        self.followups.stop_jobs();
        let program = self.program.clone();
        let signalled =
            tokio::task::spawn_blocking(move || program.map(|p| reaper::stop_own(&[p.as_path()])))
                .await;
        self.engine.wind_down(STOP_GRACE).await;
        // A rewind of an interrupted turn needs its closing snapshot.
        let _ = tokio::time::timeout(STOP_GRACE, self.trees.captures_settled()).await;
        if let Ok(Some(signalled)) = signalled {
            let _ = tokio::task::spawn_blocking(move || signalled.finish(STOP_GRACE)).await;
        }
    }
}
