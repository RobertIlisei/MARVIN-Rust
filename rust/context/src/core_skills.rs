//! MARVIN's own skills and the adopted ones, as a local plugin named `marvin`
//! (`core-skills.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::json;
use marvin_settings::provenance::hash_tree;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{PluginRef, plugin_dir, rules_off, texts};

const ADOPTED: [&str; 5] = [
    "pr-review",
    "security-audit",
    "systematic-debugging",
    "test-driven-development",
    "verification-before-completion",
];

const SKILLS: [(&str, &str); 7] = [
    ("adr", texts::SKILL_ADR),
    ("graph-tools", texts::SKILL_GRAPH_TOOLS),
    ("browser", texts::SKILL_BROWSER),
    ("skill-audit", texts::SKILL_SKILL_AUDIT),
    ("workflow-audit", texts::SKILL_WORKFLOW_AUDIT),
    ("greenfield", texts::SKILL_GREENFIELD),
    ("instruction-files", texts::SKILL_INSTRUCTION_FILES),
];

/// Files a skill ships beside its `SKILL.md`.
const FILES: [(&str, &str, &str); 1] =
    [("browser", "record.mjs", include_str!("texts/record.mjs"))];

const PLUGIN: &str = "marvin";
const FOLDER: &str = "core-skills";

/// Where to read from and write to.
pub struct CoreSkills<'a> {
    pub data: &'a Path,
    /// The project, whose own copy of an adopted skill wins.
    pub root: Option<&'a Path>,
    /// The user's Claude folder, whose copy wins too.
    pub claude_dir: &'a Path,
    /// The adopted skills of this install; none are served without it.
    pub adopted: Option<&'a Path>,
    /// The working rules that are off: MARVIN's skills for them stay out.
    pub off: &'a [String],
}

/// `skills/` of the app bundle or `.claude/skills/` of a checkout, looked for
/// from `from` upwards, beside the knowledge-graph builder.
pub fn adopted_skills_dir(from: &Path) -> Option<PathBuf> {
    from.ancestors().take(6).find_map(|dir| {
        if !dir.join("scripts/build-knowledge-graph.py").exists() {
            return None;
        }
        [dir.join("skills"), dir.join(".claude/skills")]
            .into_iter()
            .find(|d| d.join(ADOPTED[0]).join("SKILL.md").exists())
    })
}

/// The plugin for a project, with the user's Claude folder and the adopted
/// skills found from this process.
pub fn core_skills_plugin(data: &Path, root: &Path) -> Option<PluginRef> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".claude"), PathBuf::from);
    let adopted = std::env::current_dir()
        .ok()
        .and_then(|cwd| adopted_skills_dir(&cwd));
    let project = marvin_base::projects::slugify_work_dir(&root.to_string_lossy());
    let off = marvin_practice::Rules::new(data).off(&project);
    let off: Vec<String> = off.into_iter().map(Into::into).collect();
    core_skills_plugin_with(&CoreSkills {
        data,
        root: Some(root),
        claude_dir: &claude_dir,
        adopted: adopted.as_deref(),
        off: &off,
    })
}

/// The core skills among a turn's plugins: their folder has another name for
/// each choice of skills.
pub fn core_skills_of<'a>(data: &Path, plugins: &'a [PluginRef]) -> Option<&'a PluginRef> {
    plugins.iter().find(|dir| {
        let name = dir.file_name().and_then(|n| n.to_str());
        dir.parent() == Some(data) && name.is_some_and(|n| n.starts_with(FOLDER))
    })
}

fn sha(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Rewritten only when what it holds changes. `None` when it cannot be written:
/// the turn then runs without these skills.
pub fn core_skills_plugin_with(input: &CoreSkills) -> Option<PluginRef> {
    let mut own = vec![input.claude_dir.join("skills")];
    own.extend(input.root.map(|r| r.join(".marvin/skills")));
    let left: Vec<&str> = ADOPTED
        .into_iter()
        .filter(|n| own.iter().any(|d| d.join(n).join("SKILL.md").exists()))
        .collect();
    let adopted: Vec<(&str, PathBuf)> = input
        .adopted
        .map(|source| {
            ADOPTED
                .into_iter()
                .filter(|n| !left.contains(n))
                .map(|n| (n, source.join(n)))
                .filter(|(_, path)| path.exists())
                .collect()
        })
        .unwrap_or_default();

    let out = rules_off::own_skills(input.off);
    let name = if left.is_empty() && out.is_empty() {
        FOLDER.to_string()
    } else {
        let tag = sha(&[left, out.clone()].concat().join(","));
        format!("{FOLDER}-{}", tag.get(..8).unwrap_or(&tag))
    };
    plugin_dir::folder(input.data, &[])?;
    let dir = input.data.join(name);
    let hash = content_hash(&adopted, &out)?;
    let current = plugin_dir::is_folder(&dir)
        && fs::symlink_metadata(dir.join(".content-hash")).is_ok_and(|m| m.is_file())
        && fs::read_to_string(dir.join(".content-hash")).is_ok_and(|s| s.trim() == hash);
    if current {
        return Some(dir);
    }
    let staged = plugin_dir::staging(&dir);
    let written = write(&staged, &adopted, &out, &hash);
    let published = written.is_some() && plugin_dir::publish(&staged, &dir);
    if !published {
        let _ = fs::remove_dir_all(&staged);
    }
    published.then_some(dir)
}

/// The same value as the original computes, so both keep one folder.
fn content_hash(adopted: &[(&str, PathBuf)], out: &[&str]) -> Option<String> {
    let skills: Map<String, Value> = SKILLS
        .iter()
        .filter(|(name, _)| !out.contains(name))
        .map(|(name, text)| (name.to_string(), json!(text)))
        .collect();
    let mut files = Map::new();
    for (skill, file, body) in FILES {
        files.insert(skill.to_string(), json!({ file: body }));
    }
    let adopted = adopted
        .iter()
        .map(|(name, path)| hash_tree(path).ok().map(|h| json!([name, h])))
        .collect::<Option<Vec<Value>>>()?;
    Some(sha(&json::stringify(&json!([skills, files, adopted]))))
}

fn write(dir: &Path, adopted: &[(&str, PathBuf)], out: &[&str], hash: &str) -> Option<()> {
    fs::create_dir(dir).ok()?;
    fs::create_dir(dir.join(".claude-plugin")).ok()?;
    let manifest = json!({
        "name": PLUGIN,
        "version": "1.0.0",
        "description": texts::CORE_PLUGIN_DESCRIPTION,
    });
    let manifest = format!("{}\n", json::stringify_pretty(&manifest));
    fs::write(dir.join(".claude-plugin/plugin.json"), manifest).ok()?;
    fs::create_dir(dir.join("skills")).ok()?;
    for (name, text) in SKILLS.into_iter().filter(|(n, _)| !out.contains(n)) {
        let skill = dir.join("skills").join(name);
        fs::create_dir(&skill).ok()?;
        fs::write(skill.join("SKILL.md"), text).ok()?;
        for (of, file, body) in FILES {
            if of == name {
                fs::write(skill.join(file), body).ok()?;
            }
        }
    }
    for (name, source) in adopted {
        copy_tree(source, &dir.join("skills").join(name), 0)?;
    }
    fs::write(dir.join(".content-hash"), format!("{hash}\n")).ok()
}

/// Regular files and folders; a link among a skill's files is not copied.
fn copy_tree(from: &Path, to: &Path, depth: u32) -> Option<()> {
    if depth > 16 {
        return None;
    }
    fs::create_dir(to).ok()?;
    for entry in fs::read_dir(from).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target, depth + 1)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target).ok()?;
        }
    }
    Some(())
}
