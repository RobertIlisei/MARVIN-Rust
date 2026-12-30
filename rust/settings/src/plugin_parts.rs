//! Which parts of a plugin a turn gets (ADR-0053): skills, commands, agents,
//! MCP servers and the files they name. The `claude` program starts or reads
//! more than that by itself, and a later version may add to it, so everything
//! else stays out of the copy.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use marvin_base::{fsx, js};
use marvin_files::links;
use serde_json::{Map, Value};

use crate::plugin_loader::{manifest_path, without_header_hooks};
use crate::{Stored, parse_stored};

/// What the program looks for at the top of a plugin and MARVIN uses.
const PARTS: [&str; 5] = ["skills", "commands", "agents", ".mcp.json", "SKILL.md"];

/// What the program looks for there and MARVIN does not use, with the name the
/// user reads. Nothing brings one of these into the copy, also when it is named.
const PLACES: [(&str, &str); 11] = [
    (".claude-plugin", ""),
    (".git", ""),
    ("hooks", ""),
    (".lsp.json", "language servers"),
    ("bin", "bin"),
    ("evals", "evals"),
    ("monitors", "monitors"),
    ("output-styles", "output styles"),
    ("settings.json", "settings.json"),
    ("themes", "themes"),
    ("workflows", "workflows"),
];

/// The keys of the manifest that say something and start nothing. A server
/// may refer to a value of `userConfig`.
const WORDS: [&str; 19] = [
    "$schema",
    "author",
    "defaultEnabled",
    "description",
    "displayName",
    "documentationUrl",
    "engines",
    "homepage",
    "icon",
    "keywords",
    "license",
    "metadata",
    "name",
    "network",
    "privacyPolicyUrl",
    "repository",
    "supportUrl",
    "termsOfServiceUrl",
    "version",
];

/// What a server that runs from the plugin's folder needs and does not name.
const SERVER_FILES: [&str; 14] = [
    ".venv",
    "build",
    "dist",
    "lib",
    "node_modules",
    "package-lock.json",
    "package.json",
    "pnpm-lock.yaml",
    "pyproject.toml",
    "requirements.txt",
    "src",
    "uv.lock",
    "venv",
    "yarn.lock",
];

/// The files that are looked through for names of others, and how much of one.
const MOST_READ: usize = 2_000;
const MOST_BYTES: u64 = 256 * 1024;
const MOST_NAMED: usize = 20;

const ROOT: &str = "CLAUDE_PLUGIN_ROOT";

#[derive(Debug)]
pub(crate) struct Parts {
    /// Below the plugin's folder, none inside another.
    pub keep: Vec<PathBuf>,
    /// Nothing when the plugin has none.
    pub manifest: Option<Map<String, Value>>,
    /// Has servers in files of its own that the manifest names.
    pub server_files: bool,
    /// What stays out, for the user. The hooks are told apart from this.
    pub left_out: Vec<String>,
}

fn place(name: &str) -> Option<&'static str> {
    // The usual file system of a Mac finds `Hooks` as `hooks`.
    let found = PLACES.iter().find(|(p, _)| p.eq_ignore_ascii_case(name));
    found.map(|(_, label)| *label)
}

fn label(key: &str) -> &str {
    match key {
        "hooks" => "",
        "lspServers" => "language servers",
        "outputStyles" => "output styles",
        _ => key,
    }
}

/// The manifest, or why the plugin cannot be used: the program may read more in
/// it than MARVIN can.
fn read_manifest(root: &Path) -> Result<Option<Map<String, Value>>, String> {
    let path = manifest_path(root);
    let folder = path.parent().unwrap_or(root);
    if links::leaves_tree(root, folder) || links::leaves_tree(root, &path) {
        return Err(
            "its .claude-plugin folder or its manifest is a link out of the plugin, so what it declares cannot be cleaned"
                .into(),
        );
    }
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => {}
    }
    let text = fsx::read_text(&path).map_err(|_| "its manifest cannot be read".to_string())?;
    match parse_stored(&text) {
        Stored::Read(Value::Object(manifest)) => Ok(Some(manifest)),
        _ => Err("its manifest is not a JSON object that MARVIN can read, so its hooks cannot be removed".into()),
    }
}

/// The path of the plugin that a manifest names, when it stays inside.
fn inside(root: &Path, named: &str) -> Option<PathBuf> {
    if named.starts_with('/') || named.split(['/', '\\']).any(|p| p == "..") {
        return None;
    }
    let below: PathBuf = Path::new(named)
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .collect();
    let real = fs::canonicalize(root.join(&below)).ok()?;
    real.starts_with(fs::canonicalize(root).ok()?)
        .then_some(below)
}

fn top(path: &Path) -> String {
    let first = path.components().next();
    first.map_or_else(String::new, |c| {
        c.as_os_str().to_string_lossy().into_owned()
    })
}

fn strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(one) => vec![one],
        Value::Array(all) => all.iter().filter_map(Value::as_str).collect(),
        // Commands by name: a file each, or the text itself.
        Value::Object(map) => map.values().filter_map(|c| c["source"].as_str()).collect(),
        _ => Vec::new(),
    }
}

impl Parts {
    pub fn of(root: &Path) -> Result<Parts, String> {
        let read = read_manifest(root)?;
        let names = fsx::read_dir_names(root).map_err(|_| "its folder cannot be read")?;
        let mut parts = Parts {
            keep: Vec::new(),
            manifest: None,
            server_files: false,
            left_out: Vec::new(),
        };
        let there = PARTS.iter().filter(|p| names.iter().any(|n| n == **p));
        let mut keep: Vec<PathBuf> = there.map(PathBuf::from).collect();
        let mut out = BTreeSet::new();
        if let Some(read) = &read {
            let mut clean = Map::new();
            for (key, value) in read {
                if WORDS.contains(&key.as_str()) || key == "userConfig" {
                    clean.insert(key.clone(), value.clone());
                } else if matches!(key.as_str(), "skills" | "commands" | "agents") {
                    clean.insert(key.clone(), without_inline_hooks(value));
                    for named in strings(value) {
                        keep.extend(declared(root, key, named, &names));
                    }
                } else if key == "mcpServers" {
                    if let Some(kept) = parts.servers(root, value, &mut keep, &mut out) {
                        clean.insert(key.clone(), kept);
                    }
                } else if let ("experimental", Value::Object(inner)) = (key.as_str(), value) {
                    out.extend(inner.keys().map(|k| label(k).to_string()));
                } else {
                    out.insert(label(key).to_string());
                }
            }
            parts.manifest = Some(clean);
        }
        let named = parts.named_by(root, &keep, &names);
        keep.extend(named);
        keep.sort();
        keep.dedup();
        for path in keep {
            // Sorted, a folder comes before what is in it.
            if !parts.keep.iter().any(|k| path.starts_with(k)) {
                parts.keep.push(path);
            }
        }
        for name in &names {
            let words = name.ends_with(".md") || name.ends_with(".txt") || !name.contains('.');
            let words = words && !root.join(name).is_dir();
            match place(name) {
                Some(label) => drop(out.insert(label.to_string())),
                None if words || name.starts_with('.') || parts.holds(name) => {}
                None => drop(out.insert(name.clone())),
            }
        }
        out.remove("");
        let more = out.len() > MOST_NAMED;
        let shown = |name: String| js::slice_to(&name, 80).to_string();
        parts.left_out = out.into_iter().take(MOST_NAMED).map(shown).collect();
        if more {
            parts.left_out.push("and more".into());
        }
        Ok(parts)
    }

    /// Whether something of this name belongs at the top of the copy.
    pub fn holds(&self, name: &str) -> bool {
        self.keep.iter().any(|k| top(k) == name)
    }

    /// Servers written into the manifest or into a JSON file of the plugin. What
    /// is in a bundle, which may be on the internet, nobody has seen.
    fn servers(
        &mut self,
        root: &Path,
        value: &Value,
        keep: &mut Vec<PathBuf>,
        out: &mut BTreeSet<String>,
    ) -> Option<Value> {
        match value {
            Value::Object(_) => Some(value.clone()),
            Value::Array(all) => {
                let mut kept = Vec::new();
                for one in all.iter().filter(|v| !v.is_array()) {
                    kept.extend(self.servers(root, one, keep, out));
                }
                (!kept.is_empty()).then(|| kept.into())
            }
            Value::String(named) if named.ends_with(".json") => {
                let path = inside(root, named).filter(|p| place(&top(p)).is_none());
                let Some(path) = path else {
                    out.insert("mcpServers".into());
                    return None;
                };
                keep.push(path);
                self.server_files = true;
                Some(value.clone())
            }
            _ => {
                out.insert("MCP bundles".into());
                None
            }
        }
    }

    /// What the kept files name, and what those name.
    fn named_by(&self, root: &Path, keep: &[PathBuf], names: &[String]) -> Vec<PathBuf> {
        let mut open: Vec<&String> = names
            .iter()
            .filter(|n| n.is_ascii() && place(n).is_none())
            .filter(|n| !keep.iter().any(|k| k == Path::new(n)))
            .collect();
        let mut found: Vec<PathBuf> = Vec::new();
        let mut take = |text: &str, at_top: bool, runs: bool, open: &mut Vec<&String>| {
            let mut now = Vec::new();
            open.retain(|name| {
                let run_from = runs && SERVER_FILES.contains(&name.as_str());
                let named = run_from || names_it(text, name, at_top);
                if named {
                    now.push(PathBuf::from(name));
                }
                !named
            });
            found.extend(now.iter().cloned());
            now
        };
        let servers = self.manifest.as_ref().and_then(|m| m.get("mcpServers"));
        let inline = servers.map_or_else(String::new, |s| {
            let texts = std::iter::once(s).chain(s.as_array().into_iter().flatten());
            texts.map(marvin_base::json::stringify).collect()
        });
        let mut queue = keep.to_vec();
        queue.extend(take(&inline, false, inline.contains(ROOT), &mut open));
        let mut read = 0;
        while let Some(path) = queue.pop() {
            let at_top = path.components().count() == 1;
            let is_servers = path.extension().is_some_and(|e| e == "json") && keep.contains(&path);
            let mut files = vec![root.join(&path)];
            while let Some(file) = files.pop() {
                if open.is_empty() || read >= MOST_READ {
                    return found;
                }
                let Ok(meta) = fs::metadata(&file) else {
                    continue;
                };
                if meta.is_dir() {
                    let names = fsx::read_dir_names(&file).unwrap_or_default();
                    let below = names.iter().filter(|n| *n != "node_modules");
                    let below = below.map(|n| file.join(n));
                    files.extend(below.filter(|p| !p.is_symlink()));
                } else if meta.is_file() && meta.len() <= MOST_BYTES {
                    read += 1;
                    let text = fsx::read_text(&file).unwrap_or_default();
                    let runs = is_servers && text.contains(ROOT);
                    let at_top = at_top && file.parent() == Some(root);
                    queue.extend(take(&text, at_top, runs, &mut open));
                }
            }
        }
        found
    }
}

/// The hooks in the header of a command that is written into the manifest.
fn without_inline_hooks(value: &Value) -> Value {
    let mut value = value.clone();
    for command in value.as_object_mut().into_iter().flat_map(Map::values_mut) {
        let clean = command["content"].as_str().and_then(without_header_hooks);
        if let Some(clean) = clean {
            command["content"] = clean.into();
        }
    }
    value
}

/// The paths of one declaration of skills, commands or agents.
fn declared(root: &Path, key: &str, named: &str, names: &[String]) -> Vec<PathBuf> {
    let Some(path) = inside(root, named) else {
        return Vec::new();
    };
    if !path.as_os_str().is_empty() {
        let own = place(&top(&path)).is_none();
        return own.then_some(path).into_iter().collect();
    }
    // The plugin's folder itself holds them.
    let holds = |name: &&String| match key {
        "skills" => root.join(name).join("SKILL.md").exists(),
        "commands" => name.ends_with(".md"),
        _ => false,
    };
    let own = names.iter().filter(|n| place(n).is_none()).filter(holds);
    own.map(PathBuf::from).collect()
}

/// Whether a text names this entry of the plugin's folder: by the variable for
/// the folder or by a way up, and in a file beside it by its bare name.
fn names_it(text: &str, name: &str, beside: bool) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    let ends = |rest: &str| {
        let mut next = rest.chars();
        match next.next() {
            Some('.') => !next.next().is_some_and(word),
            Some(c) => !word(c),
            None => true,
        }
    };
    let starts = |before: &str| {
        // `${CLAUDE_PLUGIN_ROOT}/x`, also quoted.
        let folder = before.strip_suffix('/');
        let folder = folder.map(|f| f.trim_end_matches(['"', '\\', '}']));
        folder.is_some_and(|f| f.ends_with(ROOT))
            || before.ends_with("../")
            || beside && (before.ends_with("./") || !before.ends_with(|c| word(c) || c == '/'))
    };
    let named = |(at, _)| ends(&text[at + name.len()..]) && starts(&text[..at]);
    // An import leaves out the end of the file's name.
    let stem = name.rsplit_once('.').map(|(stem, _)| format!("./{stem}"));
    let imported = |stem: String| {
        let mut found = text.match_indices(&stem);
        beside && found.any(|(at, _)| ends(&text[at + stem.len()..]))
    };
    text.match_indices(name).any(named) || stem.filter(|s| s.len() > 2).is_some_and(imported)
}
