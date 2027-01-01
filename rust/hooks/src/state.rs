//! What a turn counts, what outlives it, what comes in and what goes out.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use indexmap::IndexSet;
use marvin_base::projects::slugify_work_dir;
use marvin_practice::{BuiltinGate, Rules, Spoken};
use marvin_settings::Ctx;
use marvin_settings::brief::Sessions;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

use crate::brake::Loaded;
use crate::git;
use crate::nested::Nested;
use crate::reminders::Reminders;
use crate::reviewed::Before;
use crate::turn_close::CloseState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Enforce,
    Measure,
    Off,
}

impl Mode {
    /// The value of `MARVIN_DESIGN_HOOKS`.
    pub fn parse(value: Option<&str>) -> Mode {
        let value = value.map(|v| marvin_base::js::trim(v).to_lowercase());
        match value.as_deref() {
            Some("off") => Mode::Off,
            Some("measure") => Mode::Measure,
            _ => Mode::Enforce,
        }
    }
}

/// What a turn is, fixed at its start.
pub struct TurnSetup {
    pub turn_id: String,
    /// The project root.
    pub cwd: String,
    /// Where the session's tools run; the project root for a shared tab.
    pub session_cwd: String,
    /// Project and session ids, when the session has a plan spine.
    pub spine_session: Option<(String, String)>,
    pub oriented_earlier: bool,
    pub rules: Arc<Rules>,
    pub mode: Mode,
    /// MARVIN's data folder.
    pub data_dir: PathBuf,
    /// The MARVIN session id, when the turn belongs to one.
    pub session_id: Option<String>,
    pub advisor_model: Option<String>,
    /// `MARVIN_OUTPUT_GOVERNOR` is not `off`.
    pub governor: bool,
    pub nested: Arc<Nested>,
}

/// The counters of one turn.
pub struct DesignCtx {
    pub turn_id: String,
    pub cwd: String,
    pub session_cwd: String,
    pub spine_session: Option<(String, String)>,
    pub rules: Arc<Rules>,
    pub mode: Mode,
    /// How long the hook waits for everything it reads about one commit.
    pub commit_deadline: Duration,
    pub(crate) data_dir: PathBuf,
    pub(crate) session_id: Option<String>,
    pub(crate) advisor_model: Option<String>,
    pub(crate) governor: bool,
    pub(crate) nested: Arc<Nested>,
    pub has_graph: bool,
    pub oriented_earlier: bool,
    pub graph_call_count: u32,
    pub change_impact_call_count: u32,
    pub advisor_call_count: u32,
    pub advisor_verdict: Option<String>,
    pub advisor_conditions: Option<Vec<String>>,
    pub source_files_read: u32,
    pub graphify_hook_fired: bool,
    pub graphify_denies: u32,
    pub advisor_adr_denies: u32,
    pub advisor_reject_deny_fired: bool,
    pub advisor_reconsult_deny_fired: bool,
    pub advisor_hook_fired_for_paths: HashSet<String>,
    pub seen_source_files: HashSet<String>,
    pub novel_files_since_graph: u32,
    pub charged_files: HashSet<String>,
    pub drift_charges: u32,
    pub drift_refunds: u32,
    pub graphify_nudge_count: u32,
    pub graphify_nudge_total: u32,
    pub graph_drift_deny_fired: bool,
    pub edited_files: IndexSet<String>,
    pub(crate) pr_review_denies: u32,
    pub(crate) security_audit_denies: u32,
    pub(crate) ship_impact_denies: u32,
    pub(crate) numbered_denies: u32,
    pub spoken: Spoken,
    pub pending_practice_nudge: Option<String>,
    /// What the turn's program has loaded, once it said so.
    pub loaded: Loaded,
    /// Whether the last end of this turn was refused. A turn that ended all the
    /// same was ended by its program, which overrides a check after 8 refusals
    /// in a row.
    pub close_refused: bool,
    /// The rules a call went by this turn because they could not be met.
    pub(crate) let_go: HashSet<String>,
    /// What the next allowed call is told about them.
    pub(crate) notes: Vec<String>,
    pub mutation_count: u32,
    pub(crate) failed_bash: HashMap<String, u32>,
    pub(crate) retry_nudged: HashSet<String>,
    pub(crate) search_stdin_denies: u32,
    /// Files the graph's answers named, in the order they came.
    pub graph_pointers: IndexSet<String>,
    pub(crate) created_files: HashSet<String>,
    pub file_reads: u32,
    pub bash_reads: u32,
    pub(crate) graph_pointer_denies: u32,
    pub(crate) plan_spine_denies: u32,
    pub(crate) close: CloseState,
    pub(crate) reminders: Reminders,
    /// The checkout before each shell call that has not ended yet.
    pub(crate) shell_calls: HashMap<String, Before>,
}

impl DesignCtx {
    /// How one of MARVIN's working rules works in this project, now.
    pub(crate) fn gate(&self, id: &str) -> BuiltinGate {
        self.rules.gate(&slugify_work_dir(&self.cwd), id)
    }

    /// The same for one call. A subagent may have no way to meet a rule, so for
    /// it no rule stops every time.
    pub(crate) fn gate_for(&self, id: &str, agent: bool) -> BuiltinGate {
        let mut gate = self.gate(id);
        if agent && gate.always() {
            gate.brake = None;
        }
        gate
    }

    pub fn new(setup: TurnSetup) -> DesignCtx {
        let has_graph = std::path::Path::new(&setup.cwd)
            .join("graphify-out/graph.json")
            .exists();
        DesignCtx {
            turn_id: setup.turn_id,
            cwd: setup.cwd,
            session_cwd: setup.session_cwd,
            spine_session: setup.spine_session,
            rules: setup.rules,
            mode: setup.mode,
            commit_deadline: crate::commit::DEADLINE,
            data_dir: setup.data_dir,
            session_id: setup.session_id,
            advisor_model: setup.advisor_model,
            governor: setup.governor,
            nested: setup.nested,
            has_graph,
            oriented_earlier: setup.oriented_earlier,
            graph_call_count: 0,
            change_impact_call_count: 0,
            advisor_call_count: 0,
            advisor_verdict: None,
            advisor_conditions: None,
            source_files_read: 0,
            graphify_hook_fired: false,
            graphify_denies: 0,
            advisor_adr_denies: 0,
            advisor_reject_deny_fired: false,
            advisor_reconsult_deny_fired: false,
            advisor_hook_fired_for_paths: HashSet::new(),
            seen_source_files: HashSet::new(),
            novel_files_since_graph: 0,
            charged_files: HashSet::new(),
            drift_charges: 0,
            drift_refunds: 0,
            graphify_nudge_count: 0,
            graphify_nudge_total: 0,
            graph_drift_deny_fired: false,
            edited_files: IndexSet::new(),
            pr_review_denies: 0,
            security_audit_denies: 0,
            ship_impact_denies: 0,
            numbered_denies: 0,
            spoken: Spoken::default(),
            pending_practice_nudge: None,
            loaded: Loaded::default(),
            close_refused: false,
            let_go: HashSet::new(),
            notes: Vec::new(),
            mutation_count: 0,
            failed_bash: HashMap::new(),
            retry_nudged: HashSet::new(),
            search_stdin_denies: 0,
            graph_pointers: IndexSet::new(),
            created_files: HashSet::new(),
            file_reads: 0,
            bash_reads: 0,
            graph_pointer_denies: 0,
            plan_spine_denies: 0,
            close: CloseState::default(),
            reminders: Reminders::default(),
            shell_calls: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    pub seq: u64,
    pub turn: u64,
}

/// What one checkout has seen: which skills ran and when it last committed.
#[derive(Default)]
pub(crate) struct Tree {
    pub pr_review: Option<Mark>,
    pub security_audit: Option<Mark>,
    pub ran: HashMap<String, Mark>,
    pub last_commit: Option<Mark>,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct SpineCommits {
    pub commits: u32,
    pub todo_since_commit: bool,
}

/// What outlives a turn: review and commit marks, the git cap and the graph
/// caches. One per engine.
pub struct Marks {
    trees: Mutex<HashMap<String, Arc<AsyncMutex<Tree>>>>,
    spine: Mutex<HashMap<String, SpineCommits>>,
    /// Session and document: it was told how to read a part of it.
    documents: Mutex<HashSet<(String, String)>>,
    clock: AtomicU64,
    pub(crate) git: Semaphore,
    pub(crate) areas: marvin_graph::areas::Cache,
    pub(crate) graphs: marvin_graph::read::Memo,
}

impl Default for Marks {
    fn default() -> Self {
        Marks {
            trees: Mutex::default(),
            spine: Mutex::default(),
            documents: Mutex::default(),
            clock: AtomicU64::new(0),
            git: Semaphore::new(git::PARALLEL),
            areas: Default::default(),
            graphs: Default::default(),
        }
    }
}

/// A turn id as a mark keeps it.
pub(crate) fn turn_key(turn_id: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut h = DefaultHasher::new();
    turn_id.hash(&mut h);
    h.finish()
}

impl Marks {
    /// The lock of one checkout. Held over a whole call, so that a read of the
    /// marks and the write that follows it are one step.
    pub(crate) fn tree(&self, session_cwd: &str) -> Arc<AsyncMutex<Tree>> {
        let mut trees = self.trees.lock().unwrap_or_else(PoisonError::into_inner);
        trees.entry(session_cwd.to_string()).or_default().clone()
    }

    pub(crate) fn mark(&self, turn_id: &str) -> Mark {
        Mark {
            seq: self.clock.fetch_add(1, Ordering::Relaxed) + 1,
            turn: turn_key(turn_id),
        }
    }

    pub(crate) fn spine<R>(
        &self,
        session: &(String, String),
        work: impl FnOnce(&mut SpineCommits) -> R,
    ) -> R {
        let mut spine = self.spine.lock().unwrap_or_else(PoisonError::into_inner);
        work(
            spine
                .entry(format!("{}/{}", session.0, session.1))
                .or_default(),
        )
    }

    /// Whether this session has not been told about the document yet.
    pub(crate) fn first_note(&self, session: &str, file: &str) -> bool {
        let mut told = self
            .documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if told.len() > 10_000 {
            told.clear();
        }
        told.insert((session.to_string(), file.to_string()))
    }

    /// A rewind of the conversation forgets the skills its checkout ran.
    pub fn forget_skill_runs(&self, session_cwd: &str) {
        let mut trees = self.trees.lock().unwrap_or_else(PoisonError::into_inner);
        trees.remove(session_cwd);
    }

    /// The skills a session's earlier turns ran, after a restart. The two
    /// reviews are not restored: they must run again.
    pub async fn hydrate_skill_runs(&self, ctx: &DesignCtx, names: &[String]) {
        let tree = self.tree(&ctx.session_cwd);
        let mut tree = tree.lock().await;
        for raw in names {
            let name = marvin_settings::brief::normalise_skill_name(raw);
            if name.is_empty() || name == "pr-review" || name == "security-audit" {
                continue;
            }
            tree.ran
                .entry(name)
                .or_insert_with(|| self.mark(&ctx.turn_id));
        }
    }
}

/// What the runner knows about the session when a hook fires.
pub struct SessionFacts<'a> {
    /// The session's meta, read before this call.
    pub meta: Option<Value>,
    /// The open steps of the plan seeded from the brief; empty when the plan was
    /// not seeded.
    pub seeded_open: Vec<String>,
    pub settings: &'a Ctx<'a>,
}

/// The meta of one call. Writes leave as effects.
pub(crate) struct Snapshot<'a>(pub &'a Option<Value>);

impl Sessions for Snapshot<'_> {
    fn read_meta(&self, _: &str, _: &str) -> Option<Value> {
        self.0.clone()
    }
    fn update_meta(&self, _: &str, _: &str, _: Value) -> bool {
        false
    }
}

/// What a hook wants done, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A skill ran: record it on the session meta.
    SkillRan(String),
    /// A change inside the checkout at this time.
    EditedAt(String),
    /// Files changed, relative to the checkout.
    EditedPaths(Vec<String>),
    /// Reviews that a commit needed and did not get, while the user's rules
    /// do not stop it.
    Unreviewed(Vec<String>),
    /// A review ran, or the commit it was asked for was made: the work up to
    /// this commit is reviewed.
    Reviewed {
        skill: String,
        commit: String,
    },
    /// Files a commit seals: only those not yet known.
    CommittedPaths(Vec<String>),
    /// `skills-first` refused a call.
    SkillsFirstBlock,
    /// A skill profile refused a call.
    ProfileBlock,
    /// A scope-met close was refused for a skill profile.
    ProfileCloseBlock,
    /// A scope-met close was refused for a named skill.
    SkillBlock,
    /// `Skill not used:` lines for skills only the user may waive.
    WaiverRequests(Vec<(String, String)>),
    RuleFired {
        id: String,
        bypass: bool,
    },
    /// A line for the project's auto-audit.
    Audit {
        tool: String,
        reason: String,
        input: Value,
        tool_use_id: String,
    },
    /// A telemetry record, without its time.
    Telemetry(Value),
}

/// A hook's output and what goes with it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreAnswer {
    pub output: Value,
    pub effects: Vec<Effect>,
}
