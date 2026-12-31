//! `worktrees.ts`: the state of each branch, derived from git on every read
//! (ADR-0103), and the sweep of what is spent.

use std::collections::{HashMap, HashSet};
use std::fs;

use marvin_base::projects::slugify_work_dir;
use marvin_base::{fsx, js, json};
use marvin_policy::containment::BRANCH_PREFIX;
use serde_json::{Value, json};

use crate::git::nul_fields;
use crate::integration::{listed, read_merge_tree};
use crate::paths::{
    self, KEPT_PREFIX, LOOK_PREFIX, TRASH_PREFIX, basename, canonical, exists, join, worktrees_dir,
};
use crate::worktrees::Kept;
use crate::worktrees::{
    Record, SESSION_BRANCH_PREFIX, SESSION_DIR_PREFIX, by_slug, is_session, list_worktrees,
    registry_differs, registry_path, registry_unreadable, set, text, unchanged,
};
use crate::{Trees, lock};

/// A record that must be left as the caller has it.
pub type Keep<'a> = &'a (dyn Fn(&Record) -> Option<Record> + Sync);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepOutcome {
    pub slug: String,
    pub branch: String,
    pub state: String,
    pub removed_checkout: bool,
    pub deleted_branch: bool,
    pub reason: String,
}

impl SweepOutcome {
    pub fn value(&self) -> Value {
        json!({"slug": self.slug, "branch": self.branch, "state": self.state,
            "removedCheckout": self.removed_checkout, "deletedBranch": self.deleted_branch,
            "reason": self.reason})
    }

    fn kept(w: &Record, reason: String) -> Self {
        Self {
            slug: text(w, "slug").into(),
            branch: text(w, "branch").into(),
            state: text(w, "state").into(),
            removed_checkout: false,
            deleted_branch: false,
            reason,
        }
    }
}

pub fn count(record: &Record, key: &str) -> u64 {
    record.get(key).and_then(Value::as_u64).unwrap_or(0)
}

pub fn flag(record: &Record, key: &str) -> bool {
    record.get(key).and_then(Value::as_bool) == Some(true)
}

pub(crate) enum Merged {
    Into(String),
    /// Nobody can say without a program of the project's own; the sentence.
    Unsure(String),
    Not,
}

/// One record as a tool's answer names it.
pub fn describe_worktree(w: &Record) -> String {
    let state = text(w, "state");
    let where_ = if state == "merged" && set(w, "mergedInto") {
        format!(" into {}", text(w, "mergedInto"))
    } else {
        String::new()
    };
    let dirty = if flag(w, "dirty") { ", dirty" } else { "" };
    let tab = if is_session(w) { " (chat tab)" } else { "" };
    let note = match text(w, "mergeNote") {
        "" => String::new(),
        note => format!(" ({note})"),
    };
    format!(
        "{}{tab} [{state}{where_}{dirty}]: {} — {} commit(s), {} file(s) vs {} — {}{note}",
        text(w, "slug"),
        text(w, "branch"),
        count(w, "commits"),
        count(w, "filesChanged"),
        js::slice_to(text(w, "base"), 7),
        text(w, "task")
    )
}

impl Trees {
    pub async fn checkout_paths(&self, work_dir: &str) -> Vec<String> {
        let out = self
            .git()
            .read_or(work_dir, &["worktree", "list", "--porcelain"], "")
            .await;
        let mut seen = HashSet::new();
        out.split('\n')
            .filter_map(|l| l.strip_prefix("worktree "))
            .map(|p| canonical(js::trim(p)))
            .filter(|p| seen.insert(p.clone()))
            .collect()
    }

    /// Another ref that holds the branch's work: by ancestry, else by content.
    pub(crate) async fn merged_into(&self, work_dir: &str, record: &Record) -> Merged {
        let branch = text(record, "branch");
        let holding = self
            .git()
            .read_or(
                work_dir,
                &[
                    "branch",
                    "--all",
                    "--contains",
                    branch,
                    "--format=%(refname:short)",
                ],
                "",
            )
            .await;
        let suffix = format!("/{branch}");
        let by_ancestry = holding.split('\n').map(js::trim).find(|r| {
            !r.is_empty() && !r.starts_with('(') && *r != branch && !r.ends_with(&suffix)
        });
        if let Some(found) = by_ancestry {
            return Merged::Into(found.to_string());
        }
        let head = self
            .git()
            .read_or(
                work_dir,
                &["symbolic-ref", "--quiet", "--short", "HEAD"],
                "",
            )
            .await;
        let mut targets = vec![text(record, "baseRef").to_string()];
        if !targets.contains(&head) {
            targets.push(head);
        }
        let mut unsure = Merged::Not;
        for target in targets.iter().filter(|t| !t.is_empty() && *t != branch) {
            let spec = format!("{target}^{{tree}}");
            let tree = self
                .git()
                .read_or(work_dir, &["rev-parse", "--verify", "--quiet", &spec], "")
                .await;
            if tree.is_empty() {
                continue;
            }
            let args = [
                "merge-tree",
                "--write-tree",
                "--name-only",
                "-z",
                target,
                branch,
            ];
            let (code, said) = self.integration_git(work_dir, &args).await;
            let merged = said.split('\0').next().unwrap_or_default();
            if code == 0 && merged == tree {
                return Merged::Into(target.clone());
            }
            if code != 1 || !matches!(unsure, Merged::Not) {
                continue;
            }
            let args = [
                "diff-tree",
                "-r",
                "-z",
                "--name-only",
                "--no-renames",
                &tree,
                merged,
            ];
            let Ok(differ) = self.git().read(work_dir, &args).await else {
                continue;
            };
            // Of a program that is not run, git may keep the target's file as it
            // is: such a file is in conflict and does not differ.
            let mut open = read_merge_tree(&said).conflicts;
            open.extend(nul_fields(differ.as_bytes()));
            open.sort();
            open.dedup();
            let own = self.own_program_files(work_dir, &open).await;
            if !open.is_empty() && own.len() == open.len() {
                unsure = Merged::Unsure(format!(
                    "It may be merged into {target} already: all its other changes are there, and this project merges {} with its own program, which MARVIN does not run to look.",
                    listed(&own)
                ));
            }
        }
        unsure
    }

    /// The record with everything git says about it now.
    pub(crate) async fn reconcile_one(
        &self,
        work_dir: &str,
        record: &Record,
        checkouts: &[String],
        now: i64,
    ) -> Record {
        let path = text(record, "path");
        let real = canonical(path);
        let present = checkouts.contains(&real);
        let range = format!("{}..{}", text(record, "base"), text(record, "branch"));
        // A failed `worktree list` reads as an empty one, so a folder with its
        // `.git` is looked at too. A status that fails says nothing about a
        // tree that is there: it counts as work. A folder that is gone holds
        // none.
        let there = present || exists(&join(path, ".git"));
        let counted = self
            .git()
            .read(work_dir, &["rev-list", "--count", &range])
            .await;
        // Commits git could not count are not "no commits".
        let uncounted = counted.is_err();
        let dirty = uncounted
            || (there
                && match self.git().read(path, &["status", "--porcelain"]).await {
                    Ok(out) => !js::trim(&out).is_empty(),
                    Err(_) => exists(path),
                });
        let commits = counted.map_or(0.0, |out| js::number(js::trim(&out)));
        let commits = if commits.is_finite() && commits > 0.0 {
            commits as u64
        } else {
            0
        };
        let files_changed = if commits == 0 {
            0
        } else {
            self.git()
                .read_or(work_dir, &["diff", "--name-only", &range], "")
                .await
                .split('\n')
                .filter(|l| !l.is_empty())
                .count()
        };
        let stale_hours = self
            .git()
            .var("MARVIN_WORKTREE_RUNNING_STALE_HOURS")
            .map_or(24.0, js::number);
        let still_running = set(record, "taskId")
            && !set(record, "finishedAt")
            && js::date_parse(text(record, "createdAt"))
                .is_some_and(|at| ((now - at) as f64) < stale_hours * 3_600_000.0);
        let mut merged = Merged::Not;
        let state = if is_session(record) && !set(record, "finishedAt") {
            if commits > 0 {
                merged = self.merged_into(work_dir, record).await;
            }
            "session"
        } else if still_running {
            "running"
        } else if commits == 0 && !uncounted {
            "empty"
        } else {
            merged = self.merged_into(work_dir, record).await;
            if matches!(merged, Merged::Into(_)) {
                "merged"
            } else {
                "ready"
            }
        };
        let last = self
            .git()
            .read_or(
                work_dir,
                &["log", "-1", "--format=%cI", text(record, "branch")],
                "",
            )
            .await;
        let mut lines = None;
        if commits > 0 && (state == "ready" || state == "session") {
            let (mut added, mut removed) = (0u64, 0u64);
            for line in self
                .git()
                .read_or(work_dir, &["diff", "--numstat", &range], "")
                .await
                .split('\n')
            {
                let mut parts = line.split('\t');
                let mut number = || {
                    let n = parts.next().map_or(0.0, js::number);
                    if n.is_finite() && n > 0.0 {
                        n as u64
                    } else {
                        0
                    }
                };
                added += number();
                removed += number();
            }
            lines = Some((added, removed));
        }
        let mut out = record.clone();
        out.shift_remove("mergedInto");
        out.shift_remove("mergeNote");
        out.insert("state".into(), state.into());
        out.insert("commits".into(), commits.into());
        out.insert("filesChanged".into(), files_changed.into());
        out.insert("dirty".into(), dirty.into());
        out.insert("checkoutPresent".into(), present.into());
        match merged {
            Merged::Into(into) => out.insert("mergedInto".into(), into.into()),
            Merged::Unsure(note) => out.insert("mergeNote".into(), note.into()),
            Merged::Not => None,
        };
        if !last.is_empty() {
            out.insert("lastCommitAt".into(), last.into());
        }
        if let Some((added, removed)) = lines {
            out.insert("added".into(), added.into());
            out.insert("removed".into(), removed.into());
        }
        out
    }

    async fn checked_out_ref(&self, path: &str) -> String {
        let name = self
            .git()
            .read_or(path, &["rev-parse", "--abbrev-ref", "HEAD"], "")
            .await;
        if name == "HEAD" {
            self.git().read_or(path, &["rev-parse", "HEAD"], "").await
        } else {
            name
        }
    }

    /// Branches and checkouts the registry does not know.
    async fn adopt_orphans(
        &self,
        work_dir: &str,
        known: &[Record],
        checkouts: &[String],
    ) -> Vec<Record> {
        let creating = self.creations_of(work_dir);
        let known_branches: HashSet<&str> = known
            .iter()
            .map(|w| text(w, "branch"))
            .chain(creating.iter().map(|c| c.branch.as_str()))
            .collect();
        let pattern = format!("{BRANCH_PREFIX}*");
        let branches = self
            .git()
            .read_or(
                work_dir,
                &["branch", "--list", &pattern, "--format=%(refname:short)"],
                "",
            )
            .await;
        let epoch = js::iso(0);
        let mut adopted: Vec<Record> = Vec::new();
        for branch in branches.split('\n').map(js::trim) {
            if branch.is_empty() || known_branches.contains(branch) {
                continue;
            }
            let session = branch.starts_with(SESSION_BRANCH_PREFIX);
            let slug = branch
                .strip_prefix(if session {
                    SESSION_BRANCH_PREFIX
                } else {
                    BRANCH_PREFIX
                })
                .unwrap_or(branch);
            let dir_name = if session {
                format!("{SESSION_DIR_PREFIX}{slug}")
            } else {
                slug.to_string()
            };
            let guessed = join(&worktrees_dir(work_dir), &dir_name);
            let real = canonical(&guessed);
            let suffix = format!("/{dir_name}");
            let path = if checkouts.contains(&real) {
                guessed
            } else {
                checkouts
                    .iter()
                    .find(|c| c.ends_with(&suffix))
                    .cloned()
                    .unwrap_or(guessed)
            };
            let tip = self
                .git()
                .read_or(work_dir, &["rev-parse", branch], "")
                .await;
            let base = self
                .git()
                .read_or(work_dir, &["merge-base", branch, "HEAD"], &tip)
                .await;
            let task = if session {
                "(adopted session worktree)"
            } else {
                "(adopted — branch found outside the registry)"
            };
            let mut record = Record::new();
            record.insert("slug".into(), slug.into());
            record.insert("path".into(), path.into());
            record.insert("branch".into(), branch.into());
            record.insert("base".into(), base.into());
            record.insert("createdAt".into(), epoch.clone().into());
            record.insert("task".into(), task.into());
            if session {
                record.insert("kind".into(), "session".into());
            } else {
                record.insert("finishedAt".into(), epoch.clone().into());
            }
            adopted.push(record);
        }
        let claimed: HashSet<String> = known
            .iter()
            .chain(&adopted)
            .map(|w| canonical(text(w, "path")))
            .chain(lock(&self.inner.creations).keys().map(|k| canonical(k)))
            .collect();
        let root = format!("{}/", canonical(&worktrees_dir(work_dir)));
        for path in checkouts {
            if claimed.contains(path) || !path.starts_with(&root) {
                continue;
            }
            let branch = self.checked_out_ref(path).await;
            if branch.is_empty() || branch.starts_with(BRANCH_PREFIX) {
                continue;
            }
            let base = self
                .git()
                .read_or(work_dir, &["merge-base", &branch, "HEAD"], &branch)
                .await;
            let mut record = Record::new();
            record.insert("slug".into(), basename(path).into());
            record.insert("path".into(), path.clone().into());
            record.insert("branch".into(), branch.into());
            record.insert("base".into(), base.into());
            record.insert("createdAt".into(), epoch.clone().into());
            record.insert(
                "task".into(),
                "(adopted — checkout found outside the registry)".into(),
            );
            record.insert("finishedAt".into(), epoch.clone().into());
            adopted.push(record);
        }
        adopted
    }

    /// Every tree's state now. `keep` answers for a record the caller still
    /// holds a derivation of.
    pub async fn reconcile_keeping(
        &self,
        work_dir: &str,
        now: i64,
        keep: Option<Keep<'_>>,
    ) -> Result<Vec<Record>, String> {
        crate::worktrees::check_rows(work_dir)?;
        let stored = list_worktrees(work_dir);
        let checkouts = self.checkout_paths(work_dir).await;
        let mut alive = Vec::new();
        let mut kept: HashMap<String, Record> = HashMap::new();
        for w in &stored {
            if let Some(known) = keep.and_then(|keep| keep(w)) {
                kept.insert(text(w, "slug").into(), known);
                alive.push(w.clone());
                continue;
            }
            if self
                .git()
                .read_ok(
                    work_dir,
                    &["rev-parse", "--verify", "--quiet", text(w, "branch")],
                )
                .await
            {
                alive.push(w.clone());
                continue;
            }
            // Either git call may have failed: a checkout on disk keeps its
            // record.
            let path = text(w, "path");
            if !checkouts.contains(&canonical(path)) && !exists(&join(path, ".git")) {
                continue;
            }
            let current = self.checked_out_ref(path).await;
            let mut w = w.clone();
            if !current.is_empty() {
                w.insert("branch".into(), current.into());
            }
            alive.push(w);
        }
        let adopted = self.adopt_orphans(work_dir, &alive, &checkouts).await;
        let mut reconciled = Vec::new();
        for w in alive.iter().chain(&adopted) {
            reconciled.push(match kept.get(text(w, "slug")) {
                Some(known) => known.clone(),
                None => self.reconcile_one(work_dir, w, &checkouts, now).await,
            });
        }
        // What was written while git answered is kept: nothing is awaited here.
        self.with_registry(work_dir, || {
            // Left as it is, so that the sweep still finds it unreadable.
            if registry_unreadable(work_dir) {
                return Ok(());
            }
            let current = crate::worktrees::records_to_change(work_dir)?;
            let next = merge_derived(&current, &stored, &reconciled);
            if registry_differs(&next, &current) {
                crate::worktrees::save_worktrees(work_dir, &next)
            } else {
                Ok(())
            }
        })?;
        Ok(reconciled)
    }

    pub async fn reconcile(&self, work_dir: &str, now: i64) -> Result<Vec<Record>, String> {
        self.reconcile_keeping(work_dir, now, None).await
    }

    /// One tab's tree, without reconciling the others.
    pub async fn reconcile_session(
        &self,
        work_dir: &str,
        session: &str,
        now: i64,
    ) -> Option<Record> {
        let record = self.find_session_worktree(work_dir, session)?;
        let checkouts = self.checkout_paths(work_dir).await;
        Some(self.reconcile_one(work_dir, &record, &checkouts, now).await)
    }

    pub async fn sweep(&self, work_dir: &str, now: i64) -> Result<Vec<SweepOutcome>, String> {
        self.recover_interrupted(work_dir).await;
        let reconciled = self.reconcile(work_dir, now).await?;
        self.sweep_reconciled(work_dir, &reconciled).await
    }

    async fn stale_spent_reason(&self, work_dir: &str, w: &Record) -> Option<String> {
        if text(w, "state") == "empty" {
            let range = format!("{}..{}", text(w, "base"), text(w, "branch"));
            let commits = js::number(
                &self
                    .git()
                    .or(work_dir, &["rev-list", "--count", &range], "?")
                    .await,
            );
            if commits.is_nan() {
                return Some("git could not count the branch's commits; try again".into());
            }
            return (commits > 0.0)
                .then(|| format!("branch now holds {commits} commit(s) past its base"));
        }
        let mut record = w.clone();
        record.shift_remove("mergedInto");
        match self.merged_into(work_dir, &record).await {
            Merged::Into(_) => None,
            Merged::Unsure(note) => Some(note),
            Merged::Not => Some(
                "no other ref contains the branch and its content is not merged anywhere now"
                    .into(),
            ),
        }
    }

    /// Why the checkout itself must stay, asked right before a removal: work
    /// written since the reconcile, a status git cannot give, or a commit only
    /// a detached HEAD holds.
    async fn work_only_here(&self, path: &str) -> Option<&'static str> {
        if !exists(path) {
            return None;
        }
        if !self.head_is_held(path).await {
            return Some("its HEAD holds commits that no branch has");
        }
        // Asked last: the caller removes next.
        match self.git().read(path, &["status", "--porcelain"]).await {
            Err(_) => {
                Some("git could not say whether the checkout holds uncommitted work; try again")
            }
            Ok(out) => (!js::trim(&out).is_empty())
                .then_some("the checkout holds uncommitted or untracked work"),
        }
    }

    /// Some ref reaches what the checkout is on. False too when git cannot say.
    pub(crate) async fn head_is_held(&self, path: &str) -> bool {
        let args = [
            "for-each-ref",
            "--count=1",
            "--contains",
            "HEAD",
            "--format=%(refname)",
        ];
        !js::trim(&self.git().read_or(path, &args, "").await).is_empty()
    }

    /// Who holds a tree, as the registry says it now.
    fn holder_of(work_dir: &str, slug: &str) -> String {
        let record = list_worktrees(work_dir)
            .into_iter()
            .find(|w| text(w, "slug") == slug);
        let held: Vec<Value> = ["branch", "sessionId", "taskId", "finishedAt"]
            .iter()
            .map(|key| {
                record
                    .as_ref()
                    .and_then(|r| r.get(*key))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect();
        Value::Array(held).to_string()
    }

    fn open_session_tree_paths(&self, work_dir: &str) -> Option<HashSet<String>> {
        let metas =
            marvin_sessions::meta::list_session_metas(self.data(), &slugify_work_dir(work_dir))
                .ok()?;
        Some(
            metas
                .iter()
                .filter(|m| !json::truthy(m.get("closedAt")))
                .filter_map(|m| m.get("tree"))
                .filter(|t| t["mode"] == "worktree")
                .filter_map(|t| t["path"].as_str())
                .map(canonical)
                .collect(),
        )
    }

    pub async fn sweep_reconciled(
        &self,
        work_dir: &str,
        reconciled: &[Record],
    ) -> Result<Vec<SweepOutcome>, String> {
        let mut out = Vec::new();
        if registry_unreadable(work_dir) {
            self.say_once(
                &registry_path(work_dir),
                "cannot be read; the sweep removes nothing in this project",
            );
            return Ok(out);
        }
        let mut open_trees: Option<Option<HashSet<String>>> = None;
        let mut queue: Option<Option<HashSet<String>>> = None;
        for raw in reconciled {
            let mut w = raw.clone();
            let unbound = text(&w, "state") == "session"
                && is_session(&w)
                && !set(&w, "sessionId")
                && set(&w, "mergedInto")
                && open_trees
                    .get_or_insert_with(|| self.open_session_tree_paths(work_dir))
                    .as_ref()
                    .is_some_and(|open| !open.contains(&canonical(text(&w, "path"))));
            if unbound {
                w.insert("state".into(), "merged".into());
            }
            let state = text(&w, "state").to_string();
            if matches!(state.as_str(), "running" | "session" | "ready") {
                continue;
            }
            let session = text(&w, "sessionId");
            if is_session(&w) && !session.is_empty() && self.world().session_busy(session) {
                continue;
            }
            let slug = text(&w, "slug").to_string();
            let (branch, path) = (text(&w, "branch").to_string(), text(&w, "path").to_string());
            let ours = branch.starts_with(BRANCH_PREFIX);
            let present = flag(&w, "checkoutPresent");
            let foreign = present && paths::foreign_checkout(work_dir, &path);
            if foreign || flag(&w, "dirty") {
                // Known already: a dirty tree stays for days and is not asked
                // again.
                let kept = if foreign {
                    "its checkout is outside .marvin/worktrees; remove it with `git worktree remove`"
                } else {
                    "the checkout holds uncommitted or untracked work, or git could not say"
                };
                out.push(SweepOutcome::kept(&w, format!("kept — {kept}")));
                continue;
            }
            let holder = Self::holder_of(work_dir, &slug);
            let stale = if ours {
                self.stale_spent_reason(work_dir, &w).await
            } else {
                None
            };
            // After everything else git is asked, so nothing waits between
            // this look and the removal.
            let only = if present {
                self.work_only_here(&path).await
            } else {
                None
            };
            // A tab may have been reopened, or a turn started, meanwhile.
            if Self::holder_of(work_dir, &slug) != holder
                || (is_session(&w) && !session.is_empty() && self.world().session_busy(session))
            {
                continue;
            }
            if let Some(only) = only {
                out.push(SweepOutcome::kept(&w, format!("kept — {only}")));
                continue;
            }
            if let Some(refusal) = stale {
                self.world()
                    .telemetry(json!({"kind": "worktree.sweep.refused", "branch": branch,
                    "slug": slug, "state": state, "reason": refusal}));
                out.push(SweepOutcome::kept(&w, format!("kept — {refusal}")));
                continue;
            }
            if !present && exists(&join(&path, ".git")) {
                let kept = Kept {
                    path: path.clone(),
                    why: "git no longer lists it as a worktree.".into(),
                };
                out.push(SweepOutcome::kept(&w, kept.row()));
                continue;
            }
            if present && let Err(kept) = self.remove_checkout(work_dir, &path, &["--force"]).await
            {
                out.push(SweepOutcome::kept(&w, kept.row()));
                continue;
            }
            let removed = present;
            self.prune(work_dir).await;
            // `None`: there is a queue and it cannot be read, so any branch
            // may be waited for.
            let waited = ours.then(|| {
                queue
                    .get_or_insert_with(|| {
                        self.branches_held_for_queue(&slugify_work_dir(work_dir))
                    })
                    .as_ref()
                    .map(|held| held.contains(&branch))
            });
            let held = matches!(waited, Some(None | Some(true)));
            let deleted = ours && !held && self.delete_branch_preserving(work_dir, &branch).await.0;
            if deleted || (!ours && (removed || !present)) {
                let real = canonical(&path);
                self.edit(work_dir, |all| {
                    all.retain(|r| {
                        text(r, "branch") != branch && canonical(text(r, "path")) != real
                    });
                    ((), true)
                })?;
            }
            let what = if state == "empty" {
                "branch had no commits".to_string()
            } else {
                let into = w
                    .get("mergedInto")
                    .and_then(Value::as_str)
                    .unwrap_or("another branch");
                format!("already merged into {into}")
            };
            let reason = if waited == Some(None) {
                format!(
                    "checkout reclaimed — {what}; branch {branch} kept, the supervisor queue cannot be read"
                )
            } else if held {
                format!(
                    "checkout reclaimed — {what}; branch {branch} kept until the queued entry that comes after it has opened"
                )
            } else if ours {
                format!("reclaimed — {what}")
            } else {
                format!(
                    "checkout reclaimed — {what}; branch {branch} kept, MARVIN did not create it"
                )
            };
            out.push(SweepOutcome {
                slug: text(&w, "slug").into(),
                branch,
                state,
                removed_checkout: removed,
                deleted_branch: deleted,
                reason,
            });
        }
        out.extend(self.sweep_leftover_dirs(work_dir, reconciled).await);
        Ok(out)
    }

    /// Folders under the worktrees folder that are no checkout any more.
    async fn sweep_leftover_dirs(
        &self,
        work_dir: &str,
        reconciled: &[Record],
    ) -> Vec<SweepOutcome> {
        // Through a link nothing is removed: it would be a folder of wherever
        // the link points.
        let linked = paths::linked_folder(work_dir);
        let dir = worktrees_dir(work_dir);
        let Ok(names) = fsx::read_dir_names(dir.as_ref()) else {
            return Vec::new();
        };
        let checkouts = self.checkout_paths(work_dir).await;
        let held: HashSet<String> = reconciled
            .iter()
            .filter(|w| matches!(text(w, "state"), "session" | "running"))
            .map(|w| canonical(text(w, "path")))
            .collect();
        let mut out = Vec::new();
        for name in names {
            let path = join(&dir, &name);
            if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            if name.starts_with(KEPT_PREFIX) {
                out.push(SweepOutcome {
                    slug: name,
                    branch: String::new(),
                    state: "leftover".into(),
                    removed_checkout: false,
                    deleted_branch: false,
                    reason: format!(
                        "kept — {path} holds a checkout that could not be removed; delete it yourself if it is not needed"
                    ),
                });
                continue;
            }
            if name.starts_with(LOOK_PREFIX) {
                continue;
            }
            if name.starts_with(TRASH_PREFIX) {
                if linked.is_none() {
                    paths::delete_in_background(path);
                }
                continue;
            }
            let real = canonical(&path);
            let key = join(&canonical(&dir), &name);
            if lock(&self.inner.creations).contains_key(&key)
                || checkouts.contains(&real)
                || held.contains(&real)
                || exists(&join(&path, ".git"))
            {
                continue;
            }
            if let Some(linked) = linked {
                out.push(SweepOutcome {
                    slug: name,
                    branch: String::new(),
                    state: "leftover".into(),
                    removed_checkout: false,
                    deleted_branch: false,
                    reason: format!(
                        "kept — {linked} is a link, so MARVIN does not delete folders behind it; delete {path} yourself if it is not needed"
                    ),
                });
                continue;
            }
            let Some(aside) = paths::set_aside(&path) else {
                continue;
            };
            paths::delete_in_background(aside);
            out.push(SweepOutcome {
                slug: name,
                branch: String::new(),
                state: "leftover".into(),
                removed_checkout: true,
                deleted_branch: false,
                reason: "reclaimed — leftover directory, no longer a git checkout".into(),
            });
        }
        out
    }

    /// A damaged file stays damaged for many sweeps: it is said once.
    fn say_once(&self, file: &str, what: &str) {
        if lock(&self.inner.told).insert(file.to_string()) {
            eprintln!("[worktrees] {file} {what}");
        }
    }

    /// Branches a queued entry still comes after (ADR-0133). `None` when the
    /// queue is there and cannot be read: only a missing file means that
    /// nobody waits.
    pub(crate) fn branches_held_for_queue(&self, project: &str) -> Option<HashSet<String>> {
        let mut out = HashSet::new();
        if !marvin_base::paths::is_safe_project_dir(project) {
            return Some(out);
        }
        let file = self
            .data()
            .0
            .join("supervisor")
            .join(project)
            .join("queue.json");
        if fs::metadata(&file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return Some(out);
        }
        let Some(entries) = fsx::read_text(&file)
            .ok()
            .and_then(|raw| json::parse(&raw))
            .and_then(|v| v.get("entries").and_then(Value::as_array).cloned())
        else {
            self.say_once(
                &file.to_string_lossy(),
                "cannot be read; the sweep keeps every branch of this project",
            );
            return None;
        };
        let by_id: HashMap<&str, &str> = entries
            .iter()
            .filter_map(|e| {
                Some((
                    e.get("id")?.as_str()?,
                    e.get("openedBranch").and_then(Value::as_str).unwrap_or(""),
                ))
            })
            .collect();
        for entry in &entries {
            if entry["status"] != "queued" {
                continue;
            }
            for after in entry["after"].as_array().into_iter().flatten() {
                if let Some(branch) = after.as_str().and_then(|a| by_id.get(a))
                    && !branch.is_empty()
                {
                    out.insert((*branch).to_string());
                }
            }
        }
        Some(out)
    }
}

/// The reconciled states over what the registry holds now: a record written
/// meanwhile is kept as it is.
fn merge_derived(current: &[Record], stored: &[Record], reconciled: &[Record]) -> Vec<Record> {
    let seen = by_slug(stored);
    let derived = by_slug(reconciled);
    let mut next: Vec<Record> = Vec::new();
    for r in current {
        if !unchanged(&seen, r) {
            next.push(r.clone());
            continue;
        }
        let Some(d) = derived.get(text(r, "slug")) else {
            continue; // its branch is gone
        };
        let mut out = r.clone();
        out.shift_remove("mergedInto");
        for key in ["branch", "state", "mergedInto"] {
            if let Some(v) = d.get(key) {
                out.insert(key.into(), v.clone());
            }
        }
        next.push(out);
    }
    for d in reconciled {
        if seen.contains_key(text(d, "slug"))
            || next.iter().any(|r| {
                text(r, "slug") == text(d, "slug")
                    || text(r, "branch") == text(d, "branch")
                    || canonical(text(r, "path")) == canonical(text(d, "path"))
            })
        {
            continue;
        }
        let mut record = Record::new();
        for key in [
            "slug",
            "path",
            "branch",
            "base",
            "createdAt",
            "task",
            "kind",
            "finishedAt",
            "state",
            "mergedInto",
        ] {
            let truthy_only = matches!(key, "kind" | "finishedAt" | "mergedInto");
            if let Some(v) = d.get(key)
                && (!truthy_only || json::truthy(Some(v)))
            {
                record.insert(key.into(), v.clone());
            }
        }
        next.push(record);
    }
    next
}
