//! `install-provenance.ts`: where an installed skill or plugin came from.

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::json;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::{Ctx, Stored, entries, mkdirs, parse_stored, write_file};

pub const SKILL_SOURCE_FILE: &str = ".marvin-source.json";

const FIELDS: [&str; 5] = ["url", "marketplace", "plugin", "skillName", "sourcePath"];

/// The source fields that are strings, in the order they are written.
pub type Source = Map<String, Value>;

pub fn field<'a>(source: &'a Source, name: &str) -> Option<&'a str> {
    source.get(name).and_then(Value::as_str)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub source: Source,
    pub installed_at: String,
    pub last_updated: String,
    pub content_hash: String,
    /// The commit the content was fetched at.
    pub commit: Option<String>,
}

impl Record {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "version": 1,
            "source": self.source,
            "installedAt": self.installed_at,
            "lastUpdated": self.last_updated,
            "contentHash": self.content_hash,
        });
        if let Some(commit) = &self.commit {
            out["commit"] = commit.as_str().into();
        }
        out
    }
}

/// Enough to clone again from.
pub fn is_actionable(source: Option<&Source>) -> bool {
    let filled = |s: &Source, k: &str| field(s, k).is_some_and(|v| !v.is_empty());
    source.is_some_and(|s| filled(s, "url") || (filled(s, "marketplace") && filled(s, "plugin")))
}

/// How much `hash_tree` visits before it gives up: a tree with links into
/// itself or to `/` would keep the original busy for hours.
const HASH_ENTRIES: usize = 200_000;
const HASH_BYTES: u64 = 2 << 30;

/// sha256 over relative paths and contents, links followed. `Err` past the
/// limits above.
pub fn hash_tree(root: &Path) -> Result<String, String> {
    hash_tree_without(root, &|_| false)
}

/// The same without the entries whose name `skip` takes.
pub fn hash_tree_without(root: &Path, skip: &dyn Fn(&str) -> bool) -> Result<String, String> {
    let mut hash = Sha256::new();
    let mut left = (HASH_ENTRIES, HASH_BYTES);
    walk(root, "", &mut hash, &mut left, skip)?;
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("sha256:{hex}"))
}

fn walk(
    dir: &Path,
    prefix: &str,
    hash: &mut Sha256,
    left: &mut (usize, u64),
    skip: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let too_large = || "the tree is too large to compare".to_string();
    let Ok(mut names) = marvin_base::fsx::read_dir_names(dir) else {
        return Ok(());
    };
    names.sort_by(|a, b| marvin_base::js::cmp_utf16(a, b));
    for name in names {
        if name == ".git" || name == SKILL_SOURCE_FILE || skip(&name) {
            continue;
        }
        left.0 = left.0.checked_sub(1).ok_or_else(too_large)?;
        let abs = dir.join(&name);
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(meta) = fs::metadata(&abs) else {
            continue;
        };
        if meta.is_dir() {
            walk(&abs, &rel, hash, left, skip)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        left.1 = left.1.checked_sub(meta.len()).ok_or_else(too_large)?;
        hash.update(rel.as_bytes());
        hash.update([0]);
        if let Ok(mut file) = fs::File::open(&abs) {
            let mut chunk = [0u8; 65536];
            loop {
                match std::io::Read::read(&mut file, &mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => hash.update(&chunk[..n]),
                }
            }
        }
        hash.update([0]);
    }
    Ok(())
}

pub fn build_record(
    source: Source,
    content_hash: String,
    now: &str,
    previous: Option<&Record>,
) -> Record {
    Record {
        source,
        installed_at: previous.map_or_else(|| now.to_string(), |p| p.installed_at.clone()),
        last_updated: now.to_string(),
        content_hash,
        commit: None,
    }
}

pub fn coerce(raw: &Value) -> Option<Record> {
    let source = raw
        .get("source")
        .filter(|s| s.is_object() || s.is_array())?;
    let mut kept = Map::new();
    for name in FIELDS {
        if let Some(v) = source.get(name).and_then(Value::as_str) {
            kept.insert(name.into(), v.into());
        }
    }
    let text = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(Record {
        source: kept,
        installed_at: text("installedAt"),
        last_updated: text("lastUpdated"),
        content_hash: text("contentHash"),
        commit: Some(text("commit")).filter(|c| crate::git::is_commit(c)),
    })
}

pub fn read_skill(dir: &Path) -> Option<Record> {
    coerce(&crate::read_json(&dir.join(SKILL_SOURCE_FILE))?)
}

/// Best effort: a failure never fails the install.
pub fn write_skill(dir: &Path, record: &Record) {
    let text = format!("{}\n", json::stringify_pretty(&record.to_json()));
    if mkdirs(dir).is_ok() {
        // A package may ship this name as a link: not written through it.
        if crate::safety::is_link(&dir.join(SKILL_SOURCE_FILE)) {
            let _ = fs::remove_file(dir.join(SKILL_SOURCE_FILE));
        }
        let _ = write_file(&dir.join(SKILL_SOURCE_FILE), text);
    }
}

pub fn sources_path(ctx: &Ctx) -> PathBuf {
    // `paths.pluginSources` goes through `getMarvinDataDir`, which makes the
    // folder and closes it to other users on every call.
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::create_dir_all(ctx.data_dir);
    let _ = std::fs::set_permissions(ctx.data_dir, std::fs::Permissions::from_mode(0o700));
    ctx.data_file("plugin-sources.json")
}

fn plugins_of(file: &Value) -> Map<String, Value> {
    file.get("plugins").map_or_else(Map::new, json::spread)
}

/// The registry; `None` when there is a file that cannot be used, which is
/// then never written over.
fn load_sources(ctx: &Ctx) -> Option<Value> {
    match marvin_base::fsx::read_text(&sources_path(ctx)) {
        Ok(text) => match parse_stored(&text) {
            Stored::Read(value @ Value::Object(_)) => Some(value),
            _ => None,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Value::Null),
        Err(_) => None,
    }
}

fn read_sources(ctx: &Ctx) -> Value {
    load_sources(ctx).unwrap_or(Value::Null)
}

/// Every recorded plugin, in the file's order.
pub fn read_all_plugins(ctx: &Ctx) -> Vec<(String, Record)> {
    let plugins = plugins_of(&read_sources(ctx));
    entries(&plugins)
        .into_iter()
        .filter_map(|(k, v)| Some((k.clone(), coerce(v)?)))
        .collect()
}

pub fn read_plugin(ctx: &Ctx, key: &str) -> Option<Record> {
    read_all_plugins(ctx)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, r)| r)
}

/// `upsertPluginProvenance`.
pub fn upsert(file: &Value, key: &str, record: Value) -> Value {
    let mut plugins = plugins_of(file);
    plugins.insert(key.into(), record);
    json!({ "version": 1, "plugins": plugins })
}

fn save(path: &Path, file: &Value) {
    let _ = crate::registry::write_json_atomic(path, file);
}

pub fn write_plugin(ctx: &Ctx, key: &str, record: &Record) {
    if let Some(file) = load_sources(ctx) {
        save(&sources_path(ctx), &upsert(&file, key, record.to_json()));
    }
}

pub fn remove_plugin(ctx: &Ctx, key: &str) {
    let Some(file) = load_sources(ctx) else {
        return;
    };
    if !json::truthy(file.get("plugins").and_then(|p| p.get(key))) {
        return;
    }
    let mut plugins = plugins_of(&file);
    plugins.shift_remove(key);
    save(
        &sources_path(ctx),
        &json!({ "version": 1, "plugins": plugins }),
    );
}

/// What a row of the panes shows.
pub fn source_info(record: Option<&Record>) -> Option<Value> {
    let record = record?;
    let mut out = Map::new();
    for name in ["url", "marketplace", "plugin"] {
        if let Some(v) = field(&record.source, name).filter(|v| !v.is_empty()) {
            out.insert(name.into(), v.into());
        }
    }
    out.insert("installedAt".into(), record.installed_at.clone().into());
    out.insert("lastUpdated".into(), record.last_updated.clone().into());
    out.insert(
        "updatable".into(),
        is_actionable(Some(&record.source)).into(),
    );
    Some(Value::Object(out))
}
