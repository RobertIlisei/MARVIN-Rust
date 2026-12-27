//! `skill-installer.ts`: add and update skills from a git repository.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use regex::Regex;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

use crate::frontmatter::{self, re};
use crate::provenance::{self, Source, field};
use crate::safety::{self, Failure};
use crate::{Ctx, git, njoin, read_json, relative, show, skills};

#[derive(Debug, Clone, PartialEq)]
pub struct GitUrl {
    pub clone_url: String,
    pub branch: Option<String>,
    pub subpath: Option<String>,
}

static TREE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^https?://github\.com/([^/]+)/([^/]+?)(?:\.git)?/(tree|blob)/([^/]+)(?:/(<.>*))?$")
});
static REPO: LazyLock<Regex> =
    LazyLock::new(|| re(r"^https?://github\.com/([^/]+)/([^/]+?)(?:\.git)?/?$"));
static GENERIC: LazyLock<Regex> = LazyLock::new(|| re(r"^(git@[^:]+:|https?://|git://)<.>+"));

fn safe_ref(r: &str) -> bool {
    let b = r.as_bytes();
    b.first()
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._+@-".contains(c))
        && !r.contains("..")
}

pub fn parse_git_url(raw: &str) -> Option<GitUrl> {
    let url = js::trim(raw);
    let plain = |clone_url: String| GitUrl {
        clone_url,
        branch: None,
        subpath: None,
    };
    let part = |c: &regex::Captures, i: usize| c.get(i).map_or("", |m| m.as_str()).to_string();
    if let Some(at) = TREE.captures(url) {
        let branch = part(&at, 4);
        let subpath = part(&at, 5).trim_end_matches('/').to_string();
        if !safe_ref(&branch) || (part(&at, 3) == "blob" && subpath.is_empty()) {
            return None;
        }
        return Some(GitUrl {
            clone_url: format!("https://github.com/{}/{}.git", part(&at, 1), part(&at, 2)),
            branch: Some(branch),
            subpath: (!subpath.is_empty()).then_some(subpath),
        });
    }
    if let Some(repo) = REPO.captures(url) {
        let (owner, name) = (part(&repo, 1), part(&repo, 2));
        return Some(plain(format!("https://github.com/{owner}/{name}.git")));
    }
    (GENERIC.is_match(url) || url.starts_with("file://") || url.starts_with('/'))
        .then(|| plain(url.to_string()))
}

/// What the original throws: the route answers an empty 500.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thrown;

/// `replace(/[^a-zA-Z0-9._-]/g, "-").replace(/^-+|-+$/g, "")`, one dash for
/// each UTF-16 unit.
pub(crate) fn slug(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() { fallback } else { out }.to_string()
}

pub(crate) fn sanitize_name(name: &str) -> String {
    slug(name, "skill")
}

fn basename(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub description: String,
    pub dir: PathBuf,
}

/// A repository with more folders than this within three levels is not one of
/// skills.
const WALK_CAP: usize = 100_000;

/// A `SKILL.md` that is a link to something outside the tree.
fn leaves_tree(root: &Path, file: &Path) -> bool {
    safety::is_link(file)
        && match (fs::canonicalize(file), fs::canonicalize(root)) {
            (Ok(real), Ok(root)) => real == root || !real.starts_with(root),
            _ => true,
        }
}

/// `discoverSkills`: folders holding a `SKILL.md`, up to three levels down.
pub fn discover(root: &Path) -> Vec<Found> {
    fn walk(root: &Path, dir: &Path, depth: u8, out: &mut Vec<Found>, left: &mut usize) {
        let skill_md = dir.join("SKILL.md");
        if skill_md.exists() {
            if leaves_tree(root, &skill_md) {
                // Listed by its folder, so that the install refuses it.
                out.push(Found {
                    name: basename(dir),
                    description: String::new(),
                    dir: dir.to_path_buf(),
                });
                return;
            }
            if let Some(text) = skills::read_skill_md(&skill_md) {
                let fm = frontmatter::parse(&text);
                let filled = |v: &Option<String>| v.as_ref().is_some_and(|s| !s.is_empty());
                if filled(&fm.description) || filled(&fm.name) {
                    out.push(Found {
                        name: fm.name.unwrap_or_else(|| basename(dir)),
                        description: fm.description.unwrap_or_default(),
                        dir: dir.to_path_buf(),
                    });
                }
            }
            return;
        }
        if depth >= 3 {
            return;
        }
        for name in fsx::read_dir_names(dir).unwrap_or_default() {
            let child = dir.join(&name);
            let real_dir = fs::symlink_metadata(&child).is_ok_and(|m| m.is_dir());
            if real_dir && !name.starts_with('.') && *left > 0 {
                *left -= 1;
                walk(root, &child, depth + 1, out, left);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out, &mut { WALK_CAP });
    out
}

/// `readMarketplace`: name and the entries as written.
pub fn read_marketplace(dir: &Path) -> Option<(String, Vec<Value>)> {
    let path = njoin(dir, &[".claude-plugin", "marketplace.json"]);
    let j = read_json(&path)?;
    let plugins = j.get("plugins")?.as_array()?.clone();
    let name = j
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("marketplace");
    Some((name.to_string(), plugins))
}

/// `plugins.find((p) => p.name === wanted)`; a `null` entry before it throws.
pub fn find_entry<'a>(
    plugins: &'a [Value],
    wanted: Option<&str>,
) -> Result<Option<&'a Value>, Thrown> {
    for entry in plugins {
        if entry.is_null() {
            return Err(Thrown);
        }
        if entry.get("name").and_then(Value::as_str) == wanted && wanted.is_some() {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// The entries of a marketplace as the panes show them.
pub fn listing(plugins: &[Value]) -> Result<Vec<Value>, Thrown> {
    plugins
        .iter()
        .map(|p| {
            if p.is_null() {
                return Err(Thrown);
            }
            let mut out = Map::new();
            if let Some(name) = p.get("name") {
                out.insert("name".into(), name.clone());
            }
            for key in ["displayName", "description"] {
                if let Some(v) = p.get(key).filter(|v| json::truthy(Some(v))) {
                    out.insert(key.into(), v.clone());
                }
            }
            Ok(Value::Object(out))
        })
        .collect()
}

/// `cloneInto`: a fresh folder under the temporary one, kept in `tmps`.
pub fn clone_into(
    ctx: &Ctx,
    url: &str,
    branch: Option<&str>,
    tmps: &mut Vec<TempDir>,
) -> Result<Option<PathBuf>, Thrown> {
    let tmp = git::temp_dir(ctx, "marvin-plug-").map_err(|_| Thrown)?;
    let path = tmp.path().to_path_buf();
    tmps.push(tmp);
    let cloned = git::clone(ctx, url, branch, &show(&path));
    Ok(cloned.is_ok().then_some(path))
}

static CATALOG_REF: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_][A-Za-z0-9._+@/-]*$"));
static OWNER_REPO: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[A-Za-z0-9_-][A-Za-z0-9_.-]*/[A-Za-z0-9_-][A-Za-z0-9_.-]*$"));

/// A path or `file://` URL: something on this machine.
pub fn is_local_url(url: &str) -> bool {
    let u = js::trim(url);
    u.starts_with('/') || u.starts_with("file://")
}

/// Where a marketplace entry's plugin lives, or why not. The entry is somebody
/// else's: URL, ref and path are checked, and only a catalog that is itself on
/// this machine (`allow_local`) may name a repository on this machine.
pub fn resolve_plugin_dir(
    ctx: &Ctx,
    repo_root: &Path,
    entry: &Value,
    tmps: &mut Vec<TempDir>,
    allow_local: bool,
) -> Result<Result<PathBuf, String>, Thrown> {
    let name = crate::js_string(entry.get("name"));
    let unsupported = Err(format!(
        "plugin '{name}' uses an unsupported source type (supported: relative path, github, url, git-subdir)."
    ));
    let leaves = Err(format!("plugin '{name}' points outside its repository."));
    let inside = |base: &Path, sub: &str| {
        let dir = njoin(base, &[sub]);
        if safety::stays_inside(base, &dir) {
            Ok(dir)
        } else {
            leaves.clone()
        }
    };
    let source = entry.get("source");
    if let Some(Value::String(path)) = source {
        return Ok(if path.starts_with("./") {
            inside(repo_root, path)
        } else {
            Err(format!("plugin '{name}' has an unsupported string source."))
        });
    }
    let Some(source) = source.filter(|s| s.is_object()) else {
        return Ok(unsupported);
    };
    let text = |k: &str| source.get(k).and_then(Value::as_str);
    let branch = text("ref").filter(|r| !r.is_empty());
    let refused = Ok(Err(format!(
        "plugin '{name}' names a source that is not allowed."
    )));
    if branch.is_some_and(|r| !CATALOG_REF.is_match(r) || r.contains("..")) {
        return refused;
    }
    let allowed = |url: &str| parse_git_url(url).is_some() && (allow_local || !is_local_url(url));
    let (url, sub) = match (text("source"), text("repo"), text("url"), text("path")) {
        (Some("github"), Some(repo), _, _) => {
            if !OWNER_REPO.is_match(repo) {
                return refused;
            }
            (format!("https://github.com/{repo}.git"), None)
        }
        (Some("url"), _, Some(url), _) => {
            if !allowed(url) {
                return refused;
            }
            (url.to_string(), None)
        }
        (Some("git-subdir"), _, Some(url), Some(path)) => {
            if !allowed(url) {
                return refused;
            }
            (url.to_string(), Some(path))
        }
        _ => return Ok(unsupported),
    };
    Ok(match clone_into(ctx, &url, branch, tmps)? {
        Some(dir) => sub.map_or_else(|| Ok(dir.clone()), |s| inside(&dir, s)),
        None => Err(format!("clone of plugin '{name}' failed.")),
    })
}

/// `join(homedir(), ".claude", "skills")` or the project's folder.
pub fn target_dir(ctx: &Ctx, project: bool, work_dir: Option<&Path>) -> Option<PathBuf> {
    if project {
        work_dir.map(skills::project_dir)
    } else {
        Some(skills::user_global_dir(ctx))
    }
}

pub fn scope_name(project: bool) -> &'static str {
    if project {
        "project-local"
    } else {
        "user-global"
    }
}

struct Origin<'a> {
    source: Source,
    root: &'a Path,
}

fn install(
    candidates: &[&Found],
    target: &Path,
    project: bool,
    work_dir: Option<&Path>,
    origin: &Origin,
) -> Result<Vec<Value>, Failure> {
    let project_dir = work_dir.filter(|_| project);
    // All or none: every name and folder is checked before the first copy.
    let mut planned = Vec::new();
    for found in candidates {
        let name = Value::from(found.name.as_str());
        let dest = safety::destination(target, &[("skill name", &name)], project_dir)?;
        safety::check_package(&found.dir)?;
        planned.push((*found, dest));
    }
    fs::create_dir_all(target)?;
    let now = js::now_iso();
    let mut installed = Vec::new();
    for (found, dest) in planned {
        let previous = provenance::read_skill(&dest);
        safety::swap_in(target, &found.dir, &dest, |copy| {
            let mut source = origin.source.clone();
            source.insert("skillName".into(), found.name.clone().into());
            let path = relative(origin.root, &found.dir);
            if !path.is_empty() {
                source.insert("sourcePath".into(), path.into());
            }
            let hash = provenance::hash_tree(copy).map_err(|_| Failure::Failed(None))?;
            provenance::write_skill(
                copy,
                &provenance::build_record(source, hash, &now, previous.as_ref()),
            );
            Ok(())
        })?
        .commit()?;
        installed.push(json!({
            "name": found.name,
            "scope": scope_name(project),
            "path": show(&dest.join("SKILL.md")),
        }));
    }
    Ok(installed)
}

pub struct Add<'a> {
    pub url: &'a str,
    pub project: bool,
    pub work_dir: Option<&'a Path>,
    pub only: Option<Vec<&'a str>>,
    pub plugin: Option<&'a str>,
}

/// `addSkillFromGit`: the result object; `Err` where the original throws.
pub fn add(ctx: &Ctx, input: &Add) -> Result<Value, Thrown> {
    let refused = |error: String| Ok(json!({ "ok": false, "error": error }));
    let Some(parsed) = parse_git_url(input.url) else {
        return refused("Not a recognised Git URL.".into());
    };
    let Some(target) = target_dir(ctx, input.project, input.work_dir) else {
        return refused("project-local scope requires a workDir.".into());
    };
    let mut tmps = vec![git::temp_dir(ctx, "marvin-skill-").map_err(|_| Thrown)?];
    // Past this point the original answers a throw with its message.
    Ok(add_from(ctx, input, &parsed, &target, &mut tmps)
        .unwrap_or_else(|Thrown| json!({ "ok": false, "error": Failure::Failed(None).message() })))
}

fn add_from(
    ctx: &Ctx,
    input: &Add,
    parsed: &GitUrl,
    target: &Path,
    tmps: &mut Vec<TempDir>,
) -> Result<Value, Thrown> {
    let refused = |error: String| Ok(json!({ "ok": false, "error": error }));
    let tmp = tmps[0].path().to_path_buf();
    if let Err(message) = git::clone(
        ctx,
        &parsed.clone_url,
        parsed.branch.as_deref(),
        &show(&tmp),
    ) {
        return refused(format!(
            "git clone failed: {}",
            git::short_message(&message)
        ));
    }
    let root = parsed
        .subpath
        .as_deref()
        .map_or_else(|| tmp.clone(), |s| njoin(&tmp, &[s]));
    if !safety::stays_inside(&tmp, &root) {
        let subpath = parsed.subpath.as_deref().unwrap_or("undefined");
        return refused(format!("path '{subpath}' points outside the repository."));
    }
    if !root.exists() {
        let subpath = parsed.subpath.as_deref().unwrap_or("undefined");
        return refused(format!("path '{subpath}' not found in the repository."));
    }
    let only = input.only.as_ref().filter(|o| !o.is_empty());
    let wanted = |found: &&Found| only.is_none_or(|o| o.contains(&found.name.as_str()));
    let done = |result: Result<Vec<Value>, Failure>| match result {
        Ok(installed) => Ok(json!({ "ok": true, "installed": installed })),
        Err(failure) => refused(failure.message()),
    };
    let mut source = Source::new();
    source.insert("url".into(), input.url.into());
    if let Some((name, plugins)) = read_marketplace(&root) {
        let Some(plugin) = input.plugin.filter(|p| !p.is_empty()) else {
            let listed = listing(&plugins)?;
            return Ok(json!({ "ok": true, "marketplace": { "name": name, "plugins": listed } }));
        };
        let Some(entry) = find_entry(&plugins, Some(plugin))? else {
            return refused(format!("plugin '{plugin}' is not in this marketplace."));
        };
        let dir = match resolve_plugin_dir(ctx, &root, entry, tmps, is_local_url(input.url))? {
            Ok(dir) => dir,
            Err(error) => return refused(error),
        };
        if !dir.exists() {
            return refused(format!(
                "plugin '{plugin}' directory not found in the marketplace."
            ));
        }
        let found = discover(&dir);
        if found.is_empty() {
            return refused(format!(
                "plugin '{plugin}' has no SKILL.md skills (it may provide commands/agents/MCP only)."
            ));
        }
        let chosen: Vec<&Found> = found.iter().filter(wanted).collect();
        source.insert("plugin".into(), plugin.into());
        let origin = Origin { source, root: &dir };
        return done(install(
            &chosen,
            target,
            input.project,
            input.work_dir,
            &origin,
        ));
    }
    let found = discover(&root);
    if found.is_empty() {
        return refused("No SKILL.md found in that repository / path.".into());
    }
    let chosen: Vec<&Found> = found.iter().filter(wanted).collect();
    if only.is_some() {
        if chosen.is_empty() {
            return refused("None of the selected skills were found in the repo.".into());
        }
    } else if found.len() > 1 {
        let available: Vec<Value> = found
            .iter()
            .map(|c| json!({ "name": c.name, "description": c.description }))
            .collect();
        return Ok(json!({ "ok": true, "available": available }));
    }
    let origin = Origin {
        source,
        root: &root,
    };
    done(install(
        &chosen,
        target,
        input.project,
        input.work_dir,
        &origin,
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstalledRef {
    pub name: String,
    pub dir: PathBuf,
    pub provenance: Option<provenance::Record>,
}

/// `listInstalledSkillRefs`.
pub fn list_refs(ctx: &Ctx, project: bool, work_dir: Option<&Path>) -> Vec<InstalledRef> {
    let Some(target) = target_dir(ctx, project, work_dir) else {
        return Vec::new();
    };
    let mut out: Vec<InstalledRef> = skills::list_dir(&target)
        .into_iter()
        .filter(|entry| !entry.starts_with('.'))
        .filter_map(|entry| {
            let dir = target.join(&entry);
            let skill_md = dir.join("SKILL.md");
            if !skill_md.exists() {
                return None;
            }
            let name = skills::read_skill_md(&skill_md)
                .and_then(|text| frontmatter::parse(&text).name)
                .unwrap_or(entry);
            Some(InstalledRef {
                name,
                provenance: provenance::read_skill(&dir),
                dir,
            })
        })
        .collect();
    out.sort_by(|a, b| js::locale_compare(&a.name, &b.name));
    out
}

pub struct Update<'a> {
    pub name: &'a str,
    pub project: bool,
    pub work_dir: Option<&'a Path>,
    pub url: Option<&'a str>,
    pub check_only: bool,
}

/// `updateSkill`: one outcome row.
pub fn update(ctx: &Ctx, input: &Update) -> Result<Value, Thrown> {
    let scope = scope_name(input.project);
    let name = input.name;
    // What the original catches comes back as this row.
    Ok(update_one(ctx, input).unwrap_or_else(|Thrown| {
        let error = Failure::Failed(None).message();
        json!({ "name": name, "scope": scope, "status": "error", "error": error })
    }))
}

fn update_one(ctx: &Ctx, input: &Update) -> Result<Value, Thrown> {
    let scope = scope_name(input.project);
    let name = input.name;
    let fail = |error: String| {
        Ok(json!({ "name": name, "scope": scope, "status": "error", "error": error }))
    };
    let Some(target) = target_dir(ctx, input.project, input.work_dir) else {
        return fail("project-local scope requires a workDir.".into());
    };
    let refs = list_refs(ctx, input.project, input.work_dir);
    let want = sanitize_name(name);
    let found = refs
        .iter()
        .find(|r| r.name == name)
        .or_else(|| refs.iter().find(|r| sanitize_name(&r.name) == want))
        .or_else(|| refs.iter().find(|r| basename(&r.dir) == want));
    let Some(installed) = found else {
        return fail(format!("'{name}' is not installed in {scope}."));
    };
    let recorded = installed.provenance.as_ref().map(|p| &p.source);
    let explicit = input.url.map(js::trim).filter(|u| !u.is_empty());
    let source: Option<Source> = match explicit {
        Some(url) => {
            let skill_name = recorded
                .and_then(|s| field(s, "skillName"))
                .unwrap_or(&installed.name);
            let mut source = Source::new();
            source.insert("url".into(), url.into());
            source.insert("skillName".into(), skill_name.into());
            Some(source)
        }
        None => recorded.cloned(),
    };
    let url = source
        .as_ref()
        .and_then(|s| field(s, "url"))
        .filter(|u| !u.is_empty());
    let (Some(source), Some(url)) = (&source, url) else {
        return fail(
            "no recorded source — supply the Git URL once to enable updates for this skill.".into(),
        );
    };
    let mut tmps = Vec::new();
    let Some(parsed) = parse_git_url(url) else {
        return fail("Not a recognised Git URL.".into());
    };
    let branch = parsed.branch.as_deref();
    let Some(tmp) = clone_into(ctx, &parsed.clone_url, branch, &mut tmps)? else {
        return fail("git clone failed.".into());
    };
    let root = parsed
        .subpath
        .as_deref()
        .map_or_else(|| tmp.clone(), |s| njoin(&tmp, &[s]));
    if !safety::stays_inside(&tmp, &root) {
        let subpath = parsed.subpath.as_deref().unwrap_or("undefined");
        return fail(format!("path '{subpath}' points outside the repository."));
    }
    if !root.exists() {
        let subpath = parsed.subpath.as_deref().unwrap_or("undefined");
        return fail(format!("path '{subpath}' not found in the repository."));
    }
    let mut discovery_root = root.clone();
    if let Some(plugin) = field(source, "plugin").filter(|p| !p.is_empty())
        && let Some((_, plugins)) = read_marketplace(&root)
    {
        let Some(entry) = find_entry(&plugins, Some(plugin))? else {
            return fail(format!(
                "plugin '{plugin}' is no longer in that marketplace."
            ));
        };
        match resolve_plugin_dir(ctx, &root, entry, &mut tmps, is_local_url(url))? {
            Ok(dir) if dir.exists() => discovery_root = dir,
            Ok(_) => return fail("could not resolve the plugin.".into()),
            Err(error) => return fail(error),
        }
    }
    let candidates = discover(&discovery_root);
    if candidates.is_empty() {
        return fail("no SKILL.md found at that source any more.".into());
    }
    let skill_name = field(source, "skillName");
    let source_path = field(source, "sourcePath").filter(|p| !p.is_empty());
    let wanted = skill_name.unwrap_or(&installed.name);
    let by_path = source_path.and_then(|p| {
        candidates
            .iter()
            .find(|c| relative(&discovery_root, &c.dir) == p)
    });
    let only_one = skill_name.is_none_or(str::is_empty) && source_path.is_none();
    let picked = by_path
        .or_else(|| candidates.iter().find(|c| c.name == wanted))
        .or_else(|| {
            let want = sanitize_name(wanted);
            candidates.iter().find(|c| sanitize_name(&c.name) == want)
        })
        .or_else(|| {
            candidates
                .first()
                .filter(|_| only_one && candidates.len() == 1)
        });
    let Some(picked) = picked else {
        let names: Vec<&str> = candidates.iter().map(|c| c.name.as_str()).collect();
        return fail(format!(
            "'{wanted}' is no longer in that repository (found: {}).",
            names.join(", ")
        ));
    };
    // Before hashing, which follows links.
    if let Err(failure) = safety::check_package(&picked.dir) {
        return fail(failure.message());
    }
    let hash = provenance::hash_tree(&picked.dir).map_err(|_| Thrown)?;
    let known = installed
        .provenance
        .as_ref()
        .map(|p| p.content_hash.as_str());
    let outcome = |name: &str, status: &str| json!({ "name": name, "scope": scope, "status": status, "url": url });
    if known.is_some_and(|k| !k.is_empty() && k == hash) {
        return Ok(outcome(&installed.name, "up-to-date"));
    }
    if input.check_only {
        return Ok(outcome(&installed.name, "update-available"));
    }
    let now = js::now_iso();
    let replace = || -> Result<(), Failure> {
        let wanted = Value::from(picked.name.as_str());
        let project = input.work_dir.filter(|_| input.project);
        let dest = safety::destination(&target, &[("skill name", &wanted)], project)?;
        safety::swap_in(&target, &picked.dir, &dest, |copy| {
            let mut next = source.clone();
            next.insert("skillName".into(), picked.name.clone().into());
            let path = relative(&discovery_root, &picked.dir);
            if !path.is_empty() {
                next.insert("sourcePath".into(), path.into());
            }
            let record = provenance::build_record(next, hash, &now, installed.provenance.as_ref());
            provenance::write_skill(copy, &record);
            Ok(())
        })?
        .commit()?;
        if dest != installed.dir {
            safety::remove_installed(&target, &installed.dir)?;
        }
        Ok(())
    };
    if let Err(failure) = replace() {
        return fail(failure.message());
    }
    let mut row = outcome(&picked.name, "updated");
    if let Some(map) = row.as_object_mut() {
        map.insert("lastUpdated".into(), now.into());
    }
    Ok(row)
}

/// `updateAllSkills`.
pub fn update_all(
    ctx: &Ctx,
    project: bool,
    work_dir: Option<&Path>,
    check_only: bool,
) -> Result<Value, Thrown> {
    if target_dir(ctx, project, work_dir).is_none() {
        let error = "project-local scope requires a workDir.";
        return Ok(json!({ "ok": false, "error": error, "results": [] }));
    }
    let mut results = Vec::new();
    for installed in list_refs(ctx, project, work_dir) {
        let source = installed.provenance.as_ref().map(|p| &p.source);
        if !provenance::is_actionable(source) {
            continue;
        }
        results.push(update(
            ctx,
            &Update {
                name: &installed.name,
                project,
                work_dir,
                url: None,
                check_only,
            },
        )?);
    }
    Ok(json!({ "ok": true, "results": results }))
}
