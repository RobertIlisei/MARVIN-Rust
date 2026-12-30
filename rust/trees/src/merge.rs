//! `worktrees.ts`: folding a tab's branch into the current one, locally
//! (ADR-0103, ADR-0109). Nothing here pushes.

use std::collections::HashSet;
use std::fs;
use std::time::Duration;

use marvin_base::projects::slugify_work_dir;
use marvin_base::{fsx, js};
use marvin_notes::plans::seed::{TickEvent, auto_tick_spine};
use serde_json::{Value, json};

use crate::Trees;
use crate::git::nul_fields;
use crate::git::status_path;
use crate::git::{GitFail, Opts};
use crate::lifecycle::count;
use crate::paths::{canonical, join};
use crate::seen::{Purpose, Seen};
use crate::worktrees::git_reason;
use crate::worktrees::{Record, SESSION_BRANCH_PREFIX, is_session, list_worktrees, text};

const COMMIT_TIMEOUT: Duration = Duration::from_secs(600);

const BOOKKEEPING_FILES: [&str; 4] = [
    ".marvin/advisor-caveats.md",
    ".marvin/backlog.md",
    ".marvin/memory.md",
    ".marvin/session-notes.md",
];
const BOOKKEEPING_DIRS: [&str; 3] = [".marvin/backlog/", ".marvin/memory/", ".marvin/security/"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub ok: bool,
    pub message: String,
    pub slug: String,
    pub branch: String,
}

impl MergeOutcome {
    pub fn value(&self) -> Value {
        json!({"ok": self.ok, "message": self.message, "slug": self.slug, "branch": self.branch})
    }
}

/// One branch a batch folded or stopped at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folded {
    pub slug: String,
    pub branch: String,
    pub message: String,
}

impl Folded {
    pub fn value(&self) -> Value {
        json!({"slug": self.slug, "branch": self.branch, "message": self.message})
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub slug: String,
    pub branch: String,
    pub reason: String,
}

impl Skipped {
    pub fn value(&self) -> Value {
        json!({"slug": self.slug, "branch": self.branch, "reason": self.reason})
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAllOutcome {
    pub merged: Vec<Folded>,
    pub stopped: Option<Folded>,
    pub skipped: Vec<Skipped>,
    pub message: String,
}

impl MergeAllOutcome {
    pub fn value(&self) -> Value {
        let mut out = json!({
            "merged": self.merged.iter().map(Folded::value).collect::<Vec<_>>(),
            "skipped": self.skipped.iter().map(Skipped::value).collect::<Vec<_>>(),
        });
        if let Some(stopped) = &self.stopped {
            out["stopped"] = stopped.value();
        }
        out["message"] = self.message.clone().into();
        out
    }
}

pub fn conflicted_files(output: &str) -> Vec<String> {
    let patterns = [
        r"^CONFLICT \(.*?\): Merge conflict in (.+)$",
        r"^CONFLICT \(.*?\): (?:.*? )?(?:in|of) (.+?) (?:deleted|renamed|added) ",
    ]
    .map(|p| regex::Regex::new(p).ok());
    let mut out: Vec<String> = Vec::new();
    for line in output.split('\n') {
        let line = js::trim(line);
        let found = patterns
            .iter()
            .flatten()
            .find_map(|r| r.captures(line))
            .and_then(|c| c.get(1).map(|m| js::trim(m.as_str()).to_string()));
        if let Some(file) = found
            && !file.is_empty()
            && !out.contains(&file)
        {
            out.push(file);
        }
    }
    out
}

pub fn describe_conflicts(files: &[String]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let shown = files[..files.len().min(3)].join(", ");
    if files.len() > 3 {
        format!("{shown} and {} more", files.len() - 3)
    } else {
        shown
    }
}

pub fn is_marvin_bookkeeping(path: &str) -> bool {
    BOOKKEEPING_FILES.contains(&path) || BOOKKEEPING_DIRS.iter().any(|d| path.starts_with(d))
}

fn dirty_tracked_paths(status: &[String]) -> HashSet<String> {
    status
        .iter()
        .map(|entry| status_path(entry))
        .filter(|path| !path.starts_with(".marvin/"))
        .map(str::to_string)
        .collect()
}

fn describe_blocking(paths: &[String]) -> String {
    let shown = paths[..paths.len().min(4)].join(", ");
    if paths.len() > 4 {
        format!("{shown} and {} more", paths.len() - 4)
    } else {
        shown
    }
}

/// The last `n` non-empty lines of what a failed git said.
/// Why a branch is not folded in now; nothing for a `ready` one.
pub(crate) fn skip_reason(w: &Record) -> Option<String> {
    Some(match text(w, "state") {
        "ready" => return None,
        "session" => "belongs to an open chat tab — close the tab to decide its branch".into(),
        "running" => "still being built by its implementer".into(),
        "empty" => "has no commits".into(),
        _ => {
            let into = w
                .get("mergedInto")
                .and_then(Value::as_str)
                .unwrap_or("another branch");
            format!("already merged into {into}")
        }
    })
}

/// Why an act on a card is not done.
pub(crate) fn unlike(changes: &[String]) -> String {
    format!(
        "It changed since the card was made: {}. Nothing was done.",
        changes.join("; ")
    )
}

pub(crate) fn last_lines(said: &str, n: usize) -> String {
    let lines: Vec<&str> = js::trim(said)
        .split('\n')
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

struct SetAside {
    path: String,
    saved: Vec<u8>,
    base: String,
}

impl Trees {
    pub async fn unstage_symlinked_dirs(&self, worktree: &str, dirs: &[String]) {
        if dirs.is_empty() {
            return;
        }
        let mut args = vec!["--literal-pathspecs", "reset", "-q", "--"];
        args.extend(dirs.iter().map(String::as_str));
        self.git().ok(worktree, &args).await;
    }

    /// A tree git cannot answer for counts as holding work.
    pub async fn worktree_has_work(&self, worktree: &str) -> bool {
        match self.git().run(worktree, &["status", "--porcelain"]).await {
            Ok(out) => !out.is_empty(),
            // A folder deleted by hand holds none.
            Err(_) => crate::paths::exists(worktree),
        }
    }

    pub(crate) async fn commit_run(
        &self,
        cwd: &str,
        args: &[&str],
        timeout: Duration,
    ) -> Result<(), GitFail> {
        let opts = Opts {
            timeout: Some(timeout),
            ..Opts::default()
        };
        self.git().raw(cwd, args, opts).await.map(drop)
    }

    /// The commit that folds a tab's loose work into its branch, hooks and all.
    pub async fn commit_work_in_progress(
        &self,
        worktree: &str,
        slug: &str,
        timeout: Option<Duration>,
    ) -> (bool, String) {
        let timeout = timeout.unwrap_or(COMMIT_TIMEOUT);
        let subject = format!("chore: work in progress from tab {slug}");
        let done = match self.commit_run(worktree, &["add", "-A"], timeout).await {
            Ok(()) => {
                self.commit_run(worktree, &["commit", "-qm", &subject], timeout)
                    .await
            }
            failed => failed,
        };
        match done {
            Ok(()) => (
                true,
                format!("committed the worktree's uncommitted work on {slug}"),
            ),
            Err(e) if e.timed_out => (
                false,
                format!(
                    "git commit did not finish within {} s — a commit hook is probably running long. Commit in the worktree yourself, then close the tab again.",
                    (timeout.as_millis() as f64 / 1000.0).round()
                ),
            ),
            Err(e) => {
                let detail = last_lines(&format!("{}{}", e.stderr, e.stdout), 6);
                if detail.is_empty() {
                    (false, format!("git commit failed: {}", e.message))
                } else {
                    (false, format!("git commit failed:\n{detail}"))
                }
            }
        }
    }

    /// Nothing at all when git could not list them.
    async fn branch_changed_paths(&self, work_dir: &str, branch: &str) -> Option<Vec<String>> {
        let range = format!("HEAD...{branch}");
        let args = ["diff", "--name-only", "--no-renames", "-z", &range];
        let out = self.git().raw(work_dir, &args, Opts::default()).await;
        out.map(|o| nul_fields(&o.stdout)).ok()
    }

    fn bookkeeping_attributes_file(&self) -> String {
        let path = join(&self.git().tmpdir(), "marvin-bookkeeping.gitattributes");
        let body: String = BOOKKEEPING_FILES
            .iter()
            .map(|f| format!("/{f} merge=union\n"))
            .chain(
                BOOKKEEPING_DIRS
                    .iter()
                    .map(|d| format!("/{d}** merge=union\n")),
            )
            .collect();
        if fsx::read_text(path.as_ref()).ok().as_deref() != Some(body.as_str()) {
            // Merging without it only brings back the old refusal.
            let _ = fs::write(&path, body);
        }
        path
    }

    async fn set_aside_bookkeeping(
        &self,
        work_dir: &str,
        branch: &str,
        status: &[String],
    ) -> Vec<SetAside> {
        let dirty: HashSet<&str> = status
            .iter()
            .map(|entry| status_path(entry))
            .filter(|p| is_marvin_bookkeeping(p))
            .collect();
        let mut out = Vec::new();
        if dirty.is_empty() {
            return out;
        }
        // Left where they are when they cannot be listed: git's refusal names them.
        let changed = self.branch_changed_paths(work_dir, branch).await;
        for path in changed.unwrap_or_default() {
            if !dirty.contains(path.as_str()) {
                continue;
            }
            // Left where it is when it cannot be kept: git's refusal names it.
            let Ok(saved) = fs::read(join(work_dir, &path)) else {
                continue;
            };
            let spec = format!("HEAD:{path}");
            let base = match self
                .git()
                .run(work_dir, &["show", "--no-ext-diff", "--no-textconv", &spec])
                .await
            {
                Err(e) if e.code.is_none() => continue,
                out => out.unwrap_or_default(),
            };
            if self
                .git()
                .run(work_dir, &["--literal-pathspecs", "checkout", "--", &path])
                .await
                .is_ok()
            {
                let base = if base.is_empty() {
                    base
                } else {
                    format!("{base}\n")
                };
                out.push(SetAside { path, saved, base });
            }
        }
        out
    }

    async fn restore_bookkeeping(&self, work_dir: &str, items: Vec<SetAside>, merged: bool) {
        for it in items {
            let target = join(work_dir, &it.path);
            if merged
                && let Some(unioned) = self.union(work_dir, &target, &it).await
                && fs::write(&target, unioned).is_ok()
            {
                continue;
            }
            let _ = fs::write(&target, &it.saved);
        }
    }

    async fn union(&self, work_dir: &str, target: &str, it: &SetAside) -> Option<Vec<u8>> {
        let dir = tempfile::Builder::new()
            .prefix("marvin-bk-")
            .tempdir_in(self.git().tmpdir())
            .ok()?;
        let file = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let (ours, base, theirs) = (file("ours"), file("base"), file("theirs"));
        let current = if std::path::Path::new(target).exists() {
            fs::read(target).ok()?
        } else {
            Vec::new()
        };
        fs::write(&ours, current).ok()?;
        fs::write(&base, &it.base).ok()?;
        fs::write(&theirs, &it.saved).ok()?;
        let args = ["merge-file", "--union", "-p", &ours, &base, &theirs];
        self.git()
            .raw(work_dir, &args, Opts::default())
            .await
            .ok()
            .map(|o| o.stdout)
    }

    /// Why merging this branch is the user's decision and not this tab's, with
    /// the commit it would take. Nothing for a tree the tab made, whose commits
    /// are on no branch but its own trees' (ADR-0081).
    pub async fn merge_is_the_users(
        &self,
        work_dir: &str,
        slug: &str,
        session: &str,
    ) -> Option<String> {
        let all = list_worktrees(work_dir);
        // The tool itself says that there is none.
        let record = all.iter().find(|w| text(w, "slug") == slug)?;
        let branch = text(record, "branch");
        let of_a_tab =
            |w: &Record| is_session(w) || text(w, "branch").starts_with(SESSION_BRANCH_PREFIX);
        let mine = |w: &Record| !session.is_empty() && !of_a_tab(w) && text(w, "madeBy") == session;
        let git = self.git();
        let at = format!("refs/heads/{branch}");
        let beyond = async |args: &[&str]| {
            let args = [&["rev-list", "--count", at.as_str(), "--not", "HEAD"], args].concat();
            git.read(work_dir, &args).await.ok()
        };
        let commits = beyond(&[]).await;
        let why = if of_a_tab(record) {
            "It is the work of a chat tab."
        } else if !mine(record) {
            "This tab did not make that worktree."
        } else {
            let own = all.iter().filter(|w| mine(w));
            let mut others: Vec<String> = own
                .map(|w| format!("--exclude={}", text(w, "branch")))
                .collect();
            others.push("--branches".into());
            let others: Vec<&str> = others.iter().map(String::as_str).collect();
            let alone = beyond(&others).await;
            if commits.is_some() && commits == alone {
                return None;
            }
            if commits.is_some() && alone.is_some() {
                "It also holds commits of another branch."
            } else {
                "git could not say whose commits it holds."
            }
        };
        let commits = commits.map_or_else(|| "?".into(), |n| js::trim(&n).to_string());
        let tip = git
            .read_or(work_dir, &["rev-parse", "--short", &at], "?")
            .await;
        Some(format!(
            "Merge {branch} into the current branch, locally? {why} It brings {commits} commit(s); the newest is {}.",
            js::trim(&tip)
        ))
    }

    /// Merges one branch into the current one, or changes nothing.
    pub async fn merge_worktree(&self, work_dir: &str, slug: &str) -> MergeOutcome {
        self.merge_as_seen(work_dir, slug, None).await
    }

    /// The same for a card: the commit it was made on is merged, into the
    /// commit it was made on, or nothing is.
    pub async fn merge_as_seen(
        &self,
        work_dir: &str,
        slug: &str,
        seen: Option<&Seen>,
    ) -> MergeOutcome {
        let _held = self
            .inner
            .locks
            .hold(&format!("merge:{}", canonical(work_dir)))
            .await;
        let stored = list_worktrees(work_dir)
            .into_iter()
            .find(|r| text(r, "slug") == slug);
        let w = match stored {
            Some(stored) => {
                let checkouts = self.checkout_paths(work_dir).await;
                Some(
                    self.reconcile_one(work_dir, &stored, &checkouts, js::now_ms())
                        .await,
                )
            }
            None => None,
        };
        let status = [
            "status",
            "--porcelain",
            "--no-renames",
            "-z",
            "--untracked-files=no",
        ];
        let status = match self.git().read(work_dir, &status).await {
            Err(e) if e.code.is_none() => {
                return MergeOutcome {
                    ok: false,
                    message: format!("Nothing merged: {}. Try again.", git_reason(&e)),
                    slug: slug.into(),
                    branch: String::new(),
                };
            }
            out => out.map(|o| nul_fields(o.as_bytes())).ok(),
        };
        let Some(w) = w else {
            return MergeOutcome {
                ok: false,
                message: format!("No worktree named {slug}."),
                slug: slug.into(),
                branch: String::new(),
            };
        };
        let branch = text(&w, "branch").to_string();
        let outcome = |ok: bool, message: String| MergeOutcome {
            ok,
            message,
            slug: slug.into(),
            branch: branch.clone(),
        };
        // A status that failed is not a checkout without changes.
        let Some(status) = status else {
            return outcome(
                false,
                "Nothing merged: git could not say whether this checkout has uncommitted changes. Try again.".into(),
            );
        };
        let what = match seen {
            None => branch.clone(),
            Some(seen) => {
                let one = [slug.to_string()];
                let now = self.seen(work_dir, Some(&one), Purpose::Integrate).await;
                let card = seen.of(slug);
                match (now, card.branches.get(slug)) {
                    (Ok(now), Some(b)) if now == card => b.tip.clone(),
                    (Ok(now), _) => return outcome(false, unlike(&card.changes(&now))),
                    (Err(why), _) => {
                        return outcome(false, format!("Nothing merged: {why}. Try again."));
                    }
                }
            }
        };
        if let Some(why) = self.merge_refusal(work_dir, &w, &what, &status).await {
            return outcome(false, why);
        }
        let onto = self
            .git()
            .or(work_dir, &["rev-parse", "--abbrev-ref", "HEAD"], "HEAD")
            .await;
        let set_aside = self.set_aside_bookkeeping(work_dir, &what, &status).await;
        let attributes = format!("core.attributesFile={}", self.bookkeeping_attributes_file());
        let subject = format!("Merge branch '{branch}'");
        let args = [
            "-c",
            &attributes,
            "merge",
            "--no-ff",
            "-m",
            &subject,
            "-m",
            text(&w, "task"),
            &what,
        ];
        match self.git().run(work_dir, &args).await {
            Ok(_) => self.restore_bookkeeping(work_dir, set_aside, true).await,
            Err(e) => {
                self.git().ok(work_dir, &["merge", "--abort"]).await;
                self.restore_bookkeeping(work_dir, set_aside, false).await;
                let files = conflicted_files(&format!("{}\n{}", e.stdout, e.stderr));
                if !files.is_empty() {
                    return outcome(
                        false,
                        format!(
                            "{branch} conflicts with {onto} in {}. Nothing changed — the merge was aborted. Sync that branch to resolve it in the tab that wrote it, then merge again.",
                            describe_conflicts(&files)
                        ),
                    );
                }
                let detail = last_lines(&format!("{}{}", e.stderr, e.stdout), 3);
                let detail = if detail.is_empty() { e.message } else { detail };
                return outcome(
                    false,
                    format!("Merge of {branch} into {onto} failed and was aborted. {detail}"),
                );
            }
        }
        let session = text(&w, "sessionId");
        if !session.is_empty() {
            // The spine is bookkeeping.
            auto_tick_spine(
                self.data(),
                &slugify_work_dir(work_dir),
                session,
                TickEvent::Merge,
                &js::now_iso(),
            );
        }
        outcome(
            true,
            format!(
                "Merged {branch} into {onto} ({} commit(s), {} file(s)). Not pushed.",
                count(&w, "commits"),
                count(&w, "filesChanged")
            ),
        )
    }

    async fn merge_refusal(
        &self,
        work_dir: &str,
        w: &Record,
        what: &str,
        status: &[String],
    ) -> Option<String> {
        let branch = text(w, "branch");
        let session = text(w, "sessionId");
        match text(w, "state") {
            "running" => return Some(format!("{branch} is still being built by its implementer.")),
            "session" if !session.is_empty() && self.world().session_busy(session) => {
                return Some(format!(
                    "{branch} belongs to a chat tab with a turn in flight — wait for it or stop it first."
                ));
            }
            "empty" => return Some(format!("{branch} has no commits to merge.")),
            "merged" => {
                return Some(format!(
                    "{branch} is already merged into {}.",
                    text(w, "mergedInto")
                ));
            }
            _ => {}
        }
        let dirty = dirty_tracked_paths(status);
        if dirty.is_empty() {
            return None;
        }
        let Some(changed) = self.branch_changed_paths(work_dir, what).await else {
            return Some(format!(
                "git could not list the files that branch changes ({branch}), so uncommitted work might be overwritten. Nothing merged — try again."
            ));
        };
        let blocking: Vec<String> = changed.into_iter().filter(|p| dirty.contains(p)).collect();
        (!blocking.is_empty()).then(|| {
            format!(
                "Uncommitted changes to {} would be overwritten by {branch} — commit or stash {} before merging.",
                describe_blocking(&blocking),
                if blocking.len() == 1 { "that file" } else { "those files" }
            )
        })
    }

    /// Every finished branch, oldest first, up to the first that will not go.
    pub async fn merge_all(&self, work_dir: &str) -> Result<MergeAllOutcome, String> {
        self.merge_all_as_seen(work_dir, None).await
    }

    /// The same for a card: only the branches on it, each at its commit.
    pub async fn merge_all_as_seen(
        &self,
        work_dir: &str,
        seen: Option<&Seen>,
    ) -> Result<MergeAllOutcome, String> {
        let all = self.reconcile(work_dir, js::now_ms()).await?;
        let mut skipped = Vec::new();
        let mut candidates = Vec::new();
        let on_card = |w: &Record| seen.is_none_or(|s| s.branches.contains_key(text(w, "slug")));
        for w in &all {
            let Some(reason) = skip_reason(w).or_else(|| {
                (!on_card(w)).then(|| "was not ready when the card was made".to_string())
            }) else {
                candidates.push(w);
                continue;
            };
            skipped.push(Skipped {
                slug: text(w, "slug").into(),
                branch: text(w, "branch").into(),
                reason,
            });
        }
        candidates.sort_by(|a, b| js::locale_compare(text(a, "createdAt"), text(b, "createdAt")));
        let done = |merged, stopped, message| MergeAllOutcome {
            merged,
            stopped,
            skipped: skipped.clone(),
            message,
        };
        if candidates.is_empty() {
            return Ok(done(
                Vec::new(),
                None,
                "No finished branches to merge.".into(),
            ));
        }
        if self
            .start_integration_job(work_dir, "merge-all", candidates.len())
            .is_none()
        {
            let running = self.integration_job(work_dir);
            let what = if running.is_some_and(|j| j["kind"] == "prepare-mr") {
                "Prepare MR"
            } else {
                "Merge all"
            };
            return Ok(done(
                Vec::new(),
                None,
                format!(
                    "An integration is already running on this project ({what}). Wait for it to finish."
                ),
            ));
        }
        let mut merged: Vec<Folded> = Vec::new();
        let mut stopped = None;
        let mut seen = seen.cloned();
        for w in candidates {
            self.note_integration_progress(
                work_dir,
                &[
                    ("phase", "merging".into()),
                    ("current", text(w, "branch").into()),
                    ("done", merged.len().into()),
                ],
            );
            let slug = text(w, "slug");
            let out = self.merge_as_seen(work_dir, slug, seen.as_ref()).await;
            // The next one goes onto the merge just made.
            if let (true, Some(seen)) = (out.ok, seen.as_mut()) {
                let head = self.git().or(work_dir, &["rev-parse", "HEAD"], "").await;
                seen.head = head;
            }
            let branch = if out.branch.is_empty() {
                text(w, "branch").to_string()
            } else {
                out.branch
            };
            let folded = Folded {
                slug: out.slug,
                branch,
                message: out.message,
            };
            if out.ok {
                merged.push(folded);
                continue;
            }
            stopped = Some(folded);
            break;
        }
        let onto = self
            .git()
            .or(work_dir, &["rev-parse", "--abbrev-ref", "HEAD"], "HEAD")
            .await;
        let head = if merged.is_empty() {
            "Nothing merged.".to_string()
        } else {
            format!(
                "Merged {} branch(es) into {onto}. Not pushed — one push covers all of them.",
                merged.len()
            )
        };
        let message = match &stopped {
            Some(s) => format!("{head} Stopped at {}: {}", s.branch, s.message),
            None => head,
        };
        self.finish_integration_job(work_dir, stopped.is_none(), &message, None);
        Ok(done(merged, stopped, message))
    }
}
