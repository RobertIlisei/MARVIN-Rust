//! Keeping installed skills and plugins up to date (ADR-0154): where each came
//! from, whether something newer exists, what it would change, and the swap.
//!
//! Nothing here installs what was not shown, and nothing asks an address that
//! is not the recorded source of an installed item.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use marvin_base::js;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::provenance::{self, Source};
use crate::skill_installer::parse_git_url;
use crate::{Ctx, copy, safety};

pub mod items;
pub mod review;
pub mod source;
pub mod store;
pub mod swap;
pub mod tree;

use items::{Item, Kind};
use source::{Run, Trouble};
use store::{Baseline, Found, Kept, Proposal, Row, State, Step, Version};
use swap::{New, What};

/// Why something was not done. `code` is what the app acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct No {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl No {
    fn refused(code: &'static str, message: impl Into<String>) -> No {
        No {
            status: 409,
            code,
            message: message.into(),
        }
    }

    fn failed(message: impl Into<String>) -> No {
        No {
            status: 500,
            code: "failed",
            message: message.into(),
        }
    }

    /// What was shown is not what would be installed.
    fn moved(message: &str) -> No {
        No::refused("moved", message)
    }

    fn unknown(id: &str) -> No {
        No {
            status: 404,
            code: "unknown",
            message: format!("'{id}' is not installed."),
        }
    }
}

impl From<Trouble> for No {
    fn from(t: Trouble) -> No {
        No::refused(t.state(), t.reason())
    }
}

impl From<safety::Failure> for No {
    fn from(f: safety::Failure) -> No {
        No::failed(f.message())
    }
}

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;

/// Whether the quiet check should run now: a day after the last answer, and
/// after a try without one not before an hour has gone by.
pub fn is_due(ctx: &Ctx, now_ms: i64) -> bool {
    let state = store::read(ctx);
    let since = |iso: &str| js::date_parse(iso).map_or(i64::MAX, |at| now_ms.saturating_sub(at));
    let (checked, tried) = (since(&state.checked_at), since(&state.tried_at));
    // A clock that was set back must not stop the checks for good.
    state.looks() && !(0..DAY).contains(&checked) && !(0..HOUR).contains(&tried)
}

/// The data folders a check is running for.
static CHECKING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

struct Checking(PathBuf);

impl Checking {
    fn begin(ctx: &Ctx) -> Option<Checking> {
        let mut all = CHECKING.lock().unwrap_or_else(PoisonError::into_inner);
        let new = all
            .get_or_insert_with(HashSet::new)
            .insert(ctx.data_dir.to_path_buf());
        new.then(|| Checking(ctx.data_dir.to_path_buf()))
    }

    fn runs(ctx: &Ctx) -> bool {
        let all = CHECKING.lock().unwrap_or_else(PoisonError::into_inner);
        all.as_ref().is_some_and(|a| a.contains(ctx.data_dir))
    }
}

impl Drop for Checking {
    fn drop(&mut self) {
        let mut all = CHECKING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(all) = all.as_mut() {
            all.remove(&self.0);
        }
    }
}

fn source_of(item: &Item) -> Option<&Source> {
    let source = item.record.as_ref().map(|r| &r.source);
    source.filter(|s| provenance::is_actionable(Some(s)))
}

/// What the last check found, when it is about this install and this source.
fn found_for<'a>(item: &Item, row: &'a Row) -> Option<&'a Found> {
    let found = row.found.as_ref()?;
    (found.stamp == item.stamp() && Some(&found.source) == source_of(item)).then_some(found)
}

fn is_gone(found: &Found) -> bool {
    found.state == "gone"
}

fn state_of(item: &Item, row: &Row) -> &'static str {
    if item.left_alone.is_some() {
        return "linked";
    }
    if source_of(item).is_none() {
        return "yours";
    }
    if row.hold {
        return "held";
    }
    let Some(found) = found_for(item, row) else {
        return "unchecked";
    };
    match found.state.as_str() {
        "update" if row.skip.as_ref() == Some(&found.tree) => "skipped",
        "update" => "update",
        "current" => "current",
        "offline" => "offline",
        "gone" => "gone",
        _ => "refused",
    }
}

fn row_json(item: &Item, row: &Row) -> Value {
    let found = found_for(item, row);
    let source = source_of(item);
    let scope = match item.kind {
        Kind::ProjectSkill => "project-local",
        _ => "user-global",
    };
    let kind = if item.kind == Kind::Plugin {
        "plugin"
    } else {
        "skill"
    };
    let proposal = row.proposal.as_ref().filter(|_| source.is_none());
    json!({
        "id": item.id,
        "kind": kind,
        "scope": scope,
        "name": item.name,
        "folder": item.dir.file_name().map(|n| n.to_string_lossy()),
        "state": state_of(item, row),
        "reason": item.left_alone.map(str::to_string)
            .or_else(|| found.filter(|f| !row.hold || is_gone(f)).map(|f| f.reason.clone()))
            .filter(|r| !r.is_empty()),
        "quiet": found.is_some_and(|f| f.quiet),
        "source": source.map(|s| json!({ "label": source::label(s), "url": s.get("url") })),
        "proposal": proposal.filter(|_| item.left_alone.is_none()).map(|p| json!({
            "from": p.from, "label": source::label(&p.source), "same": p.same,
        })),
        "from": item.version(row),
        "to": found.filter(|f| f.state == "update").map(|f| &f.to),
        "tree": found.filter(|f| f.state == "update").map(|f| &f.tree),
        "attention": found.filter(|f| f.state == "update").map_or(&[][..], |f| &f.attention),
        "points": found.filter(|f| f.state == "update").map_or(&[][..], |f| &f.points),
        "files": found.map_or(0, |f| f.files),
        "local": if row.local.is_empty() { "unknown" } else { &row.local },
        "auto": row.auto,
        "autoAt": Some(&row.auto_at).filter(|at| !at.is_empty()),
        "hold": row.hold,
        "checkedAt": found.map(|f| f.at.clone()),
        "kept": row.kept.iter().map(|k| json!({
            "id": k.id, "at": k.at, "version": k.version,
        })).collect::<Vec<_>>(),
    })
}

/// One at a time from here on, and nothing is half done.
pub(crate) fn settled(ctx: &Ctx, work_dir: Option<&Path>) -> Result<MutexGuard<'static, ()>, No> {
    let one = swap::hold();
    swap::recover(ctx, work_dir)?;
    Ok(one)
}

/// Everything the panes and the count on the rail show. Asks nobody.
pub fn status(ctx: &Ctx, work_dir: Option<&Path>) -> Value {
    let state = store::read(ctx);
    let rows: Vec<Value> = items::all(ctx, work_dir)
        .iter()
        .map(|item| row_json(item, &state.row(&item.key)))
        .collect();
    let count = rows.iter().filter(|r| r["state"] == "update").count();
    let at = |iso: &str| (!iso.is_empty()).then(|| iso.to_string());
    json!({
        "look": state.looks(),
        "checkedAt": at(&state.checked_at),
        "triedAt": at(&state.tried_at),
        "checking": Checking::runs(ctx),
        "count": count,
        "items": rows,
    })
}

fn find(ctx: &Ctx, work_dir: Option<&Path>, id: &str) -> Result<Item, No> {
    let item = items::all(ctx, work_dir).into_iter().find(|i| i.id == id);
    let item = item.ok_or_else(|| No::unknown(id))?;
    match item.left_alone {
        Some(why) => Err(No::refused(
            "linked",
            format!("MARVIN leaves it alone: {why}."),
        )),
        None => Ok(item),
    }
}

fn values(points: &[review::Point]) -> Vec<Value> {
    points.iter().map(|p| json!(p)).collect()
}

/// What a check asks for one item, and what it then knows.
fn look_at(run: &mut Run, item: &Item, source: &Source, row: &Row) -> (Found, Option<Baseline>) {
    let blank = Found {
        at: js::now_iso(),
        stamp: item.stamp(),
        source: source.clone(),
        rules: review::RULES,
        ..Found::default()
    };
    let failed = |t: &Trouble, base: String| Found {
        state: t.state().into(),
        reason: t.reason(),
        base,
        ..blank.clone()
    };
    let installed = match tree::read(&item.dir) {
        Ok(tree) => tree,
        Err(e) => return (failed(&Trouble::Refused(e.message()), String::new()), None),
    };
    let base = tree::digest(&installed);
    let known = found_for(item, row)
        .filter(|f| f.base == base && matches!(f.state.as_str(), "update" | "current"))
        .cloned();
    let asked = match &known {
        Some(known) if known.rules == review::RULES => run.unmoved(&known.trail),
        _ => Ok(false),
    };
    let newest = match asked {
        Ok(true) => Err(None),
        Ok(false) => run.newest(item, source).map_err(Some),
        Err(t) => Err(Some(t)),
    };
    let newest = match (newest, known) {
        (Ok(newest), _) => newest,
        // Nothing moved: what was found still holds.
        (Err(None), Some(known)) => {
            let at = blank.at;
            let found = Found {
                at,
                quiet: false,
                reason: String::new(),
                ..known
            };
            return (found, None);
        }
        // Nobody answered: what was found before is shown on.
        (Err(Some(Trouble::Offline)), Some(known)) => {
            let found = Found {
                quiet: true,
                reason: Trouble::Offline.reason(),
                ..known
            };
            return (found, None);
        }
        (Err(t), _) => return (failed(&t.unwrap_or(Trouble::Offline), base), None),
    };
    let new = match tree::read(&newest.dir) {
        Ok(tree) => tree,
        Err(e) => return (failed(&Trouble::Refused(e.message()), base), None),
    };
    let sum = tree::digest(&new);
    let plain = tree::digest(&tree::without_noise(&new));
    let found = Found {
        tree: sum.clone(),
        to: newest.to.clone(),
        trail: newest.trail.clone(),
        base,
        ..blank
    };
    if plain == tree::digest(&tree::without_noise(&installed)) {
        // The same content: from now on a change made here can be told.
        let baseline = Baseline {
            stamp: item.stamp(),
            tree: sum,
            plain,
            version: newest.to,
        };
        let state = "current".to_string();
        return (Found { state, ..found }, Some(baseline));
    }
    let recorded = item.record.as_ref().map(|r| r.content_hash.as_str());
    let as_installed = item.baseline(row).is_some_and(|b| b.tree == sum)
        || recorded.is_some_and(|h| {
            !h.is_empty() && provenance::hash_tree(&newest.dir).as_deref() == Ok(h)
        });
    if as_installed {
        // Only the installed copy differs: the user changed it.
        let state = "current".to_string();
        return (Found { state, ..found }, None);
    }
    let points = review::points(&item.dir, &installed, &newest.dir, &new);
    let found = Found {
        state: "update".into(),
        files: review::changed(&installed, &new).len(),
        attention: review::kinds(&points),
        points: values(&points),
        ..found
    };
    (found, None)
}

/// Ask the recorded sources of the installed items for what they have now.
/// `ids` are the ones the user asks about; without them it is everything of
/// the user's, and of the project when a folder is given.
pub fn check(ctx: &Ctx, work_dir: Option<&Path>, ids: Option<&[&str]>) -> Result<(), No> {
    let Some(_checking) = Checking::begin(ctx) else {
        return Ok(());
    };
    {
        let _one = settled(ctx, work_dir)?;
        source::sweep(ctx);
    }
    let every = items::all(ctx, work_dir);
    let mut run = Run::new(ctx).map_err(No::failed)?;
    let mut in_plugins: Option<HashMap<String, Source>> = None;
    let mut asked = false;
    for item in &every {
        if item.left_alone.is_some() || ids.is_some_and(|ids| !ids.contains(&item.id.as_str())) {
            continue;
        }
        let before = store::read(ctx).row(&item.key);
        let Some(source) = source_of(item) else {
            let known = in_plugins.get_or_insert_with(|| source::plugin_skills(ctx, &every));
            let proposal = source::proposal(ctx, item, known);
            store::change_row(ctx, &item.key, |row| {
                row.found = None;
                // One the user asked for by naming a repository stays.
                let named = row
                    .proposal
                    .as_ref()
                    .is_some_and(|p| p.from == "repository");
                if proposal.is_some() || !named {
                    row.proposal = proposal;
                }
            })
            .map_err(No::failed)?;
            continue;
        };
        // The user said to stop asking a source that has it no more.
        if ids.is_none() && before.hold && found_for(item, &before).is_some_and(is_gone) {
            continue;
        }
        asked = true;
        let (found, baseline) = look_at(&mut run, item, source, &before);
        let mut with = before.clone();
        with.baseline = baseline.clone().or(with.baseline);
        let local = tree::read(&item.dir).map_or("unknown", |t| item.local(&with, &t));
        store::change_row(ctx, &item.key, |row| {
            // A swap in the meantime knows better.
            if row.baseline != before.baseline || row.kept != before.kept {
                return;
            }
            row.found = Some(found);
            row.local = local.into();
            row.proposal = None;
            if baseline.is_some() {
                row.baseline = baseline;
            }
        })
        .map_err(No::failed)?;
    }
    if ids.is_none() {
        let now = js::now_iso();
        store::change(ctx, |state| {
            state.tried_at.clone_from(&now);
            if run.answered || !asked {
                state.checked_at = now;
            }
        })
        .map_err(No::failed)?;
    }
    Ok(())
}

/// A fetched version that waits for the user's yes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Staged {
    tree: String,
    to: Version,
    trail: Vec<Step>,
    /// The recorded source it was fetched for, and the one to record.
    asked: Map<String, Value>,
    source: Map<String, Value>,
    kinds: Vec<String>,
}

fn staged(ctx: &Ctx, item: &Item) -> Option<(PathBuf, Staged)> {
    let dir = store::stage_dir(ctx, &item.key);
    let meta = crate::read_json(&dir.join("about.json"))?;
    Some((dir.join("tree"), serde_json::from_value(meta).ok()?))
}

fn stage(ctx: &Ctx, item: &Item, from: &Path, about: &Staged) -> Result<PathBuf, No> {
    let to = store::stage_dir(ctx, &item.key);
    let half = to.with_extension(format!("partial-{}", safety::unique()));
    fs::create_dir_all(&half).map_err(safety::Failure::from)?;
    let made = copy::cp_sync(from, &half.join("tree"))
        .map_err(|e| No::from(safety::Failure::from(e)))
        .and_then(|()| {
            // MARVIN's own record is never taken from a package.
            let record = half.join("tree").join(provenance::SKILL_SOURCE_FILE);
            if fs::symlink_metadata(&record).is_ok_and(|m| !m.is_dir()) {
                fs::remove_file(&record).map_err(safety::Failure::from)?;
            }
            let about = serde_json::to_value(about).unwrap_or_default();
            crate::registry::write_json_atomic(&half.join("about.json"), &about)
                .map_err(safety::Failure::from)?;
            let _ = fs::remove_dir_all(&to);
            fs::rename(&half, &to).map_err(safety::Failure::from)?;
            Ok(())
        });
    if let Err(no) = made {
        let _ = fs::remove_dir_all(&half);
        return Err(no);
    }
    Ok(to.join("tree"))
}

/// Fetch the newest version of one item, keep it, and say what it changes.
pub fn preview(ctx: &Ctx, work_dir: Option<&Path>, id: &str) -> Result<Value, No> {
    let item = find(ctx, work_dir, id)?;
    let Some(source) = source_of(&item) else {
        return Err(No::refused("no-source", "It has no recorded source."));
    };
    let mut run = Run::new(ctx).map_err(No::failed)?;
    let newest = run.newest(&item, source)?;
    let row = store::read(ctx).row(&item.key);
    let installed = tree::read(&item.dir)?;
    let new = tree::read(&newest.dir)?;
    let sum = tree::digest(&new);
    let base = tree::digest(&installed);
    let mut points = review::points(&item.dir, &installed, &newest.dir, &new);
    let (texts, unread) = review::texts(ctx, &item.dir, &installed, &newest.dir, &new);
    for point in unread {
        if !points
            .iter()
            .any(|p| p.kind == "long" && p.path == point.path)
        {
            points.push(point);
        }
    }
    let about = Staged {
        tree: sum.clone(),
        to: newest.to.clone(),
        trail: newest.trail.clone(),
        asked: source.clone(),
        source: newest.source.clone(),
        kinds: review::kinds(&points),
    };
    {
        let _one = swap::hold();
        let at = stage(ctx, &item, &newest.dir, &about)?;
        if tree::digest_of(&at)? != sum {
            return Err(No::failed("The fetched copy changed while it was stored."));
        }
    }
    let local = item.local(&row, &installed);
    let found = Found {
        state: if sum == base { "current" } else { "update" }.into(),
        at: js::now_iso(),
        tree: sum.clone(),
        to: newest.to.clone(),
        attention: about.kinds.clone(),
        points: values(&points),
        rules: review::RULES,
        files: review::changed(&installed, &new).len(),
        trail: newest.trail,
        stamp: item.stamp(),
        base: base.clone(),
        source: source.clone(),
        ..Found::default()
    };
    store::change_row(ctx, &item.key, |row| {
        row.found = Some(found);
        row.local = local.into();
    })
    .map_err(No::failed)?;
    Ok(json!({
        "id": item.id,
        "name": item.name,
        "source": source::label(source),
        "from": item.version(&row),
        "to": newest.to,
        "tree": sum,
        "base": base,
        "local": local,
        "files": review::changed(&installed, &new),
        "texts": texts,
        "attention": points,
    }))
}

/// What the user saw, and what they said about their own changes.
#[derive(Debug, Clone, Copy)]
pub struct Yes<'a> {
    pub id: &'a str,
    pub tree: &'a str,
    pub base: &'a str,
    /// The version here may be replaced although it was changed here, or
    /// although nobody can tell.
    pub replace: bool,
}

pub fn apply(ctx: &Ctx, work_dir: Option<&Path>, yes: &Yes) -> Result<(), No> {
    apply_in_steps(ctx, work_dir, yes, &|_| ())
}

/// [`apply`] with a call after each step.
#[doc(hidden)]
pub fn apply_in_steps(
    ctx: &Ctx,
    work_dir: Option<&Path>,
    yes: &Yes,
    step: swap::Step,
) -> Result<(), No> {
    let _one = settled(ctx, work_dir)?;
    let item = find(ctx, work_dir, yes.id)?;
    let row = store::read(ctx).row(&item.key);
    let Some((from, about)) = staged(ctx, &item) else {
        return Err(No::moved(
            "Look at the change again before it is installed.",
        ));
    };
    if about.tree != yes.tree
        || Some(&about.asked) != source_of(&item)
        || found_for(&item, &row).is_some_and(|f| f.state == "update" && f.tree != yes.tree)
    {
        return Err(No::moved(
            "There is a newer version than the one that was shown.",
        ));
    }
    let installed = tree::read(&item.dir)?;
    let base = tree::digest(&installed);
    if base != yes.base {
        return Err(No::moved(
            "The installed version changed after it was shown.",
        ));
    }
    let local = item.local(&row, &installed);
    if local != "clean" && !yes.replace {
        return Err(if local == "changed" {
            No::refused("local-changes", "You changed this version here.")
        } else {
            No::refused(
                "local-unknown",
                "MARVIN has no record of what was fetched, so it cannot tell whether you changed it.",
            )
        });
    }
    let hash = provenance::hash_tree(&from).map_err(No::failed)?;
    let now = js::now_iso();
    let before = item.record.as_ref();
    let mut record = provenance::build_record(about.source.clone(), hash, &now, before);
    record.commit = about.to.commit.clone();
    let found = Found {
        source: about.source,
        trail: about.trail,
        ..Found::default()
    };
    let new = New {
        from: &from,
        tree: yes.tree,
        version: about.to,
        what: What::Fetched(record, Box::new(found)),
    };
    swap::put(ctx, &item, &base, new, step)
}

/// Update what needs no look, each on its own. `shown` names the versions the
/// user saw in the list; anything else is left out and says why.
pub fn apply_all(ctx: &Ctx, work_dir: Option<&Path>, shown: &[(&str, &str)]) -> Vec<Value> {
    let one = |id: &str, tree: &str| -> Result<(), No> {
        let item = find(ctx, work_dir, id)?;
        let row = store::read(ctx).row(&item.key);
        if state_of(&item, &row) != "update" {
            return Err(No::refused("not-waiting", "No update is waiting."));
        }
        let seen = preview(ctx, work_dir, id)?;
        if seen["tree"] != tree {
            return Err(No::moved(
                "There is a newer version than the one in the list.",
            ));
        }
        if seen["attention"].as_array().is_none_or(|a| !a.is_empty()) {
            return Err(No::refused(
                "attention",
                "Look at this one before it is installed.",
            ));
        }
        if seen["local"] != "clean" {
            return Err(No::refused(
                "local-changes",
                "This version may hold your own changes.",
            ));
        }
        let yes = Yes {
            id,
            tree,
            base: seen["base"].as_str().unwrap_or_default(),
            replace: false,
        };
        apply(ctx, work_dir, &yes)
    };
    let row = |(id, tree): &(&str, &str)| match one(id, tree) {
        Ok(()) => json!({ "id": id, "status": "updated" }),
        Err(no) => {
            let left = matches!(
                no.code,
                "attention" | "local-changes" | "local-unknown" | "moved" | "not-waiting"
            );
            let status = if left { "left-out" } else { "failed" };
            json!({ "id": id, "status": status, "code": no.code, "error": no.message })
        }
    };
    shown.iter().map(row).collect()
}

/// The updates of what the user lets update by itself. A project's own skills
/// are never among them.
pub fn apply_automatic(ctx: &Ctx) -> Vec<Value> {
    let state = store::read(ctx);
    let every = items::all(ctx, None);
    let waiting: Vec<(&str, String)> = every
        .iter()
        .filter_map(|item| {
            let row = state.row(&item.key);
            let found = found_for(item, &row)?;
            let plain = row.auto && found.attention.is_empty() && row.local == "clean";
            (plain && state_of(item, &row) == "update")
                .then(|| (item.id.as_str(), found.tree.clone()))
        })
        .collect();
    let shown: Vec<(&str, &str)> = waiting.iter().map(|(id, t)| (*id, t.as_str())).collect();
    let done = apply_all(ctx, None, &shown);
    let now = js::now_iso();
    for item in &every {
        let updated = |d: &Value| d["id"] == item.id && d["status"] == "updated";
        if done.iter().any(updated) {
            // Nobody clicked, so the row says that it happened.
            let _ = store::change_row(ctx, &item.key, |row| row.auto_at.clone_from(&now));
        }
    }
    done
}

/// The daily run: a check, then the updates that may go by themselves.
pub fn daily(ctx: &Ctx) -> Result<(), No> {
    check(ctx, None, None)?;
    apply_automatic(ctx);
    Ok(())
}

/// Bring a kept version back.
pub fn back(
    ctx: &Ctx,
    work_dir: Option<&Path>,
    id: &str,
    kept: &str,
    replace: bool,
) -> Result<(), No> {
    back_in_steps(ctx, work_dir, id, kept, replace, &|_| ())
}

#[doc(hidden)]
pub fn back_in_steps(
    ctx: &Ctx,
    work_dir: Option<&Path>,
    id: &str,
    kept: &str,
    replace: bool,
    step: swap::Step,
) -> Result<(), No> {
    let _one = settled(ctx, work_dir)?;
    let item = find(ctx, work_dir, id)?;
    let row = store::read(ctx).row(&item.key);
    let one: Option<&Kept> = row.kept.iter().find(|k| k.id == kept);
    let Some(one) = one else {
        return Err(No::refused("gone", "That version is not kept any more."));
    };
    let installed = tree::read(&item.dir)?;
    if item.local(&row, &installed) == "changed" && !replace {
        return Err(No::refused(
            "local-changes",
            "You changed this version here.",
        ));
    }
    let from = store::kept_dir(ctx, &item.key).join(&one.id);
    let new = New {
        from: &from,
        tree: &one.tree,
        version: one.version.clone(),
        what: What::Before(Box::new(one.clone())),
    };
    swap::put(ctx, &item, &tree::digest(&installed), new, step)
}

/// Take a plugin whose source has it no more from the list that Claude Code
/// reads too. Its folder is marked the way Claude Code marks one, and stays
/// until that clears it away. A skill is a folder that the app moves to the
/// Trash.
pub fn remove(ctx: &Ctx, id: &str) -> Result<(), No> {
    let _one = settled(ctx, None)?;
    let item = find(ctx, None, id)?;
    if item.kind != Kind::Plugin {
        return Err(No::refused("not-a-plugin", "Only a plugin is in the list."));
    }
    if !found_for(&item, &store::read(ctx).row(&item.key)).is_some_and(is_gone) {
        return Err(No::refused("not-gone", "Its source still has it."));
    }
    swap::unregister(ctx, &item)
}

/// Record a source. The original content stays known where it was; a source
/// that has exactly what is installed makes it known.
fn record(ctx: &Ctx, item: &Item, source: Source, same: bool) -> Result<(), No> {
    let known = item.record.as_ref().map(|r| r.content_hash.clone());
    let hash = match known.filter(|h| !h.is_empty()) {
        Some(hash) => hash,
        None if same => provenance::hash_tree(&item.dir).map_err(No::failed)?,
        None => String::new(),
    };
    let now = js::now_iso();
    let mut record = provenance::build_record(source, hash, &now, item.record.as_ref());
    record.commit = item.record.as_ref().and_then(|r| r.commit.clone());
    if item.kind == Kind::Plugin {
        provenance::write_plugin(ctx, item.plugin_key(), &record);
    } else {
        provenance::write_skill(&item.dir, &record);
    }
    store::change_row(ctx, &item.key, |row| {
        row.proposal = None;
        row.found = None;
    })
    .map_err(No::failed)
}

/// Take the proposed sources of these items, or of all that have one.
pub fn confirm(ctx: &Ctx, work_dir: Option<&Path>, ids: Option<&[&str]>) -> Result<usize, No> {
    let _one = settled(ctx, work_dir)?;
    let state = store::read(ctx);
    let mut done = 0;
    for item in items::all(ctx, work_dir) {
        let wanted = ids.is_none_or(|ids| ids.contains(&item.id.as_str()));
        if !wanted || item.left_alone.is_some() || source_of(&item).is_some() {
            continue;
        }
        let Some(Proposal { source, same, .. }) = state.row(&item.key).proposal else {
            continue;
        };
        record(ctx, &item, source, same)?;
        done += 1;
    }
    Ok(done)
}

/// A source the user types in.
pub fn set_source(ctx: &Ctx, work_dir: Option<&Path>, id: &str, url: &str) -> Result<(), No> {
    let _one = settled(ctx, work_dir)?;
    let item = find(ctx, work_dir, id)?;
    if parse_git_url(url).is_none() {
        return Err(No {
            status: 400,
            code: "address",
            message: "That is not a Git address.".into(),
        });
    }
    let mut source = Source::new();
    source.insert("url".into(), js::trim(url).into());
    let name = if item.kind == Kind::Plugin {
        "plugin"
    } else {
        "skillName"
    };
    source.insert(name.into(), item.name.clone().into());
    record(ctx, &item, source, false)
}

/// Look in a repository the user names for the items without a source. What it
/// has becomes their proposal.
pub fn compare(ctx: &Ctx, work_dir: Option<&Path>, url: &str) -> Result<usize, No> {
    let every = items::all(ctx, work_dir);
    let without: Vec<&Item> = every
        .iter()
        .filter(|i| i.left_alone.is_none() && source_of(i).is_none())
        .collect();
    let mut run = Run::new(ctx).map_err(No::failed)?;
    let found: BTreeMap<String, Proposal> = source::compare(&mut run, url, &without)?
        .into_iter()
        .collect();
    let count = found.len();
    store::change(ctx, |state: &mut State| {
        for (key, proposal) in found {
            state.items.entry(key).or_default().proposal = Some(proposal);
        }
    })
    .map_err(No::failed)?;
    Ok(count)
}

/// What the user may set for one item. Nothing is "leave it as it is".
#[derive(Debug, Clone, Copy, Default)]
pub struct Prefs<'a> {
    pub auto: Option<bool>,
    pub hold: Option<bool>,
    /// The version to skip, or an empty one to stop skipping.
    pub skip: Option<&'a str>,
}

pub fn set_prefs(ctx: &Ctx, work_dir: Option<&Path>, id: &str, prefs: &Prefs) -> Result<(), No> {
    let item = find(ctx, work_dir, id)?;
    if prefs.auto == Some(true) && item.kind == Kind::ProjectSkill {
        return Err(No::refused(
            "project",
            "A project's own skill is updated only when you ask.",
        ));
    }
    let _one = swap::hold();
    store::change_row(ctx, &item.key, |row| {
        if let Some(auto) = prefs.auto {
            row.auto = auto;
        }
        if let Some(hold) = prefs.hold {
            row.hold = hold;
        }
        if let Some(skip) = prefs.skip {
            row.skip = Some(skip.to_string()).filter(|s| !s.is_empty());
        }
    })
    .map_err(No::failed)
}

/// "Look for updates of skills and plugins."
pub fn set_look(ctx: &Ctx, look: bool) -> Result<(), No> {
    store::change(ctx, |state| state.look = Some(look)).map_err(No::failed)
}
