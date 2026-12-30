//! `plugin-installer.ts`: install and update plugins from git or from a
//! registered marketplace. Clone and copy only.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{js, json};
use regex::Regex;
use serde_json::{Map, Value, json};
use tempfile::TempDir;

use crate::frontmatter::re;
use crate::provenance::{self, Source};
use crate::safety::{self, Failure};
use crate::skill_installer::{self, Thrown, find_entry, parse_git_url, read_marketplace, slug};
use crate::{Ctx, entries, git, njoin, plugin_loader, read_json, registry, show};

fn plugins_root(ctx: &Ctx) -> PathBuf {
    njoin(ctx.home, &[".claude", "plugins"])
}

/// `upsertInstalledPlugin`: entries of other scopes stay, ours goes last.
pub fn upsert_installed(file: &Value, key: &str, entry: Value) -> Value {
    let mut next = file.as_object().cloned().unwrap_or_default();
    let version = next.get("version").filter(|v| !v.is_null()).cloned();
    let mut plugins = next.get("plugins").map_or_else(Map::new, json::spread);
    let scope = entry.get("scope").cloned();
    let mut list: Vec<Value> = registry::entries_of(plugins.get(key))
        .into_iter()
        .filter(|e| e.get("scope") != scope.as_ref())
        .cloned()
        .collect();
    list.push(entry);
    plugins.insert(key.into(), list.into());
    next.insert("version".into(), version.unwrap_or_else(|| 2.into()));
    next.insert("plugins".into(), plugins.into());
    next.into()
}

fn register(ctx: &Ctx, key: &str, install: &str, version: &str) -> Result<(), Failure> {
    let now = js::now_iso();
    let entry = json!({
        "scope": "user",
        "installPath": install,
        "version": version,
        "installedAt": now,
        "lastUpdated": now,
    });
    registry::change(ctx, |file| {
        let entries = file.get("plugins").and_then(|p| p.get(key));
        let done = registry::entries_of(entries).contains(&&entry);
        Ok((!done).then(|| upsert_installed(file, key, entry.clone())))
    })
    .map_err(Failure::Refused)
}

/// `(name, version)` of a plugin's manifest, `plugin` / `unknown` without one.
fn manifest_of(dir: &Path) -> (String, String) {
    let manifest = read_json(&njoin(dir, &[".claude-plugin", "plugin.json"]));
    let at = |key: &str| manifest.as_ref().and_then(|m| m.get(key));
    let name = at("name").and_then(Value::as_str).unwrap_or("plugin");
    let version = match at("version") {
        Some(v @ Value::Number(_)) => crate::js_string(Some(v)),
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => "unknown".into(),
    };
    (name.to_string(), version)
}

/// A market name from a clone URL: no leading dot or dash.
fn sanitize(segment: &str) -> String {
    let slugged = slug(segment, "");
    let out = slugged.trim_start_matches(['-', '.']);
    if out.is_empty() { "local" } else { out }.to_string()
}

struct Installing<'a> {
    dir: &'a Path,
    market: &'a str,
    /// The entry's or the manifest's own value, checked where it is used.
    plugin: &'a Value,
    source: Source,
    commit: Option<String>,
}

/// The result object of one install; a failure carries its message.
fn install_resolved(ctx: &Ctx, what: Installing) -> Result<Value, Failure> {
    let plugin = crate::js_string(Some(what.plugin));
    if !njoin(what.dir, &[".claude-plugin", "plugin.json"]).exists() {
        let error = format!("'{plugin}' has no .claude-plugin/plugin.json — not a valid plugin.");
        return Ok(json!({ "ok": false, "error": error }));
    }
    let (name, version) = manifest_of(what.dir);
    let cache = njoin(&plugins_root(ctx), &["cache"]);
    let (market, wanted) = (Value::from(what.market), Value::from(version.as_str()));
    let dest = safety::destination(
        &cache,
        &[
            ("marketplace name", &market),
            ("plugin name", what.plugin),
            ("plugin version", &wanted),
        ],
        None,
    )?;
    let key = format!("{plugin}@{}", what.market);
    // A registry that cannot be read stops the install before anything changes.
    registry::read(ctx).map_err(Failure::Refused)?;
    let previous = installed_path_of(ctx, &key);
    let swapped = safety::swap_in(&cache, what.dir, &dest, |_| Ok(()))?;
    if let Err(failure) = register(ctx, &key, &show(&dest), &version) {
        swapped.rollback()?;
        return Err(failure);
    }
    swapped.commit()?;
    let mut source = what.source;
    if source.get("plugin").is_none_or(Value::is_null) {
        source.insert("plugin".into(), plugin.as_str().into());
    }
    let hash = provenance::hash_tree(&dest).map_err(|_| Failure::Failed(None))?;
    let before = provenance::read_plugin(ctx, &key);
    let mut record = provenance::build_record(source, hash, &js::now_iso(), before.as_ref());
    record.commit = what.commit.clone();
    provenance::write_plugin(ctx, &key, &record);
    if let Some(previous) = previous.filter(|p| *p != show(&dest)) {
        prune_cached(ctx, &previous);
    }
    Ok(json!({
        "ok": true,
        "installed": { "name": name, "key": key, "installPath": show(&dest), "version": version },
    }))
}

fn failed(failure: &Failure) -> Value {
    json!({ "ok": false, "error": failure.message() })
}

/// What the original catches comes back as the result object.
fn caught(result: Result<Value, Thrown>) -> Value {
    result.unwrap_or_else(|Thrown| failed(&Failure::Failed(None)))
}

fn installed_path_of(ctx: &Ctx, key: &str) -> Option<String> {
    let plugins = registry::plugins(ctx);
    let list = registry::entries_of(plugins.get(key));
    let path = |e: &&Value| json::truthy(e.get("installPath"));
    let entry = list
        .iter()
        .find(|e| e.get("scope").and_then(Value::as_str) == Some("user") && path(e))
        .or_else(|| list.iter().find(|e| path(e)))?;
    entry.get("installPath")?.as_str().map(str::to_string)
}

/// Exactly `<market>/<plugin>/<version>` under the cache.
pub fn is_prunable_cache_path(cache_root: &Path, path: &Path) -> bool {
    let rel = crate::relative(cache_root, path);
    !rel.is_empty()
        && !rel.starts_with("..")
        && rel.split(['/', '\\']).filter(|p| !p.is_empty()).count() == 3
}

fn prune_cached(ctx: &Ctx, path: &str) {
    let path = ctx.cwd.join(path);
    let cache = plugins_root(ctx).join("cache");
    if is_prunable_cache_path(&cache, &path) {
        let _ = safety::remove_installed(&cache, &path);
    }
}

static OWNER_REPO: LazyLock<Regex> = LazyLock::new(|| re(r"([^/:]+)/([^/]+?)(?:\.git)?/?$"));

pub fn derive_market_name(clone_url: &str) -> String {
    match OWNER_REPO.captures(clone_url) {
        Some(m) => sanitize(&format!(
            "{}-{}",
            m.get(1).map_or("", |g| g.as_str()),
            m.get(2).map_or("", |g| g.as_str())
        )),
        None => "local".into(),
    }
}

/// `installPluginFromGit`.
pub fn install_from_git(ctx: &Ctx, url: &str, plugin: Option<&str>) -> Result<Value, Thrown> {
    let refused = |error: String| Ok(json!({ "ok": false, "error": error }));
    let Some(parsed) = parse_git_url(url) else {
        return refused("Not a recognised Git URL.".into());
    };
    let tmp = match git::temp_dir(ctx, "marvin-fullplug-") {
        Ok(tmp) => tmp,
        Err(e) => return Ok(failed(&e.into())),
    };
    let mut tmps = vec![tmp];
    Ok(caught(install_clone(ctx, url, plugin, &parsed, &mut tmps)))
}

fn install_clone(
    ctx: &Ctx,
    url: &str,
    plugin: Option<&str>,
    parsed: &skill_installer::GitUrl,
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
    let subpath = parsed.subpath.as_deref();
    let root = subpath.map_or_else(|| tmp.clone(), |s| njoin(&tmp, &[s]));
    if !safety::stays_inside(&tmp, &root) {
        let subpath = subpath.unwrap_or("undefined");
        return refused(format!("path '{subpath}' points outside the repository."));
    }
    if !root.exists() {
        let subpath = subpath.unwrap_or("undefined");
        return refused(format!("path '{subpath}' not found in the repository."));
    }
    let mut source = Source::new();
    source.insert("url".into(), url.into());
    if let Some((market, plugins)) = read_marketplace(&root) {
        let Some(wanted) = plugin.filter(|p| !p.is_empty()) else {
            let listed = skill_installer::listing(&plugins)?;
            return Ok(json!({ "ok": true, "marketplace": { "name": market, "plugins": listed } }));
        };
        let Some(entry) = find_entry(&plugins, Some(wanted))? else {
            return refused(format!("plugin '{wanted}' is not in this marketplace."));
        };
        let local = skill_installer::is_local_url(url);
        let found = skill_installer::resolve_plugin_dir(ctx, &root, entry, tmps, local)?;
        let (dir, commit) = match found {
            Ok(found) if found.0.exists() => found,
            Ok(_) => return refused("could not resolve the plugin.".into()),
            Err(error) => return refused(error),
        };
        source.insert("plugin".into(), wanted.into());
        let done = install_resolved(
            ctx,
            Installing {
                dir: &dir,
                market: &market,
                plugin: &wanted.into(),
                source,
                commit: Some(commit.unwrap_or(got.commit)),
            },
        );
        return Ok(done.unwrap_or_else(|f| failed(&f)));
    }
    if njoin(&root, &[".claude-plugin", "plugin.json"]).exists() {
        let (name, _) = manifest_of(&root);
        let market = derive_market_name(&parsed.clone_url);
        let done = install_resolved(
            ctx,
            Installing {
                dir: &root,
                market: &market,
                plugin: &name.into(),
                source,
                commit: Some(got.commit),
            },
        );
        return Ok(done.unwrap_or_else(|f| failed(&f)));
    }
    refused(
        "No marketplace.json and no root .claude-plugin/plugin.json — that URL isn't a plugin or a plugin marketplace."
            .into(),
    )
}

/// `(name, install location)` of the registered marketplaces.
pub fn known_marketplaces(ctx: &Ctx) -> Vec<(String, PathBuf)> {
    let Some(Value::Object(map)) = read_json(&plugins_root(ctx).join("known_marketplaces.json"))
    else {
        return Vec::new();
    };
    entries(&map)
        .into_iter()
        .filter_map(|(name, v)| {
            let location = ctx.cwd.join(v.get("installLocation")?.as_str()?);
            if v.get("installLocation").and_then(Value::as_str) == Some("") {
                return None;
            }
            location.exists().then(|| (name.clone(), location))
        })
        .collect()
}

/// `buildCatalog`: installed by bare name.
pub fn build_catalog(
    markets: &[(String, Vec<Value>)],
    installed_keys: &[String],
) -> Result<Vec<Value>, Thrown> {
    let installed: HashSet<&str> = installed_keys
        .iter()
        .filter_map(|k| k.split('@').next())
        .filter(|n| !n.is_empty())
        .collect();
    let mut out: Vec<(String, Value)> = Vec::new();
    for (market, plugins) in markets {
        for p in plugins {
            if p.is_null() {
                return Err(Thrown);
            }
            let name = p.get("name").and_then(Value::as_str);
            let mut row = Map::new();
            row.insert("marketplace".into(), market.clone().into());
            if let Some(name) = p.get("name") {
                row.insert("name".into(), name.clone());
            }
            for key in ["displayName", "description", "category"] {
                if let Some(v) = p.get(key).filter(|v| json::truthy(Some(v))) {
                    row.insert(key.into(), v.clone());
                }
            }
            if let Some(author) = plugin_loader::author_name(p.get("author")) {
                row.insert("author".into(), author.into());
            }
            row.insert(
                "installed".into(),
                name.is_some_and(|n| installed.contains(n)).into(),
            );
            out.push((name.unwrap_or_default().to_string(), Value::Object(row)));
        }
    }
    // `a.name.localeCompare` of a missing name throws once two rows are compared.
    if out.len() > 1
        && out
            .iter()
            .any(|(_, row)| !row.get("name").is_some_and(Value::is_string))
    {
        return Err(Thrown);
    }
    out.sort_by(|a, b| js::locale_compare(&a.0, &b.0));
    Ok(out.into_iter().map(|(_, row)| row).collect())
}

/// `listMarketplaceCatalog`.
pub fn catalog(ctx: &Ctx) -> Result<Vec<Value>, Thrown> {
    let markets: Vec<(String, Vec<Value>)> = known_marketplaces(ctx)
        .into_iter()
        .filter_map(|(name, location)| Some((name, read_marketplace(&location)?.1)))
        .collect();
    let keys: Vec<String> = registry::plugins(ctx).keys().cloned().collect();
    build_catalog(&markets, &keys)
}

/// `installFromKnownMarketplace`.
pub fn install_from_marketplace(ctx: &Ctx, market: &str, plugin: &str) -> Result<Value, Thrown> {
    let refused = |error: String| Ok(json!({ "ok": false, "error": error }));
    let known = known_marketplaces(ctx);
    let Some((_, location)) = known.iter().find(|(name, _)| name == market) else {
        return refused(format!(
            "marketplace '{market}' is not in known_marketplaces.json."
        ));
    };
    let Some((_, plugins)) = read_marketplace(location) else {
        return refused(format!("marketplace '{market}' has no readable catalog."));
    };
    let Some(entry) = find_entry(&plugins, Some(plugin))? else {
        return refused(format!("plugin '{plugin}' is not in that marketplace."));
    };
    let mut tmps = Vec::new();
    let mut resolve_and_install = || -> Result<Value, Thrown> {
        let found = skill_installer::resolve_plugin_dir(ctx, location, entry, &mut tmps, false)?;
        let (dir, commit) = match found {
            Ok(found) if found.0.exists() => found,
            Ok(_) => return refused("could not resolve the plugin.".into()),
            Err(error) => return refused(error),
        };
        let mut source = Source::new();
        source.insert("marketplace".into(), market.into());
        source.insert("plugin".into(), plugin.into());
        let done = install_resolved(
            ctx,
            Installing {
                dir: &dir,
                market,
                plugin: &plugin.into(),
                source,
                commit,
            },
        );
        Ok(done.unwrap_or_else(|f| failed(&f)))
    };
    Ok(caught(resolve_and_install()))
}
