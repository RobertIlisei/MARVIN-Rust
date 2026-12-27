//! A project's own skills, served by making its `.marvin` folder a plugin
//! (`project-skills-plugin.ts`). The caller has checked that the folder is a
//! registered project.

use std::fs;
use std::io::Write;
use std::path::Path;

use marvin_base::json;
use marvin_files::links::leaves_project;
use serde_json::json;

use crate::{PluginRef, texts};

fn has_skill(skills: &Path) -> bool {
    let Ok(entries) = fs::read_dir(skills) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|e| {
        !e.file_name().to_string_lossy().starts_with('.')
            && fs::metadata(e.path().join("SKILL.md")).is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

/// `None` without a skill. A manifest that is there is never rewritten.
pub fn project_skills_plugin(root: &Path) -> Option<PluginRef> {
    let plugin = root.join(".marvin");
    if !has_skill(&plugin.join("skills")) {
        return None;
    }
    let folder = plugin.join(".claude-plugin");
    let manifest = folder.join("plugin.json");
    if manifest.exists() {
        return Some(plugin);
    }
    if leaves_project(root, &manifest) {
        eprintln!(
            "[marvin] {} is a link out of the project; MARVIN does not write through it, so this project's skills are not loaded.",
            manifest.display()
        );
        return None;
    }
    fs::create_dir_all(&folder).ok()?;
    let content = json!({
        "name": "marvin-project-local",
        "version": "0.1.0",
        "description": texts::PROJECT_PLUGIN_DESCRIPTION,
    });
    // `create_new` does not follow a link that points nowhere.
    let mut file = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&manifest)
        .ok()?;
    file.write_all(format!("{}\n", json::stringify_pretty(&content)).as_bytes())
        .ok()?;
    Some(plugin)
}
