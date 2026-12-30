//! The parts of `skill-brief.ts` the settings units read: names, the
//! project's `.marvin/skills.json` lists and what a session still owes.
//! Seeding a brief and the per-turn reminder belong to the turn engine.

use std::collections::HashSet;
use std::path::Path;

use marvin_base::js;
use serde_json::{Value, json};

use crate::{Ctx, njoin, read_json, skills, slash};

const FIRST_SETTING_MAX: usize = 20;

/// `^[A-Za-z0-9][A-Za-z0-9._:-]{0,79}$`.
fn is_name(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() <= 80
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(c))
}

pub fn is_skill_name(raw: &str) -> bool {
    is_name(js::trim(raw))
}

/// Last `:` segment, lower case, no leading slash.
pub fn normalise_skill_name(raw: &str) -> String {
    let s = js::trim(raw);
    let s = s.strip_prefix('/').unwrap_or(s);
    js::trim(s.rsplit(':').next().unwrap_or(s)).to_lowercase()
}

/// The valid names of a list from a project file, in order, without doubles.
pub(crate) fn names_in(raw: Option<&Value>, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw.and_then(Value::as_array).into_iter().flatten() {
        let Some(item) = item.as_str().filter(|s| is_skill_name(s)) else {
            continue;
        };
        let name = normalise_skill_name(item);
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

fn project_json(work_dir: &Path) -> Option<Value> {
    read_json(&njoin(work_dir, &[".marvin", "skills.json"]))
}

pub fn read_project_first(work_dir: &Path) -> Vec<String> {
    let j = project_json(work_dir);
    names_in(j.as_ref().and_then(|j| j.get("first")), FIRST_SETTING_MAX)
}

pub fn read_project_after_last_edit(work_dir: &Path) -> Vec<String> {
    let j = project_json(work_dir);
    let list = j.as_ref().and_then(|j| j.get("after_last_edit"));
    names_in(list, FIRST_SETTING_MAX)
}

/// `(strict, optional)`; only a literal `true` turns strict on.
pub fn read_project_strict(work_dir: &Path) -> (bool, Vec<String>) {
    match project_json(work_dir) {
        Some(j) if j.get("strict") == Some(&Value::Bool(true)) => {
            (true, names_in(j.get("optional"), FIRST_SETTING_MAX))
        }
        _ => (false, Vec::new()),
    }
}

/// The session's `.meta.json`, owned by the sessions code.
pub trait Sessions {
    fn read_meta(&self, project_id: &str, session_id: &str) -> Option<Value>;
    /// A shallow merge of `patch` into the meta; false when not written.
    fn update_meta(&self, project_id: &str, session_id: &str, patch: Value) -> bool;
}

/// The names a list of meta holds.
pub(crate) fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The last name of a skill that is MARVIN's or the user's own. A project's
/// copy takes the place of MARVIN's. Another plugin's skill can have the same
/// last name and be anything.
pub fn own_name(skill: &str) -> Option<&str> {
    let name = js::trim(skill);
    let name = ["marvin:", "marvin-project-local:"]
        .iter()
        .find_map(|own| name.strip_prefix(own))
        .unwrap_or(name);
    (!name.contains(':')).then_some(name)
}

/// The names this install cannot run; empty when that is not known.
pub fn unavailable(ctx: &Ctx, project_id: &str, work_dir: &Path, names: &[String]) -> Vec<String> {
    not_known(ctx, project_id, work_dir, names, |name| {
        Some(normalise_skill_name(name))
    })
}

/// The same for the reviews of a commit, for which only an own skill counts.
pub fn reviews_unavailable(
    ctx: &Ctx,
    project_id: &str,
    work_dir: &Path,
    names: &[String],
) -> Vec<String> {
    not_known(ctx, project_id, work_dir, names, |name| {
        own_name(name).map(str::to_string)
    })
}

/// Whether a skill of exactly this name is installed: on disk, or a plugin's.
pub fn installed(ctx: &Ctx, project_id: &str, work_dir: &Path, name: &str) -> bool {
    let blocked = skills::blocked(ctx, work_dir);
    let captured = slash::read(ctx, project_id).map_or_else(Vec::new, |c| c.commands);
    slash::filesystem_catalog(ctx, work_dir)
        .iter()
        .filter(|c| !blocked.contains(&c.name))
        // Without a plugin before it the name can be a command and no skill.
        .chain(captured.iter().filter(|c| c.name.contains(':')))
        .any(|c| c.name == name || c.name.rsplit(':').next() == Some(name))
}

fn not_known(
    ctx: &Ctx,
    project_id: &str,
    work_dir: &Path,
    names: &[String],
    stands_for: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let Some(captured) = slash::read(ctx, project_id) else {
        return Vec::new();
    };
    let blocked = skills::blocked(ctx, work_dir);
    let on_disk = slash::filesystem_catalog(ctx, work_dir);
    let known: HashSet<String> = captured
        .commands
        .iter()
        .chain(on_disk.iter().filter(|c| !blocked.contains(&c.name)))
        .filter_map(|c| stands_for(&c.name))
        .collect();
    names
        .iter()
        .filter(|n| !known.contains(*n))
        .cloned()
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stale {
    pub name: String,
    pub ran_at: String,
    pub edit_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CloseFacts {
    pub required: Vec<String>,
    pub used: Vec<String>,
    pub unavailable: Vec<String>,
    pub blocks: f64,
    pub strict: bool,
    pub optional: Vec<String>,
    pub stale: Vec<Stale>,
    pub locked: Option<Vec<String>>,
    pub via: Option<Vec<(String, String)>>,
}

impl CloseFacts {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "required": self.required,
            "used": self.used,
            "unavailable": self.unavailable,
            "blocks": number(self.blocks),
            "strict": self.strict,
            "optional": self.optional,
        });
        if let Some(map) = out.as_object_mut() {
            if let Some(locked) = &self.locked {
                map.insert("locked".into(), json!(locked));
            }
            if let Some(via) = &self.via {
                let via = via.iter().map(|(k, v)| (k.clone(), v.clone().into()));
                map.insert("via".into(), Value::Object(via.collect()));
            }
            if !self.stale.is_empty() {
                let stale: Vec<Value> = self
                    .stale
                    .iter()
                    .map(|s| json!({ "name": s.name, "ranAt": s.ran_at, "editAt": s.edit_at }))
                    .collect();
                map.insert("stale".into(), stale.into());
            }
        }
        out
    }
}

/// A count as JavaScript prints it.
pub(crate) fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// `skillCloseFacts`.
pub fn close_facts(
    ctx: &Ctx,
    sessions: &dyn Sessions,
    project_id: &str,
    session_id: &str,
    work_dir: &Path,
) -> Option<CloseFacts> {
    let meta = sessions.read_meta(project_id, session_id)?;
    let required = strings(meta.get("skills")?.get("required"));
    if required.is_empty() {
        return None;
    }
    let run: HashSet<String> = strings(meta.get("skillsRun")).into_iter().collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|n| !run.contains(*n))
        .cloned()
        .collect();
    let fresh = read_project_after_last_edit(work_dir);
    let edit_at = meta
        .get("lastEditAt")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let mut stale = Vec::new();
    if let Some(edit_at) = edit_at {
        for name in &required {
            if !run.contains(name) || !fresh.contains(name) {
                continue;
            }
            let ran_at = meta
                .get("skillsRunAt")
                .and_then(|m| m.get(name))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if ran_at.is_empty() || js::cmp_utf16(ran_at, edit_at).is_le() {
                stale.push(Stale {
                    name: name.clone(),
                    ran_at: ran_at.into(),
                    edit_at: edit_at.into(),
                });
            }
        }
    }
    let used = required
        .iter()
        .filter(|n| run.contains(*n) && !stale.iter().any(|s| s.name == **n))
        .cloned()
        .collect();
    let (strict, optional) = read_project_strict(work_dir);
    Some(CloseFacts {
        used,
        unavailable: unavailable(ctx, project_id, work_dir, &missing),
        blocks: meta
            .get("skills")
            .and_then(|s| s.get("blocks"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        required,
        strict,
        optional,
        stale,
        locked: None,
        via: None,
    })
}
