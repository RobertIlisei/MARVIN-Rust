//! The session meta: what the hooks read from it and how their effects are
//! written back (`skill-brief.ts`).

use std::path::Path;

use marvin_base::projects::slugify_work_dir;
use marvin_base::{js, json};
use marvin_practice::{Note, Rules};
use marvin_settings::brief::{self, Sessions};
use marvin_settings::{Ctx, profiles};
use serde_json::{Map, Value};

use crate::state::Effect;

const SKILLS_RUN_MAX: usize = 64;

fn list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// `meta.skills`, when the brief named any.
fn skills(meta: &Value) -> Option<&Value> {
    meta.get("skills").filter(|s| json::truthy(Some(s)))
}

pub(crate) struct FirstFacts {
    pub missing: Vec<String>,
    /// Those that are not installed.
    pub gone: Vec<String>,
    pub blocks: f64,
    pub strict: bool,
}

/// The start skills the brief marks that have not run.
pub(crate) fn skills_first_facts(
    ctx: &Ctx,
    meta: &Value,
    project_id: &str,
    work_dir: &Path,
) -> Option<FirstFacts> {
    let skills = skills(meta)?;
    let first = list(skills.get("first"));
    let run = list(meta.get("skillsRun"));
    let not_run: Vec<String> = first.into_iter().filter(|n| !run.contains(n)).collect();
    if not_run.is_empty() {
        return None;
    }
    let gone = brief::unavailable(ctx, project_id, work_dir, &not_run);
    let missing: Vec<String> = not_run.into_iter().filter(|n| !gone.contains(n)).collect();
    Some(FirstFacts {
        missing,
        gone,
        blocks: skills
            .get("firstBlocks")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        strict: brief::read_project_strict(work_dir).0,
    })
}

fn patch(key: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([(key.to_string(), value)]))
}

fn count_skill_block(sessions: &dyn Sessions, pid: &str, sid: &str, key: &str) {
    let Some(meta) = sessions.read_meta(pid, sid) else {
        return;
    };
    let Some(skills) = skills(&meta) else {
        return;
    };
    let mut skills = json::spread(skills);
    let n = skills.get(key).and_then(Value::as_f64).unwrap_or(0.0) + 1.0;
    skills.insert(key.into(), crate::util::number(n));
    sessions.update_meta(pid, sid, patch("skills", Value::Object(skills)));
}

fn note_skill_run(sessions: &dyn Sessions, pid: &str, sid: &str, name: &str, at: &str) {
    let name = brief::normalise_skill_name(name);
    let Some(meta) = sessions.read_meta(pid, sid).filter(|_| !name.is_empty()) else {
        return;
    };
    let mut run = list(meta.get("skillsRun"));
    let mut run_at = meta.get("skillsRunAt").map_or_else(Map::new, json::spread);
    run_at.insert(name.clone(), at.into());
    let drop = run_at.len().saturating_sub(SKILLS_RUN_MAX);
    let run_at: Map<String, Value> = run_at.into_iter().skip(drop).collect();
    if !run.contains(&name) {
        run.push(name);
        let drop = run.len().saturating_sub(SKILLS_RUN_MAX);
        run.drain(..drop);
    }
    let mut p = Map::new();
    p.insert("skillsRun".into(), run.into());
    p.insert("skillsRunAt".into(), Value::Object(run_at));
    sessions.update_meta(pid, sid, Value::Object(p));
}

/// A review covers what there is, so it also makes up for the one that an
/// earlier commit lacked.
fn note_review(sessions: &dyn Sessions, pid: &str, sid: &str, skill: &str, commit: &str) {
    let Some(meta) = sessions.read_meta(pid, sid) else {
        return;
    };
    let mut p = Map::new();
    let mut left = list(meta.get("unreviewed"));
    if left.iter().any(|name| name == skill) {
        left.retain(|name| name != skill);
        p.insert("unreviewed".into(), left.into());
    }
    if !commit.is_empty() {
        let mut reviewed = meta.get("reviewed").map_or_else(Map::new, json::spread);
        reviewed.insert(skill.into(), commit.into());
        p.insert("reviewed".into(), Value::Object(reviewed));
    }
    sessions.update_meta(pid, sid, Value::Object(p));
}

/// Writes what the effects record: the session meta and the rule counters.
/// Audit and telemetry records are the caller's.
pub fn apply(
    effects: &[Effect],
    sessions: &dyn Sessions,
    session: Option<(&str, &str)>,
    work_dir: &Path,
    rules: &Rules,
) {
    let project = session.map_or_else(
        || slugify_work_dir(&work_dir.to_string_lossy()),
        |(project, _)| project.to_string(),
    );
    for effect in effects {
        if let Effect::RuleFired { id, bypass } = effect {
            let kind = if *bypass { Note::Bypass } else { Note::Fired };
            rules.note(&project, id, kind);
            continue;
        }
        let Some((pid, sid)) = session else {
            continue;
        };
        let now = js::now_iso();
        match effect {
            Effect::SkillRan(name) => note_skill_run(sessions, pid, sid, name, &now),
            Effect::EditedAt(at) => {
                if sessions
                    .read_meta(pid, sid)
                    .is_some_and(|m| skills(&m).is_some())
                {
                    sessions.update_meta(pid, sid, patch("lastEditAt", at.as_str().into()));
                }
            }
            Effect::Unreviewed(skills) => {
                if let Some(meta) = sessions.read_meta(pid, sid) {
                    let mut all = list(meta.get("unreviewed"));
                    all.extend(skills.iter().cloned());
                    all.sort();
                    all.dedup();
                    sessions.update_meta(pid, sid, patch("unreviewed", all.into()));
                }
            }
            Effect::EditedPaths(rels) => {
                profiles::note_edited(sessions, pid, sid, work_dir, rels, &now, false);
            }
            Effect::CommittedPaths(rels) => {
                profiles::note_edited(sessions, pid, sid, work_dir, rels, &now, true);
            }
            Effect::SkillsFirstBlock => count_skill_block(sessions, pid, sid, "firstBlocks"),
            Effect::SkillBlock => count_skill_block(sessions, pid, sid, "blocks"),
            Effect::ProfileBlock => profiles::note_block(sessions, pid, sid, false),
            Effect::ProfileCloseBlock => profiles::note_block(sessions, pid, sid, true),
            Effect::WaiverRequests(requests) => {
                profiles::note_waivers(sessions, pid, sid, requests, &now);
            }
            Effect::Reviewed { skill, commit } => {
                note_review(sessions, pid, sid, skill, commit);
            }
            Effect::RuleFired { .. } | Effect::Audit { .. } | Effect::Telemetry(_) => {}
        }
    }
}
