//! `worktrees.ts`: "Prepare MR" — chosen branches squashed into one commit on
//! a fresh branch, pushed only when asked (ADR-0109).

use std::time::Duration;

use marvin_base::js;
use serde_json::{Value, json};

use crate::Trees;
use crate::git::Opts;
use crate::lifecycle::count;
use crate::merge::{Folded, Skipped, last_lines, unlike};
use crate::paths::{basename, join, worktrees_dir};
use crate::seen::{Purpose, Seen};
use crate::worktrees::{Prepare, Record, text, worktree_slug};

const MR_BRANCH_PREFIX: &str = "mr/";
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);
const COMMIT_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct MergeRequestInput<'a> {
    pub slugs: Vec<String>,
    pub name: Option<String>,
    pub message: Option<String>,
    pub push: bool,
    pub open_merge_request: bool,
    pub target: Option<String>,
    /// What the card was made on; without a card the branches as they stand.
    pub seen: Option<Seen>,
    /// Prepares the temporary tree; its failure is not the request's.
    pub prepare: Option<Prepare<'a>>,
}

#[derive(Debug, Clone, Default)]
pub struct Pushed {
    pub remote: String,
    pub target: String,
    pub merge_request: bool,
    pub url: Option<String>,
    pub output: String,
}

#[derive(Debug, Clone, Default)]
pub struct MergeRequestOutcome {
    pub ok: bool,
    pub branch: String,
    pub commit: Option<String>,
    pub message: String,
    pub merged: Vec<Folded>,
    pub stopped: Option<Folded>,
    pub skipped: Vec<Skipped>,
    pub pushed: Option<Pushed>,
    pub summary: String,
}

impl MergeRequestOutcome {
    pub fn value(&self) -> Value {
        let mut out = json!({"ok": self.ok, "branch": self.branch});
        if let Some(commit) = &self.commit {
            out["commit"] = commit.clone().into();
        }
        out["message"] = self.message.clone().into();
        out["merged"] = self.merged.iter().map(Folded::value).collect();
        out["skipped"] = self.skipped.iter().map(Skipped::value).collect();
        // A refusal that stopped at a branch names it after the summary.
        let late = !self.ok && self.commit.is_none();
        if let Some(stopped) = self.stopped.as_ref().filter(|_| !late) {
            out["stopped"] = stopped.value();
        }
        if let Some(p) = &self.pushed {
            let mut pushed =
                json!({"remote": p.remote, "target": p.target, "mergeRequest": p.merge_request});
            if let Some(url) = &p.url {
                pushed["url"] = url.clone().into();
            }
            pushed["output"] = p.output.clone().into();
            out["pushed"] = pushed;
        }
        out["summary"] = self.summary.clone().into();
        if let Some(stopped) = self.stopped.as_ref().filter(|_| late) {
            out["stopped"] = stopped.value();
        }
        out
    }
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn merge_request_message(rows: &[&Record]) -> String {
    let subject = match rows {
        [one] => format!("chore: integrate {}", js::slice_to(text(one, "task"), 50)),
        _ => format!("chore: integrate {} branches", rows.len()),
    };
    let body: Vec<String> = rows
        .iter()
        .map(|w| {
            let (commits, files) = (count(w, "commits"), count(w, "filesChanged"));
            format!(
                "- {}: {} ({commits} commit{}, {files} file{})",
                text(w, "branch"),
                text(w, "task"),
                plural(commits),
                plural(files)
            )
        })
        .collect();
    format!("{}\n\n{}\n", js::slice_to(&subject, 72), body.join("\n"))
}

fn strip_typed(name: &str) -> &str {
    let mut name = name;
    if name.len() >= 3
        && name.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("mr"))
        && matches!(name.as_bytes()[2], b'/' | b'-')
    {
        name = &name[3..];
    }
    let b = name.as_bytes();
    let date = b.len() >= 10
        && b[..10].iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if date {
        name = &name[10..];
        name = name.strip_prefix('-').unwrap_or(name);
    }
    name
}

impl Trees {
    /// The remote and the branch a merge request would go to.
    pub async fn detect_merge_target(&self, work_dir: &str) -> Option<(String, String)> {
        let upstream = self
            .git()
            .or(
                work_dir,
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
                "",
            )
            .await;
        if let Some((remote, target)) = upstream.split_once('/')
            && !remote.is_empty()
        {
            return Some((remote.into(), target.into()));
        }
        let remotes = self.git().or(work_dir, &["remote"], "").await;
        let remote = remotes
            .split('\n')
            .map(js::trim)
            .find(|r| !r.is_empty())?
            .to_string();
        let head_ref = format!("refs/remotes/{remote}/HEAD");
        let head = self
            .git()
            .or(work_dir, &["symbolic-ref", "--short", "-q", &head_ref], "")
            .await;
        let target = if head.is_empty() {
            self.git()
                .or(work_dir, &["rev-parse", "--abbrev-ref", "HEAD"], "main")
                .await
        } else {
            head.get(remote.len() + 1..).unwrap_or("").to_string()
        };
        Some((remote, target))
    }

    pub async fn prepare_merge_request(
        &self,
        work_dir: &str,
        input: MergeRequestInput<'_>,
    ) -> Result<MergeRequestOutcome, String> {
        let started = js::now_ms();
        if self
            .start_integration_job(work_dir, "prepare-mr", input.slugs.len())
            .is_none()
        {
            let running = self.integration_job(work_dir);
            let what = if running.as_ref().is_some_and(|j| j["kind"] == "merge-all") {
                "Merge all"
            } else {
                "Prepare MR"
            };
            let since = running
                .as_ref()
                .and_then(|j| j["startedAt"].as_str())
                .unwrap_or("just now");
            return Ok(MergeRequestOutcome {
                summary: format!(
                    "An integration is already running on this project ({what}, started {since}). Wait for it to finish."
                ),
                message: input.message.unwrap_or_default(),
                ..MergeRequestOutcome::default()
            });
        }
        let out = match self.prepare_inner(work_dir, input).await {
            Ok(out) => out,
            Err(why) => {
                self.finish_integration_job(
                    work_dir,
                    false,
                    &format!("Prepare MR failed: {why}"),
                    None,
                );
                return Err(why);
            }
        };
        let branch = Some(out.branch.as_str()).filter(|b| !b.is_empty());
        self.finish_integration_job(work_dir, out.ok, &out.summary, branch);
        eprintln!(
            "[prepare-mr] {} after {} s — {}: {}",
            if out.ok { "ok" } else { "failed" },
            ((js::now_ms() - started) as f64 / 1000.0).round(),
            branch.unwrap_or("(no branch)"),
            out.summary.split('\n').next().unwrap_or("")
        );
        Ok(out)
    }

    async fn prepare_inner(
        &self,
        work_dir: &str,
        mut input: MergeRequestInput<'_>,
    ) -> Result<MergeRequestOutcome, String> {
        let all = self.reconcile(work_dir, js::now_ms()).await?;
        let mut out = MergeRequestOutcome::default();
        let mut rows: Vec<&Record> = Vec::new();
        let mut seen: Vec<&String> = Vec::new();
        for slug in &input.slugs {
            if seen.contains(&slug) {
                continue;
            }
            seen.push(slug);
            let Some(w) = all.iter().find(|r| text(r, "slug") == slug) else {
                out.skipped.push(Skipped {
                    slug: slug.clone(),
                    branch: String::new(),
                    reason: "no such worktree".into(),
                });
                continue;
            };
            let reason = match text(w, "state") {
                "ready" => {
                    rows.push(w);
                    continue;
                }
                "session" => {
                    "belongs to an open tab — close the tab (keeping the branch) to include it"
                        .to_string()
                }
                "running" => "still being built by its implementer".into(),
                "empty" => "has no commits".into(),
                _ => {
                    let into = w
                        .get("mergedInto")
                        .and_then(Value::as_str)
                        .unwrap_or("another branch");
                    format!("already merged into {into}")
                }
            };
            out.skipped.push(Skipped {
                slug: text(w, "slug").into(),
                branch: text(w, "branch").into(),
                reason,
            });
        }
        rows.sort_by(|a, b| js::locale_compare(text(a, "createdAt"), text(b, "createdAt")));
        let typed_message = input.message.clone().filter(|m| !js::trim(m).is_empty());
        out.message = typed_message
            .clone()
            .unwrap_or_else(|| merge_request_message(&rows));
        if rows.is_empty() {
            out.summary = "Nothing to integrate — no finished branch was selected.".into();
            return Ok(out);
        }

        let day = js::slice_to(&js::now_iso(), 10);
        let typed = strip_typed(input.name.as_deref().map_or("", js::trim));
        let first = Some(text(rows[0], "task"))
            .filter(|t| !t.is_empty())
            .unwrap_or("integration");
        let base_name = worktree_slug(if typed.is_empty() { first } else { typed });
        let mut branch = format!("{MR_BRANCH_PREFIX}{day}-{base_name}");
        let mut n = 2;
        while self
            .git()
            .ok(work_dir, &["rev-parse", "--verify", "--quiet", &branch])
            .await
            && n < 10_000
        {
            branch = format!("{MR_BRANCH_PREFIX}{day}-{base_name}-{n}");
            n += 1;
        }
        out.branch = branch.clone();
        self.note_integration_progress(
            work_dir,
            &[
                ("phase", "preparing".into()),
                ("branch", branch.clone().into()),
                ("total", rows.len().into()),
            ],
        );
        let dir = worktrees_dir(work_dir);
        let tmp = join(
            &dir,
            &format!("mr-{day}-{base_name}-{}", std::process::id()),
        );
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let base = self
            .git()
            .run(work_dir, &["rev-parse", "HEAD"])
            .await
            .map_err(|e| e.message)?;
        if let Some(seen) = &input.seen {
            let now = self
                .seen(work_dir, Some(&input.slugs), Purpose::Integrate)
                .await?;
            let mut changes = seen.changes(&now);
            if base != seen.head && changes.is_empty() {
                changes.push(format!("{} moved", seen.target));
            }
            if !changes.is_empty() {
                out.summary = unlike(&changes);
                return Ok(out);
            }
        }
        let key = self.begin_creating(work_dir, &tmp, basename(&tmp), &branch);
        let added = self
            .git()
            .run(
                work_dir,
                &["worktree", "add", "-q", "-b", &branch, &tmp, &base],
            )
            .await;
        if let Err(e) = added {
            self.end_creating(&key);
            out.summary = format!("Could not cut {branch} from HEAD: {}", e.message);
            return Ok(out);
        }
        if let Some(prepare) = input.prepare.as_mut() {
            let _ = prepare(tmp.clone()).await;
        }

        for w in &rows {
            let source = text(w, "branch");
            self.note_integration_progress(
                work_dir,
                &[
                    ("phase", "squashing".into()),
                    ("current", source.into()),
                    ("done", out.merged.len().into()),
                ],
            );
            let subject = format!("squash {source}");
            let seen = input.seen.as_ref();
            let tip = seen.and_then(|s| s.branches.get(text(w, "slug")));
            let what = tip.map_or(source, |b| b.tip.as_str());
            let done = match self
                .git()
                .run(&tmp, &["merge", "--squash", "-q", what])
                .await
            {
                Ok(_) => {
                    self.git()
                        .run(&tmp, &["commit", "-q", "--no-verify", "-m", &subject])
                        .await
                }
                failed => failed,
            };
            match done {
                Ok(_) => out.merged.push(Folded {
                    slug: text(w, "slug").into(),
                    branch: source.into(),
                    message: format!(
                        "{} commit(s), {} file(s)",
                        count(w, "commits"),
                        count(w, "filesChanged")
                    ),
                }),
                Err(e) => {
                    self.git().ok(&tmp, &["reset", "--hard", "HEAD"]).await;
                    self.git().ok(&tmp, &["clean", "-fdq"]).await;
                    let lines: Vec<&str> = e.message.split('\n').collect();
                    let tail = lines[lines.len().saturating_sub(3)..].join(" ");
                    out.stopped = Some(Folded {
                        slug: text(w, "slug").into(),
                        branch: source.into(),
                        message: format!("conflicts with what is already integrated: {tail}"),
                    });
                    break;
                }
            }
        }
        if out.merged.is_empty() {
            self.clean_mr_tree(work_dir, &tmp, &key).await;
            self.git().ok(work_dir, &["branch", "-D", &branch]).await;
            let why = out
                .stopped
                .as_ref()
                .map(|s| format!("{} {}", s.branch, s.message))
                .unwrap_or_default();
            out.summary = js::trim(&format!("Nothing integrated. {why}")).to_string();
            return Ok(out);
        }
        if typed_message.is_none() {
            let kept: Vec<&Record> = rows
                .iter()
                .filter(|r| out.merged.iter().any(|m| m.slug == text(r, "slug")))
                .copied()
                .collect();
            out.message = merge_request_message(&kept);
        }

        self.note_integration_progress(
            work_dir,
            &[
                ("phase", "committing".into()),
                ("current", Value::Null),
                ("done", out.merged.len().into()),
            ],
        );
        let quiet: &[(&str, &str)] = &[("GIT_TERMINAL_PROMPT", "0")];
        let committed = match self.git().run(&tmp, &["reset", "--soft", &base]).await {
            Ok(_) => {
                let opts = Opts {
                    timeout: Some(COMMIT_TIMEOUT),
                    env: quiet,
                    ..Opts::default()
                };
                match self
                    .git()
                    .raw(&tmp, &["commit", "-q", "-m", &out.message], opts)
                    .await
                {
                    Ok(_) => self.git().run(&tmp, &["rev-parse", "HEAD"]).await,
                    Err(e) => Err(e),
                }
            }
            failed => failed,
        };
        self.clean_mr_tree(work_dir, &tmp, &key).await;
        let commit = match committed {
            Ok(commit) => commit,
            Err(e) => {
                self.git().ok(work_dir, &["branch", "-D", &branch]).await;
                let detail = last_lines(&format!("{}{}", e.stderr, e.stdout), 6);
                out.summary = if detail.is_empty() {
                    format!("The squash commit was refused: {}", e.message)
                } else {
                    format!("The squash commit was refused:\n{detail}")
                };
                return Ok(out);
            }
        };
        out.ok = true;
        out.commit = Some(commit);

        let folded = format!(
            "Squashed {} branch(es) into one commit on {branch}.",
            out.merged.len()
        );
        if !input.push {
            let stop = out
                .stopped
                .as_ref()
                .map(|s| format!(" Stopped at {}: {}", s.branch, s.message))
                .unwrap_or_default();
            out.summary = format!("{folded} Not pushed.{stop}");
            return Ok(out);
        }
        if let Some(s) = &out.stopped {
            out.summary = format!(
                "{folded} Not pushed — it stopped at {}: {}. Sync that branch and run Prepare MR again, or push {branch} yourself if a partial integration is what you want.",
                s.branch, s.message
            );
            return Ok(out);
        }
        let Some((remote, aim)) = self.detect_merge_target(work_dir).await else {
            out.summary = format!("{folded} Not pushed: this repository has no remote.");
            return Ok(out);
        };
        let target = input
            .target
            .as_deref()
            .map(js::trim)
            .filter(|t| !t.is_empty())
            .map_or(aim, str::to_string);
        self.note_integration_progress(
            work_dir,
            &[
                ("phase", "pushing".into()),
                ("current", remote.clone().into()),
                ("done", out.merged.len().into()),
            ],
        );
        let refspec = format!("{branch}:{branch}");
        let title = out
            .message
            .split('\n')
            .next()
            .unwrap_or(&branch)
            .to_string();
        let (to, titled) = (
            format!("merge_request.target={target}"),
            format!("merge_request.title={title}"),
        );
        let mut args = vec!["push", "-u", remote.as_str(), refspec.as_str()];
        if input.open_merge_request {
            args.extend(["-o", "merge_request.create", "-o", &to, "-o", &titled]);
        }
        let opts = Opts {
            timeout: Some(PUSH_TIMEOUT),
            env: quiet,
            ..Opts::default()
        };
        match self.git().raw(work_dir, &args, opts).await {
            Ok(done) => {
                let output = js::trim(&format!(
                    "{}{}",
                    String::from_utf8_lossy(&done.stdout),
                    done.stderr
                ))
                .to_string();
                let url = regex::Regex::new(r"https?://\S+/merge_requests/[0-9]+")
                    .ok()
                    .and_then(|r| r.find(&output).map(|m| m.as_str().to_string()));
                let tail = match (&url, input.open_merge_request) {
                    (Some(url), true) => format!(" Merge request: {url}"),
                    (None, true) => " Merge request requested — see the push output.".into(),
                    (_, false) => String::new(),
                };
                out.summary = format!("{folded} Pushed to {remote}.{tail}");
                out.pushed = Some(Pushed {
                    remote,
                    target,
                    merge_request: input.open_merge_request,
                    url,
                    output,
                });
            }
            Err(e) => {
                let detail = last_lines(&format!("{}{}", e.stderr, e.stdout), 6);
                let detail = if detail.is_empty() {
                    format!(": {}", e.message)
                } else {
                    format!(":\n{detail}")
                };
                let late = if e.timed_out { " (timed out)" } else { "" };
                out.ok = false;
                out.summary = format!(
                    "{folded} Push to {remote} failed{late}{detail}. The branch is on disk; push it yourself when the remote is reachable."
                );
            }
        }
        Ok(out)
    }

    async fn clean_mr_tree(&self, work_dir: &str, tmp: &str, key: &str) {
        // A temporary tree that stays is named by the next creation's sweep.
        let _ = self.remove_checkout(work_dir, tmp, &["--force"]).await;
        self.prune(work_dir).await;
        self.end_creating(key);
    }
}
