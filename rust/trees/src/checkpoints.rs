//! `change-checkpoints.ts` (ADR-0034): what each file held before a tab first
//! wrote it, and accept or reject of the difference.
//!
//! A pre-image is kept as the file's own bytes. For text that is what the
//! original writes; for anything else the original keeps a lossy decoding and
//! a reject would write that back over the file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use marvin_base::{fsx, js, json, sha1};
use marvin_files::nodefs;
use serde_json::{Map, Value, json};

use crate::git::Opts;
use crate::jsdiff::{self, Hunk};
use crate::paths::{exists, is_link, join, leaves_tree, read_small};
use crate::{Trees, lock};

/// Manifests of MARVIN's own; a project file is capped far lower.
const MAX_MANIFEST: u64 = 64 * 1024 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub project_id: String,
    pub session_id: String,
}

struct Manifest {
    cwd: String,
    /// The whole file, so that what this version does not know is kept.
    value: Map<String, Value>,
}

impl Manifest {
    fn files(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.value
            .get("files")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
    }

    fn names(&self) -> Vec<String> {
        self.files().map(|(k, _)| k.clone()).collect()
    }

    fn entry(&self, rel: &str) -> Option<&Value> {
        self.value.get("files")?.get(rel).filter(|e| e.is_object())
    }

    fn files_mut(&mut self) -> Option<&mut Map<String, Value>> {
        self.value.get_mut("files")?.as_object_mut()
    }
}

struct Store {
    dir: PathBuf,
}

impl Store {
    fn manifest(&self) -> PathBuf {
        self.dir.join("manifest.json")
    }

    /// Only a name this store gave: a sha-1.
    fn blob(&self, name: &str) -> Option<PathBuf> {
        (name.len() == 40 && name.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| self.dir.join("blobs").join(name))
    }

    fn read(&self) -> Option<Manifest> {
        let raw = read_small(&self.manifest().to_string_lossy(), MAX_MANIFEST)?;
        Self::manifest_of(json::parse(&raw)?)
    }

    /// What a new pre-image is added to. A manifest that cannot be read names
    /// pre-images that would be forgotten.
    fn read_to_change(&self) -> Result<Option<Manifest>, String> {
        let whole = |v: &Value| v["files"].is_object() && v["cwd"].is_string();
        Ok(fsx::read_to_change(&self.manifest(), whole)?.and_then(Self::manifest_of))
    }

    fn manifest_of(value: Value) -> Option<Manifest> {
        let Value::Object(value) = value else {
            return None;
        };
        let cwd = value.get("cwd")?.as_str()?.to_string();
        value.get("files").filter(|f| f.is_object())?;
        Some(Manifest { cwd, value })
    }

    fn write(&self, m: &Manifest) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let text = json::stringify_pretty(&Value::Object(m.value.clone()));
        fsx::keep_unreadable(&self.manifest(), |v| v["files"].is_object())?;
        fsx::write_atomic(&self.manifest(), text)
    }

    /// `Ok(None)` for a file that did not exist; an error for a pre-image that
    /// is recorded and cannot be read.
    fn baseline(&self, entry: &Value) -> Current {
        match entry.get("baselineBlob") {
            Some(Value::Null) => Ok(None),
            Some(Value::String(name)) => {
                let path = self.blob(name).ok_or(())?;
                fs::read(path).map(Some).map_err(drop)
            }
            _ => Err(()),
        }
    }

    /// The entry's file is what it was when recorded. Never so for a side that
    /// cannot be read.
    fn unchanged(&self, m: &Manifest, rel: &str) -> bool {
        m.entry(rel)
            .is_some_and(|e| status_of(&self.baseline(e), &current(&m.cwd, rel)).is_none())
    }

    fn forget_unchanged(&self) {
        let Some(mut m) = self.read() else { return };
        let done: Vec<String> = m
            .names()
            .into_iter()
            .filter(|rel| self.unchanged(&m, rel))
            .collect();
        for rel in &done {
            self.drop_entry(&mut m, rel);
        }
        if !done.is_empty() {
            let _ = self.write(&m);
        }
    }

    fn write_baseline(&self, rel: &str, content: &[u8]) -> Result<String, String> {
        fs::create_dir_all(self.dir.join("blobs")).map_err(|e| e.to_string())?;
        let name = sha1::hex(rel.as_bytes());
        fsx::write_atomic(&self.dir.join("blobs").join(&name), content)?;
        Ok(name)
    }

    fn drop_entry(&self, m: &mut Manifest, rel: &str) {
        let blob = m
            .entry(rel)
            .and_then(|e| e["baselineBlob"].as_str())
            .and_then(|name| self.blob(name));
        if let Some(blob) = blob {
            let _ = fs::remove_file(blob);
        }
        if let Some(files) = m.files_mut() {
            files.shift_remove(rel);
        }
    }
}

/// What the file holds now: `Ok(None)` for none, `Err` for one that is there
/// and cannot be read. Only a regular file is read.
type Current = Result<Option<Vec<u8>>, ()>;

fn current(cwd: &str, rel: &str) -> Current {
    let abs = join(cwd, rel);
    if !exists(&abs) {
        return Ok(None);
    }
    if !fs::metadata(&abs).is_ok_and(|m| m.is_file()) {
        return Err(());
    }
    fs::read(abs).map(Some).map_err(|_| ())
}

/// A reject never writes or deletes through a link out of the checkout, and
/// never into a checkout that is gone.
fn rejectable(cwd: &str, abs: &str, deletes: bool) -> bool {
    // Deleting a link that was there before would not undo the agent's write.
    exists(cwd) && !leaves_tree(cwd, abs) && !(deletes && is_link(abs))
}

/// Puts `content` back, or says it cannot.
fn restore(cwd: &str, rel: &str, content: Option<&[u8]>) -> bool {
    let abs = join(cwd, rel);
    if !rejectable(cwd, &abs, content.is_none()) {
        return false;
    }
    match content {
        None => match fs::remove_file(&abs) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        },
        Some(content) => {
            let special = fs::metadata(&abs).is_ok_and(|m| !m.is_file());
            !special
                && fs::create_dir_all(crate::paths::dirname(&abs)).is_ok()
                && fs::write(&abs, content).is_ok()
        }
    }
}

/// `None` when both sides are known and the same. A side that cannot be read
/// is never taken for "no file".
fn status_of(baseline: &Current, current: &Current) -> Option<&'static str> {
    match (baseline, current) {
        (Ok(None), Ok(None)) => None,
        (Ok(None), _) => Some("added"),
        (_, Ok(None)) => Some("deleted"),
        (Ok(a), Ok(b)) => (a != b).then_some("modified"),
        _ => Some("modified"),
    }
}

fn text(content: Option<&[u8]>) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(content.unwrap_or_default())
}

/// None to show when a side cannot be read: there is nothing truthful.
fn hunks_of(baseline: &Current, current: &Current) -> Vec<Hunk> {
    match (baseline, current) {
        (Ok(then), Ok(now)) => jsdiff::hunks(&text(then.as_deref()), &text(now.as_deref())),
        _ => Vec::new(),
    }
}

fn hunk_value(index: usize, h: &Hunk) -> Value {
    let lines: Vec<Value> = h
        .lines
        .iter()
        .map(|l| {
            let kind = match l.as_bytes().first() {
                Some(b'+') => "added",
                Some(b'-') => "removed",
                _ => "context",
            };
            let mut chars = l.chars();
            chars.next();
            json!({"kind": kind, "text": chars.as_str()})
        })
        .collect();
    json!({"index": index,
        "header": format!("@@ -{},{} +{},{} @@", h.old_start, h.old_lines, h.new_start, h.new_lines),
        "oldStart": h.old_start, "oldLines": h.old_lines,
        "newStart": h.new_start, "newLines": h.new_lines, "lines": lines})
}

fn resolve(path: &str) -> String {
    let cwd =
        std::env::current_dir().map_or_else(|_| "/".into(), |d| d.to_string_lossy().into_owned());
    nodefs::resolve(&cwd, path)
}

impl Trees {
    fn checkpoint_dir(&self, key: &Key) -> Option<PathBuf> {
        let safe = marvin_base::paths::is_safe_project_dir(&key.project_id)
            && !matches!(key.session_id.as_str(), "" | "." | "..")
            && !key.session_id.contains(['/', '\0']);
        safe.then(|| {
            self.data()
                .0
                .join("checkpoints")
                .join(&key.project_id)
                .join(&key.session_id)
        })
    }

    /// Runs `f` with the tab's store held.
    fn with_store<R>(&self, key: &Key, f: impl FnOnce(&Store) -> R) -> Option<R> {
        let dir = self.checkpoint_dir(key)?;
        let name = dir.to_string_lossy().into_owned();
        let held = self.inner.capture_files.get(&name);
        let _held = lock(&held);
        let store = Store { dir };
        // A process's first look drops what an earlier one recorded and never
        // wrote: no write of its turns can still come.
        if lock(&self.inner.opened_stores).insert(name) {
            store.forget_unchanged();
        }
        Some(f(&store))
    }

    /// Forgets the entries whose file equals its pre-image. A pre-image is
    /// recorded before the write, so such an entry may only be waiting for it:
    /// nothing but this forgets one, and it runs only where no write can still
    /// come, when a turn has ended and no other is live (the turn core), and
    /// at a process's first look. Not left for later than that, or the user's
    /// own next edit would read as the agent's.
    pub fn forget_unchanged(&self, key: &Key) {
        self.with_store(key, Store::forget_unchanged);
    }

    /// Called before a write; the first touch of a file is the one that counts.
    pub fn record_pre_image(
        &self,
        key: &Key,
        cwd: &str,
        turn_id: &str,
        abs_path: &str,
    ) -> Result<(), String> {
        let root = resolve(cwd);
        let rel = nodefs::relative(&root, &resolve(abs_path));
        if rel.is_empty() || rel.starts_with("..") || rel.starts_with('/') {
            return Ok(()); // outside the workspace: the file sandbox's matter
        }
        self.with_store(key, |store| {
            let mut m = store.read_to_change()?.unwrap_or_else(|| Manifest {
                cwd: root.clone(),
                value: json!({"cwd": root, "files": {}})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            });
            let now = js::now_iso();
            if let Some(entry) = m
                .files_mut()
                .and_then(|f| f.get_mut(&rel))
                .and_then(Value::as_object_mut)
            {
                entry.insert("lastTouchedAt".into(), now.into());
                return store.write(&m);
            }
            let abs = join(cwd, &rel);
            let blob = if Path::new(&abs).exists() {
                let regular = fs::metadata(&abs).is_ok_and(|meta| meta.is_file());
                if !regular {
                    return Err(format!("not a regular file: {abs}"));
                }
                let content = fs::read(&abs).map_err(|e| e.to_string())?;
                Value::String(store.write_baseline(&rel, &content)?)
            } else {
                Value::Null
            };
            if let Some(files) = m.files_mut() {
                files.insert(
                    rel.clone(),
                    json!({"path": rel, "baselineBlob": blob, "firstTurnId": turn_id,
                        "firstTouchedAt": now, "lastTouchedAt": now}),
                );
            }
            store.write(&m)
        })
        .unwrap_or(Ok(()))
    }

    /// The files that differ from their pre-image. The others are left out,
    /// and kept (see [`Trees::forget_unchanged`]).
    pub fn list_changes(&self, key: &Key) -> Vec<Value> {
        self.with_store(key, |store| {
            let Some(m) = store.read() else { return Vec::new() };
            let mut out: Vec<(String, Value)> = Vec::new();
            for rel in m.names() {
                let Some(entry) = m.entry(&rel).cloned() else { continue };
                let baseline = store.baseline(&entry);
                let now = current(&m.cwd, &rel);
                let Some(status) = status_of(&baseline, &now) else {
                    continue;
                };
                let (mut additions, mut deletions) = (0, 0);
                for h in hunks_of(&baseline, &now) {
                    additions += h.lines.iter().filter(|l| l.starts_with('+')).count();
                    deletions += h.lines.iter().filter(|l| l.starts_with('-')).count();
                }
                let mut row = json!({"path": rel, "status": status, "additions": additions, "deletions": deletions});
                for key in ["firstTurnId", "lastTouchedAt"] {
                    if let Some(v) = entry.get(key) {
                        row[key] = v.clone();
                    }
                }
                out.push((rel, row));
            }
            out.sort_by(|a, b| js::locale_compare(&a.0, &b.0));
            out.into_iter().map(|(_, row)| row).collect()
        })
        .unwrap_or_default()
    }

    pub fn diff_file(&self, key: &Key, rel: &str) -> Option<Value> {
        self.with_store(key, |store| {
            let m = store.read()?;
            let baseline = store.baseline(m.entry(rel)?);
            let now = current(&m.cwd, rel);
            let status = status_of(&baseline, &now)?;
            let hunks: Vec<Value> = hunks_of(&baseline, &now)
                .iter()
                .enumerate()
                .map(|(i, h)| hunk_value(i, h))
                .collect();
            Some(json!({"path": rel, "status": status, "hunks": hunks}))
        })?
    }

    pub fn accept_file(&self, key: &Key, rel: &str) -> bool {
        self.with_store(key, |store| {
            let Some(mut m) = store.read() else {
                return false;
            };
            if m.entry(rel).is_none() || store.unchanged(&m, rel) {
                return false;
            }
            store.drop_entry(&mut m, rel);
            store.write(&m).is_ok()
        })
        .unwrap_or(false)
    }

    fn reject_in(store: &Store, rel: &str) -> bool {
        let Some(mut m) = store.read() else {
            return false;
        };
        if store.unchanged(&m, rel) {
            return false;
        }
        let Some(entry) = m.entry(rel).cloned() else {
            return false;
        };
        let Ok(baseline) = store.baseline(&entry) else {
            return false;
        };
        if !restore(&m.cwd, rel, baseline.as_deref()) {
            return false;
        }
        store.drop_entry(&mut m, rel);
        store.write(&m).is_ok()
    }

    /// Puts the pre-image back. Refused when the pre-image cannot be read or
    /// the path leads out of the checkout.
    pub fn reject_file(&self, key: &Key, rel: &str) -> bool {
        self.with_store(key, |store| Self::reject_in(store, rel))
            .unwrap_or(false)
    }

    /// One hunk of a file whose two sides are text.
    fn with_hunk(&self, key: &Key, rel: &str, index: u64, accept: bool) -> bool {
        self.with_store(key, |store| {
            let Some(mut m) = store.read() else {
                return false;
            };
            let Some(entry) = m.entry(rel).cloned() else {
                return false;
            };
            let Ok(baseline) = store.baseline(&entry) else {
                return false;
            };
            let Ok(now) = current(&m.cwd, rel) else {
                return false;
            };
            // Through a lossy decoding the rest of the file would not survive.
            let decode =
                |c: &Option<Vec<u8>>| String::from_utf8(c.clone().unwrap_or_default()).ok();
            let (Some(before), Some(after)) = (decode(&baseline), decode(&now)) else {
                return false;
            };
            let hunks = jsdiff::hunks(&before, &after);
            let Some(hunk) = usize::try_from(index).ok().and_then(|i| hunks.get(i)) else {
                return false;
            };
            if accept {
                let Some(advanced) = jsdiff::apply(&before, hunk) else {
                    return false;
                };
                let Ok(blob) = store.write_baseline(rel, advanced.as_bytes()) else {
                    return false;
                };
                if let Some(entry) = m.files_mut().and_then(|f| f.get_mut(rel)) {
                    entry["baselineBlob"] = blob.into();
                }
                if advanced == after {
                    store.drop_entry(&mut m, rel);
                }
            } else {
                let Some(reverted) = jsdiff::apply(&after, &jsdiff::reverse(hunk)) else {
                    return false;
                };
                let gone = reverted.is_empty() && baseline.is_none();
                if !restore(&m.cwd, rel, (!gone).then_some(reverted.as_bytes())) {
                    return false;
                }
                if reverted == before {
                    store.drop_entry(&mut m, rel);
                }
            }
            store.write(&m).is_ok()
        })
        .unwrap_or(false)
    }

    pub fn accept_hunk(&self, key: &Key, rel: &str, index: u64) -> bool {
        self.with_hunk(key, rel, index, true)
    }

    pub fn reject_hunk(&self, key: &Key, rel: &str, index: u64) -> bool {
        self.with_hunk(key, rel, index, false)
    }

    pub fn accept_all(&self, key: &Key) -> usize {
        self.with_store(key, |store| {
            let Some(mut m) = store.read() else { return 0 };
            let all = m.names();
            let changed: Vec<&String> = all.iter().filter(|r| !store.unchanged(&m, r)).collect();
            if changed.len() < all.len() {
                for rel in &changed {
                    store.drop_entry(&mut m, rel);
                }
                if !changed.is_empty() {
                    let _ = store.write(&m);
                }
            } else {
                // Best effort; `remove_dir_all` follows no link.
                let _ = fs::remove_dir_all(&store.dir);
            }
            changed.len()
        })
        .unwrap_or(0)
    }

    pub fn reject_all(&self, key: &Key) -> usize {
        self.with_store(key, |store| {
            let Some(m) = store.read() else { return 0 };
            m.names()
                .iter()
                .filter(|rel| Self::reject_in(store, rel))
                .count()
        })
        .unwrap_or(0)
    }

    /// Accepts the files a commit has since taken. While a turn is live no
    /// entry is dropped: a committed one takes what was committed as its
    /// pre-image, so it leaves the list and a write still on its way is seen;
    /// one still equal to its pre-image is not touched.
    pub async fn reconcile_committed(&self, key: &Key, cwd: &str) -> Vec<String> {
        let Some(Some(m)) = self.with_store(key, Store::read) else {
            return Vec::new();
        };
        let names = m.names();
        if names.is_empty() {
            return Vec::new();
        }
        let opts = || Opts {
            timeout: Some(HEAD_TIMEOUT),
            ..Opts::default()
        };
        let Ok(head) = self
            .git()
            .raw(cwd, &["-C", cwd, "rev-parse", "HEAD"], opts())
            .await
        else {
            return Vec::new();
        };
        let head = js::trim(&String::from_utf8_lossy(&head.stdout)).to_string();
        let id = format!("{}/{}", key.project_id, key.session_id);
        if head.is_empty() || lock(&self.inner.reconciled_heads).get(&id) == Some(&head) {
            return Vec::new();
        }
        let write_may_come = self.world().session_busy(&key.session_id);
        let mut committed = Vec::new();
        for rel in names {
            let args = [
                "-C",
                cwd,
                "--literal-pathspecs",
                "status",
                "--porcelain",
                "--",
                &rel,
            ];
            let clean = self
                .git()
                .raw(cwd, &args, opts())
                .await
                .is_ok_and(|out| js::trim(&String::from_utf8_lossy(&out.stdout)).is_empty());
            if clean {
                committed.push(rel);
            }
        }
        let dropped = self
            .with_store(key, |store| {
                let Some(mut m) = store.read() else {
                    return Vec::new();
                };
                let mut dropped: Vec<String> = Vec::new();
                for rel in committed {
                    let Some(entry) = m.entry(&rel).cloned() else {
                        continue;
                    };
                    if !write_may_come {
                        store.drop_entry(&mut m, &rel);
                    } else if store.unchanged(&m, &rel) {
                        continue;
                    } else {
                        let blob = match current(&m.cwd, &rel) {
                            Err(()) => continue,
                            Ok(None) => {
                                // Its blob goes with it.
                                store.drop_entry(&mut m, &rel);
                                Value::Null
                            }
                            Ok(Some(now)) => match store.write_baseline(&rel, &now) {
                                Ok(name) => Value::String(name),
                                Err(_) => continue,
                            },
                        };
                        let mut entry = entry;
                        entry["baselineBlob"] = blob;
                        if let Some(files) = m.files_mut() {
                            files.insert(rel.clone(), entry);
                        }
                    }
                    dropped.push(rel);
                }
                if !dropped.is_empty() {
                    let _ = store.write(&m);
                }
                dropped
            })
            .unwrap_or_default();
        lock(&self.inner.reconciled_heads).insert(id, head);
        dropped
    }
}
