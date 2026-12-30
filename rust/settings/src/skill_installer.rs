//! `skill-installer.ts`: add and update skills from a git repository.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use regex::Regex;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

use crate::frontmatter::{self, re};
use crate::provenance::{self, Source};
use crate::safety::{self, Failure};
use crate::{Ctx, git, library, njoin, read_json, relative, show, skills};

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

/// A fresh folder under the temporary one, kept in `tmps`.
pub fn clone_into(
    ctx: &Ctx,
    url: &str,
    want: git::Want,
    tmps: &mut Vec<TempDir>,
) -> Result<Option<(PathBuf, String)>, Thrown> {
    let tmp = git::temp_dir(ctx, "marvin-plug-").map_err(|_| Thrown)?;
    let path = tmp.path().to_path_buf();
    tmps.push(tmp);
    let got = git::fetch(ctx, url, want, &path);
    Ok(got.ok().map(|got| (path, got.commit)))
}

static CATALOG_REF: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_][A-Za-z0-9._+@/-]*$"));
static OWNER_REPO: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[A-Za-z0-9_-][A-Za-z0-9_.-]*/[A-Za-z0-9_-][A-Za-z0-9_.-]*$"));

/// A path or `file://` URL: something on this machine.
pub fn is_local_url(url: &str) -> bool {
    let u = js::trim(url);
    u.starts_with('/') || u.starts_with("file://")
}

/// Where a marketplace entry says its plugin is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// A folder of the marketplace itself.
    Inside(String),
    Repository {
        url: String,
        reference: Option<String>,
        /// The entry names one commit: that one and no other.
        commit: Option<String>,
        folder: Option<String>,
    },
}

/// The entry is somebody else's: URL, ref, commit and path are checked, and
/// only a catalog that is itself on this machine (`allow_local`) may name a
/// repository on this machine.
pub fn place_of(entry: &Value, allow_local: bool) -> Result<Place, String> {
    let name = crate::js_string(entry.get("name"));
    let unsupported = Err(format!(
        "plugin '{name}' uses an unsupported source type (supported: relative path, github, url, git-subdir)."
    ));
    let source = entry.get("source");
    if let Some(Value::String(path)) = source {
        return if path.starts_with("./") {
            Ok(Place::Inside(path.clone()))
        } else {
            Err(format!("plugin '{name}' has an unsupported string source."))
        };
    }
    let Some(source) = source.filter(|s| s.is_object()) else {
        return unsupported;
    };
    let text = |k: &str| source.get(k).and_then(Value::as_str);
    let reference = text("ref").filter(|r| !r.is_empty());
    let commit = text("sha").filter(|c| !c.is_empty());
    let refused = Err(format!(
        "plugin '{name}' names a source that is not allowed."
    ));
    if reference.is_some_and(|r| !CATALOG_REF.is_match(r) || r.contains(".."))
        || commit.is_some_and(|c| !git::is_commit(c))
    {
        return refused;
    }
    let allowed = |url: &str| parse_git_url(url).is_some() && (allow_local || !is_local_url(url));
    let (url, folder) = match (text("source"), text("repo"), text("url"), text("path")) {
        (Some("github"), Some(repo), _, _) => {
            if !OWNER_REPO.is_match(repo) {
                return refused;
            }
            (format!("https://github.com/{repo}.git"), None)
        }
        (Some("url"), _, Some(url), _) if allowed(url) => (url.to_string(), None),
        (Some("git-subdir"), _, Some(url), Some(path)) if allowed(url) => {
            (url.to_string(), Some(path.to_string()))
        }
        (Some("url"), _, Some(_), _) | (Some("git-subdir"), _, Some(_), Some(_)) => {
            return refused;
        }
        _ => return unsupported,
    };
    Ok(Place::Repository {
        url,
        reference: reference.map(str::to_string),
        commit: commit.map(str::to_string),
        folder,
    })
}

/// `sub` of `base`, reached by real folders only.
pub fn folder_inside(base: &Path, sub: &str) -> Option<PathBuf> {
    let dir = njoin(base, &[sub]);
    safety::stays_inside(base, &dir).then_some(dir)
}

/// The folder of a marketplace entry's plugin, fetched if it is elsewhere,
/// and the commit it then has; or why not.
pub fn resolve_plugin_dir(
    ctx: &Ctx,
    repo_root: &Path,
    entry: &Value,
    tmps: &mut Vec<TempDir>,
    allow_local: bool,
) -> Result<Result<(PathBuf, Option<String>), String>, Thrown> {
    let name = crate::js_string(entry.get("name"));
    let leaves = || format!("plugin '{name}' points outside its repository.");
    let (url, reference, commit, folder) = match place_of(entry, allow_local) {
        Err(error) => return Ok(Err(error)),
        Ok(Place::Inside(path)) => {
            let dir = folder_inside(repo_root, &path);
            return Ok(dir.map(|d| (d, None)).ok_or_else(leaves));
        }
        Ok(Place::Repository {
            url,
            reference,
            commit,
            folder,
        }) => (url, reference, commit, folder),
    };
    let want = git::Want {
        reference: reference.as_deref(),
        commit: commit.as_deref(),
        named: false,
    };
    Ok(match clone_into(ctx, &url, want, tmps)? {
        Some((dir, commit)) => match folder {
            Some(sub) => folder_inside(&dir, &sub).ok_or_else(leaves),
            None => Ok(dir),
        }
        .map(|dir| (dir, Some(commit))),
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
    commit: String,
}

/// Nothing of the user's is replaced by an install: a new version comes as an
/// update, which shows it first and keeps the one before.
fn refuse_existing(taken: &[(&str, &Path)]) -> Result<(), Failure> {
    let there: Vec<_> = taken.iter().filter(|(_, d)| is_there(d)).collect();
    if there.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = there.iter().map(|(n, _)| format!("“{n}”")).collect();
    let folders: Vec<String> = there.iter().map(|(_, d)| show(d)).collect();
    let (names, folders) = (names.join(", "), folders.join(", "));
    Err(Failure::Exists(if there.len() == 1 {
        format!(
            "Nothing was installed: {names} is already there. For a newer version, update it in the Skills pane. To install it anew, delete its folder first: {folders}"
        )
    } else {
        format!(
            "Nothing was installed: {names} are already there. For newer versions, update them in the Skills pane. To install them anew, delete their folders first: {folders}"
        )
    }))
}

fn is_there(dest: &Path) -> bool {
    fs::symlink_metadata(dest).is_ok()
}

fn install(
    ctx: &Ctx,
    candidates: &[&Found],
    target: &Path,
    project: bool,
    work_dir: Option<&Path>,
    origin: &Origin,
) -> Result<Vec<Value>, Failure> {
    let project_dir = work_dir.filter(|_| project);
    // A swap that was cut off may have to bring its folder back first.
    let _one = library::settled(ctx, project_dir).map_err(|no| Failure::Refused(no.message))?;
    // All or none: every name and folder is checked before the first copy.
    let mut planned: Vec<(&Found, PathBuf)> = Vec::new();
    for found in candidates {
        let name = Value::from(found.name.as_str());
        let dest = safety::destination(target, &[("skill name", &name)], project_dir)?;
        safety::check_package(&found.dir)?;
        // Of two with one name the later one is installed.
        planned.retain(|(_, d)| *d != dest);
        planned.push((*found, dest));
    }
    let taken: Vec<_> = planned.iter().map(|(f, d)| (&*f.name, &**d)).collect();
    refuse_existing(&taken)?;
    fs::create_dir_all(target)?;
    let now = js::now_iso();
    let mut installed = Vec::new();
    for (found, dest) in planned {
        safety::swap_in(target, &found.dir, &dest, |copy| {
            refuse_existing(&[(&*found.name, &*dest)])?;
            let mut source = origin.source.clone();
            source.insert("skillName".into(), found.name.clone().into());
            let path = relative(origin.root, &found.dir);
            if !path.is_empty() {
                source.insert("sourcePath".into(), path.into());
            }
            let hash = provenance::hash_tree(copy).map_err(|_| Failure::Failed(None))?;
            let mut record = provenance::build_record(source, hash, &now, None);
            record.commit = Some(origin.commit.clone());
            provenance::write_skill(copy, &record);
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
    let want = git::Want {
        reference: parsed.branch.as_deref(),
        ..git::Want::default()
    };
    let got = match git::fetch(ctx, &parsed.clone_url, want, &tmp) {
        Ok(got) => got,
        Err(message) => {
            return refused(format!(
                "git clone failed: {}",
                git::short_message(&message)
            ));
        }
    };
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
        Err(failure @ Failure::Exists(_)) => {
            Ok(json!({ "ok": false, "error": failure.message(), "code": "exists" }))
        }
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
        let local = is_local_url(input.url);
        let (dir, commit) = match resolve_plugin_dir(ctx, &root, entry, tmps, local)? {
            Ok(found) => found,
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
        let origin = Origin {
            source,
            root: &dir,
            commit: commit.unwrap_or(got.commit),
        };
        return done(install(
            ctx,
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
        commit: got.commit,
    };
    done(install(
        ctx,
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
