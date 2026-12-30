//! From a recorded source to the content it has now, and the sources other
//! files on this Mac prove for what has no record.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::json;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::items::{Item, Kind, cache_root, split_key};
use super::store::{self, Proposal, Step, Version};
use super::tree;
use crate::provenance::{self, Source, field};
use crate::skill_installer::{
    Found as Skill, Place, discover, find_entry, folder_inside, is_local_url, parse_git_url,
    place_of, read_marketplace, sanitize_name,
};
use crate::{Ctx, git, njoin, read_json, relative, safety};

/// Why there is no new content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody answered. Nothing is wrong with the item.
    Offline,
    /// The address answers, and what was recorded is not there any more.
    Gone(String),
    /// It is there and MARVIN does not take it.
    Refused(String),
}

impl Trouble {
    pub fn state(&self) -> &'static str {
        match self {
            Trouble::Offline => "offline",
            Trouble::Gone(_) => "gone",
            Trouble::Refused(_) => "refused",
        }
    }

    pub fn reason(&self) -> String {
        match self {
            Trouble::Offline => "The source did not answer.".into(),
            Trouble::Gone(why) | Trouble::Refused(why) => why.clone(),
        }
    }
}

/// git's own words are not shown: they can hold the whole address.
fn trouble(message: &str) -> Trouble {
    let said = message.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if any(&["too large"]) {
        return Trouble::Refused("The repository is too large.".into());
    }
    if any(&["there is no '", "not our ref", "couldn't find remote ref"]) {
        return Trouble::Gone("The recorded branch, tag or commit is not there any more.".into());
    }
    if any(&["enoent", "eacces"]) {
        return Trouble::Refused("git is not installed.".into());
    }
    if any(&[
        "could not resolve",
        "couldn't connect",
        "could not connect",
        "failed to connect",
        "timed out",
        "etimedout",
        "network is",
        "no route to host",
        "connection re",
        "connection closed",
        "ssl",
        "tls",
        "error: 5",
    ]) {
        return Trouble::Offline;
    }
    Trouble::Gone("The repository is not there any more, or it needs a sign-in.".into())
}

/// The content a source has now.
#[derive(Debug, Clone)]
pub struct Newest {
    pub dir: PathBuf,
    pub to: Version,
    pub trail: Vec<Step>,
    /// The record's source, with the place it was found at.
    pub source: Source,
}

struct Tree {
    dir: PathBuf,
    commit: String,
    date: String,
}

/// A fetched repository: its folder, and the commit with its date.
type Fetched = (PathBuf, String, String);

/// One check: every address is asked once and fetched once, however many
/// items come from it.
pub struct Run<'a> {
    pub ctx: Ctx<'a>,
    work: PathBuf,
    folders: Vec<TempDir>,
    heads: HashMap<(String, Option<String>), Result<String, Trouble>>,
    trees: HashMap<(String, String), Result<Fetched, Trouble>>,
    /// Hosts that did not answer are not waited for again.
    silent: HashSet<String>,
    /// Whether any address answered.
    pub answered: bool,
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
    rest.split(['/', ':'])
        .next()
        .unwrap_or_default()
        .to_string()
}

impl<'a> Run<'a> {
    pub fn new(ctx: &Ctx<'a>) -> Result<Self, String> {
        let work = store::dir(ctx).join("work");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        Ok(Run {
            ctx: *ctx,
            work,
            folders: Vec::new(),
            heads: HashMap::new(),
            trees: HashMap::new(),
            silent: HashSet::new(),
            answered: false,
        })
    }

    fn note<T>(&mut self, url: &str, asked: &Result<T, Trouble>) {
        match asked {
            Err(Trouble::Offline) => {
                self.silent.insert(host_of(url));
            }
            _ => self.answered = true,
        }
    }

    /// The commit an address has now under a branch, a tag or its default.
    pub fn head(&mut self, url: &str, reference: Option<&str>) -> Result<String, Trouble> {
        let key = (url.to_string(), reference.map(str::to_string));
        if let Some(known) = self.heads.get(&key) {
            return known.clone();
        }
        if self.silent.contains(&host_of(url)) {
            return Err(Trouble::Offline);
        }
        let asked = git::head(&self.ctx, url, reference)
            .map(|(commit, _)| commit)
            .map_err(|e| trouble(&e));
        self.note(url, &asked);
        self.heads.insert(key, asked.clone());
        asked
    }

    fn tree(
        &mut self,
        url: &str,
        reference: Option<&str>,
        commit: Option<&str>,
    ) -> Result<Tree, Trouble> {
        let pinned = commit.is_some();
        let commit = match commit {
            Some(commit) => commit.to_string(),
            None => self.head(url, reference)?,
        };
        let key = (url.to_string(), commit.clone());
        if !self.trees.contains_key(&key) {
            if self.silent.contains(&host_of(url)) {
                return Err(Trouble::Offline);
            }
            let folder = tempfile::Builder::new()
                .prefix("fetch-")
                .tempdir_in(&self.work)
                .map_err(|_| Trouble::Refused("There is no room to fetch it.".into()))?;
            let into = folder.path().to_path_buf();
            self.folders.push(folder);
            // A commit that was looked up by name may be fetched by that name.
            let want = git::Want {
                reference,
                commit: Some(&commit),
                named: !pinned,
            };
            let got = git::fetch(&self.ctx, url, want, &into);
            let got = got
                .map(|got| (into, got.commit, got.date))
                .map_err(|e| trouble(&e));
            self.note(url, &got);
            self.trees.insert(key.clone(), got);
        }
        match &self.trees[&key] {
            Ok((dir, commit, date)) => Ok(Tree {
                dir: dir.clone(),
                commit: commit.clone(),
                date: date.clone(),
            }),
            Err(trouble) => Err(trouble.clone()),
        }
    }

    /// Whether every address on the way still has what it had.
    pub fn unmoved(&mut self, trail: &[Step]) -> Result<bool, Trouble> {
        if trail.is_empty() || trail.iter().any(|s| s.commit.is_empty()) {
            return Ok(false);
        }
        for step in trail.iter().filter(|s| !s.pinned) {
            if self.head(&step.url, step.reference.as_deref())? != step.commit {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The folder a marketplace's catalogue is read from, and whether it is on
    /// this Mac.
    fn market(
        &mut self,
        name: &str,
        trail: &mut Vec<Step>,
    ) -> Result<(PathBuf, bool, Option<Tree>), Trouble> {
        let known = known_markets(&self.ctx);
        let Some(entry) = known.get(name) else {
            return Err(Trouble::Gone(format!(
                "The marketplace '{name}' is not registered any more."
            )));
        };
        let text = |k: &str| entry["source"].get(k).and_then(Value::as_str);
        let here = entry
            .get("installLocation")
            .and_then(Value::as_str)
            .map(|p| self.ctx.cwd.join(p));
        let url = match (text("source"), text("repo"), text("url")) {
            (Some("directory"), ..) => {
                let dir = text("path").map(|p| self.ctx.cwd.join(p)).or(here);
                let dir = dir.filter(|d| d.is_dir());
                trail.push(Step::default());
                return dir
                    .map(|d| (d, true, None))
                    .ok_or_else(|| Trouble::Gone("The marketplace's folder is gone.".into()));
            }
            (Some("github"), Some(repo), _) => Some(format!("https://github.com/{repo}")),
            (Some("git"), _, Some(url)) => Some(url.to_string()),
            _ => None,
        };
        let parsed = url.as_deref().and_then(parse_git_url);
        let reference = text("ref").filter(|r| !r.is_empty());
        if let Some(parsed) = parsed {
            let tree = self.step(&parsed.clone_url, reference, None, trail)?;
            if read_marketplace(&tree.dir).is_some() {
                return Ok((tree.dir.clone(), false, Some(tree)));
            }
            trail.clear();
        }
        // The catalogue Claude Code keeps, where its address gives none.
        trail.push(Step::default());
        here.filter(|d| d.is_dir())
            .map(|d| (d, false, None))
            .ok_or_else(|| Trouble::Gone("The marketplace has no catalogue here.".into()))
    }

    fn step(
        &mut self,
        url: &str,
        reference: Option<&str>,
        commit: Option<&str>,
        trail: &mut Vec<Step>,
    ) -> Result<Tree, Trouble> {
        let tree = self.tree(url, reference, commit)?;
        trail.push(Step {
            url: url.to_string(),
            reference: reference.map(str::to_string),
            commit: tree.commit.clone(),
            pinned: commit.is_some(),
        });
        Ok(tree)
    }

    /// The content an item's source has now, in a folder of this run.
    pub fn newest(&mut self, item: &Item, source: &Source) -> Result<Newest, Trouble> {
        let mut trail = Vec::new();
        let url = field(source, "url").filter(|u| !u.is_empty());
        let market = field(source, "marketplace").filter(|m| !m.is_empty());
        let plugin = field(source, "plugin").filter(|p| !p.is_empty());
        let (mut root, local, mut tree) = match (url, market) {
            (Some(url), _) => {
                let Some(parsed) = parse_git_url(url) else {
                    return Err(Trouble::Refused(
                        "The recorded source is not a Git address.".into(),
                    ));
                };
                let branch = parsed.branch.as_deref();
                let tree = self.step(&parsed.clone_url, branch, None, &mut trail)?;
                let root = match parsed.subpath.as_deref() {
                    None => tree.dir.clone(),
                    Some(sub) => folder_inside(&tree.dir, sub)
                        .filter(|d| d.is_dir())
                        .ok_or_else(|| {
                            Trouble::Gone(format!("The folder '{sub}' is not there any more."))
                        })?,
                };
                (root, is_local_url(url), Some(tree))
            }
            (None, Some(market)) => self.market(market, &mut trail)?,
            _ => return Err(Trouble::Refused("There is no recorded source.".into())),
        };
        let mut version = None;
        let wanted = plugin.or_else(|| (item.kind == Kind::Plugin).then_some(item.name.as_str()));
        if let (Some(wanted), Some((_, entries))) = (wanted, read_marketplace(&root)) {
            let gone = || {
                Trouble::Gone(format!(
                    "The plugin '{wanted}' is not in that marketplace any more."
                ))
            };
            let entry = find_entry(&entries, Some(wanted))
                .ok()
                .flatten()
                .ok_or_else(gone)?;
            version = entry
                .get("version")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            root = match place_of(entry, local).map_err(Trouble::Refused)? {
                Place::Inside(path) => folder_inside(&root, &path),
                Place::Repository {
                    url,
                    reference,
                    commit,
                    folder,
                } => {
                    let own =
                        self.step(&url, reference.as_deref(), commit.as_deref(), &mut trail)?;
                    let dir = own.dir.clone();
                    tree = Some(own);
                    match folder {
                        Some(sub) => folder_inside(&dir, &sub),
                        None => Some(dir),
                    }
                }
            }
            .ok_or_else(|| Trouble::Refused("The plugin points outside its repository.".into()))?;
            if !root.is_dir() {
                return Err(gone());
            }
        }
        let mut to = Version {
            version: None,
            commit: tree.as_ref().map(|t| t.commit.clone()),
            date: tree.as_ref().map(|t| t.date.clone()),
        };
        let mut source = source.clone();
        let dir = if item.kind == Kind::Plugin {
            let manifest = |dir: &Path| njoin(dir, &[".claude-plugin", "plugin.json"]).exists();
            if manifest(&item.dir) && !manifest(&root) {
                return Err(Trouble::Gone(
                    "There is no plugin at the source any more.".into(),
                ));
            }
            // The rule Claude Code names the folder by.
            let short = to.commit.as_ref().map(|c| c.chars().take(12).collect());
            to.version = Item::manifest_version(&root).or(version).or(short);
            root
        } else {
            let found = pick(&root, &source, &item.name)?;
            source.insert("skillName".into(), found.name.clone().into());
            let path = relative(&root, &found.dir);
            if path.is_empty() {
                source.shift_remove("sourcePath");
            } else {
                source.insert("sourcePath".into(), path.into());
            }
            found.dir
        };
        safety::check_package(&dir).map_err(|f| Trouble::Refused(f.message()))?;
        Ok(Newest {
            dir,
            to,
            trail,
            source,
        })
    }
}

/// The recorded skill in what the source has now: by its place, then by its
/// name; the only skill there only when nothing was recorded about which.
fn pick(root: &Path, source: &Source, installed: &str) -> Result<Skill, Trouble> {
    let place = field(source, "sourcePath").filter(|p| !p.is_empty());
    let name = field(source, "skillName").filter(|n| !n.is_empty());
    if let Some(dir) = place.and_then(|p| folder_inside(root, p))
        && let Some(found) = discover(&dir).into_iter().find(|f| f.dir == dir)
    {
        return Ok(found);
    }
    let mut all = Vec::new();
    deep(root, DEEP, &mut all);
    let wanted = name.unwrap_or(installed);
    let at = all
        .iter()
        .position(|c| c.name == wanted)
        .or_else(|| {
            let wanted = sanitize_name(wanted);
            all.iter().position(|c| sanitize_name(&c.name) == wanted)
        })
        // An address that is one skill itself has no place to record.
        .or_else(|| {
            let only = place.is_none() && all.len() == 1;
            (only && (name.is_none() || all[0].dir == root)).then_some(0)
        });
    match at {
        Some(at) => Ok(all.swap_remove(at)),
        None => Err(Trouble::Gone(format!(
            "The skill '{wanted}' is not in that repository any more."
        ))),
    }
}

fn known_markets(ctx: &Ctx) -> serde_json::Map<String, Value> {
    let path = njoin(ctx.home, &[".claude", "plugins", "known_marketplaces.json"]);
    match read_json(&path) {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

fn source(pairs: &[(&str, &str)]) -> Source {
    let filled = pairs.iter().filter(|(_, v)| !v.is_empty());
    filled.map(|(k, v)| (k.to_string(), json!(v))).collect()
}

/// A plugin's key names its marketplace, and the catalogue there names it.
fn of_plugin(ctx: &Ctx, item: &Item) -> Option<Proposal> {
    let (name, market) = split_key(item.plugin_key());
    let known = known_markets(ctx);
    let entry = known.get(market)?;
    let here = ctx.cwd.join(entry.get("installLocation")?.as_str()?);
    let (_, entries) = read_marketplace(&here)?;
    find_entry(&entries, Some(name)).ok()??;
    Some(Proposal {
        from: "marketplace".into(),
        source: source(&[("marketplace", market), ("plugin", name)]),
        same: false,
    })
}

/// The lock file other programs that install skills write.
fn of_lock_file(ctx: &Ctx, folder: &str) -> Option<Proposal> {
    let lock = read_json(&njoin(ctx.home, &[".agents", ".skill-lock.json"]))?;
    let entry = lock.get("skills")?.get(folder)?;
    let text = |k: &str| entry.get(k).and_then(Value::as_str);
    let url = text("sourceUrl").filter(|u| parse_git_url(u).is_some() && !is_local_url(u))?;
    let path = text("skillPath").unwrap_or_default();
    let path = path.strip_suffix("SKILL.md").unwrap_or(path);
    let path = path.trim_matches('/');
    if path.split('/').any(|p| p == "..") {
        return None;
    }
    Some(Proposal {
        from: "lock-file".into(),
        source: source(&[("url", url), ("skillName", folder), ("sourcePath", path)]),
        same: false,
    })
}

/// The remote a skill folder that is a repository was cloned from. Read as
/// text: git is not started in a folder that could configure it.
fn of_git(item: &Item) -> Option<Proposal> {
    let config = item.dir.join(".git/config");
    if fs::metadata(&config).ok()?.len() > 1 << 20 {
        return None;
    }
    let config = marvin_base::fsx::read_text(&config).ok()?;
    let mut origin = false;
    let url = config.lines().map(str::trim).find_map(|line| {
        if line.starts_with('[') {
            origin = line == "[remote \"origin\"]";
        }
        let (key, value) = line.split_once('=')?;
        (origin && key.trim() == "url").then(|| value.trim().to_string())
    })?;
    if parse_git_url(&url).is_none() || is_local_url(&url) {
        return None;
    }
    Some(Proposal {
        from: "git".into(),
        source: source(&[("url", &url), ("skillName", &item.name)]),
        same: false,
    })
}

/// The skills inside installed plugins whose origin is known, by content.
pub fn plugin_skills(ctx: &Ctx, items: &[Item]) -> HashMap<String, Source> {
    let mut out = HashMap::new();
    for item in items.iter().filter(|i| i.kind == Kind::Plugin) {
        let recorded = item.record.as_ref().map(|r| r.source.clone());
        let Some(from) = recorded
            .filter(|s| provenance::is_actionable(Some(s)))
            .or_else(|| of_plugin(ctx, item).map(|p| p.source))
        else {
            continue;
        };
        if !safety::stays_inside(&cache_root(ctx), &item.dir) {
            continue;
        }
        for skill in discover(&item.dir) {
            let Ok(tree) = tree::read(&skill.dir) else {
                continue;
            };
            let mut from = from.clone();
            from.insert("skillName".into(), skill.name.clone().into());
            from.insert("sourcePath".into(), relative(&item.dir, &skill.dir).into());
            out.insert(tree::digest(&tree::without_noise(&tree)), from);
        }
    }
    out
}

/// What proves where an item without a record came from.
pub fn proposal(ctx: &Ctx, item: &Item, in_plugins: &HashMap<String, Source>) -> Option<Proposal> {
    if item.kind == Kind::Plugin {
        return of_plugin(ctx, item);
    }
    let folder = item.dir.file_name()?.to_string_lossy().into_owned();
    let own = (item.kind == Kind::Skill).then(|| of_lock_file(ctx, &folder));
    own.flatten().or_else(|| of_git(item)).or_else(|| {
        let tree = tree::read(&item.dir).ok()?;
        let same = in_plugins.get(&tree::digest(&tree::without_noise(&tree)))?;
        Some(Proposal {
            from: "plugin".into(),
            source: same.clone(),
            same: true,
        })
    })
}

/// How deep a repository is searched for a skill that has moved.
const DEEP: usize = 6;

fn deep(dir: &Path, left: usize, out: &mut Vec<Skill>) {
    if dir.join("SKILL.md").exists() {
        out.extend(discover(dir).into_iter().filter(|f| f.dir == *dir));
        return;
    }
    if left == 0 || out.len() > 5_000 {
        return;
    }
    for name in marvin_base::fsx::read_dir_names(dir).unwrap_or_default() {
        let child = dir.join(&name);
        if name != ".git" && !safety::is_link(&child) && child.is_dir() {
            deep(&child, left - 1, out);
        }
    }
}

/// The items without a source that a repository has, by content or by name.
pub fn compare(
    run: &mut Run,
    url: &str,
    items: &[&Item],
) -> Result<Vec<(String, Proposal)>, Trouble> {
    let Some(parsed) = parse_git_url(url) else {
        return Err(Trouble::Refused("That is not a Git address.".into()));
    };
    let mut trail = Vec::new();
    let branch = parsed.branch.as_deref();
    let tree = run.step(&parsed.clone_url, branch, None, &mut trail)?;
    let root = match parsed.subpath.as_deref() {
        None => tree.dir,
        Some(sub) => folder_inside(&tree.dir, sub)
            .filter(|d| d.is_dir())
            .ok_or_else(|| Trouble::Gone(format!("There is no folder '{sub}' there.")))?,
    };
    let mut skills = Vec::new();
    deep(&root, DEEP, &mut skills);
    let digest = |dir: &Path| {
        let tree = tree::read(dir).ok()?;
        Some(tree::digest(&tree::without_noise(&tree)))
    };
    let known: Vec<(Skill, Option<String>)> = skills
        .into_iter()
        .map(|s| {
            let sum = digest(&s.dir);
            (s, sum)
        })
        .collect();
    let mut out = Vec::new();
    for item in items.iter().filter(|i| i.kind != Kind::Plugin) {
        let own = digest(&item.dir);
        let same = known.iter().find(|(_, d)| d.is_some() && *d == own);
        let named = || {
            let mut by_name = known
                .iter()
                .filter(|(s, _)| sanitize_name(&s.name) == sanitize_name(&item.name));
            by_name.next().filter(|_| by_name.next().is_none())
        };
        let Some((skill, _)) = same.or_else(named) else {
            continue;
        };
        out.push((
            item.key.clone(),
            Proposal {
                from: "repository".into(),
                source: source(&[
                    ("url", url),
                    ("skillName", &skill.name),
                    ("sourcePath", &relative(&root, &skill.dir)),
                ]),
                same: same.is_some(),
            },
        ));
    }
    Ok(out)
}

/// A source in one line, for a person.
pub fn label(source: &Source) -> String {
    let text = |k: &str| field(source, k).unwrap_or_default().to_string();
    if json::truthy(source.get("url")) {
        text("url")
    } else {
        format!(
            "{} in the marketplace {}",
            text("plugin"),
            text("marketplace")
        )
    }
}

/// Fetched trees a cut-off left behind.
pub fn sweep(ctx: &Ctx) {
    let work = store::dir(ctx).join("work");
    let old = |path: &Path| {
        let changed = fs::symlink_metadata(path).and_then(|m| m.modified());
        changed.is_ok_and(|at| at.elapsed().is_ok_and(|d| d.as_secs() > 86_400))
    };
    for name in marvin_base::fsx::read_dir_names(&work).unwrap_or_default() {
        let path = work.join(name);
        if old(&path) && !safety::is_link(&path) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}
