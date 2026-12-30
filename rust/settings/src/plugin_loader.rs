//! `plugin-loader.ts`: the installed plugins, the project's choice of them and
//! the sanitised copy a turn loads. Manifests are other people's files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use marvin_base::{fsx, js, json};
use marvin_files::links;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::plugin_parts::Parts;
use crate::project_write::{self, WriteError};
use crate::skill_installer::Thrown;
use crate::{Ctx, copy, entries, njoin, provenance, read_json, registry, show};

pub fn choice_path(work_dir: &Path) -> PathBuf {
    njoin(work_dir, &[".marvin", "plugins.json"])
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    let list = value?.as_array()?;
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

pub fn read_enabled(work_dir: &Path) -> Vec<String> {
    let j = read_json(&choice_path(work_dir));
    strings(j.as_ref().and_then(|j| j.get("enabled"))).unwrap_or_default()
}

pub fn set_enabled(work_dir: &Path, enabled: &[String]) -> Result<(), WriteError> {
    let mut names = enabled.to_vec();
    names.sort_by(|a, b| js::cmp_utf16(a, b));
    names.dedup();
    let text = format!("{}\n", json::stringify_pretty(&json!({ "enabled": names })));
    project_write::write(work_dir, "plugins.json", &text, None).map(|_| ())
}

fn install_path(entry: &Value) -> Option<&str> {
    entry
        .get("installPath")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
}

/// The user-scope entry whose folder exists, else any such.
fn pick<'a>(ctx: &Ctx, value: &'a Value) -> Option<(&'a Value, PathBuf)> {
    let list = registry::entries_of(Some(value));
    let there = |e: &'a Value| {
        let path = ctx.cwd.join(install_path(e)?);
        path.exists().then_some((e, path))
    };
    list.iter()
        .copied()
        .filter(|e| e.get("scope").and_then(Value::as_str) == Some("user"))
        .find_map(there)
        .or_else(|| list.iter().copied().find_map(there))
}

pub(crate) fn manifest_path(root: &Path) -> PathBuf {
    njoin(root, &[".claude-plugin", "plugin.json"])
}

/// The manifest object, or `{}`.
fn manifest(root: &Path) -> Value {
    read_json(&manifest_path(root))
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub fn author_name(author: Option<&Value>) -> Option<String> {
    let name = match author? {
        Value::String(s) => s.as_str(),
        object => object.get("name")?.as_str()?,
    };
    Some(js::trim(name).to_string()).filter(|n| !n.is_empty())
}

fn list_dir_names(dir: &Path) -> Vec<String> {
    let names = fsx::read_dir_names(dir).unwrap_or_default();
    let mut out = Vec::new();
    for name in names.into_iter().filter(|n| !n.starts_with('.')) {
        match fs::metadata(dir.join(&name)) {
            Ok(meta) if meta.is_dir() => out.push(name),
            Ok(_) => {}
            // One link that leads nowhere empties the whole list.
            Err(_) => return Vec::new(),
        }
    }
    sort(out)
}

fn sort(mut names: Vec<String>) -> Vec<String> {
    names.sort_by(|a, b| js::cmp_utf16(a, b));
    names
}

fn list_command_names(dir: &Path) -> Vec<String> {
    let names = fsx::read_dir_names(dir).unwrap_or_default();
    sort(
        names
            .iter()
            .filter_map(|n| n.strip_suffix(".md"))
            .map(str::to_string)
            .collect(),
    )
}

/// The declared component paths that stay inside the plugin.
fn declared_paths(root: &Path, value: Option<&Value>) -> Vec<PathBuf> {
    let list = match value {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) => vec![v],
        None => Vec::new(),
    };
    let base = fs::canonicalize(root).ok();
    list.into_iter()
        .filter_map(Value::as_str)
        .filter(|v| !v.starts_with('/') && !v.split(['/', '\\']).any(|p| p == ".."))
        .filter_map(|v| {
            let path = njoin(root, &[v]);
            let real = fs::canonicalize(&path).ok()?;
            real.starts_with(base.as_ref()?).then_some(path)
        })
        .collect()
}

fn basename(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn set(mut names: Vec<String>) -> Vec<String> {
    names = sort(names);
    names.dedup();
    names
}

fn list_skills(root: &Path, declared: Option<&Value>, plugin: &str) -> Vec<String> {
    let mut names = list_dir_names(&njoin(root, &["skills"]));
    for dir in declared_paths(root, declared) {
        if !dir.join("SKILL.md").exists() {
            names.extend(list_dir_names(&dir));
        } else if dir == marvin_base::paths::resolve(root) {
            names.push(plugin.to_string());
        } else {
            names.push(basename(&dir));
        }
    }
    set(names)
}

fn list_markdown(root: &Path, declared: Option<&Value>, fallback: &str) -> Vec<String> {
    let Some(value) = declared else {
        return list_command_names(&njoin(root, &[fallback]));
    };
    if fallback == "commands"
        && let Value::Object(map) = value
    {
        return sort(map.keys().cloned().collect());
    }
    let names = declared_paths(root, declared).into_iter().flat_map(|path| {
        match show(&path).ends_with(".md") {
            true => {
                let name = basename(&path);
                vec![
                    name.strip_suffix(".md")
                        .filter(|n| !n.is_empty())
                        .unwrap_or(&name)
                        .to_string(),
                ]
            }
            false => list_command_names(&path),
        }
    });
    set(names.collect())
}

fn read_object(path: &Path) -> Option<Map<String, Value>> {
    match read_json(path)? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Only entries with a `command` or a `url` string are servers.
fn server_configs(map: Option<&Value>) -> Map<String, Value> {
    let Some(Value::Object(map)) = map else {
        return Map::new();
    };
    entries(map)
        .into_iter()
        .filter(|(_, v)| {
            v.is_object()
                && ["command", "url"]
                    .iter()
                    .any(|k| v.get(k).is_some_and(Value::is_string))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `readPluginMcpDeclarations`: the manifest's inline map, else `.mcp.json`.
pub fn mcp_declarations(root: &Path) -> Map<String, Value> {
    let manifest = read_object(&manifest_path(root));
    let inline = server_configs(manifest.as_ref().and_then(|m| m.get("mcpServers")));
    if !inline.is_empty() {
        return inline;
    }
    let Some(file) = read_object(&njoin(root, &[".mcp.json"])) else {
        return Map::new();
    };
    let explicit = server_configs(file.get("mcpServers"));
    if !explicit.is_empty() {
        return explicit;
    }
    server_configs(Some(&Value::Object(file)))
}

/// `listInstalledPlugins`: the rows of the pane.
pub fn list_installed(ctx: &Ctx, work_dir: &Path) -> Result<Vec<Value>, Thrown> {
    let enabled: HashSet<String> = read_enabled(work_dir).into_iter().collect();
    let provenance: HashMap<String, provenance::Record> =
        provenance::read_all_plugins(ctx).into_iter().collect();
    let plugins = registry::plugins(ctx);
    let mut seen = HashSet::new();
    let mut out: Vec<(String, Value)> = Vec::new();
    for (key, value) in entries(&plugins) {
        let Some((entry, root)) = pick(ctx, value) else {
            continue;
        };
        let first = key.split('@').next().unwrap_or_default();
        let name = if first.is_empty() {
            key.as_str()
        } else {
            first
        };
        if !seen.insert(name.to_string()) {
            continue;
        }
        let manifest = manifest(&root);
        let market = key
            .split_once('@')
            .map(|(_, m)| m)
            .filter(|m| !m.is_empty());
        let mut row = Map::new();
        row.insert("key".into(), key.clone().into());
        row.insert("name".into(), name.into());
        if let Some(market) = market {
            row.insert("marketplace".into(), market.into());
        }
        if let Some(author) = author_name(manifest.get("author")) {
            row.insert("author".into(), author.into());
        }
        let version = entry.get("version").filter(|v| !v.is_null());
        if let Some(v) = version.or_else(|| manifest.get("version")) {
            row.insert("version".into(), v.clone());
        }
        if let Some(v) = manifest.get("description") {
            row.insert("description".into(), v.clone());
        }
        row.insert(
            "skills".into(),
            list_skills(&root, manifest.get("skills"), name).into(),
        );
        for part in ["commands", "agents"] {
            row.insert(
                part.into(),
                list_markdown(&root, manifest.get(part), part).into(),
            );
        }
        let parts = Parts::of(&root);
        let server_files = parts.as_ref().is_ok_and(|p| p.server_files);
        row.insert(
            "hasMcp".into(),
            (server_files || !mcp_declarations(&root).is_empty()).into(),
        );
        let (_, refused) = servers_of(&root, name);
        if !refused.is_empty() {
            row.insert("refusedServers".into(), refused.into());
        }
        let has_hooks = njoin(&root, &["hooks"]).exists() || manifest.get("hooks").is_some();
        row.insert("hasHooks".into(), has_hooks.into());
        let left_out = match parts {
            Ok(parts) => parts.left_out,
            Err(why) => vec![format!("the whole plugin: {why}")],
        };
        if !left_out.is_empty() {
            row.insert("leftOut".into(), left_out.into());
        }
        row.insert(
            "enabled".into(),
            (enabled.contains(name) || enabled.contains(key.as_str())).into(),
        );
        if let Some(source) = provenance::source_info(provenance.get(key.as_str())) {
            row.insert("source".into(), source);
        }
        out.push((name.to_string(), Value::Object(row)));
    }
    out.sort_by(|a, b| js::locale_compare(&a.0, &b.0));
    Ok(out.into_iter().map(|(_, row)| row).collect())
}

/// A plugin's servers under the names a turn gets them by, those first that it
/// may bring, then the names it may not: a name of MARVIN's own servers would
/// replace them and be trusted like them.
fn servers_of(root: &Path, bare: &str) -> (Vec<(String, Value)>, Vec<String>) {
    let (refused, kept): (Vec<_>, Vec<_>) = mcp_declarations(root)
        .into_iter()
        .map(|(server, config)| match server.is_empty() {
            true => (bare.to_string(), config),
            false => (server, config),
        })
        .partition(|(server, _)| marvin_policy::policy::is_own_server_name(server));
    (
        kept,
        refused.into_iter().map(|(server, _)| server).collect(),
    )
}

/// Plugins by full key and by bare name.
pub fn installed_entries(ctx: &Ctx) -> Result<Vec<(String, PathBuf, Value)>, Thrown> {
    let plugins = registry::plugins(ctx);
    let mut out: Vec<(String, PathBuf, Value)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (key, value) in entries(&plugins) {
        let Some((entry, path)) = pick(ctx, value) else {
            continue;
        };
        let found = (path, entry.clone());
        match at.get(key.as_str()) {
            Some(&i) => out[i] = (key.clone(), found.0.clone(), found.1.clone()),
            None => {
                at.insert(key.clone(), out.len());
                out.push((key.clone(), found.0.clone(), found.1.clone()));
            }
        }
        let bare = key.split('@').next().unwrap_or_default();
        if !bare.is_empty() && !at.contains_key(bare) {
            at.insert(bare.to_string(), out.len());
            out.push((bare.to_string(), found.0, found.1));
        }
    }
    Ok(out)
}

/// What one turn loads.
#[derive(Debug, Default)]
pub struct Loaded {
    pub plugins: Vec<PathBuf>,
    pub mcp_servers: Map<String, Value>,
    pub loaded: Vec<String>,
    /// `(name, reason)`.
    pub skipped: Vec<(String, String)>,
}

const SKIPPED_NAMES: [&str; 2] = ["hooks", ".git"];
const STAGE_FORMAT: u8 = 2;
const UNUSED_COPY: Duration = Duration::from_secs(24 * 60 * 60);

fn random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default(),
    );
    format!("{:08x}", hasher.finish() as u32)
}

/// `rmSync(path, { recursive: true, force: true })`.
fn remove_all(path: &Path) -> Result<(), Thrown> {
    let gone = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    gone.map_err(|_| Thrown)
}

/// Why there is no staged copy, as the person is told.
#[derive(Debug, PartialEq, Eq)]
pub struct Unstaged(pub String);

impl From<Thrown> for Unstaged {
    fn from(_: Thrown) -> Self {
        Unstaged("the plugin could not be copied".into())
    }
}

/// Take out of the copy what is not one of the parts, and write its manifest
/// again from the plugin's own. Nothing of that may fail: what is left could
/// start a program.
fn clean(dir: &Path, parts: &Parts) -> Result<(), Unstaged> {
    let failed = |_| Unstaged("its manifest cannot be written in the copy".into());
    for name in fsx::read_dir_names(dir).map_err(|_| Thrown)? {
        if name != ".claude-plugin" && !parts.holds(&name) {
            remove_all(&dir.join(name))?;
        }
    }
    let path = manifest_path(dir);
    let folder = path.parent().ok_or(Thrown)?;
    let Some(manifest) = &parts.manifest else {
        remove_all(folder)?;
        return strip_headers(dir);
    };
    if fs::symlink_metadata(folder).is_ok_and(|m| !m.is_dir()) {
        remove_all(folder)?;
    }
    fs::create_dir_all(folder).map_err(failed)?;
    let text = format!(
        "{}\n",
        json::stringify_pretty(&Value::Object(manifest.clone()))
    );
    let same = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
        && fs::read(&path).is_ok_and(|now| now == text.as_bytes());
    if !same {
        // Beside the copy, where another turn that cleans it does not look.
        let mut tmp = dir.to_path_buf().into_os_string();
        tmp.push(format!(".manifest.{}", random_hex()));
        let written = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, &path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written.map_err(failed)?;
    }
    strip_headers(dir)
}

/// The top-level key a header line starts with, when it is a plain word.
fn plain_key(line: &str) -> Option<&str> {
    let end = line.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')));
    let (key, rest) = line.split_at(end?);
    let after = rest.trim_start().strip_prefix(':')?;
    (!key.is_empty() && (after.is_empty() || after.starts_with(char::is_whitespace))).then_some(key)
}

/// The Markdown file without the hooks of its header, or nothing when it has
/// none. Only plainly written keys stay: YAML has many ways to spell one.
pub(crate) fn without_header_hooks(text: &str) -> Option<String> {
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    let breaks = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];
    let start = text.len() - text.trim_start_matches(blank).len();
    let open = text[start..].split_inclusive(breaks).next()?;
    if open.trim_end_matches(blank) != "---" {
        return None;
    }
    let (mut out, rest) = (
        text[..start + open.len()].to_string(),
        &text[start + open.len()..],
    );
    // The program ends a header at any `---`, others only at a line of it.
    let mut at = 0;
    let line = rest.split_inclusive(breaks).find_map(|line| {
        let here = at;
        at += line.len();
        (line.trim_end_matches(blank) == "---").then_some(here)
    });
    let (header, body) = rest.split_at(line.or_else(|| rest.find("---"))?);
    let (mut kept, mut dropped) = (false, false);
    for line in header.split_inclusive(breaks) {
        let content = line.trim_end();
        if !content.is_empty() && !content.starts_with('#') {
            // An indented line or a list entry belongs to the key above it.
            if !(content.starts_with([' ', '\t']) || content == "-" || content.starts_with("- ")) {
                kept = plain_key(content).is_some_and(|k| !k.eq_ignore_ascii_case("hooks"));
            }
            if !kept {
                dropped = true;
                continue;
            }
        }
        out.push_str(line);
    }
    out.push_str(body);
    dropped.then_some(out)
}

/// More files than any plugin has; a link can lead to a whole disk.
const MOST_FILES: usize = 50_000;

/// A skill or a command may bring hooks in its own header.
fn strip_headers(dir: &Path) -> Result<(), Unstaged> {
    let (mut folders, mut seen) = (vec![dir.to_path_buf()], HashSet::new());
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        if !seen.insert(fs::canonicalize(&folder).map_err(|_| Thrown)?) {
            continue;
        }
        for entry in fs::read_dir(&folder).map_err(|_| Thrown)? {
            let path = entry.map_err(|_| Thrown)?.path();
            files += 1;
            if files > MOST_FILES {
                return Err(Unstaged(
                    "it has too many files to look for hooks in all of them".into(),
                ));
            }
            // A link to nothing holds nothing.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let end = path.extension().unwrap_or_default();
            if !end.eq_ignore_ascii_case("md") || !meta.is_file() {
                continue;
            }
            let bytes = fs::read(&path).map_err(|_| Thrown)?;
            let Some(clean) = without_header_hooks(&String::from_utf8_lossy(&bytes)) else {
                continue;
            };
            if folder != dir && links::leaves_tree(dir, &folder) {
                return Err(Unstaged(format!(
                    "{} is behind a link out of the plugin, so its hooks cannot be removed",
                    show(path.strip_prefix(dir).unwrap_or(&path))
                )));
            }
            let mut tmp = path.clone().into_os_string();
            tmp.push(format!(".{}", random_hex()));
            fs::write(&tmp, clean).map_err(|_| Thrown)?;
            fs::rename(&tmp, &path).map_err(|_| Thrown)?;
        }
    }
    Ok(())
}

/// A copy of the parts that a turn may use, without `hooks` and `.git` anywhere
/// and without the hooks a skill or a command names in its header.
pub fn stage_sanitised(source: &Path, dest: &Path) -> Result<(), Unstaged> {
    stage(source, dest, &Parts::of(source).map_err(Unstaged)?)
}

fn stage(source: &Path, dest: &Path, parts: &Parts) -> Result<(), Unstaged> {
    fs::create_dir_all(dest).map_err(|_| Thrown)?;
    for path in &parts.keep {
        let to = dest.join(path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|_| Thrown)?;
        }
        copy::cp_filtered(&source.join(path), &to, &SKIPPED_NAMES).map_err(|_| Thrown)?;
    }
    clean(dest, parts)
}

/// Where the copy of one installed version goes, named after what it was
/// made from.
fn stage_key(source: &Path, entry: &Value) -> Result<String, Thrown> {
    let dir = fs::metadata(source).map_err(|_| Thrown)?;
    let ms = |m: &fs::Metadata| json!(fsx::mtime_ms(m));
    let stamp = match fs::metadata(manifest_path(source)) {
        Ok(m) => json!([m.ino(), ms(&m), m.len()]),
        Err(_) => ms(&dir),
    };
    let field = |k: &str| entry.get(k).cloned().unwrap_or(Value::Null);
    let key = json!([
        STAGE_FORMAT,
        show(source),
        field("version"),
        field("lastUpdated"),
        field("gitCommitSha"),
        dir.ino(),
        stamp,
    ]);
    let hash = Sha256::digest(json::stringify(&key).as_bytes());
    Ok(hash.iter().take(8).map(|b| format!("{b:02x}")).collect())
}

fn staged_copy(
    entry: &Value,
    install: &Path,
    stage_root: &Path,
    bare: &str,
    handed_out: &mut HashSet<PathBuf>,
) -> Result<PathBuf, Unstaged> {
    let source = fs::canonicalize(install).map_err(|_| Thrown)?;
    let key = stage_key(&source, entry)?;
    let outer = stage_root.join(format!("{bare}.{key}"));
    let dest = outer.join(bare);
    // `stage_root` is `<work_dir>/.marvin/plugins-stage`.
    let work_dir = stage_root.parent().and_then(Path::parent).ok_or(Thrown)?;
    if let Some(out) = [stage_root, &outer, &dest]
        .into_iter()
        .find(|p| links::leaves_project(work_dir, p))
    {
        return Err(Unstaged(format!(
            "{} is a link out of the project; nothing was written there",
            show(out)
        )));
    }
    handed_out.insert(outer.clone());
    let parts = Parts::of(&source).map_err(Unstaged)?;
    if dest.exists() {
        clean(&dest, &parts)?;
        if let Ok(file) = fs::File::open(&outer) {
            let now = SystemTime::now();
            let times = fs::FileTimes::new().set_accessed(now).set_modified(now);
            let _ = file.set_times(times);
        }
        return Ok(dest);
    }
    let tmp = stage_root.join(format!(".tmp-{bare}.{key}-{}", random_hex()));
    let result =
        stage(&source, &tmp.join(bare), &parts).and_then(|()| match fs::rename(&tmp, &outer) {
            Ok(()) => Ok(()),
            Err(_) if dest.exists() => Ok(()),
            Err(_) => Err(Thrown.into()),
        });
    remove_all(&tmp)?;
    result.map(|()| dest)
}

fn prune(stage_root: &Path, bare: &str, handed_out: &HashSet<PathBuf>) {
    let Some(cutoff) = SystemTime::now().checked_sub(UNUSED_COPY) else {
        return;
    };
    for name in fsx::read_dir_names(stage_root).unwrap_or_default() {
        let keyed = name
            .strip_prefix(bare)
            .and_then(|r| r.strip_prefix('.'))
            .is_some_and(|k| {
                k.len() == 16 && k.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
        let ours = name == bare || name.starts_with(&format!(".tmp-{bare}.")) || keyed;
        let path = stage_root.join(&name);
        if !ours || handed_out.contains(&path) {
            continue;
        }
        let old = fs::symlink_metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < cutoff);
        if old {
            let _ = remove_all(&path);
        }
    }
}

/// `loadEnabledPlugins`. `handed_out` is what the process has already given to
/// a turn and so never removes.
pub fn load_enabled(
    ctx: &Ctx,
    work_dir: &str,
    handed_out: &mut HashSet<PathBuf>,
) -> Result<Loaded, Thrown> {
    let mut out = Loaded::default();
    let data = marvin_base::paths::DataDir(ctx.data_dir.to_path_buf());
    if marvin_base::projects::validate_project_cwd(&data, Some(work_dir)).is_err() {
        return Ok(out);
    }
    let work_dir = Path::new(work_dir);
    let enabled = read_enabled(work_dir);
    if enabled.is_empty() {
        return Ok(out);
    }
    let installed = installed_entries(ctx)?;
    let stage_root = njoin(work_dir, &[".marvin", "plugins-stage"]);
    for name in enabled {
        let Some((_, path, entry)) = installed.iter().find(|(k, ..)| *k == name) else {
            out.skipped
                .push((name, "not installed in ~/.claude/plugins".into()));
            continue;
        };
        let first = name.split('@').next().unwrap_or_default();
        let bare = if first.is_empty() { &name } else { first };
        let unsafe_name = matches!(bare, "." | "..") || bare.contains(['\\', '/']);
        let staged = if unsafe_name {
            Err("staging failed: unsafe plugin name".to_string())
        } else {
            staged_copy(entry, path, &stage_root, bare, handed_out)
                .map_err(|Unstaged(why)| format!("staging failed: {why}"))
        };
        match staged {
            Ok(staged) => {
                prune(&stage_root, bare, handed_out);
                out.plugins.push(staged);
                let (servers, refused) = servers_of(path, bare);
                for (server, config) in servers {
                    out.mcp_servers.entry(server).or_insert(config);
                }
                for server in refused {
                    out.skipped.push((
                        format!("{name}: {server}"),
                        "a server of this name is MARVIN's own".into(),
                    ));
                }
                out.loaded.push(name.clone());
            }
            Err(reason) => out.skipped.push((name.clone(), reason)),
        }
    }
    Ok(out)
}

/// The user's own Claude Code settings.
fn user_settings(ctx: &Ctx) -> PathBuf {
    let dir = ctx.var("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty());
    let dir = dir.map_or_else(|| ctx.claude_dir(), |d| ctx.cwd.join(d));
    dir.join("settings.json")
}

/// Does a hook of the user's settings answer permission questions? It would
/// answer in place of MARVIN's card.
pub fn answers_permissions(ctx: &Ctx) -> bool {
    read_json(&user_settings(ctx)).is_some_and(|s| match &s["hooks"]["PermissionRequest"] {
        Value::Null => false,
        Value::Array(entries) => !entries.is_empty(),
        _ => true,
    })
}

/// `userPluginsOff`: every plugin the user's settings enable, switched off.
pub fn user_plugins_off(ctx: &Ctx, settings: Option<&Path>) -> Map<String, Value> {
    let path = settings.map_or_else(|| user_settings(ctx), Path::to_path_buf);
    let settings = read_json(&path);
    let enabled = settings.as_ref().and_then(|s| s.get("enabledPlugins"));
    let spread = enabled
        .filter(|e| e.is_object() || e.is_array())
        .map_or_else(Map::new, json::spread);
    entries(&spread)
        .into_iter()
        .map(|(k, _)| (k.clone(), Value::Bool(false)))
        .collect()
}
