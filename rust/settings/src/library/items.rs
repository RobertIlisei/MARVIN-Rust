//! The installed skills and plugins, each under one name.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::store::{Baseline, Row, Version};
use super::tree::{self, Tree};
use crate::provenance::{self, Record};
use crate::{Ctx, frontmatter, njoin, read_json, registry, safety, show, skills};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skill,
    /// A skill of one project: its record is a file of that repository.
    ProjectSkill,
    Plugin,
}

#[derive(Debug, Clone)]
pub struct Item {
    /// What the app calls it: `skill:…`, `project:…` or `plugin:…`.
    pub id: String,
    /// What its row is stored under.
    pub key: String,
    pub kind: Kind,
    pub name: String,
    pub dir: PathBuf,
    pub record: Option<Record>,
    /// The registry entry of a plugin.
    pub entry: Option<Value>,
    /// Why MARVIN leaves it alone.
    pub left_alone: Option<&'static str>,
}

pub const LINKED: &str = "its folder is a link to somewhere else";
pub const ELSEWHERE: &str = "it is used from a folder of its own";

pub fn cache_root(ctx: &Ctx) -> PathBuf {
    njoin(ctx.home, &[".claude", "plugins", "cache"])
}

fn text<'a>(entry: &'a Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
}

/// `(name, marketplace)` of a registry key.
pub fn split_key(key: &str) -> (&str, &str) {
    key.rsplit_once('@').unwrap_or((key, ""))
}

/// The entry an update is about: the user's own, else the first with a folder.
pub fn entry_of(entries: &[&Value]) -> Option<Value> {
    let filled = |e: &&&Value| text(e, "installPath").is_some();
    let user = |e: &&&Value| e.get("scope").and_then(Value::as_str) == Some("user");
    entries
        .iter()
        .find(|e| user(e) && filled(e))
        .or_else(|| entries.iter().find(filled))
        .map(|e| (*e).clone())
}

fn skills_in(dir: &Path, kind: Kind, project: Option<&Path>) -> Vec<Item> {
    let prefix = if kind == Kind::Skill {
        "skill"
    } else {
        "project"
    };
    let names = skills::list_dir(dir);
    let here = names.into_iter().filter(|n| !n.starts_with('.'));
    here.filter_map(|folder| {
        let at = dir.join(&folder);
        let text = skills::read_skill_md(&at.join("SKILL.md"))?;
        let id = format!("{prefix}:{folder}");
        Some(Item {
            key: project.map_or_else(|| id.clone(), |p| format!("{id}@{}", show(p))),
            id,
            kind,
            name: frontmatter::parse(&text).name.unwrap_or(folder),
            record: provenance::read_skill(&at),
            entry: None,
            left_alone: safety::is_link(&at).then_some(LINKED),
            dir: at,
        })
    })
    .collect()
}

fn plugins(ctx: &Ctx) -> Vec<Item> {
    let cache = cache_root(ctx);
    registry::plugins(ctx)
        .iter()
        .filter_map(|(key, entries)| {
            let entry = entry_of(&registry::entries_of(Some(entries)))?;
            let dir = marvin_base::paths::resolve(&ctx.cwd.join(text(&entry, "installPath")?));
            let ours = crate::plugin_installer::is_prunable_cache_path(&cache, &dir)
                && !safety::is_link(&dir)
                && safety::stays_inside(&cache, &dir);
            Some(Item {
                id: format!("plugin:{key}"),
                key: format!("plugin:{key}"),
                kind: Kind::Plugin,
                name: split_key(key).0.to_string(),
                record: provenance::read_plugin(ctx, key),
                left_alone: (!ours).then_some(ELSEWHERE),
                entry: Some(entry),
                dir,
            })
        })
        .filter(|item| item.dir.is_dir())
        .collect()
}

/// The folder of a project's own skills. One that leads out of the project is
/// not the project's.
pub fn own_skills(project: &Path) -> Option<PathBuf> {
    let own = skills::project_dir(project);
    let (project, real) = (safety::resolved_path(project), safety::resolved_path(&own));
    safety::within(&project, &real).then_some(own)
}

/// Every installed item, those of a project last.
pub fn all(ctx: &Ctx, work_dir: Option<&Path>) -> Vec<Item> {
    let mut out = skills_in(&skills::user_global_dir(ctx), Kind::Skill, None);
    out.extend(plugins(ctx));
    if let Some(dir) = work_dir
        && let Some(own) = own_skills(dir)
    {
        out.extend(skills_in(&own, Kind::ProjectSkill, Some(dir)));
    }
    out
}

impl Item {
    pub fn plugin_key(&self) -> &str {
        self.id.strip_prefix("plugin:").unwrap_or(&self.id)
    }

    fn entry_text(&self, key: &str) -> Option<&str> {
        self.entry.as_ref().and_then(|e| text(e, key))
    }

    /// Which install this is: another one has another stamp.
    pub fn stamp(&self) -> String {
        match self.kind {
            Kind::Plugin => format!(
                "{} {}",
                self.entry_text("installPath").unwrap_or_default(),
                self.entry_text("lastUpdated").unwrap_or_default()
            ),
            _ => self
                .record
                .as_ref()
                .map(|r| r.last_updated.clone())
                .unwrap_or_default(),
        }
    }

    pub fn baseline<'a>(&self, row: &'a Row) -> Option<&'a Baseline> {
        row.baseline.as_ref().filter(|b| b.stamp == self.stamp())
    }

    /// The installed version, as far as it is known.
    pub fn version(&self, row: &Row) -> Version {
        if let Some(base) = self.baseline(row) {
            return base.version.clone();
        }
        let commit = self.record.as_ref().and_then(|r| r.commit.clone());
        match self.kind {
            Kind::Plugin => Version {
                version: self.entry_text("version").map(str::to_string),
                commit: self
                    .entry_text("gitCommitSha")
                    .map(str::to_string)
                    .or(commit),
                date: None,
            },
            _ => Version {
                version: None,
                commit,
                date: None,
            },
        }
    }

    /// `clean`, `changed`, or `unknown` where nothing says what was installed.
    pub fn local(&self, row: &Row, installed: &Tree) -> &'static str {
        let plain = tree::digest(&tree::without_noise(installed));
        let say = |same: bool| if same { "clean" } else { "changed" };
        if let Some(base) = self.baseline(row) {
            return say(base.plain == plain);
        }
        let recorded = self.record.as_ref().map(|r| r.content_hash.as_str());
        let recorded = recorded.filter(|h| !h.is_empty());
        let same = recorded.is_some_and(|hash| {
            provenance::hash_tree(&self.dir).as_deref() == Ok(hash)
                || provenance::hash_tree_without(&self.dir, &tree::is_noise).as_deref() == Ok(hash)
        });
        if same {
            return "clean";
        }
        if self.kind == Kind::Plugin {
            // Another program may have updated it since. Then the folder is as
            // that update left it.
            if tree::untouched_since(
                &self.dir,
                self.entry_text("lastUpdated").unwrap_or_default(),
            ) {
                return "clean";
            }
        }
        if recorded.is_some() {
            "changed"
        } else {
            "unknown"
        }
    }

    /// The manifest's version, as the registry has it.
    pub fn manifest_version(dir: &Path) -> Option<String> {
        let manifest = read_json(&njoin(dir, &[".claude-plugin", "plugin.json"]))?;
        match manifest.get("version") {
            Some(v @ Value::Number(_)) => Some(crate::js_string(Some(v))),
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        }
    }
}
