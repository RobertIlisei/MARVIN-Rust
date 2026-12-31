//! One version in the place of another, in one step, with the way back.
//!
//! The order is what makes a cut-off harmless: the version before is copied
//! away, the swap is noted, the new one is made beside the installed one and
//! checked, the two folders change places, the registry names the new one, the
//! rest is cleared away, the note goes. [`recover`] reads the note: a new
//! version that is in place is finished, anything else is dropped.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::js;
use serde_json::{Map, Value, json};

use super::No;
use super::items::{self, Item, Kind, split_key};
use super::store::{self, Baseline, Entries, Found, Kept, Pending, Row, Version};
use super::tree;
use crate::provenance::{self, Record};
use crate::{Ctx, copy, registry, safety, show, skills};

/// How many versions before the installed one are kept.
const KEEP: usize = 2;

/// Called after each step; a test cuts off there.
pub type Step<'a> = &'a dyn Fn(&'static str);

static ONE: Mutex<()> = Mutex::new(());

/// Swaps, recoveries and changes of sources, one at a time.
pub fn hold() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What takes the place of the installed version.
pub struct New<'a> {
    pub from: &'a Path,
    /// The digest that was shown.
    pub tree: &'a str,
    pub version: Version,
    pub what: What,
}

pub enum What {
    /// A version from the source, with its new record.
    Fetched(Record, Box<Found>),
    /// A version that was here before.
    Before(Box<Kept>),
}

fn io(e: impl Into<safety::Failure>) -> No {
    No::failed(e.into().message())
}

fn root_of(ctx: &Ctx, item: &Item) -> PathBuf {
    match item.kind {
        Kind::Plugin => items::cache_root(ctx),
        Kind::Skill => skills::user_global_dir(ctx),
        Kind::ProjectSkill => item.dir.parent().unwrap_or(&item.dir).to_path_buf(),
    }
}

/// Where a plugin's version goes, by the rule Claude Code uses.
fn plugin_folder(ctx: &Ctx, item: &Item, version: &str) -> Result<PathBuf, No> {
    let (name, market) = split_key(item.plugin_key());
    let (name, market) = (Value::from(name), Value::from(market));
    let version = Value::from(version);
    let names = [
        ("marketplace name", &market),
        ("plugin name", &name),
        ("plugin version", &version),
    ];
    safety::destination(&items::cache_root(ctx), &names, None)
        .map_err(|f| No::refused("name", f.message()))
}

/// The registry's list for a key with `edit` applied to every entry that names
/// the folder of the installed version.
fn entries_after(list: &Value, folder: &Value, edit: &Map<String, Value>) -> Value {
    let each = |entry: &Value| {
        let mut entry = entry.clone();
        if entry.get("installPath") == Some(folder)
            && let Some(map) = entry.as_object_mut()
        {
            for (key, value) in edit {
                if value.is_null() {
                    map.shift_remove(key);
                } else {
                    map.insert(key.clone(), value.clone());
                }
            }
        }
        entry
    };
    list.as_array()
        .map(|l| l.iter().map(each).collect::<Vec<_>>())
        .into()
}

fn list_of(file: &Value, key: &str) -> Value {
    let plugins = file.get("plugins");
    plugins
        .and_then(|p| p.get(key))
        .cloned()
        .unwrap_or_default()
}

/// A copy of the installed version, taken before anything changes.
fn keep(ctx: &Ctx, item: &Item, row: &Row, installed: &str) -> Result<Kept, No> {
    let id = safety::unique();
    let to = store::kept_dir(ctx, &item.key).join(&id);
    let half = to.with_extension("partial");
    let parent = to.parent().unwrap_or(&to);
    fs::create_dir_all(parent).map_err(io)?;
    copy::cp_sync(&item.dir, &half).map_err(io)?;
    if tree::digest_of(&half).map_err(io)? != installed {
        let _ = fs::remove_dir_all(&half);
        return Err(No::moved(
            "The installed version is being changed by something else.",
        ));
    }
    fs::rename(&half, &to).map_err(io)?;
    Ok(Kept {
        id,
        at: js::now_iso(),
        tree: installed.to_string(),
        version: item.version(row),
        baseline: item.baseline(row).cloned(),
        entry: item.entry.clone(),
        record: item.record.as_ref().map(Record::to_json),
    })
}

/// Put `new` in the place of the installed version, whose digest is
/// `installed`. The caller holds [`hold`].
pub fn put(ctx: &Ctx, item: &Item, installed: &str, new: New, step: Step) -> Result<(), No> {
    let row = store::read(ctx).row(&item.key);
    let kept = keep(ctx, item, &row, installed)?;
    step("kept");
    let root = root_of(ctx, item);
    let mut version = new.version.clone();
    let dest = match (&new.what, item.kind) {
        (_, Kind::Skill | Kind::ProjectSkill) => item.dir.clone(),
        (What::Before(kept), _) => {
            let entry = kept.entry.as_ref().and_then(|e| e.get("installPath"));
            let path = entry.and_then(Value::as_str).unwrap_or_default();
            PathBuf::from(path)
        }
        (What::Fetched(..), _) => {
            let named = version.version.clone().unwrap_or_else(|| "unknown".into());
            version.version = Some(named.clone());
            plugin_folder(ctx, item, &named)?
        }
    };
    if !safety::within(&root, &dest) || dest == root {
        return Err(No::refused("name", "That version cannot be placed here."));
    }
    let parent = dest.parent().unwrap_or(&root).to_path_buf();
    fs::create_dir_all(&parent).map_err(io)?;
    let id = safety::unique();
    let fresh = parent.join(format!(".installing-{id}"));
    let aside = parent.join(format!(".replaced-{id}"));
    let begun = Pending {
        row: item.key.clone(),
        root,
        fresh,
        aside,
        dest,
        tree: new.tree.to_string(),
        plugin: None,
        done: row.clone(),
    };
    // Noted before the copy is made, so that no half of one stays behind.
    note(ctx, &begun)?;
    let placed =
        prepare(ctx, item, installed, new, version, kept, &begun, step).and_then(|pending| {
            note(ctx, &pending)?;
            step("noted");
            change_places(&pending.fresh, &pending.dest, &pending.aside, step).map_err(io)?;
            step("swapped");
            finish(ctx, &pending, step)
        });
    placed.or_else(|no| undo(ctx, &begun).and(Err(no)))
}

fn note(ctx: &Ctx, pending: &Pending) -> Result<(), No> {
    let pending = pending.clone();
    store::change(ctx, |state| state.pending = Some(pending)).map_err(No::failed)
}

/// The new copy beside the installed one, and what is true once it has taken
/// its place.
#[allow(clippy::too_many_arguments)]
fn prepare(
    ctx: &Ctx,
    item: &Item,
    installed: &str,
    new: New,
    version: Version,
    kept: Kept,
    begun: &Pending,
    step: Step,
) -> Result<Pending, No> {
    let Pending { fresh, dest, .. } = begun;
    let row = &begun.done;
    copy::cp_sync(new.from, fresh).map_err(io)?;
    let copied = tree::read(fresh).map_err(io)?;
    if tree::digest(&copied) != new.tree {
        return Err(No::moved("The fetched copy is not the one that was shown."));
    }
    step("copied");

    let now = js::now_iso();
    let plain = tree::digest(&tree::without_noise(&copied));
    let mut done = row.clone();
    let left = row.baseline.as_ref().map(|b| b.tree.clone());
    let left = left.unwrap_or_else(|| installed.to_string());
    let mut stamp = String::new();
    let (record, mut baseline) = match &new.what {
        What::Fetched(record, _) => {
            let mut record = record.clone();
            record.last_updated.clone_from(&now);
            if item.kind != Kind::Plugin {
                provenance::write_skill(fresh, &record);
            }
            stamp.clone_from(&now);
            let baseline = Baseline {
                stamp: String::new(),
                tree: new.tree.to_string(),
                plain: plain.clone(),
                version: version.clone(),
            };
            (Some(record.to_json()), Some(baseline))
        }
        What::Before(before) => {
            let updated = before.record.as_ref().and_then(|r| r.get("lastUpdated"));
            stamp = updated.and_then(Value::as_str).unwrap_or_default().into();
            (before.record.clone(), before.baseline.clone())
        }
    };
    let plugin = match item.kind {
        Kind::Plugin => {
            let file = registry::read(ctx).map_err(|e| No::refused("registry", e))?;
            let key = item.plugin_key();
            let before = list_of(&file, key);
            let folder = item.entry.as_ref().and_then(|e| e.get("installPath"));
            let folder = folder.cloned().unwrap_or_default();
            let mut edit = Map::new();
            if let What::Before(kept) = &new.what
                && let Some(Value::Object(entry)) = &kept.entry
            {
                edit.extend(entry.clone());
                edit.shift_remove("scope");
                edit.shift_remove("projectPath");
                edit.shift_remove("installedAt");
                if !entry.contains_key("gitCommitSha") {
                    edit.insert("gitCommitSha".into(), Value::Null);
                }
            } else {
                edit.insert("version".into(), json!(version.version));
                edit.insert("gitCommitSha".into(), json!(version.commit));
            }
            edit.insert("installPath".into(), show(dest).into());
            edit.insert("lastUpdated".into(), now.clone().into());
            stamp = format!("{} {now}", show(dest));
            Some(Entries {
                key: key.to_string(),
                after: entries_after(&before, &folder, &edit),
                before,
                record: record.clone(),
            })
        }
        _ => None,
    };
    if let Some(base) = &mut baseline {
        base.stamp.clone_from(&stamp);
    }
    let hash = record.as_ref().and_then(|r| r.get("contentHash"));
    let hash = hash.and_then(Value::as_str).filter(|h| !h.is_empty());
    let same = match (&baseline, hash) {
        (Some(base), _) => Some(base.plain == plain),
        (None, Some(hash)) => {
            let skip = tree::is_noise;
            Some(provenance::hash_tree_without(fresh, &skip).as_deref() == Ok(hash))
        }
        _ => None,
    };
    done.local = match same {
        Some(true) => "clean",
        Some(false) => "changed",
        None => "unknown",
    }
    .into();
    done.baseline = baseline;
    done.skip = None;
    done.auto_at.clear();
    done.proposal = None;
    done.kept.insert(0, kept);
    match new.what {
        What::Fetched(_, found) => {
            done.found = Some(Found {
                state: "current".into(),
                tree: new.tree.to_string(),
                to: version,
                base: new.tree.to_string(),
                stamp,
                at: now,
                ..*found
            });
        }
        What::Before(before) => {
            // The version that was left is not offered again by itself.
            done.found = row.found.clone().map(|found| Found {
                state: "update".into(),
                base: before.tree.clone(),
                stamp,
                trail: Vec::new(),
                ..found
            });
            let newest = done.found.as_ref().map(|f| f.tree.clone());
            done.skip = newest.filter(|t| !t.is_empty()).or(Some(left));
            done.kept.retain(|k| k.id != before.id);
        }
    }
    done.kept.truncate(KEEP);

    Ok(Pending {
        plugin,
        done,
        ..begun.clone()
    })
}

fn change_places(fresh: &Path, dest: &Path, aside: &Path, step: Step) -> std::io::Result<()> {
    if fs::symlink_metadata(dest).is_err() {
        return fs::rename(fresh, dest);
    }
    if safety::exchange(fresh, dest)? {
        return Ok(());
    }
    // A volume that cannot exchange: the note tells which folder is which.
    fs::rename(dest, aside)?;
    step("aside");
    fs::rename(fresh, dest)
}

/// Some entry of the registry names this folder.
fn is_named(ctx: &Ctx, folder: &Path) -> bool {
    let plugins = registry::plugins(ctx);
    let mut entries = plugins.values().flat_map(|l| registry::entries_of(Some(l)));
    let folder = marvin_base::paths::resolve(folder);
    entries.any(|e| {
        let path = e.get("installPath").and_then(Value::as_str);
        path.is_some_and(|p| marvin_base::paths::resolve(&ctx.cwd.join(p)) == folder)
    })
}

/// The new version is in place: the registry names it, the note goes, what
/// was replaced is cleared away. Safe to do twice.
fn finish(ctx: &Ctx, pending: &Pending, step: Step) -> Result<(), No> {
    if let Some(plugin) = &pending.plugin {
        registry::change(ctx, |file| {
            let now = list_of(file, &plugin.key);
            if now == plugin.after {
                return Ok(None);
            }
            if now != plugin.before {
                return Err("Another program changed this plugin at the same time.".into());
            }
            let mut next = file.clone();
            next["plugins"][&plugin.key] = plugin.after.clone();
            Ok(Some(next))
        })
        .map_err(|e| No::refused("registry", e))?;
        step("registered");
        if let Some(record) = plugin.record.as_ref().and_then(provenance::coerce) {
            provenance::write_plugin(ctx, &plugin.key, &record);
        }
    }
    let done = pending.done.clone();
    store::change(ctx, |state| {
        state.items.insert(pending.row.clone(), done);
    })
    .map_err(No::failed)?;
    step("finished");
    clear(ctx, pending);
    // Last, so that a cut-off before it does the rest again.
    let gone = store::change(ctx, |state| state.pending = None);
    gone.map_err(No::failed)
}

/// What a finished swap leaves over.
fn clear(ctx: &Ctx, pending: &Pending) {
    for path in [&pending.fresh, &pending.aside] {
        let _ = safety::remove_installed(&pending.root, path);
    }
    if let Some(plugin) = &pending.plugin {
        let entries = registry::entries_of(Some(&plugin.before));
        let folder = items::entry_of(&entries)
            .and_then(|e| e.get("installPath")?.as_str().map(|p| ctx.cwd.join(p)));
        if let Some(folder) = folder.filter(|f| *f != pending.dest) {
            orphan(ctx, &pending.root, &folder);
        }
    }
    let _ = fs::remove_dir_all(store::stage_dir(ctx, &pending.row));
    prune(ctx);
}

/// Back to the version before, as far as the swap had come.
fn undo(ctx: &Ctx, pending: &Pending) -> Result<(), No> {
    let there = |p: &Path| fs::symlink_metadata(p).is_ok();
    let Pending {
        root,
        fresh,
        aside,
        dest,
        ..
    } = pending;
    if there(aside) {
        if there(dest) {
            fs::rename(dest, fresh).map_err(io)?;
        }
        fs::rename(aside, dest).map_err(io)?;
    } else if tree::digest_of(dest).is_ok_and(|now| now == pending.tree) {
        if there(fresh) {
            safety::exchange(fresh, dest).map_err(io)?;
        } else if !is_named(ctx, dest) {
            safety::remove_installed(root, dest).map_err(io)?;
        }
    }
    let _ = safety::remove_installed(root, fresh);
    store::change(ctx, |state| state.pending = None).map_err(No::failed)?;
    prune(ctx);
    Ok(())
}

/// The registry without a plugin's entries for the installed folder, and what
/// MARVIN knew about it. The caller holds [`hold`].
pub fn unregister(ctx: &Ctx, item: &Item) -> Result<(), No> {
    let key = item.plugin_key();
    let folder = item.entry.as_ref().and_then(|e| e.get("installPath"));
    registry::change(ctx, |file| {
        let mut left = list_of(file, key);
        let Some(entries) = left.as_array_mut() else {
            return Ok(None);
        };
        let before = entries.len();
        entries.retain(|e| e.get("installPath") != folder);
        if entries.len() == before {
            return Ok(None);
        }
        let none = entries.is_empty();
        let mut next = file.clone();
        if none && let Some(plugins) = next["plugins"].as_object_mut() {
            plugins.shift_remove(key);
        } else {
            next["plugins"][key] = left;
        }
        Ok(Some(next))
    })
    .map_err(|e| No::refused("registry", e))?;
    provenance::remove_plugin(ctx, key);
    orphan(ctx, &items::cache_root(ctx), &item.dir);
    let _ = fs::remove_dir_all(store::stage_dir(ctx, &item.key));
    let _ = fs::remove_dir_all(store::kept_dir(ctx, &item.key));
    store::change(ctx, |state| state.items.remove(&item.key)).map_err(No::failed)?;
    Ok(())
}

/// Claude Code clears such a folder away once no session uses it.
fn orphan(ctx: &Ctx, root: &Path, folder: &Path) {
    if safety::within(root, folder) && folder.is_dir() && !is_named(ctx, folder) {
        let _ = fs::write(folder.join(".orphaned_at"), js::now_ms().to_string());
    }
}

/// Finish or drop what a cut-off left: a swap by its note, the copy of an
/// install by its name. The caller holds [`hold`].
pub fn recover(ctx: &Ctx, work_dir: Option<&Path>) -> Result<(), No> {
    match store::read(ctx).pending {
        None => prune(ctx),
        Some(pending) => {
            let placed = tree::digest_of(&pending.dest).is_ok_and(|now| now == pending.tree);
            if !(placed && finish(ctx, &pending, &|_| ()).is_ok()) {
                undo(ctx, &pending)?;
            }
        }
    }
    sweep(ctx, work_dir);
    Ok(())
}

/// A copy that no install works on any more. Another engine can share the
/// folder, so a young one may be in use.
const LEFT_OVER: Duration = Duration::from_secs(60 * 60);

fn is_left_over(name: &str, path: &Path) -> bool {
    let id = name.strip_prefix(".installing-");
    let changed = fs::symlink_metadata(path).and_then(|m| m.modified());
    id.is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        && changed.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT_OVER))
}

/// Clear away the unfinished copies of installs that were cut off. A folder
/// `.replaced-…` stays: it can hold the only copy of what was installed.
fn sweep(ctx: &Ctx, work_dir: Option<&Path>) {
    let names = |dir: &Path| marvin_base::fsx::read_dir_names(dir).unwrap_or_default();
    let folders = |dir: &Path| -> Vec<PathBuf> {
        let all = names(dir).into_iter().map(|name| dir.join(name));
        all.filter(|p| p.is_dir() && !safety::is_link(p)).collect()
    };
    let mut places: Vec<(PathBuf, PathBuf)> = [
        Some(skills::user_global_dir(ctx)),
        work_dir.and_then(items::own_skills),
    ]
    .into_iter()
    .flatten()
    .map(|dir| (dir.clone(), dir))
    .collect();
    let cache = items::cache_root(ctx);
    for market in folders(&cache) {
        let plugins = folders(&market).into_iter();
        places.extend(plugins.map(|plugin| (cache.clone(), plugin)));
    }
    for (root, place) in places {
        for name in names(&place) {
            let path = place.join(&name);
            if is_left_over(&name, &path) {
                let _ = safety::remove_installed(&root, &path);
            }
        }
    }
}

/// Kept versions their row does not name any more.
fn prune(ctx: &Ctx) {
    for (key, row) in store::read(ctx).items {
        let dir = store::kept_dir(ctx, &key);
        for name in marvin_base::fsx::read_dir_names(&dir).unwrap_or_default() {
            if !row.kept.iter().any(|k| k.id == name) {
                let _ = fs::remove_dir_all(dir.join(name));
            }
        }
        // Only an empty folder goes.
        let _ = fs::remove_dir(&dir);
    }
}
