//! P4's hooks, as a turn of the runner holds them: what they are told about
//! the session, what their effects write, and the guards at a turn's end.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_claude::{HookCallback, hook};
use marvin_hooks::{
    Arrivals, BacklogFacts, CloseFacts, DesignCtx, Effect, Loaded, Marks, Mode, Nested,
    SessionFacts, TurnFacts, TurnSetup, WorkflowGap,
};
use marvin_practice::Rules;
use marvin_sessions::meta::{read_session_meta, update_session_meta};
use marvin_settings::brief::Sessions;
use marvin_settings::{Ctx, profiles};
use marvin_turns::host::BoxFuture;
use marvin_turns::telemetry;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::sync::Mutex as AsyncMutex;

use crate::parts::{Closed, Closing, FollowUp, GraphCounts, Hooks, TurnRules, TurnStart};
use crate::run::Surroundings;
use crate::{audit, brief};

const ORIENTING: &str = "mcp__marvin-graph__graph_search";

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session metas, as the hooks and the settings units read and write them.
struct Metas(DataDir);

impl Sessions for Metas {
    fn read_meta(&self, project_id: &str, session_id: &str) -> Option<Value> {
        read_session_meta(&self.0, project_id, session_id)
            .ok()
            .flatten()
            .map(Value::Object)
    }

    fn update_meta(&self, project_id: &str, session_id: &str, patch: Value) -> bool {
        let Value::Object(patch) = patch else {
            return false;
        };
        let patch: Vec<(&str, Option<Value>)> = patch
            .iter()
            .map(|(k, v)| (k.as_str(), Some(v.clone())))
            .collect();
        matches!(
            update_session_meta(&self.0, project_id, session_id, &patch, js::now_ms()),
            Ok(Some(_))
        )
    }
}

struct Shared {
    metas: Metas,
    surroundings: Arc<dyn Surroundings>,
    marks: Marks,
    rules: Arc<Rules>,
    nested: Arc<Nested>,
}

/// One per engine.
pub struct Design(Arc<Shared>);

impl Design {
    pub fn new(data: DataDir, surroundings: Arc<dyn Surroundings>) -> Self {
        let rules = Arc::new(Rules::new(&data.0));
        Self(Arc::new(Shared {
            metas: Metas(data),
            surroundings,
            marks: Marks::default(),
            rules,
            nested: Arc::default(),
        }))
    }

    pub fn rules(&self) -> Arc<Rules> {
        self.0.rules.clone()
    }

    /// A rewind of the conversation (P5).
    pub fn forget_skill_runs(&self, session_cwd: &str) {
        self.0.marks.forget_skill_runs(session_cwd);
    }
}

/// What the turn called, as its own design hook saw it.
#[derive(Default)]
struct Heard {
    todos: Option<Value>,
    asked: bool,
}

struct Turn {
    shared: Arc<Shared>,
    start: TurnStart,
    ctx: AsyncMutex<Held>,
    /// The order the hook requests were read in (`marvin_hooks::Arrivals`).
    arrivals: Mutex<Arrivals>,
    heard: Mutex<Heard>,
    /// Kept beside the context, so that they can be read while a hook runs.
    counts: Mutex<GraphCounts>,
    loaded: Mutex<Loaded>,
    /// The project and session ids, when the turn has both.
    ids: Option<(String, String)>,
    seeded_now: bool,
    /// What the first message says and was not read, told in its turn.
    unread: Option<String>,
}

struct Held {
    ctx: DesignCtx,
    hydrated: bool,
}

impl Hooks for Design {
    fn boundary_path(&self, rel: &str) -> Option<String> {
        marvin_hooks::matching_boundary(rel).map(str::to_string)
    }

    fn turn(&self, start: &TurnStart) -> Arc<dyn TurnRules> {
        let shared = self.0.clone();
        let data = &shared.metas.0;
        let ids = (!start.project.is_empty() && !start.session.is_empty())
            .then(|| (start.project.clone(), start.session.clone()));
        let session = Some(start.session.clone()).filter(|s| !s.is_empty());
        let mut seeded_now = false;
        let mut unread = None;
        if let Some((project, sid)) = &ids {
            let record = |checklist: marvin_notes::plans::seed::Checklist| {
                shared.metas.update_meta(
                    project,
                    sid,
                    json!({"checklist": {"planId": checklist.plan_id,
                        "steps": checklist.steps, "seededAt": checklist.seeded_at}}),
                );
            };
            let seed = || {
                marvin_notes::plans::seed::seed_turn_spine(
                    data,
                    project,
                    sid,
                    &start.message,
                    match (start.by_supervisor, start.external) {
                        (true, _) => Some("supervisor"),
                        (false, true) => Some("external"),
                        (false, false) => None,
                    },
                    &start.turn,
                    record,
                )
            };
            // A rule that is off neither makes a plan nor remembers a list.
            if rule_on(&shared, start, "builtin:plan-spine") {
                seeded_now = seed().seeded;
            }
            unread = read_brief(&shared, project, sid, start);
        }
        let env = |name: &str| std::env::var(name).ok();
        let ctx = DesignCtx::new(TurnSetup {
            turn_id: start.turn.clone(),
            cwd: start.work_dir.clone(),
            session_cwd: start.cwd.clone(),
            spine_session: ids.clone(),
            oriented_earlier: start.oriented_earlier,
            rules: shared.rules.clone(),
            mode: Mode::parse(env("MARVIN_DESIGN_HOOKS").as_deref()),
            data_dir: data.0.clone(),
            session_id: session,
            advisor_model: Some(start.advisor_model.clone()).filter(|m| !m.is_empty()),
            governor: env("MARVIN_OUTPUT_GOVERNOR").is_none_or(|v| v.to_lowercase() != "off"),
            nested: shared.nested.clone(),
        });
        Arc::new(TurnHooks(Arc::new(Turn {
            shared,
            start: start.clone(),
            ctx: AsyncMutex::new(Held {
                ctx,
                hydrated: false,
            }),
            arrivals: Mutex::default(),
            heard: Mutex::default(),
            counts: Mutex::default(),
            loaded: Mutex::default(),
            ids,
            seeded_now,
            unread,
        })))
    }
}

/// Whether one of MARVIN's working rules is on in the turn's project.
fn rule_on(shared: &Shared, start: &TurnStart, id: &str) -> bool {
    let project = marvin_base::projects::slugify_work_dir(&start.work_dir);
    !shared.rules.gate(&project, id).off
}

fn skill_rules_on(shared: &Shared, start: &TurnStart) -> bool {
    ["builtin:skills-named", "builtin:skills-first"]
        .iter()
        .any(|id| rule_on(shared, start, id))
}

/// What the session's first message says, recorded once. The answer is what the
/// model is told about it in this turn.
fn read_brief(shared: &Shared, project: &str, session: &str, start: &TurnStart) -> Option<String> {
    let with = (
        skill_rules_on(shared, start),
        rule_on(shared, start, "builtin:plan-spine"),
    );
    if with == (false, false) {
        return None;
    }
    let meta = shared.metas.read_meta(project, session)?;
    let has = |key: &str| meta.get(key).is_some_and(|s| !s.is_null());
    if has("skills") || has("briefUnread") {
        return None;
    }
    let first_turn = shared
        .metas
        .0
        .session_file(project, session)
        .and_then(|file| marvin_sessions::listing::scan_session_summary(&file).ok())
        .is_some_and(|s| s.turn_count.as_deref() == Some("1"));
    if !first_turn {
        return None;
    }
    let work_dir = Path::new(&start.work_dir);
    let installed = |name: &str| {
        let mut out = false;
        shared.surroundings.with(&mut |settings| {
            out = marvin_settings::brief::installed(settings, project, work_dir, name);
        });
        out
    };
    let read = brief::first_message(&start.message, work_dir, &js::now_iso(), with, installed);
    let mut patch = Map::new();
    if let Some(skills) = &read.skills {
        patch.insert("skills".into(), skills.clone());
    }
    if let Some(unread) = read.unread {
        patch.insert("briefUnread".into(), unread);
    }
    if !patch.is_empty()
        && shared
            .metas
            .update_meta(project, session, Value::Object(patch))
        && let Some(skills) = &read.skills
    {
        let count = |k: &str| skills[k].as_array().map_or(0, Vec::len);
        telemetry::log(json!({"kind": "skills.seed", "turnId": start.turn,
            "count": count("required"), "first": count("first")}));
    }
    read.note
}

fn plan_state(shared: &Shared, ids: Option<&(String, String)>) -> Option<Value> {
    let (project, session) = ids?;
    marvin_notes::plans::state::read_plan_state(&shared.metas.0, project, session)
        .ok()
        .filter(|s| !s.is_null())
}

impl Turn {
    /// Runs one hook off the async threads, with the turn's counters and a
    /// fresh view of the settings.
    async fn on_hook<T: Send + 'static>(
        self: Arc<Self>,
        work: impl FnOnce(&Turn, &mut DesignCtx, &Ctx<'_>, &Handle) -> T + Send + 'static,
    ) -> Result<T, String> {
        let handle = Handle::current();
        let ran = tokio::task::spawn_blocking(move || {
            let mut held = self.ctx.blocking_lock();
            if !held.hydrated {
                held.hydrated = true;
                if let Some((project, session)) = &self.ids {
                    let run: Vec<String> = self
                        .shared
                        .metas
                        .read_meta(project, session)
                        .and_then(|m| serde_json::from_value(m.get("skillsRun")?.clone()).ok())
                        .unwrap_or_default();
                    handle.block_on(self.shared.marks.hydrate_skill_runs(&held.ctx, &run));
                }
            }
            held.ctx.loaded = *lock(&self.loaded);
            let mut work = Some(work);
            let mut out = None;
            self.shared.surroundings.with(&mut |settings| {
                if let Some(work) = work.take() {
                    out = Some(work(&self, &mut held.ctx, settings, &handle));
                    *lock(&self.counts) = GraphCounts {
                        graph_calls: held.ctx.graph_call_count.into(),
                        file_reads: held.ctx.file_reads.into(),
                        bash_reads: held.ctx.bash_reads.into(),
                    };
                }
            });
            out
        })
        .await;
        match ran {
            Ok(Some(out)) => Ok(out),
            Ok(None) => Err("its settings could not be read".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn apply(&self, ctx: &DesignCtx, effects: &[Effect]) {
        let ids = self.ids.as_ref().map(|(p, s)| (p.as_str(), s.as_str()));
        let work_dir = Path::new(&self.start.work_dir);
        marvin_hooks::apply(effects, &self.shared.metas, ids, work_dir, &ctx.rules);
        for effect in effects {
            match effect {
                Effect::Audit {
                    tool,
                    reason,
                    input,
                    tool_use_id,
                } => audit::append(work_dir, tool, reason, input, &ctx.turn_id, tool_use_id),
                Effect::Telemetry(fields) => telemetry::log(fields.clone()),
                _ => {}
            }
        }
    }

    fn pre(&self, ctx: &mut DesignCtx, settings: &Ctx<'_>, rt: &Handle, input: &Value) -> Value {
        match input["tool_name"].as_str() {
            Some("TodoWrite") => {
                if let Some(todos) = input["tool_input"].get("todos") {
                    lock(&self.heard).todos = Some(todos.clone());
                }
            }
            Some("AskUserQuestion") => lock(&self.heard).asked = true,
            _ => {}
        }
        let meta = self
            .ids
            .as_ref()
            .and_then(|(p, s)| self.shared.metas.read_meta(p, s));
        let seeded_open = plan_state(&self.shared, self.ids.as_ref())
            .filter(marvin_notes::plans::seed::has_seeded_plan)
            .map(|s| marvin_notes::plans::seed::seeded_open_steps(&s))
            .unwrap_or_default();
        let facts = SessionFacts {
            meta,
            seeded_open,
            settings,
        };
        let answer = rt.block_on(marvin_hooks::pre_tool_use(
            ctx,
            &self.shared.marks,
            &facts,
            input,
        ));
        self.apply(ctx, &answer.effects);
        answer.output
    }

    fn after_call(&self, ctx: &mut DesignCtx, rt: &Handle, input: &Value) {
        let effects = rt.block_on(marvin_hooks::after_call(ctx, &self.shared.marks, input));
        self.apply(ctx, &effects);
    }

    fn stop(&self, ctx: &mut DesignCtx, settings: &Ctx<'_>, input: &Value) -> Value {
        let heard = lock(&self.heard);
        let (todos, asked) = (heard.todos.clone(), heard.asked);
        drop(heard);
        let state = plan_state(&self.shared, self.ids.as_ref());
        let plan_open = match (&todos, &state) {
            (None, Some(state)) => marvin_hooks::open_plan_steps(state),
            _ => Vec::new(),
        };
        let seeded = state.as_ref().map(|state| {
            let applied = todos.as_ref().map(|t| {
                marvin_notes::plans::spine::apply_todos_to_spine(state, t, &js::now_iso()).state
            });
            let now = applied.as_ref().unwrap_or(state);
            (
                marvin_notes::plans::seed::seeded_open_steps(now),
                marvin_notes::plans::seed::seeded_step_count(state),
            )
        });
        let (seeded_open, seeded_count) = seeded.unwrap_or_default();
        static MACHINE: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(
            || {
                regex::Regex::new(
                r"^\[(scheduled wakeup|queued |[0-9]+ messages queued|Message from the MARVIN supervisor)",
            )
            .ok()
            },
        );
        let turn = TurnFacts {
            mutations: ctx.mutation_count,
            last_todos: todos,
            machine_turn: MACHINE
                .as_ref()
                .is_some_and(|re| re.is_match(&self.start.message)),
            plan_open_steps: plan_open,
            seeded_open,
            mode: self.start.mode.clone(),
            asked_user_question: asked,
            seeded_step_count: seeded_count as f64,
        };
        let edited: Vec<String> = ctx.edited_files.iter().cloned().collect();
        let work_dir = Path::new(&self.start.work_dir);
        let backlog = || -> Option<BacklogFacts> {
            let items = marvin_notes::backlog::list_backlog(work_dir, None);
            Some(marvin_hooks::backlog_close_candidates(
                &items,
                &self.start.session,
                &edited,
            ))
        };
        let skills = || {
            let (project, session) = self.ids.as_ref()?;
            profiles::close_facts(settings, &self.shared.metas, project, session, work_dir)
        };
        let answer = marvin_hooks::turn_close(
            ctx,
            &CloseFacts {
                last_message: input["last_assistant_message"].as_str().unwrap_or_default(),
                stop_hook_active: input["stop_hook_active"] == true,
                turn,
                backlog: Some(&backlog),
                skills: Some(&skills),
            },
        );
        self.apply(ctx, &answer.effects);
        answer.output
    }

    /// The plan projection (ADR-0116) and the workflow guard (ADR-0057).
    fn closed(
        &self,
        ctx: &DesignCtx,
        closing: &Closing,
        follow_up: Option<&Arc<dyn FollowUp>>,
        rt: &Handle,
    ) -> Closed {
        if let Some(summary) = marvin_hooks::turn_summary(ctx) {
            telemetry::log(summary);
        }
        let mut untagged = false;
        let mut state = plan_state(&self.shared, self.ids.as_ref());
        if let (Some(todos), Some(before), Some((project, session))) =
            (&closing.todos, &state, &self.ids)
        {
            let at = js::now_iso();
            let applied = marvin_notes::plans::spine::apply_todos_to_spine(before, todos, &at);
            untagged = applied.total_rows > 0
                && applied.tagged_rows == 0
                && !marvin_hooks::open_plan_steps(before).is_empty();
            telemetry::log(json!({
                "kind": "plan.spine.project",
                "turnId": self.start.turn,
                "joined": applied.joined,
                "changed": applied.changed,
                "distrusted": applied.distrusted,
                "taggedRows": applied.tagged_rows,
                "totalRows": applied.total_rows,
                "closed": marvin_notes::plans::spine::steps_closed_by_batch(todos).len(),
            }));
            if applied.joined {
                let _ = marvin_notes::plans::state::write_plan_state(
                    &self.shared.metas.0,
                    project,
                    session,
                    &applied.state,
                );
                state = Some(applied.state);
            }
        }
        let Some((project, session)) = &self.ids else {
            return Closed::default();
        };
        if !closing.ok || !marvin_sessions::ending::has_scope_met(&closing.final_text) {
            return Closed::default();
        }
        // The program ends a turn after 8 refusals in a row. What was refused
        // is not done because of it.
        if ctx.close_refused {
            telemetry::log(json!({"kind": "turn.close.forced", "turnId": self.start.turn}));
            return Closed {
                scope_rejected: true,
            };
        }
        let on = |id: &str| rule_on(&self.shared, &self.start, id);
        // Nothing asked for this claim and nothing checks it, so it says
        // nothing about the work (ADR-0158).
        if !on("builtin:scope-met") {
            return Closed {
                scope_rejected: true,
            };
        }
        let decisions = on("builtin:decisions");
        let unticked: Vec<String> = closing
            .edited_adrs
            .iter()
            .filter(|_| decisions)
            .filter(|path| {
                std::fs::read_to_string(path)
                    .is_ok_and(|t| marvin_hooks::scope_of_done_entirely_unticked(&t))
            })
            .filter_map(|path| Some(Path::new(path).file_name()?.to_string_lossy().into_owned()))
            .collect();
        let spine = state.as_ref().map(marvin_hooks::open_plan_steps);
        let batch = closing.todos.as_ref().map(marvin_hooks::open_todos);
        let mut open =
            marvin_hooks::merge_open_items(&spine.unwrap_or_default(), &batch.unwrap_or_default());
        let checklist = self
            .shared
            .metas
            .read_meta(project, session)
            .and_then(|m| m.get("checklist").cloned())
            .filter(Value::is_object);
        let no_plans = state
            .as_ref()
            .and_then(|s| s["plans"].as_array())
            .is_none_or(Vec::is_empty);
        if let Some(checklist) = checklist.filter(|_| no_plans && on("builtin:plan-spine")) {
            let (steps, plan) = (&checklist["steps"], checklist["planId"].as_str());
            let plan = plan.unwrap_or_default();
            open.push(format!(
                "(no plan spine) this tab's brief carried a {steps}-step checklist, seeded as {plan}, \
                 and the spine is gone — re-state the plan with TodoWrite ([1]…[{steps}]) and reconcile \
                 each step before claiming scope met"
            ));
        }
        let gap = WorkflowGap {
            open_todos: open,
            unticked_adrs: unticked,
            open_conditions: ctx.advisor_conditions.clone().unwrap_or_default(),
            untagged_close: untagged,
            own_consequences: follow_up
                .filter(|_| on("builtin:backlog-care"))
                .map(|f| rt.block_on(f.own_consequences(closing)))
                .unwrap_or_default(),
        };
        if !marvin_hooks::has_workflow_gap(&gap) {
            return Closed::default();
        }
        let (reason, prompt) = marvin_hooks::build_reconcile_prompt(&gap);
        let armed = follow_up.map_or_else(
            || Err("nothing can arm it".into()),
            |f| f.reconcile(&reason, &prompt),
        );
        let mut line = json!({
            "kind": "workflow.reconcile",
            "turnId": self.start.turn,
            "armed": armed.is_ok(),
            "openTodos": gap.open_todos.len(),
            "untickedAdrs": gap.unticked_adrs.len(),
            "ownConsequences": gap.own_consequences.len(),
            "untaggedClose": untagged,
        });
        match armed {
            Ok(id) => line["wakeupId"] = id.into(),
            Err(why) => line["skipped"] = why.into(),
        }
        telemetry::log(line);
        Closed {
            scope_rejected: true,
        }
    }
}

struct TurnHooks(Arc<Turn>);

fn on_event(
    turn: &Arc<Turn>,
    event: &'static str,
    work: fn(&Turn, &mut DesignCtx, &Ctx<'_>, &Handle, &Value) -> Value,
) -> HookCallback {
    let turn = turn.clone();
    hook(move |input, _| {
        let turn = turn.clone();
        let place = (input["hook_event_name"] == event).then(|| lock(&turn.arrivals).arrive());
        async move {
            let Some(mut place) = place else {
                return Ok(Value::Object(Map::new()));
            };
            place.turn().await;
            turn.on_hook(move |t, ctx, settings, rt| {
                // Held until the work ends, also when nobody waits for it.
                let _place = place;
                work(t, ctx, settings, rt, &input)
            })
            .await
        }
    })
}

impl TurnRules for TurnHooks {
    fn design(&self) -> HookCallback {
        on_event(&self.0, "PreToolUse", Turn::pre)
    }

    fn after_tool(&self) -> Vec<HookCallback> {
        let mut hooks = vec![on_event(&self.0, "PostToolUse", |t, ctx, _, rt, input| {
            let answer = rt.block_on(marvin_hooks::post_tool_use(ctx, input));
            t.apply(ctx, &answer.effects);
            t.after_call(ctx, rt, input);
            answer.output
        })];
        // The original registers four; this one does the work of all of them.
        hooks.resize_with(4, || hook(|_, _| async { Ok(Value::Object(Map::new())) }));
        hooks
    }

    fn after_failure(&self) -> Vec<HookCallback> {
        vec![on_event(
            &self.0,
            "PostToolUseFailure",
            |t, ctx, _, rt, input| {
                t.after_call(ctx, rt, input);
                marvin_hooks::tool_failed(ctx, input)
            },
        )]
    }

    fn stop(&self) -> Vec<HookCallback> {
        vec![on_event(&self.0, "Stop", |t, ctx, settings, _, input| {
            t.stop(ctx, settings, input)
        })]
    }

    fn rule_on(&self, id: &str) -> bool {
        rule_on(&self.0.shared, &self.0.start, id)
    }

    fn spine_reminder(&self) -> Option<String> {
        if !rule_on(&self.0.shared, &self.0.start, "builtin:plan-spine") {
            return None;
        }
        let state = plan_state(&self.0.shared, self.0.ids.as_ref())?;
        marvin_notes::plans::seed::seeded_spine_reminder(&state, self.0.seeded_now)
    }

    fn skills_reminder(&self) -> Option<String> {
        let owed = || {
            if !skill_rules_on(&self.0.shared, &self.0.start) {
                return None;
            }
            let (project, session) = self.0.ids.as_ref()?;
            let meta = self.0.shared.metas.read_meta(project, session)?;
            let work_dir = Path::new(&self.0.start.work_dir);
            let mut out = None;
            self.0.shared.surroundings.with(&mut |settings| {
                out = brief::reminder(settings, &meta, project, work_dir);
            });
            out
        };
        let told: Vec<String> = self.0.unread.clone().into_iter().chain(owed()).collect();
        (!told.is_empty()).then(|| told.join(" "))
    }

    fn oriented<'a>(&'a self, query: &'a str, answer: &'a str) -> BoxFuture<'a, ()> {
        let input = json!({"query": query});
        let answer = Value::from(answer);
        Box::pin(async move {
            let ran = self
                .0
                .clone()
                .on_hook(move |t, ctx, _, rt| {
                    let marks = &t.shared.marks;
                    let effects = rt.block_on(marvin_hooks::record_allowed_tool(
                        ctx, marks, ORIENTING, &input,
                    ));
                    // The files it names are places the graph pointed to.
                    marvin_hooks::note_graph_answer(ctx, ORIENTING, &answer);
                    t.apply(ctx, &effects);
                })
                .await;
            if let Err(e) = ran {
                telemetry::warn(&format!(
                    "[marvin] the orientation query was not counted: {e}"
                ));
            }
        })
    }

    fn loaded(&self, init: &Value) {
        *lock(&self.0.loaded) = Loaded::read(init);
    }

    fn graph_counts(&self) -> GraphCounts {
        *lock(&self.0.counts)
    }

    fn compacted(&self) {
        let start = &self.0.start;
        let key = Some(&start.session).filter(|s| !s.is_empty());
        self.0.shared.nested.reset(key.unwrap_or(&start.turn));
    }

    fn close(
        &self,
        closing: Closing,
        follow_up: Option<Arc<dyn FollowUp>>,
    ) -> BoxFuture<'_, Closed> {
        Box::pin(async move {
            let ran = self
                .0
                .clone()
                .on_hook(move |t, ctx, _, rt| t.closed(ctx, &closing, follow_up.as_ref(), rt))
                .await;
            ran.unwrap_or_else(|e| {
                // An unchecked claim of done is not one.
                telemetry::warn(&format!("[marvin] the close guard failed: {e}"));
                Closed {
                    scope_rejected: true,
                }
            })
        })
    }
}
