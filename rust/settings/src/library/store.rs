//! What MARVIN keeps about updates, in its data folder: `library/`.
//!
//! `state.json` holds the settings, what the last check found and the note of
//! a swap that is under way. Beside it lie the fetched versions that wait for
//! a yes (`stage/`), the versions before (`kept/`) and the folder repositories
//! are fetched into (`work/`).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use marvin_base::fsx;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::tree;
use crate::{Ctx, registry};

/// A version as far as it is known.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Version {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// One address on the way to the content, and what it had.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub url: String,
    pub reference: Option<String>,
    pub commit: String,
    /// The commit is named by the step before, so it cannot move alone.
    pub pinned: bool,
}

/// What the last check found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Found {
    /// `update`, `current`, `offline`, `gone` or `refused`.
    pub state: String,
    pub reason: String,
    pub at: String,
    /// The digest of the newest version.
    pub tree: String,
    pub to: Version,
    pub attention: Vec<String>,
    /// What deserves a look, as the list says it, and the rules it was found by.
    pub points: Vec<Value>,
    pub rules: u32,
    pub files: usize,
    pub trail: Vec<Step>,
    /// The source did not answer this time; the rest is from before.
    pub quiet: bool,
    /// The install, its content and the source this was found for.
    pub stamp: String,
    pub base: String,
    pub source: Map<String, Value>,
}

/// The content as it was installed: what a local change is measured against.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Baseline {
    /// Which install this belongs to.
    pub stamp: String,
    /// The digest it had, whole and without what other programs leave there.
    pub tree: String,
    pub plain: String,
    pub version: Version,
}

/// A version that was replaced.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub id: String,
    pub at: String,
    pub tree: String,
    pub version: Version,
    pub baseline: Option<Baseline>,
    /// The registry entry and the record of a plugin.
    pub entry: Option<Value>,
    pub record: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proposal {
    /// `marketplace`, `lock-file`, `git`, `plugin` or `repository`.
    pub from: String,
    pub source: Map<String, Value>,
    /// The content there is what is installed.
    pub same: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub auto: bool,
    /// When it last updated by itself; empty once the user installs another.
    pub auto_at: String,
    pub hold: bool,
    pub skip: Option<String>,
    pub local: String,
    pub found: Option<Found>,
    pub baseline: Option<Baseline>,
    pub proposal: Option<Proposal>,
    pub kept: Vec<Kept>,
}

/// The registry's part of a swap.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entries {
    pub key: String,
    pub before: Value,
    pub after: Value,
    pub record: Option<Value>,
}

/// A swap that has begun. Written before the first change to what is
/// installed, removed after the last.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub row: String,
    /// The folder of installs all three are in.
    pub root: PathBuf,
    pub fresh: PathBuf,
    pub aside: PathBuf,
    pub dest: PathBuf,
    /// What `dest` holds once the swap is done.
    pub tree: String,
    pub plugin: Option<Entries>,
    /// The row as it is once the swap is done.
    pub done: Row,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    /// "Look for updates of skills and plugins"; nothing is on.
    pub look: Option<bool>,
    /// The last check that got an answer, and the last one that was tried.
    pub checked_at: String,
    pub tried_at: String,
    pub items: BTreeMap<String, Row>,
    pub pending: Option<Pending>,
}

impl State {
    pub fn looks(&self) -> bool {
        self.look != Some(false)
    }

    pub fn row(&self, key: &str) -> Row {
        self.items.get(key).cloned().unwrap_or_default()
    }
}

pub fn dir(ctx: &Ctx) -> PathBuf {
    ctx.data_dir.join("library")
}

fn path(ctx: &Ctx) -> PathBuf {
    dir(ctx).join("state.json")
}

/// The folder name of a row under `stage/` and `kept/`.
fn folder(key: &str) -> String {
    tree::sha_of(key).chars().take(24).collect()
}

pub fn stage_dir(ctx: &Ctx, key: &str) -> PathBuf {
    dir(ctx).join("stage").join(folder(key))
}

pub fn kept_dir(ctx: &Ctx, key: &str) -> PathBuf {
    dir(ctx).join("kept").join(folder(key))
}

pub fn read(ctx: &Ctx) -> State {
    let text = fsx::read_text(&path(ctx)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

static CHANGES: Mutex<()> = Mutex::new(());

fn hold() -> MutexGuard<'static, ()> {
    CHANGES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read, change and write the state; one engine owns the folder.
pub fn change<T>(ctx: &Ctx, edit: impl FnOnce(&mut State) -> T) -> Result<T, String> {
    use std::os::unix::fs::PermissionsExt as _;
    let _held = hold();
    let dir = dir(ctx);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let held = fsx::read_to_change(&path(ctx), |v| {
        serde_json::from_value::<State>(v.clone()).is_ok()
    })?;
    let mut state: State = held
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let answer = edit(&mut state);
    let value = serde_json::to_value(&state).map_err(|e| e.to_string())?;
    registry::write_json_atomic(&path(ctx), &value)
        .map_err(|_| "MARVIN's note about updates can't be written.".to_string())?;
    Ok(answer)
}

pub fn change_row<T>(ctx: &Ctx, key: &str, edit: impl FnOnce(&mut Row) -> T) -> Result<T, String> {
    change(ctx, |state| {
        edit(state.items.entry(key.into()).or_default())
    })
}
