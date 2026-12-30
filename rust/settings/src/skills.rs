//! `skills-index.ts`, `skill-enablement.ts`, `skills-allowlist.ts`, the listing
//! of `project-skills-plugin.ts` and `applySuggestionRules`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::{fsx, js, json};
use serde_json::{Map, Value, json};

use crate::project_write::{self, WriteError};
use crate::tables::SUGGESTION_RULES;
use crate::{Ctx, Stored, brief, fingerprint, frontmatter, njoin, parse_stored, profiles};
use crate::{provenance, read_json, show};

pub const PROJECT_SKILLS_PLUGIN: &str = "marvin-project-local";

pub const CORE_SKILLS: [&str; 6] = [
    "graphify",
    "skill-creator",
    "systematic-debugging",
    "test-driven-development",
    "pr-review",
    "security-audit",
];

/// A `SKILL.md` larger than this is left out; the original reads it whole and
/// sends its description along.
const SKILL_MD_CAP: u64 = 4 << 20;

/// `readFileSync(path, "utf-8")` of a skill file: a regular file only, so that
/// a pipe or a device planted there cannot hold a request open.
pub fn read_skill_md(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > SKILL_MD_CAP {
        return None;
    }
    fsx::read_text(path).ok()
}

/// The entries of a folder, in the order the original reads them.
pub fn list_dir(path: &Path) -> Vec<String> {
    match fs::metadata(path) {
        Ok(meta) if meta.is_dir() => fsx::read_dir_names(path).unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub fn user_global_dir(ctx: &Ctx) -> PathBuf {
    njoin(ctx.home, &[".claude", "skills"])
}

pub fn project_dir(work_dir: &Path) -> PathBuf {
    njoin(work_dir, &[".marvin", "skills"])
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    /// `(blocked, reason)`. A skill of the user's is never blocked.
    pub load_issue: Option<(bool, String)>,
    pub source: Option<Value>,
}

fn has_header(text: &str) -> bool {
    text.strip_prefix("---\n")
        .is_some_and(|rest| rest.contains("\n---"))
}

/// What the skill loader will make of a project's skill file.
fn classify(dir_name: &str, text: &str) -> (String, Option<(bool, String)>) {
    if !has_header(text) {
        let reason = "no YAML frontmatter — the skill loader skips this file, so MARVIN \
                      cannot invoke it. Add `---` / `name:` / `description:` / `---` at the top.";
        return (String::new(), Some((true, reason.into())));
    }
    let fm = frontmatter::parse(text);
    let Some(description) = fm.description.filter(|d| !d.is_empty()) else {
        let reason = "frontmatter has no `description:` — the loader requires it and \
                      skips the file without it, so MARVIN cannot invoke this skill.";
        return (String::new(), Some((true, reason.into())));
    };
    let issue = fm
        .name
        .filter(|n| !n.is_empty() && n != dir_name)
        .map(|name| {
            (
                false,
                format!(
                    "frontmatter says `name: {name}` but the loader registers the \
                 DIRECTORY name — this skill is invoked as `{dir_name}`. Rename the \
                 directory or the key so they agree."
                ),
            )
        });
    (description, issue)
}

/// What the user should know about a skill of their own. The program loads one
/// without a header or a description too, and takes its first line for it.
fn note_on(text: &str) -> Option<(bool, String)> {
    let what = if !has_header(text) {
        "no YAML frontmatter at its top"
    } else if frontmatter::parse(text)
        .description
        .is_none_or(|d| d.is_empty())
    {
        "no `description:` in its frontmatter"
    } else {
        return None;
    };
    Some((
        false,
        format!(
            "SKILL.md has {what}, so MARVIN sees only its first line and may not know when to \
             use the skill. Add `---` / `name:` / `description:` / `---` at the top."
        ),
    ))
}

/// `listProjectSkills`, in folder order.
pub fn list_project(work_dir: &Path) -> Vec<Skill> {
    let dir = project_dir(work_dir);
    list_dir(&dir)
        .into_iter()
        .filter(|n| !n.starts_with('.'))
        .filter_map(|name| {
            let path = dir.join(&name).join("SKILL.md");
            let text = read_skill_md(&path)?;
            let (description, load_issue) = classify(&name, &text);
            Some(Skill {
                name,
                description,
                path,
                load_issue,
                source: None,
            })
        })
        .collect()
}

fn source_of(skill_md: &Path) -> Option<Value> {
    let record = provenance::read_skill(skill_md.parent()?);
    provenance::source_info(record.as_ref())
}

fn list_user_global(ctx: &Ctx) -> Vec<Skill> {
    let dir = user_global_dir(ctx);
    let mut out: Vec<Skill> = list_dir(&dir)
        .into_iter()
        .filter(|n| !n.starts_with('.'))
        .filter_map(|name| {
            let path = dir.join(&name).join("SKILL.md");
            let text = read_skill_md(&path)?;
            let fm = frontmatter::parse(&text);
            Some(Skill {
                name: fm.name.filter(|n| !n.is_empty()).unwrap_or(name),
                description: fm.description.unwrap_or_default(),
                source: source_of(&path),
                path,
                load_issue: note_on(&text),
            })
        })
        .collect();
    out.sort_by(|a, b| js::locale_compare(&a.name, &b.name));
    out
}

#[derive(Debug, Clone)]
pub struct Suggestion {
    pub name: &'static str,
    pub verb: &'static str,
    pub matched_tags: Vec<&'static str>,
    pub rationale: &'static str,
}

/// `applySuggestionRules`.
pub fn suggestions(tags: &[String]) -> Vec<Suggestion> {
    // `framework:react@19` is `framework:react`.
    let has = |t: &str| {
        let bare = |x: &String| x.split('@').next() == Some(t);
        tags.iter().any(bare)
    };
    let mut out: Vec<Suggestion> = Vec::new();
    for &(tag, also, name, verb, rationale) in SUGGESTION_RULES {
        if out.iter().any(|s| s.name == name) || !has(tag) || also.is_some_and(|a| !has(a)) {
            continue;
        }
        let matched_tags = std::iter::once(tag).chain(also).collect();
        out.push(Suggestion {
            name,
            verb,
            matched_tags,
            rationale,
        });
    }
    out
}

pub struct Index {
    pub tags: Vec<String>,
    pub by_namespace: Map<String, Value>,
    pub detected_at: String,
    pub suggestions: Vec<Suggestion>,
    pub user_global: Vec<Skill>,
    pub project_local: Vec<Skill>,
    pub skills_md: PathBuf,
    pub decision: Option<String>,
    pub decided: bool,
    /// The cached discovery file, as parsed.
    pub discovery: Option<Value>,
}

/// `buildSkillsIndex`. `Err` is the message of what the original would throw.
pub fn build_index(ctx: &Ctx, work_dir: &Path) -> Result<Index, String> {
    let fp = fingerprint::detect(work_dir)?;
    let user_global = list_user_global(ctx);
    let mut project_local = list_project(work_dir);
    for skill in &mut project_local {
        skill.source = source_of(&skill.path);
    }
    project_local.sort_by(|a, b| js::locale_compare(&a.name, &b.name));
    let skills_md = njoin(work_dir, &[".marvin", "skills.md"]);
    let text = read_skill_md(&skills_md).unwrap_or_default();
    let text = js::trim(&text);
    let decision = text
        .split('\n')
        .next()
        .map(|l| js::slice_to(l, 200).to_string())
        .filter(|l| !l.is_empty());
    let cache = njoin(work_dir, &[".marvin", "discovered-skills.json"]);
    Ok(Index {
        suggestions: suggestions(&fp.tags),
        tags: fp.tags,
        by_namespace: fp.by_namespace,
        detected_at: js::now_iso(),
        decided: !text.is_empty(),
        decision,
        skills_md,
        user_global,
        project_local,
        discovery: read_json(&cache),
    })
}

impl Index {
    pub fn to_json(&self) -> Value {
        let installed: BTreeSet<&str> = self.user_global.iter().map(|s| s.name.as_str()).collect();
        let local: BTreeSet<&str> = self.project_local.iter().map(|s| s.name.as_str()).collect();
        let skill = |s: &Skill, project: bool| {
            let mut out = Map::new();
            out.insert("name".into(), s.name.clone().into());
            out.insert("description".into(), s.description.clone().into());
            out.insert("path".into(), show(&s.path).into());
            if let Some((blocked, reason)) = &s.load_issue {
                out.insert(
                    "loadIssue".into(),
                    json!({ "blocked": blocked, "reason": reason }),
                );
            }
            if project {
                let shadows = installed.contains(s.name.as_str());
                out.insert("shadowsUserGlobal".into(), shadows.into());
            }
            if let Some(source) = &s.source {
                out.insert("source".into(), source.clone());
            }
            Value::Object(out)
        };
        let suggestions: Vec<Value> = self
            .suggestions
            .iter()
            .map(|s| {
                let install = s.verb == "install";
                let have = if install { &installed } else { &local };
                json!({
                    "name": s.name,
                    "verb": s.verb,
                    "matchedTags": s.matched_tags,
                    "rationale": s.rationale,
                    "alreadyInstalled": have.contains(s.name),
                    "scope": if install { "user-global" } else { "project-local" },
                })
            })
            .collect();
        let mut audit = Map::new();
        audit.insert("decided".into(), self.decided.into());
        audit.insert("skillsMdPath".into(), show(&self.skills_md).into());
        if let Some(line) = &self.decision {
            audit.insert("decisionLine".into(), line.clone().into());
        }
        let cached = self.discovery.as_ref().filter(|c| !c.is_null());
        let at = |k: &str| {
            cached
                .and_then(|c| c.get(k))
                .filter(|v| !v.is_null())
                .cloned()
        };
        let marker = self.tags.join("|");
        let stale = cached.is_some_and(|c| {
            c.get("fingerprintMarker").and_then(Value::as_str) != Some(marker.as_str())
        });
        json!({
            "fingerprint": {
                "tags": self.tags,
                "byNamespace": self.by_namespace,
                "detectedAt": self.detected_at,
            },
            "suggestions": suggestions,
            "userGlobal": self.user_global.iter().map(|s| skill(s, false)).collect::<Vec<_>>(),
            "projectLocal": self.project_local.iter().map(|s| skill(s, true)).collect::<Vec<_>>(),
            "audit": audit,
            "discovered": {
                "suggestions": at("suggestions").unwrap_or_else(|| json!([])),
                "discoveredAt": at("discoveredAt"),
                "costCents": at("costCents"),
                "fingerprintMarker": at("fingerprintMarker"),
                "stale": stale,
            },
        })
    }
}

/// `writeSkillsAuditDecision`: the path and the line written.
pub fn write_audit_decision(
    work_dir: &Path,
    note: Option<&str>,
    parked: &[&str],
    now: &str,
) -> Result<(PathBuf, String), String> {
    let path = njoin(work_dir, &[".marvin", "skills.md"]);
    crate::mkdirs(&njoin(work_dir, &[".marvin"]))?;
    let date = now.get(..10).unwrap_or(now);
    let mut line = format!("audited {date}");
    if !parked.is_empty() {
        line.push_str(&format!(" (parked: {})", parked.join(", ")));
    }
    if let Some(note) = note.filter(|n| !n.is_empty()) {
        line.push_str(&format!(" — {note}"));
    }
    crate::write_file(&path, format!("{line}\n"))?;
    Ok((path, line))
}

pub fn clear_audit_decision(work_dir: &Path) -> bool {
    let path = njoin(work_dir, &[".marvin", "skills.md"]);
    path.exists() && fs::remove_file(path).is_ok()
}

pub fn skills_json_path(work_dir: &Path) -> PathBuf {
    njoin(work_dir, &[".marvin", "skills.json"])
}

/// The explicit selection, or nothing for "automatic".
pub fn read_enabled(work_dir: &Path) -> Option<Vec<String>> {
    let j = read_json(&skills_json_path(work_dir))?;
    let list = j.get("enabled")?.as_array()?;
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

/// `setEnabledSkills`.
pub fn set_enabled(work_dir: &Path, enabled: &[String], now: &str) -> Result<(), WriteError> {
    let path = project_write::marvin_file(work_dir, "skills.json")?;
    let mut names = enabled.to_vec();
    names.sort_by(|a, b| js::cmp_utf16(a, b));
    names.dedup();
    // Everything else in the file is the project's own: a toggle keeps it.
    let text = match fsx::read_text(&path) {
        Ok(text) => Some(text),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => None,
        Err(why) => return Err(WriteError::Failed(fsx::cannot_be_read(&path, &why))),
    };
    let mut payload = match text.map(|t| parse_stored(&t)) {
        Some(Stored::Unholdable) => {
            let message = format!("{}: {}", show(&path), crate::UNHOLDABLE);
            return Err(WriteError::Failed(message));
        }
        Some(Stored::Read(Value::Object(prior))) => prior,
        _ => Map::new(),
    };
    payload.insert("enabled".into(), names.into());
    payload.insert("source".into(), "user".into());
    payload.insert("decidedAt".into(), now.into());
    let text = format!("{}\n", json::stringify_pretty(&Value::Object(payload)));
    project_write::write(work_dir, "skills.json", &text, None).map(|_| ())
}

/// `selectActiveSkills`, sorted as `.sort()` does.
pub fn select_active(index: &Index, explicit: Option<&[String]>) -> Vec<String> {
    let installed: BTreeSet<&str> = index.user_global.iter().map(|s| s.name.as_str()).collect();
    let mut set = BTreeSet::new();
    match explicit {
        Some(names) => set.extend(
            names
                .iter()
                .filter(|n| installed.contains(n.as_str()))
                .cloned(),
        ),
        None => {
            set.extend(
                installed
                    .iter()
                    .filter(|n| CORE_SKILLS.contains(n))
                    .map(|n| n.to_string()),
            );
            set.extend(
                index
                    .suggestions
                    .iter()
                    .filter(|s| s.verb == "install" && installed.contains(s.name))
                    .map(|s| s.name.to_string()),
            );
        }
    }
    set.extend(
        index
            .project_local
            .iter()
            .filter(|s| !s.load_issue.as_ref().is_some_and(|i| i.0))
            .map(|s| s.name.clone()),
    );
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort_by(|a, b| js::cmp_utf16(a, b));
    out
}

/// The project's skill files that the program skips, so that nobody can run
/// them, unless the user has a skill of the same name.
pub fn blocked(ctx: &Ctx, work_dir: &Path) -> Vec<String> {
    let Ok(index) = build_index(ctx, work_dir) else {
        return Vec::new();
    };
    let installed = |name: &str| index.user_global.iter().any(|s| s.name == name);
    index
        .project_local
        .iter()
        .filter(|s| s.load_issue.as_ref().is_some_and(|i| i.0) && !installed(&s.name))
        .map(|s| s.name.clone())
        .collect()
}

/// `computeActiveSkills`: the active names, whether chosen, and the index.
pub fn compute_active(ctx: &Ctx, work_dir: &Path) -> Result<(Vec<String>, bool, Index), String> {
    let index = build_index(ctx, work_dir)?;
    let explicit = read_enabled(work_dir);
    let active = select_active(&index, explicit.as_deref());
    Ok((active, explicit.is_some(), index))
}

/// The prompt's block about the project's skills.
pub fn active_block(ctx: &Ctx, work_dir: &Path) -> String {
    let Ok((active, _, index)) = compute_active(ctx, work_dir) else {
        return String::new();
    };
    if index.user_global.is_empty() && index.project_local.is_empty() {
        return String::new();
    }
    let on = |s: &&Skill| active.contains(&s.name);
    let names: Vec<String> = index
        .user_global
        .iter()
        .filter(on)
        .map(|s| format!("`{}`", s.name))
        .chain(
            index
                .project_local
                .iter()
                .filter(on)
                .map(|s| format!("`{PROJECT_SKILLS_PLUGIN}:{}`", s.name)),
        )
        .collect();
    let first = if names.is_empty() {
        "(none active)".to_string()
    } else {
        format!(
            "Reach for these first, per their descriptions in the skill list: {}. \
             Invoke each by EXACTLY this name — project-local skills are plugin-scoped and \
             the `Skill` tool rejects the bare name.",
            names.join(", ")
        )
    };
    let mut lines = vec![
        "## Active skills for this project".to_string(),
        String::new(),
        first,
    ];
    let blocked: Vec<String> = index
        .project_local
        .iter()
        .filter_map(|s| {
            let (blocked, reason) = s.load_issue.as_ref()?;
            blocked.then(|| format!("- `{}` — {} ({reason})", s.name, show(&s.path)))
        })
        .collect();
    if !blocked.is_empty() {
        lines.push(String::new());
        lines.push(
            "These files live in `.marvin/skills/` but are NOT registered skills — \
             the `Skill` tool does not know them, so calling it will fail. Read \
             the file directly if you need it, and tell the user it needs fixing:"
                .into(),
        );
        lines.push(String::new());
        lines.push(blocked.join("\n"));
    }
    lines.join("\n")
}

pub fn allowlist_enabled(work_dir: &Path) -> bool {
    read_json(&skills_json_path(work_dir))
        .is_some_and(|j| j.get("allowlist") == Some(&Value::Bool(true)))
}

/// What the session meta of a brief adds to the kept skills: `skills.required`
/// then `skills.first`, read by the caller that owns sessions.
pub type SessionSkills<'a> = &'a [String];

/// `skillsKeepSet`: nothing when the project has no allowlist.
pub fn keep_set(
    ctx: &Ctx,
    work_dir: &Path,
    session: SessionSkills,
) -> Result<Option<Vec<String>>, String> {
    if !allowlist_enabled(work_dir) {
        return Ok(None);
    }
    let mut keep: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if brief::is_skill_name(name) && !keep.iter().any(|k| k == name) {
            keep.push(name.into());
        }
    };
    for name in compute_active(ctx, work_dir)?.0 {
        add(&name);
    }
    for name in ["pr-review", "security-audit"] {
        add(name);
    }
    for name in brief::read_project_first(work_dir)
        .into_iter()
        .chain(brief::read_project_after_last_edit(work_dir))
        .chain(brief::read_project_strict(work_dir).1)
    {
        add(&name);
    }
    let profiles = profiles::read_project(work_dir);
    for name in &profiles.close {
        add(name);
    }
    for p in &profiles.profiles {
        for name in p
            .first
            .iter()
            .chain(&p.before_commit)
            .chain(&p.after_last_edit)
        {
            add(name);
        }
    }
    for name in session {
        add(name);
    }
    Ok(Some(keep))
}

/// `skillOverridesFor`; nothing is hidden when the list cannot be built.
pub fn overrides_for(ctx: &Ctx, work_dir: &Path, session: SessionSkills) -> Option<Value> {
    let keep = keep_set(ctx, work_dir, session).ok()??;
    let index = compute_active(ctx, work_dir).ok()?.2;
    let out: Map<String, Value> = index
        .user_global
        .iter()
        .filter(|s| !keep.contains(&s.name))
        .map(|s| (s.name.clone(), "user-invocable-only".into()))
        .collect();
    Some(Value::Object(out))
}
