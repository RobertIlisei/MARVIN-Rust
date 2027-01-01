//! ADR-0104, ADR-0158: a review counts when it ran, and commits are judged by
//! what is in them, whatever made them.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use marvin_base::git::{GitHead, head_commit, ref_id};
use marvin_base::js;
use serde_json::Value;
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::commit::{DEADLINE, Reads, Review, ShipDiff, Stop, beside, classify_ship_diff, since};
use crate::design::{is_edit, review_satisfied, string};
use crate::git;
use crate::state::{DesignCtx, Effect, Marks, Snapshot, Tree};

const REVIEWS: [Review; 2] = [Review::PrReview, Review::SecurityAudit];

/// The line the session's branch was cut from; empty when not on record.
pub(crate) fn line_of(meta: Option<&Value>) -> &str {
    meta.map_or("", |m| string(&m["tree"], "baseRef"))
}

/// The checkout as it was before a shell call.
pub(crate) struct Before {
    commit: String,
    /// The length of git's own record of where HEAD was.
    record: u64,
    /// The reviews that cover a commit of this call.
    covering: Vec<Review>,
    /// What is known without this call: the line the branch was cut from.
    known: Vec<String>,
    /// The session's record of what was reviewed.
    reviewed: Value,
}

impl Before {
    pub fn of(ctx: &DesignCtx, tree: &Tree, meta: &Snapshot<'_>) -> Option<Before> {
        let head = head_commit(Path::new(&ctx.session_cwd))?;
        let meta = meta.0.as_ref();
        let base = line_of(meta);
        // Without one, what was fetched is the work of others.
        let known = if base.is_empty() {
            vec!["--remotes".to_string()]
        } else {
            // As it is now: the call can commit on it, or move it.
            let at = ref_id(&head.common_dir, &format!("refs/heads/{base}"));
            let mut known = vec![
                format!("refs/remotes/{base}"),
                format!("--remotes=*/{base}"),
            ];
            known.extend(Some(at).filter(|at| !at.is_empty()));
            known
        };
        let record = std::fs::metadata(head.git_dir.join("logs/HEAD"));
        Some(Before {
            commit: head.commit,
            record: record.map_or(0, |m| m.len()),
            covering: REVIEWS
                .into_iter()
                .filter(|r| review_satisfied(tree, *r, &ctx.turn_id))
                .collect(),
            known,
            reviewed: meta.map_or(Value::Null, |m| m["reviewed"].clone()),
        })
    }

    /// The stretches of commits that this call made: from, to. Going to another
    /// branch makes none, and starts the next one.
    fn stretches(&self, now: &GitHead) -> Vec<(String, String)> {
        let mut added = String::new();
        let read = std::fs::File::open(now.git_dir.join("logs/HEAD")).and_then(|mut file| {
            file.seek(SeekFrom::Start(self.record))?;
            file.read_to_string(&mut added)
        });
        if read.is_err() {
            added.clear();
        }
        let mut stretches = Vec::new();
        let mut from = self.commit.clone();
        for line in added.lines() {
            let Some((ids, what)) = line.split_once('\t') else {
                continue;
            };
            let mut ids = ids.split(' ');
            let (Some(left), Some(at)) = (ids.next(), ids.next()) else {
                continue;
            };
            if what.starts_with("checkout: ") {
                stretches.push((std::mem::replace(&mut from, at.into()), left.into()));
            }
        }
        stretches.push((from, now.commit.clone()));
        stretches.retain(|(from, to)| from != to);
        stretches
    }
}

fn owes(diff: &ShipDiff, skill: Review) -> bool {
    classify_ship_diff(diff).iter().any(|n| n.skill == skill)
}

/// Does the review this session had cover `tip`, apart from what is known?
async fn covers(
    reads: Reads<'_>,
    dir: &str,
    reviewed: &Value,
    skill: Review,
    tip: &str,
    known: &[String],
) -> Result<bool, Stop> {
    let at = string(reviewed, skill.name());
    if at.is_empty() || at == tip {
        return Ok(!at.is_empty());
    }
    Ok(!owes(&since(reads, dir, at, tip, known).await?, skill))
}

/// The reviews that what this call committed needs and did not get.
async fn unreviewed(
    reads: Reads<'_>,
    dir: &str,
    before: &Before,
    stretches: &[(String, String)],
) -> Result<Vec<Review>, Stop> {
    let mut missed = Vec::new();
    for (from, to) in stretches {
        let made = since(reads, dir, from, to, &before.known).await?;
        for need in classify_ship_diff(&made) {
            if !missed.contains(&need.skill)
                && !before.covering.contains(&need.skill)
                && !covers(reads, dir, &before.reviewed, need.skill, to, &before.known).await?
            {
                missed.push(need.skill);
            }
        }
    }
    Ok(missed)
}

/// The review a skill is, when it is MARVIN's or the user's own.
pub(crate) fn review_of(skill: &str) -> Option<Review> {
    let name = marvin_settings::brief::own_name(skill)?;
    REVIEWS.into_iter().find(|r| r.name() == name)
}

/// The full name of another plugin's skill that is called like a review.
pub(crate) fn foreign_review(skill: &str) -> Option<String> {
    let name = js::trim(skill).to_lowercase();
    let last = name.rsplit(':').next().unwrap_or_default();
    (review_of(&name).is_none() && review_of(last).is_some()).then_some(name)
}

fn succeeded(event: &Value) -> bool {
    string(event, "hook_event_name") == "PostToolUse"
        && event["tool_response"]["success"] != Value::Bool(false)
}

pub(crate) async fn after_call(ctx: &mut DesignCtx, marks: &Marks, event: &Value) -> Vec<Effect> {
    let mut effects = Vec::new();
    if is_edit(string(event, "tool_name")) && succeeded(event) {
        ctx.mutation_count += 1;
    }
    if string(event, "tool_name") == "Skill" {
        let skill = string(&event["tool_input"], "skill");
        if !succeeded(event) {
            return effects;
        }
        let lock = marks.tree(&ctx.session_cwd);
        let mut tree = lock.lock().await;
        let mark = marks.mark(&ctx.turn_id);
        if let Some(review) = review_of(skill) {
            match review {
                Review::PrReview => tree.pr_review = Some(mark),
                Review::SecurityAudit => tree.security_audit = Some(mark),
            }
            effects.push(Effect::Reviewed {
                skill: review.name().into(),
                commit: head_commit(Path::new(&ctx.session_cwd))
                    .map(|head| head.commit)
                    .unwrap_or_default(),
            });
        } else if let Some(name) = foreign_review(skill) {
            tree.ran.insert(name, mark);
        }
        return effects;
    }
    let Some(before) = ctx.shell_calls.remove(string(event, "tool_use_id")) else {
        return effects;
    };
    let dir = ctx.session_cwd.clone();
    let Some(now) = head_commit(Path::new(&dir)) else {
        return effects;
    };
    let stretches = before.stretches(&now);
    if stretches.is_empty() {
        return effects;
    }
    let reads = Reads {
        cap: &marks.git,
        until: Some(Instant::now() + ctx.commit_deadline),
    };
    let missed = unreviewed(reads, &dir, &before, &stretches)
        .await
        // What could not be read was not looked at either.
        .unwrap_or_else(|_| vec![Review::PrReview]);
    for review in &before.covering {
        effects.push(Effect::Reviewed {
            skill: review.name().into(),
            commit: now.commit.clone(),
        });
    }
    if !missed.is_empty() {
        let names = missed.iter().map(|r| r.name().to_string()).collect();
        effects.push(Effect::Unreviewed(names));
    }
    let lock = marks.tree(&dir);
    lock.lock().await.last_commit = Some(marks.mark(&ctx.turn_id));
    effects
}

pub(crate) async fn missing(
    dir: &str,
    target: &str,
    tip: &str,
    reviewed: &Value,
) -> Option<Vec<String>> {
    static CAP: Semaphore = Semaphore::const_new(git::PARALLEL);
    let reads = Reads {
        cap: &CAP,
        until: Some(Instant::now() + DEADLINE),
    };
    let known = [target.to_string()];
    let mut missing = Vec::new();
    for need in classify_ship_diff(&beside(reads, dir, target, tip).await.ok()?) {
        if !covers(reads, dir, reviewed, need.skill, tip, &known)
            .await
            .ok()?
        {
            missing.push(need.skill.name().to_string());
        }
    }
    Some(missing)
}
