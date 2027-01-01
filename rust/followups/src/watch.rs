//! `session-watch.ts`: the project's tabs, one row each.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::git::{index_entries, read_git_head, ref_commit};
use marvin_base::paths::{is_safe_id, is_safe_project_dir};
use marvin_base::projects::slugify_work_dir;
use marvin_base::{fsx, js, json};
use marvin_files::reply::Reply;
use marvin_files::routes::Query;
use marvin_sessions::jsonx;
use marvin_sessions::listing;
use marvin_sessions::meta::{self, CLOSED_META_SKIP_MS, ListOptions, Meta, MetaCache};
use marvin_sessions::wait_stretch::read_wait_stretch;
use marvin_sessions::watch as facts;
use marvin_trees::Trees;
use marvin_trees::worktrees::{Record, is_session, list_worktrees};
use marvin_turns::engine::Engine;
use marvin_turns::registry::LiveTurn;
use serde_json::{Map, Value, json};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::Followups;
use crate::memo::Memo;
use crate::routes::param;
use crate::{lock, warn};

const RECENT_WINDOW_MS: i64 = 7 * 24 * 3600 * 1000;
const MAX_ROWS: usize = 50;
const RECONCILE_MEMO_MS: i64 = 10_000;
const GIT_FACT_MS: i64 = 5_000;
/// How long the route waits for git. What it has not said by then is named in
/// the row's `notKnownYet`.
const ROUTE_WITHIN: Duration = Duration::from_millis(800);
/// What an answer already in the memo needs, once the time is up.
const LAST_LOOK: Duration = Duration::from_millis(20);
const PAIRED_VERBS: [&str; 2] = ["answer", "confirm"];

/// One tab's tree as last reconciled, and what it was reconciled from.
#[derive(Clone)]
struct KeptRow {
    at: i64,
    sig: String,
    row: Record,
}

#[derive(Default)]
pub(crate) struct WatchMemos {
    reconcile: Memo<Vec<Record>>,
    trees: Arc<Mutex<HashMap<String, KeptRow>>>,
    behind: Memo<Option<u64>>,
    diff: Memo<Option<Value>>,
}

fn text(record: &Record, key: &str) -> String {
    record
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn tree_signature(cwd: &str) -> String {
    match read_git_head(Path::new(cwd)) {
        Some(head) => format!(
            "{}|{}|{}",
            head.branch.as_deref().unwrap_or("null"),
            head.commit,
            index_entries(&head.git_dir)
        ),
        None => "?".into(),
    }
}

async fn git(trees: &Trees, cwd: &str, args: &[&str]) -> Option<String> {
    let out = trees.git().read(cwd, args).await.ok()?;
    Some(js::trim(&out).to_string())
}

/// `work`, or None once `deadline` passes; it runs on and fills its memo.
async fn within<T: Send + 'static>(
    deadline: Option<Instant>,
    work: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    let task = tokio::spawn(work);
    match deadline {
        Some(at) => tokio::time::timeout_at(at.max(Instant::now() + LAST_LOOK), task)
            .await
            .ok()?
            .ok(),
        None => task.await.ok(),
    }
}

/// None when git gave no answer, which is never kept or shown as 0.
async fn count_behind(trees: &Trees, work_dir: &str, branch: &str) -> Option<u64> {
    let range = format!("{branch}..HEAD");
    let out = git(trees, work_dir, &["rev-list", "--count", &range]).await?;
    Some(out.parse().unwrap_or(0))
}

async fn current_branch(trees: &Trees, cwd: &str) -> Option<String> {
    match read_git_head(Path::new(cwd)) {
        Some(head) => head.branch,
        None => git(trees, cwd, &["symbolic-ref", "--short", "-q", "HEAD"])
            .await
            .filter(|b| !b.is_empty()),
    }
}

async fn compute_diff(
    trees: Trees,
    cwd: String,
    base: Option<String>,
    computed_at: i64,
) -> Option<Value> {
    if !Path::new(&cwd).exists() {
        return None;
    }
    let against = base.as_deref().unwrap_or("HEAD");
    let numstat = git(&trees, &cwd, &["diff", "--numstat", against]).await?;
    let (added, removed, files) = facts::parse_numstat(&numstat);
    let untracked = git(
        &trees,
        &cwd,
        &["ls-files", "--others", "--exclude-standard"],
    )
    .await?
    .split('\n')
    .filter(|l| !l.is_empty())
    .count();
    Some(json!({
        "added": added,
        "removed": removed,
        "files": files,
        "untracked": untracked,
        "vs": if base.is_some() { "base" } else { "HEAD" },
        "computedAt": js::iso(computed_at),
    }))
}

/// A watch row's pending card: the open shadow proposal for it, blind until
/// revealed.
pub fn proposal_view(entries: &[Value], tool_use: &str) -> (Value, bool) {
    let is = |e: &Value, key: &str, want: &str| e.get(key).and_then(Value::as_str) == Some(want);
    let found = entries.iter().rev().find(|e| {
        is(e, "kind", "verb")
            && is(e, "decision", "propose")
            && e.get("verb")
                .and_then(Value::as_str)
                .is_some_and(|v| PAIRED_VERBS.contains(&v))
            && is(e, "toolUseId", tool_use)
            && e.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
    });
    let none = (Value::Null, false);
    let Some(proposal) = found else { return none };
    let id = proposal["id"].as_str().unwrap_or_default();
    if entries
        .iter()
        .any(|e| is(e, "kind", "pairing") && is(e, "proposalId", id))
    {
        return none;
    }
    let revealed = entries
        .iter()
        .any(|e| is(e, "kind", "reveal") && is(e, "proposalId", id));
    let answer = proposal.get("answer").filter(|a| json::truthy(Some(a)));
    let action = if is(proposal, "verb", "confirm") {
        answer
            .and_then(|a| a.get(0))
            .filter(|a| !a.is_null())
            .cloned()
            .unwrap_or_else(|| "allow".into())
    } else {
        "answer".into()
    };
    let mut out = Map::new();
    out.insert("ledgerId".into(), id.into());
    out.insert("actionId".into(), action);
    let mut grounds = json!([]);
    if revealed {
        if let Some(answer) = answer {
            out.insert("answer".into(), answer.clone());
        }
        if let Some(other) = proposal.get("other").filter(|o| o.is_object()) {
            out.insert("other".into(), other.clone());
        }
        if let Some(found) = proposal.get("grounds").filter(|g| !g.is_null()) {
            grounds = found.clone();
        }
    }
    out.insert("grounds".into(), grounds);
    (Value::Object(out), revealed)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn watch_skills(meta: Option<&Meta>, work_dir: &str) -> Value {
    let dir = Path::new(work_dir);
    let brief = meta
        .and_then(|m| m.get("skills"))
        .filter(|s| !strings(s.get("required")).is_empty());
    let profiles =
        meta.and_then(|m| marvin_settings::profiles::watch(&Value::Object(m.clone()), dir));
    if brief.is_none() && profiles.is_none() {
        return Value::Null;
    }
    let strict = marvin_settings::brief::read_project_strict(dir).0;
    let mut out = match brief {
        Some(brief) => facts::skill_progress(
            &strings(brief.get("required")),
            &strings(meta.and_then(|m| m.get("skillsRun"))),
            &strings(brief.get("first")),
            strict,
        ),
        None => facts::skill_progress(&[], &[], &[], strict),
    };
    if let Some(profiles) = profiles {
        out["profiles"] = profiles["profiles"].clone();
        out["waiverRequests"] = profiles["waiverRequests"].clone();
    }
    out
}

/// What every row of one answer shares.
struct Shared {
    project: String,
    work_dir: String,
    sessions: Vec<String>,
    fresh: bool,
    /// None: every fact is waited for.
    deadline: Option<Instant>,
    now: i64,
    metas: HashMap<String, Meta>,
    live: HashMap<String, Arc<LiveTurn>>,
    costs: HashMap<String, (u64, f64)>,
    delegation: Value,
    ledger: Vec<Value>,
    last_acts: HashMap<String, String>,
    escalations: HashMap<String, usize>,
    wakeups: HashMap<String, Vec<marvin_turns::host::WakeupRecord>>,
}

impl Followups {
    /// `GET /api/sessions/watch`.
    pub async fn watch_get(self: &Arc<Self>, query: &Query) -> Reply {
        let Some(project) = param(query, "projectId") else {
            return Reply::error(400, "projectId is required");
        };
        let work_dir = match self.work_dir(&project) {
            Ok(dir) => dir,
            Err(reply) => return *reply,
        };
        let ids: Vec<String> = query
            .get("ids")
            .unwrap_or_default()
            .split(',')
            .map(|s| js::trim(s).to_string())
            .filter(|s| meta::matches_safe_id(s))
            .take(MAX_ROWS)
            .collect();
        let fresh = query.get("fresh") == Some("1");
        let Some(engine) = self.engine() else {
            return Reply::thrown();
        };
        match self
            .watch_rows(&engine, &project, &work_dir, ids, fresh, Some(ROUTE_WITHIN))
            .await
        {
            Ok(rows) => Reply::ok(&json!({
                "projectId": project,
                "rows": rows,
                "generatedAt": js::iso(self.clock.now_ms()),
                "sidecarStartedAt": js::iso(self.started_at),
            }))
            .header("cache-control", "no-store"),
            Err(why) => {
                warn(&format!("[session-watch] {why}"));
                Reply::thrown()
            }
        }
    }

    /// The session trees of a project, reconciled at most so often.
    async fn session_trees(&self, work_dir: &str, now: i64) -> Vec<Record> {
        let trees = self.trees.clone();
        let kept = self.watch_memos.trees.clone();
        let engine = self.engine();
        let dir = work_dir.to_string();
        self.watch_memos.diff.prune();
        self.watch_memos.behind.prune();
        self.watch_memos
            .reconcile
            .get(
                work_dir,
                "",
                now,
                |at| now - at >= RECONCILE_MEMO_MS,
                async move { reconciled(trees, kept, engine, dir, now).await },
            )
            .await
    }

    fn session_trees_within(
        self: &Arc<Self>,
        work_dir: &str,
        now: i64,
        deadline: Option<Instant>,
    ) -> impl Future<Output = Option<Vec<Record>>> + Send + 'static {
        let (this, dir) = (self.clone(), work_dir.to_string());
        within(deadline, async move { this.session_trees(&dir, now).await })
    }

    /// None: git had not said by the deadline. `fresh` ignores it.
    async fn worktree_info(self: &Arc<Self>, shared: &Shared, session: &str) -> Option<Value> {
        let (work_dir, now) = (shared.work_dir.as_str(), shared.now);
        let fresh = shared.fresh && shared.sessions.iter().any(|s| s == session);
        let found = if fresh {
            self.trees.reconcile_session(work_dir, session, now).await
        } else {
            self.session_trees_within(work_dir, now, shared.deadline)
                .await?
                .into_iter()
                .find(|w| w.get("sessionId").and_then(Value::as_str) == Some(session))
        };
        let Some(w) = found else {
            return Some(Value::Null);
        };
        let branch = text(&w, "branch");
        let behind = if fresh {
            count_behind(&self.trees, work_dir, &branch).await
        } else {
            let main = read_git_head(Path::new(work_dir));
            let at = main.as_ref().map_or(String::new(), |m| {
                format!(
                    "{} {}",
                    m.commit,
                    ref_commit(&m.common_dir, &format!("refs/heads/{branch}"))
                )
            });
            let known = main.is_some();
            let (this, dir, name) = (self.clone(), work_dir.to_string(), branch.clone());
            let key = format!("{work_dir}\0{branch}\0{at}");
            within(shared.deadline, async move {
                let trees = this.trees.clone();
                let count = this
                    .watch_memos
                    .behind
                    .get(
                        &key,
                        "",
                        now,
                        |at| !known && now - at >= GIT_FACT_MS,
                        async move { count_behind(&trees, &dir, &name).await },
                    )
                    .await;
                if count.is_none() {
                    this.watch_memos.behind.forget(&key);
                }
                count
            })
            .await
            .flatten()
        };
        let target = if fresh {
            git(
                &self.trees,
                work_dir,
                &["symbolic-ref", "--short", "-q", "HEAD"],
            )
            .await
            .filter(|b| !b.is_empty())
        } else {
            let (trees, dir) = (self.trees.clone(), work_dir.to_string());
            within(shared.deadline, async move {
                current_branch(&trees, &dir).await
            })
            .await
            .flatten()
        };
        let mut out = Map::new();
        for key in ["slug", "branch", "state", "commits", "dirty", "base"] {
            if let Some(v) = w.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
        if let Some(behind) = behind {
            out.insert("behind".into(), behind.into());
        }
        out.insert("closed".into(), json::truthy(w.get("finishedAt")).into());
        out.insert("target".into(), target.map_or(Value::Null, Value::from));
        if json::truthy(w.get("mergedInto")) {
            out.insert("mergedInto".into(), w["mergedInto"].clone());
        }
        if let Some(note) = w.get("mergeNote") {
            out.insert("mergeNote".into(), note.clone());
        }
        Some(Value::Object(out))
    }

    async fn diff(
        &self,
        cwd: &str,
        base: Option<String>,
        now: i64,
        written_at: i64,
    ) -> Option<Value> {
        let key = format!("{cwd}\0{}", base.as_deref().unwrap_or("HEAD"));
        let sig = tree_signature(cwd);
        let (trees, dir) = (self.trees.clone(), cwd.to_string());
        self.watch_memos
            .diff
            .get(
                &key,
                &sig,
                now,
                |at| facts::out_of_date(at, now, written_at),
                compute_diff(trees, dir, base, now),
            )
            .await
    }

    /// The diff by the deadline, else the last one there was, else None.
    async fn diff_within(
        self: &Arc<Self>,
        cwd: &str,
        base: Option<String>,
        now: i64,
        written_at: i64,
        deadline: Option<Instant>,
    ) -> Option<Option<Value>> {
        let key = format!("{cwd}\0{}", base.as_deref().unwrap_or("HEAD"));
        let (this, dir) = (self.clone(), cwd.to_string());
        let found = within(deadline, async move {
            this.diff(&dir, base, now, written_at).await
        })
        .await;
        found.or_else(|| self.watch_memos.diff.peek(&key))
    }

    /// The rows themselves. One answer at a time per project folder. With
    /// `limit`, it does not wait longer for git.
    pub async fn watch_rows(
        self: &Arc<Self>,
        engine: &Arc<Engine>,
        project: &str,
        work_dir: &str,
        session_ids: Vec<String>,
        fresh: bool,
        limit: Option<Duration>,
    ) -> Result<Vec<Value>, String> {
        // Set here: a request queued behind another does not start over.
        let deadline = limit.map(|d| Instant::now() + d);
        // A request that waits for git never holds up one that does not.
        let bounded = deadline.is_some();
        let _held = engine
            .locks
            .hold(&format!("watch:{bounded}:{work_dir}"))
            .await;
        let now = self.clock.now_ms();
        let live: HashMap<String, Arc<LiveTurn>> = engine
            .turns
            .live_in(project)
            .into_iter()
            .map(|t| (t.session.clone(), t))
            .collect();
        let live_order: Vec<String> = engine
            .turns
            .live_in(project)
            .iter()
            .map(|t| t.session.clone())
            .collect();
        // Until git answers, the states the last reconcile stored say which to list.
        let ready: Vec<String> = self
            .session_trees_within(work_dir, now, deadline)
            .await
            .unwrap_or_else(|| {
                let mut stored = list_worktrees(work_dir);
                stored.retain(is_session);
                stored
            })
            .iter()
            .filter(|w| w.get("state").and_then(Value::as_str) == Some("ready"))
            .filter_map(|w| w.get("sessionId").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let include: HashSet<String> = session_ids
            .iter()
            .chain(&live_order)
            .chain(&ready)
            .cloned()
            .collect();
        let options = ListOptions {
            skip_closed_older_than_ms: Some(CLOSED_META_SKIP_MS),
            include,
        };
        let listed = MetaCache
            .list(&self.data, project, &options, now)
            .map_err(|e| e.to_string())?;
        let costs = engine
            .cost
            .session_totals(&self.data, project)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(id, turns, cost)| (id, (turns, cost)))
            .collect();

        let mut ids: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let mut push = |ids: &mut Vec<String>, id: &str| {
            if seen.insert(id.to_string()) {
                ids.push(id.to_string());
            }
        };
        for id in session_ids.iter().chain(&live_order) {
            push(&mut ids, id);
        }
        let mut recent: Vec<(&str, &str)> = listed
            .iter()
            .filter(|m| {
                let updated = m.get("updatedAt").and_then(Value::as_str);
                !json::truthy(m.get("closedAt"))
                    && updated
                        .and_then(js::date_parse)
                        .is_some_and(|at| now - at < RECENT_WINDOW_MS)
            })
            .filter_map(|m| {
                Some((
                    m.get("updatedAt")?.as_str()?,
                    m.get("marvinSessionId")?.as_str()?,
                ))
            })
            .collect();
        recent.sort_by(|a, b| js::locale_compare(b.0, a.0));
        for (_, id) in recent
            .into_iter()
            .chain(ready.iter().map(|r| ("", r.as_str())))
        {
            if ids.len() >= MAX_ROWS {
                break;
            }
            push(&mut ids, id);
        }
        ids.truncate(MAX_ROWS);

        let state = self.supervisor.get(project);
        let ledger = if state["mode"] == "off" {
            Vec::new()
        } else {
            self.ledger.read(project, None, None)
        };
        let mut last_acts = HashMap::new();
        for e in &ledger {
            if e["kind"] == "verb"
                && e["decision"] == "act"
                && let (Some(tab), Some(at)) = (e["tab"].as_str(), e["at"].as_str())
                && !tab.is_empty()
            {
                last_acts.insert(tab.to_string(), at.to_string());
            }
        }
        let mut wakeups: HashMap<String, Vec<_>> = HashMap::new();
        for w in self.wakeups.list(Some(project), None) {
            if w.text("author") == Some("supervisor") {
                continue;
            }
            let session = w.text("marvinSessionId").unwrap_or_default().to_string();
            wakeups.entry(session).or_default().push(w);
        }
        let metas = listed
            .into_iter()
            .filter_map(|m| {
                let id = m.get("marvinSessionId")?.as_str()?.to_string();
                Some((id, m))
            })
            .collect();
        let shared = Arc::new(Shared {
            project: project.to_string(),
            work_dir: work_dir.to_string(),
            sessions: session_ids,
            fresh,
            deadline,
            now,
            metas,
            live,
            costs,
            delegation: state["delegation"].clone(),
            ledger,
            last_acts,
            escalations: self.open_escalations(project),
            wakeups,
        });

        let mut building = JoinSet::new();
        for (at, id) in ids.into_iter().enumerate() {
            let (this, engine, shared) = (self.clone(), engine.clone(), shared.clone());
            building.spawn(async move { (at, this.row(&engine, &shared, id).await) });
        }
        let mut rows = Vec::new();
        while let Some(done) = building.join_next().await {
            let (at, row) = done.map_err(|e| e.to_string())?;
            rows.push((at, row?));
        }
        rows.sort_by_key(|(at, _)| *at);
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    }

    /// The open items of the supervisor's inbox, per tab. The last line of an
    /// item is what it is.
    fn open_escalations(&self, project: &str) -> HashMap<String, usize> {
        let mut out = HashMap::new();
        if !is_safe_project_dir(project) {
            return out;
        }
        let Some(path) = self
            .ledger
            .path(project)
            .and_then(|p| Some(p.parent()?.join("inbox.jsonl")))
        else {
            return out;
        };
        let Ok(body) = fsx::read_text(&path) else {
            return out;
        };
        let mut items: HashMap<String, Value> = HashMap::new();
        for line in body.split('\n') {
            let Some(item) = json::parse(line).and_then(|v| v.get("item").cloned()) else {
                continue;
            };
            if let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) {
                items.insert(id.to_string(), item.clone());
            }
        }
        for item in items.values().filter(|i| i["state"] == "open") {
            if let Some(session) = item["sessionId"].as_str().filter(|s| !s.is_empty()) {
                *out.entry(session.to_string()).or_insert(0) += 1;
            }
        }
        out
    }

    async fn row(
        self: &Arc<Self>,
        engine: &Arc<Engine>,
        shared: &Shared,
        id: String,
    ) -> Result<Value, String> {
        let (project, now) = (shared.project.as_str(), shared.now);
        let meta = match shared.metas.get(&id) {
            Some(meta) => Some(meta.clone()),
            None if is_safe_id(&id) => {
                meta::read_session_meta(&self.data, project, &id).map_err(|e| e.to_string())?
            }
            None => None,
        };
        let meta = meta.as_ref();
        let turn = shared.live.get(&id);
        let pending: Vec<Value> = turn.map_or_else(Vec::new, |turn| {
            engine
                .confirms
                .open(&turn.turn)
                .iter()
                .map(|card| {
                    let mut out = engine.card_row(card);
                    out["userOnly"] = engine
                        .is_user_only_confirm(&card.turn, &card.tool_use)
                        .into();
                    if !shared.ledger.is_empty() {
                        let (proposal, revealed) = proposal_view(&shared.ledger, &card.tool_use);
                        out["supervisorProposal"] = proposal;
                        out["proposalRevealed"] = revealed.into();
                    }
                    out
                })
                .collect()
        });
        let mut tree = meta
            .and_then(|m| m.get("tree"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(|| {
                let mut shared = Map::new();
                shared.insert("mode".into(), "shared".into());
                shared
            });
        let isolated = tree.get("mode").and_then(Value::as_str) == Some("worktree");
        let (cwd, present) = match meta {
            Some(meta) => meta::resolve_session_cwd(meta),
            None => (
                shared.work_dir.clone(),
                Path::new(&shared.work_dir).exists(),
            ),
        };
        let base = isolated
            .then(|| tree.get("base").and_then(Value::as_str).map(str::to_string))
            .flatten();
        let title = meta
            .and_then(|m| m.get("title"))
            .filter(|t| json::truthy(Some(t)));
        let preview = match title {
            Some(_) => None,
            None => {
                listing::session_preview(&self.data, project, &id).map_err(|e| e.to_string())?
            }
        };
        let closed_at = meta
            .and_then(|m| m.get("closedAt"))
            .filter(|v| json::truthy(Some(v)));
        // A closed session waits for nobody. Its record keeps the question, so
        // a reopened one asks it again.
        let shut = closed_at.is_some() && turn.is_none();
        let (turns, cost_usd) = shared.costs.get(&id).copied().unwrap_or((0, 0.0));
        let jobs = self.jobs.list(Some(&id));
        let wakeups = shared.wakeups.get(&id).map_or(&[][..], Vec::as_slice);
        let last_turn = meta
            .and_then(|m| m.get("lastTurn"))
            .filter(|v| v.is_object());
        let last = |key: &str| last_turn.and_then(|t| t.get(key)).and_then(Value::as_str);
        let stretch = meta.and_then(read_wait_stretch);
        let waiting_on = facts::watch_waiting_on(
            jobs.first()
                .map(|j| facts::Job {
                    reason: &j.reason,
                    command: &j.command,
                    started_at: &j.started_at,
                })
                .as_ref(),
            wakeups
                .first()
                .map(|w| facts::Wakeup {
                    reason: w.text("reason").unwrap_or_default(),
                    created_at: w.text("createdAt").unwrap_or_default(),
                    restart: w.text("cause") == Some("restart"),
                })
                .as_ref(),
            jobs.len() + wakeups.len(),
            last("endedAt"),
            stretch.as_ref(),
        )
        .filter(|_| !shut);
        let waiting_kind = waiting_on
            .as_ref()
            .map_or(Value::Null, |w| w["kind"].clone());
        let attention = meta
            .and_then(|m| m.get("attention"))
            .filter(|a| a.is_object() && !shut);
        let scope_met = json::truthy(meta.and_then(|m| m.get("scopeMetAt")));
        let state = facts::derive_session_state(
            &facts::StateFacts {
                live: turn.is_some(),
                pending: pending.len(),
                last_outcome: last("outcome"),
                last_started_at: last("startedAt"),
                attention: attention.is_some(),
                waiting: waiting_on.is_some(),
                scope_met,
            },
            now,
        );

        let ended = last("endedAt").and_then(js::date_parse).unwrap_or(0);
        let written = turn.and_then(|t| t.mutated_at()).unwrap_or(0).max(ended);
        let (trees, dir) = (self.trees.clone(), cwd.clone());
        let (worktree, branch, diff) = tokio::join!(
            async {
                if isolated {
                    self.worktree_info(shared, &id).await
                } else {
                    Some(Value::Null)
                }
            },
            async {
                if present {
                    within(shared.deadline, async move {
                        current_branch(&trees, &dir).await
                    })
                    .await
                    .flatten()
                } else {
                    None
                }
            },
            async {
                if present {
                    self.diff_within(&cwd, base, now, written, shared.deadline)
                        .await
                } else {
                    Some(None)
                }
            },
        );
        let not_known: Vec<&str> = [("worktree", worktree.is_none()), ("diff", diff.is_none())]
            .into_iter()
            .filter_map(|(name, late)| late.then_some(name))
            .collect();
        tree.insert("cwd".into(), cwd.into());
        tree.insert(
            "currentBranch".into(),
            branch.map_or(Value::Null, Value::from),
        );
        tree.insert("present".into(), present.into());

        let mut row = Map::new();
        let mut put = |key: &str, value: Value| {
            row.insert(key.into(), value);
        };
        put("marvinSessionId", id.clone().into());
        put("projectId", project.into());
        put("state", state.into());
        if let Some(at) = closed_at {
            put("closedAt", at.clone());
        }
        put(
            "turn",
            turn.map_or(Value::Null, |t| {
                let mut out = json!({
                    "turnId": t.turn,
                    "kind": t.kind.as_str(),
                    "startedAt": js::iso(t.started_at),
                    "mutated": t.mutated(),
                });
                if t.by_supervisor {
                    out["author"] = "supervisor".into();
                }
                out
            }),
        );
        let activity = turn.and_then(|_| {
            let held = lock(&engine.activities);
            held.get(&id).map(|a| {
                let mut out = json!({"state": a.state});
                if let Some(tool) = &a.tool {
                    out["tool"] = tool.clone().into();
                }
                out["turnId"] = a.turn_id.clone().into();
                out["since"] = a.since.clone().into();
                out
            })
        });
        put("activity", activity.unwrap_or(Value::Null));
        put("worktree", worktree.unwrap_or(Value::Null));
        put("pending", pending.into());
        put("tree", Value::Object(tree));
        put("diff", diff.flatten().unwrap_or(Value::Null));
        if !not_known.is_empty() {
            put("notKnownYet", not_known.into());
        }
        put(
            "plan",
            facts::plan_progress(&self.data, project, &id).unwrap_or(Value::Null),
        );
        put(
            "graphUsage",
            self.graph_usage
                .session(project, &id)
                .unwrap_or(Value::Null),
        );
        let kept = meta.and_then(|m| m.get("context"));
        let context = lock(&engine.contexts).row(&id, kept);
        put("context", context.unwrap_or(Value::Null));
        put("skills", watch_skills(meta, &shared.work_dir));
        if let Some(unread) = meta.and_then(|m| m.get("briefUnread")) {
            put("briefUnread", unread.clone());
        }
        let unreviewed = strings(meta.and_then(|m| m.get("unreviewed")));
        if !unreviewed.is_empty() {
            put("unreviewed", unreviewed.into());
        }
        put(
            "lastTurn",
            last_turn.map_or(Value::Null, |t| {
                let mut out = t.clone();
                out["marker"] = if scope_met {
                    "scope-met".into()
                } else {
                    Value::Null
                };
                out
            }),
        );
        put("waitingOn", waiting_on.unwrap_or(Value::Null));
        put(
            "attention",
            attention.map_or(Value::Null, |a| {
                let mut out = Map::new();
                for key in ["kind", "reason", "excerpt", "since"] {
                    if let Some(v) = a.get(key) {
                        out.insert(key.into(), v.clone());
                    }
                }
                Value::Object(out)
            }),
        );
        put("cost", json!({"turns": turns, "costUsd": cost_usd}));
        let held = |key: &str| meta.and_then(|m| m.get(key)).filter(|v| !v.is_null());
        put(
            "title",
            held("title")
                .cloned()
                // The preview is a JSON literal; the row holds its text.
                .or_else(|| {
                    let literal = preview.as_ref().and_then(|p| p.0.as_ref())?;
                    Some(String::from_utf16_lossy(&jsonx::units(literal)).into())
                })
                .unwrap_or(Value::Null),
        );
        put(
            "updatedAt",
            held("updatedAt")
                .cloned()
                .or_else(|| preview.as_ref().map(|p| p.1.clone().into()))
                .unwrap_or_else(|| js::iso(now).into()),
        );
        for key in ["posture", "postureRevision", "postureSource"] {
            put(key, held(key).cloned().unwrap_or(Value::Null));
        }
        let touched = engine
            .touched_turn_for(project, &id)
            .map_err(|e| e.to_string())?;
        put(
            "supervisor",
            json!({
                "delegation": shared.delegation.get(&id).filter(|d| !d.is_null()).cloned().unwrap_or_else(|| "off".into()),
                "sharedCheckout": !isolated,
                "touchedTurn": touched,
                "waitingOnOwn": waiting_kind,
                "stoppedByUser": last("outcome") == Some("stopped") && last("stoppedBy") != Some("supervisor"),
                "lastActAt": shared.last_acts.get(&id),
                "openEscalations": shared.escalations.get(&id).copied().unwrap_or(0),
            }),
        );
        Ok(Value::Object(row))
    }
}

/// Reconciles a project's trees, keeping the rows nothing has written under.
async fn reconciled(
    trees: Trees,
    kept: Arc<Mutex<HashMap<String, KeptRow>>>,
    engine: Option<Arc<Engine>>,
    work_dir: String,
    now: i64,
) -> Vec<Record> {
    lock(&kept).retain(|path, _| Path::new(path).exists());
    let project = slugify_work_dir(&work_dir);
    let main = read_git_head(Path::new(&work_dir)).map_or_else(|| "?".to_string(), |h| h.commit);
    let seen: Mutex<HashMap<String, String>> = Mutex::default();
    let keep = |record: &Record| -> Option<Record> {
        let mut own = record.clone();
        own.shift_remove("state");
        own.shift_remove("mergedInto");
        let sig = format!(
            "{}|{}|{main}",
            json::stringify(&Value::Object(own)),
            tree_signature(&text(record, "path"))
        );
        lock(&seen).insert(text(record, "slug"), sig.clone());
        let last = lock(&kept).get(&text(record, "path")).cloned()?;
        let session = text(record, "sessionId");
        let written = if !session.is_empty() {
            let ended = meta::read_session_meta(&engine.as_ref()?.data, &project, &session)
                .ok()
                .flatten()
                .and_then(|m| js::date_parse(m.get("lastTurn")?.get("endedAt")?.as_str()?))
                .unwrap_or(0);
            engine
                .as_ref()
                .and_then(|e| e.turns.get(&session))
                .and_then(|t| t.mutated_at())
                .unwrap_or(0)
                .max(ended)
        } else if json::truthy(record.get("taskId")) && !json::truthy(record.get("finishedAt")) {
            now
        } else {
            0
        };
        (last.sig == sig && !facts::out_of_date(last.at, now, written)).then_some(last.row)
    };
    let rows = match trees.reconcile_keeping(&work_dir, now, Some(&keep)).await {
        Ok(rows) => rows,
        Err(why) => {
            warn(&format!("[session-watch] {why}"));
            return Vec::new();
        }
    };
    let seen = lock(&seen).clone();
    let mut held = lock(&kept);
    for row in &rows {
        if let Some(sig) = seen.get(&text(row, "slug")) {
            let path = text(row, "path");
            if held.get(&path).is_none_or(|k| k.row != *row) {
                held.insert(
                    path,
                    KeptRow {
                        at: now,
                        sig: sig.clone(),
                        row: row.clone(),
                    },
                );
            }
        }
    }
    drop(held);
    rows.into_iter().filter(is_session).collect()
}
