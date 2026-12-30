//! `skill-profiles.ts`: which skills the project asks for by the files a
//! session touched.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use marvin_base::path_glob::{matches_any_glob, sanitize_globs};
use marvin_base::{js, json};
use serde_json::{Map, Value};

use crate::brief::{self, CloseFacts, Sessions, Stale, strings};
use crate::{Ctx, entries, njoin, read_json};

pub const PROFILES_MAX: usize = 20;
pub const PROFILE_SKILLS_MAX: usize = 20;
pub const EDITED_FILES_MAX: usize = 100;
const EDITED_PATH_MAX: usize = 200;
const GLOBSTARS_MAX: usize = 4;
const WAIVER_REQUESTS_MAX: usize = 20;
const FILES_CHECKED_MAX: usize = 2000;
pub const EPOCH: &str = "1970-01-01T00:00:00.000Z";
const RESERVED_PROFILE: &str = "close";
const REASON_MAX: usize = 300;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    pub name: String,
    pub paths: Vec<String>,
    pub first: Vec<String>,
    pub before_commit: Vec<String>,
    pub after_last_edit: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectProfiles {
    pub profiles: Vec<Profile>,
    pub close: Vec<String>,
}

/// `^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$`.
fn is_profile_name(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() <= 40
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
}

/// Read at a validating boundary: the file is the repository's.
pub fn read_project(work_dir: &Path) -> ProjectProfiles {
    let Some(j) = read_json(&njoin(work_dir, &[".marvin", "skills.json"])) else {
        return ProjectProfiles::default();
    };
    let mut out = ProjectProfiles::default();
    if let Some(Value::Object(raw)) = j.get("profiles") {
        for (name, value) in entries(raw) {
            if !is_profile_name(name) || name == RESERVED_PROFILE || !value.is_object() {
                continue;
            }
            let null = Value::Null;
            let paths: Vec<String> = sanitize_globs(value.get("paths").unwrap_or(&null))
                .into_iter()
                .filter(|g| g.matches("**").count() <= GLOBSTARS_MAX)
                .collect();
            let names = |k: &str| brief::names_in(value.get(k), PROFILE_SKILLS_MAX);
            let profile = Profile {
                name: name.clone(),
                paths,
                first: names("first"),
                before_commit: names("before_commit"),
                after_last_edit: names("after_last_edit"),
            };
            if profile.paths.is_empty()
                || profile.first.is_empty()
                    && profile.before_commit.is_empty()
                    && profile.after_last_edit.is_empty()
            {
                continue;
            }
            out.profiles.push(profile);
            if out.profiles.len() >= PROFILES_MAX {
                break;
            }
        }
    }
    out.close = brief::names_in(j.get("close"), PROFILE_SKILLS_MAX);
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Ok,
    Missing,
    Stale,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub skill: String,
    pub profile: Option<String>,
    pub files: Vec<String>,
    pub state: State,
    pub stale: Option<(String, String)>,
}

impl Item {
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("skill".into(), self.skill.clone().into());
        out.insert("profile".into(), self.profile.clone().into());
        out.insert("files".into(), self.files.clone().into());
        let state = match self.state {
            State::Ok => "ok",
            State::Missing => "missing",
            State::Stale => "stale",
        };
        out.insert("state".into(), state.into());
        if let Some((ran_at, edit_at)) = &self.stale {
            out.insert(
                "stale".into(),
                serde_json::json!({ "ranAt": ran_at, "editAt": edit_at }),
            );
        }
        Value::Object(out)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Evidence {
    pub run: HashSet<String>,
    pub run_at: HashMap<String, String>,
    /// In the order the meta holds them.
    pub edited_at: Vec<(String, String)>,
}

fn after(a: &str, b: &str) -> bool {
    js::cmp_utf16(a, b).is_gt()
}

fn clock<'a>(paths: &[String], edited_at: &'a [(String, String)]) -> Option<&'a str> {
    let mut clock: Option<&str> = None;
    for (file, at) in edited_at {
        if after(at, EPOCH) && clock.is_none_or(|c| after(at, c)) && matches_any_glob(file, paths) {
            clock = Some(at);
        }
    }
    clock
}

/// `evaluateProfiles`; `close` adds the project's close list.
pub fn evaluate(
    config: &ProjectProfiles,
    close: bool,
    files: &[String],
    evidence: &Evidence,
) -> Vec<Item> {
    let files = &files[..files.len().min(FILES_CHECKED_MAX)];
    let mut out = Vec::new();
    for profile in &config.profiles {
        let hit: Vec<String> = files
            .iter()
            .filter(|f| matches_any_glob(f, &profile.paths))
            .cloned()
            .collect();
        if hit.is_empty() {
            continue;
        }
        let clock = clock(&profile.paths, &evidence.edited_at);
        let mut seen = HashSet::new();
        let all = profile
            .first
            .iter()
            .chain(&profile.before_commit)
            .chain(&profile.after_last_edit);
        for skill in all {
            if !seen.insert(skill) {
                continue;
            }
            let mut item = Item {
                skill: skill.clone(),
                profile: Some(profile.name.clone()),
                files: hit.clone(),
                state: State::Ok,
                stale: None,
            };
            if !evidence.run.contains(skill) {
                item.state = State::Missing;
            } else if let Some(clock) = clock
                && profile.after_last_edit.contains(skill)
            {
                let ran_at = evidence.run_at.get(skill).map_or("", String::as_str);
                if ran_at.is_empty() || !after(ran_at, clock) {
                    item.state = State::Stale;
                    item.stale = Some((ran_at.into(), clock.into()));
                }
            }
            out.push(item);
        }
    }
    if close {
        out.extend(config.close.iter().map(|skill| Item {
            skill: skill.clone(),
            profile: None,
            files: Vec::new(),
            state: if evidence.run.contains(skill) {
                State::Ok
            } else {
                State::Missing
            },
            stale: None,
        }));
    }
    out
}

/// `evaluateProfileFirst`.
pub fn evaluate_first(config: &ProjectProfiles, rel: &str, run: &HashSet<String>) -> Vec<Item> {
    config
        .profiles
        .iter()
        .filter(|p| !p.first.is_empty() && matches_any_glob(rel, &p.paths))
        .flat_map(|p| {
            p.first.iter().map(|skill| Item {
                skill: skill.clone(),
                profile: Some(p.name.clone()),
                files: vec![rel.to_string()],
                state: if run.contains(skill) {
                    State::Ok
                } else {
                    State::Missing
                },
                stale: None,
            })
        })
        .collect()
}

fn texts(value: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    entries(map)
        .into_iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect()
}

fn profiles_meta(meta: &Value) -> Map<String, Value> {
    meta.get("skillProfiles")
        .map_or_else(Map::new, json::spread)
}

fn evidence_of(meta: &Value) -> Evidence {
    Evidence {
        run: strings(meta.get("skillsRun")).into_iter().collect(),
        run_at: texts(meta.get("skillsRunAt")).into_iter().collect(),
        edited_at: texts(meta.get("skillProfiles").and_then(|s| s.get("editedAt"))),
    }
}

fn count(meta: &Value, key: &str) -> f64 {
    meta.get("skillProfiles")
        .and_then(|s| s.get(key))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

fn distinct<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub items: Vec<Item>,
    /// Skills that are still owed and are not installed.
    pub gone: Vec<String>,
    pub blocks: f64,
    pub strict: bool,
}

pub enum At<'a> {
    First(&'a str),
    Commit(&'a [String]),
}

/// `skillProfileCheck`: what is still open, or nothing.
pub fn check(
    ctx: &Ctx,
    sessions: &dyn Sessions,
    project_id: &str,
    session_id: &str,
    work_dir: &Path,
    at: At,
) -> Option<Check> {
    let config = read_project(work_dir);
    if config.profiles.is_empty() {
        return None;
    }
    let meta = sessions.read_meta(project_id, session_id)?;
    let evidence = evidence_of(&meta);
    let items = match at {
        At::First(rel) => evaluate_first(&config, rel, &evidence.run),
        At::Commit(files) => evaluate(&config, false, files, &evidence),
    };
    let open: Vec<Item> = items.into_iter().filter(|i| i.state != State::Ok).collect();
    if open.is_empty() {
        return None;
    }
    let names = distinct(open.iter().map(|i| &i.skill));
    let gone = brief::unavailable(ctx, project_id, work_dir, &names);
    let items: Vec<Item> = open
        .into_iter()
        .filter(|i| !gone.contains(&i.skill))
        .collect();
    Some(Check {
        items,
        gone,
        blocks: count(&meta, "blocks"),
        strict: brief::read_project_strict(work_dir).0,
    })
}

/// `noteEditedPaths`: only for a project with profiles.
#[allow(clippy::too_many_arguments)]
pub fn note_edited(
    sessions: &dyn Sessions,
    project_id: &str,
    session_id: &str,
    work_dir: &Path,
    rels: &[String],
    at: &str,
    only_new: bool,
) {
    if read_project(work_dir).profiles.is_empty() {
        return;
    }
    let Some(meta) = sessions.read_meta(project_id, session_id) else {
        return;
    };
    let mut profile_meta = profiles_meta(&meta);
    let mut edited = profile_meta
        .get("editedAt")
        .map_or_else(Map::new, json::spread);
    let mut changed = false;
    for raw in rels.iter().take(FILES_CHECKED_MAX) {
        let slashed = raw.replace('\\', "/");
        let rel = slashed.strip_prefix("./").unwrap_or(&slashed);
        if rel.is_empty()
            || js::len(rel) > EDITED_PATH_MAX
            || rel.starts_with(".marvin/")
            || rel.starts_with("../")
        {
            continue;
        }
        if only_new {
            if edited.contains_key(rel) {
                continue;
            }
            edited.insert(rel.into(), EPOCH.into());
        } else {
            edited.insert(rel.into(), at.into());
        }
        changed = true;
    }
    if !changed {
        return;
    }
    let mut ordered: Vec<(String, Value)> = entries(&edited)
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let stamp = |v: &Value| v.as_str().unwrap_or_default().to_string();
    ordered.sort_by(|a, b| js::cmp_utf16(&stamp(&b.1), &stamp(&a.1)));
    ordered.truncate(EDITED_FILES_MAX);
    let edited: Map<String, Value> = ordered.into_iter().collect();
    profile_meta.insert("editedAt".into(), Value::Object(edited));
    sessions.update_meta(
        project_id,
        session_id,
        serde_json::json!({ "skillProfiles": profile_meta }),
    );
}

/// `noteProfileBlock`.
pub fn note_block(sessions: &dyn Sessions, project_id: &str, session_id: &str, closed: bool) {
    let Some(meta) = sessions.read_meta(project_id, session_id) else {
        return;
    };
    let key = if closed { "closeBlocks" } else { "blocks" };
    let mut profile_meta = profiles_meta(&meta);
    profile_meta.insert(key.into(), brief::number(count(&meta, key) + 1.0));
    sessions.update_meta(
        project_id,
        session_id,
        serde_json::json!({ "skillProfiles": profile_meta }),
    );
}

/// `noteWaiverRequests`: `(skill, reason)` pairs.
pub fn note_waivers(
    sessions: &dyn Sessions,
    project_id: &str,
    session_id: &str,
    requests: &[(String, String)],
    at: &str,
) {
    if requests.is_empty() {
        return;
    }
    let Some(meta) = sessions.read_meta(project_id, session_id) else {
        return;
    };
    let mut profile_meta = profiles_meta(&meta);
    let mut next: Vec<Value> = profile_meta
        .get("waiverRequests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| {
            let skill = r.get("skill").and_then(Value::as_str);
            !requests.iter().any(|n| Some(n.0.as_str()) == skill)
        })
        .cloned()
        .collect();
    next.extend(requests.iter().map(|(skill, reason)| {
        serde_json::json!({ "skill": skill, "reason": js::slice_to(reason, REASON_MAX), "at": at })
    }));
    let from = next.len().saturating_sub(WAIVER_REQUESTS_MAX);
    profile_meta.insert("waiverRequests".into(), next.split_off(from).into());
    sessions.update_meta(
        project_id,
        session_id,
        serde_json::json!({ "skillProfiles": profile_meta }),
    );
}

pub fn describe(item: &Item) -> String {
    let Some(profile) = &item.profile else {
        return "the project's `close` list".into();
    };
    let shown = item
        .files
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let more = if item.files.len() > 5 {
        format!(" and {} more", item.files.len() - 5)
    } else {
        String::new()
    };
    let files = if item.files.is_empty() {
        String::new()
    } else {
        format!(" ({shown}{more})")
    };
    format!("profile `{profile}`{files}")
}

fn edited_files(evidence: &Evidence) -> Vec<String> {
    evidence.edited_at.iter().map(|(f, _)| f.clone()).collect()
}

/// `skillCloseFactsWithProfiles`.
pub fn close_facts(
    ctx: &Ctx,
    sessions: &dyn Sessions,
    project_id: &str,
    session_id: &str,
    work_dir: &Path,
) -> Option<CloseFacts> {
    let base = brief::close_facts(ctx, sessions, project_id, session_id, work_dir);
    let config = read_project(work_dir);
    if config.profiles.is_empty() && config.close.is_empty() {
        return base;
    }
    let Some(meta) = sessions.read_meta(project_id, session_id) else {
        return base;
    };
    let evidence = evidence_of(&meta);
    let items = evaluate(&config, true, &edited_files(&evidence), &evidence);
    if items.is_empty() {
        return base;
    }
    let base_required = base.iter().flat_map(|b| &b.required);
    let required = distinct(base_required.chain(items.iter().map(|i| &i.skill)));
    let mut stale: Vec<Stale> = base.as_ref().map_or_else(Vec::new, |b| b.stale.clone());
    for item in &items {
        if let (State::Stale, Some((ran_at, edit_at))) = (item.state, &item.stale)
            && !stale.iter().any(|s| s.name == item.skill)
        {
            stale.push(Stale {
                name: item.skill.clone(),
                ran_at: ran_at.clone(),
                edit_at: edit_at.clone(),
            });
        }
    }
    let used: Vec<String> = required
        .iter()
        .filter(|n| {
            evidence.run.contains(*n)
                && !stale.iter().any(|s| s.name == **n)
                && !items
                    .iter()
                    .any(|i| i.state == State::Missing && i.skill == **n)
        })
        .cloned()
        .collect();
    let (strict, optional) = brief::read_project_strict(work_dir);
    let mut via: Vec<(String, String)> = Vec::new();
    for item in &items {
        if !via.iter().any(|(k, _)| *k == item.skill) {
            via.push((item.skill.clone(), describe(item)));
        }
    }
    let owed: Vec<String> = required
        .iter()
        .filter(|n| !used.contains(n))
        .cloned()
        .collect();
    Some(CloseFacts {
        unavailable: brief::unavailable(ctx, project_id, work_dir, &owed),
        blocks: base
            .as_ref()
            .map_or(0.0, |b| b.blocks)
            .max(count(&meta, "closeBlocks")),
        required,
        used,
        strict,
        optional,
        stale,
        locked: Some(distinct(items.iter().map(|i| &i.skill))),
        via: Some(via),
    })
}

/// `watchProfiles`: what a watch row shows.
pub fn watch(meta: &Value, work_dir: &Path) -> Option<Value> {
    let config = read_project(work_dir);
    if config.profiles.is_empty() && config.close.is_empty() {
        return None;
    }
    let evidence = evidence_of(meta);
    let files = edited_files(&evidence);
    let mut by_name: Vec<(String, Vec<String>)> = Vec::new();
    for item in evaluate(&config, true, &files, &evidence) {
        if item.profile.is_none() && files.is_empty() {
            continue;
        }
        let key = item
            .profile
            .clone()
            .unwrap_or_else(|| RESERVED_PROFILE.into());
        let at = by_name
            .iter()
            .position(|(k, _)| *k == key)
            .unwrap_or_else(|| {
                by_name.push((key, Vec::new()));
                by_name.len() - 1
            });
        if item.state != State::Ok {
            by_name[at].1.push(item.skill);
        }
    }
    let profiles: Vec<Value> = by_name
        .into_iter()
        .map(|(name, missing)| serde_json::json!({ "name": name, "missing": missing }))
        .collect();
    let requests = meta
        .get("skillProfiles")
        .and_then(|s| s.get("waiverRequests"))
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    Some(serde_json::json!({ "profiles": profiles, "waiverRequests": requests }))
}
