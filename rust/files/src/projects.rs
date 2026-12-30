//! The project registry (`projects.ts`): `projects.json` and
//! `active-project.json` in the data folder, written as the original writes them.
//!
//! A file is replaced by one rename, and every read-modify-write holds
//! `projects.json.lock`. A file that does not parse is read again a few times
//! before it counts as broken.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_base::{file_lock, fsx, js, json, projects};
use serde_json::{Map, Value, json as value};

use crate::ctx::Ctx;
use crate::nodefs;

pub use marvin_base::projects::slugify_work_dir;

static LOCK: Mutex<()> = Mutex::new(());
/// Why a call could not be done, as the user reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thrown(pub String);

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `projects.json.lock`, which the original takes too: no writer of the
/// registry, in this process or another, writes over an entry it never read.
struct Held {
    _file: file_lock::Held,
    _inner: MutexGuard<'static, ()>,
}

fn hold(data: &DataDir) -> Result<Held, Thrown> {
    let inner = lock();
    let file = file_lock::hold(&data_dir(data).join("projects.json"))
        .map_err(|e| Thrown(e.to_string()))?;
    Ok(Held {
        _file: file,
        _inner: inner,
    })
}

/// `getMarvinDataDir`: made if missing, and private every time.
fn data_dir(data: &DataDir) -> &Path {
    if !data.0.exists() {
        let _ = fs::DirBuilder::new().recursive(true).create(&data.0);
    }
    let _ = fs::set_permissions(&data.0, fs::Permissions::from_mode(0o700));
    &data.0
}

enum Stored {
    Missing,
    Broken,
    Read(Value),
}

fn read_json(path: &Path) -> Stored {
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
        if !path.exists() {
            return Stored::Missing;
        }
        if let Some(value) = fsx::read_text(path).ok().and_then(|t| json::parse(&t)) {
            return Stored::Read(value);
        }
    }
    Stored::Broken
}

fn active_file(data: &DataDir) -> std::path::PathBuf {
    data_dir(data).join("active-project.json")
}

fn is_list(value: &Value) -> bool {
    value["projects"].is_array()
}

fn no_projects() -> Map<String, Value> {
    let mut empty = Map::new();
    empty.insert("projects".into(), value!([]));
    empty
}

/// The whole file, or `{ projects: [] }` when there is none. One that is there
/// and says nothing is an error, never an empty list.
fn read_projects_file(data: &DataDir) -> Result<Map<String, Value>, Thrown> {
    data_dir(data);
    match read_json(&data.projects()) {
        Stored::Read(Value::Object(map)) if map.get("projects").is_some_and(Value::is_array) => {
            Ok(map)
        }
        _ => projects::list_problem(data).map_or_else(|| Ok(no_projects()), |why| Err(Thrown(why))),
    }
}

/// The file a change starts from, with the lock held. A list that cannot be
/// read is not an empty one.
fn projects_to_change(data: &DataDir) -> Result<Map<String, Value>, Thrown> {
    if let Ok(map) = read_projects_file(data) {
        return Ok(map);
    }
    match fsx::read_to_change(&data.projects(), is_list).map_err(Thrown)? {
        Some(Value::Object(map)) => Ok(map),
        _ => Ok(no_projects()),
    }
}

fn records(file: &Map<String, Value>) -> &[Value] {
    file.get("projects")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn write(path: &Path, content: &str) -> Result<(), Thrown> {
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o777)
            .create(dir)
            .map_err(|e| Thrown(e.to_string()))?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    // One rename, so a reader never meets a half-written file.
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    fs::write(&tmp, content)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| Thrown(e.to_string()))
}

fn write_projects_file(data: &DataDir, file: &Map<String, Value>) -> Result<(), Thrown> {
    let text = json::stringify_pretty(&Value::Object(file.clone()));
    write(&data.projects(), &text)
}

/// Newest-used first, falling back to `createdAt`.
pub fn list_projects(data: &DataDir) -> Result<Vec<Value>, Thrown> {
    let file = read_projects_file(data)?;
    let mut keyed = Vec::new();
    for record in records(&file) {
        // It stays in the file; it is only not a project.
        if record.get("workDir").and_then(Value::as_str).is_none() {
            eprintln!(
                "[projects] a record with no folder is skipped: {}",
                record.get("id").unwrap_or(&Value::Null)
            );
            continue;
        }
        let used = record.get("lastUsedAt").filter(|v| !v.is_null());
        let used = used.or_else(|| record.get("createdAt"));
        keyed.push((used.and_then(Value::as_str).unwrap_or_default(), record));
    }
    keyed.sort_by(|a, b| js::locale_compare(b.0, a.0));
    Ok(keyed.into_iter().map(|(_, r)| r.clone()).collect())
}

/// `resolve(workDir)` of a stored record, from the original's own folder.
pub fn resolved_work_dir(ctx: &Ctx, record: &Value) -> Result<String, Thrown> {
    match record.get("workDir") {
        Some(Value::String(dir)) => Ok(nodefs::resolve(&ctx.server_dir, dir)),
        _ => Err(Thrown(
            "The list of projects holds a project without a folder.".into(),
        )),
    }
}

/// `validateProjectCwd`: the folder, or the status and text of the refusal.
pub fn validate_project_cwd(
    ctx: &Ctx,
    raw: Option<&str>,
) -> Result<Result<String, (u16, &'static str)>, Thrown> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Ok(Err((400, "workDir is required")));
    };
    if !raw.starts_with('/') {
        return Ok(Err((400, "workDir must be an absolute path")));
    }
    let resolved = nodefs::normalize(raw);
    for record in list_projects(&ctx.data_dir)? {
        if resolved_work_dir(ctx, &record)? == resolved {
            return Ok(Ok(resolved));
        }
    }
    Ok(Err((403, projects::NOT_OPENED)))
}

fn has_id(record: &Value, id: &Value) -> bool {
    json::strict_eq(record.get("id"), Some(id))
}

/// `getProject(id)`; `id` is whatever the file or the request held.
pub fn get_project(data: &DataDir, id: &Value) -> Result<Option<Value>, Thrown> {
    for record in records(&read_projects_file(data)?) {
        if has_id(record, id) {
            return Ok(Some(record.clone()));
        }
    }
    Ok(None)
}

/// `addProject({ name, workDir })`, with `work_dir` already resolved. `name` is
/// the request's own value.
pub fn add_project(data: &DataDir, name: Option<&Value>, work_dir: &str) -> Result<Value, Thrown> {
    let id = slugify_work_dir(work_dir);
    let now = js::now_iso();
    let trimmed = match name {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(js::trim(s).to_string()),
        Some(_) => return Err(Thrown("The name of a project must be a text.".into())),
    };
    let trimmed = trimmed.filter(|t| !t.is_empty());

    let _held = hold(data)?;
    let mut file = projects_to_change(data)?;
    let mut list = records(&file).to_vec();
    let wanted = Value::from(id.clone());
    let mut found = None;
    for (i, record) in list.iter().enumerate() {
        if has_id(record, &wanted) {
            found = Some(i);
            break;
        }
    }
    let record = if let Some(i) = found {
        let mut record = list[i].as_object().cloned().unwrap_or_default();
        if let Some(name) = trimmed {
            record.insert("name".into(), name.into());
        }
        record.insert("lastUsedAt".into(), now.into());
        let record = Value::Object(record);
        list[i] = record.clone();
        record
    } else {
        let base = nodefs::basename(work_dir);
        let name = trimmed.unwrap_or_else(|| {
            if base.is_empty() {
                id.clone()
            } else {
                base.to_string()
            }
        });
        let record = value!({
            "id": id,
            "name": name,
            "workDir": work_dir,
            "createdAt": now,
            "lastUsedAt": null,
        });
        list.push(record.clone());
        record
    };
    file.insert("projects".into(), Value::Array(list));
    write_projects_file(data, &file)?;
    Ok(record)
}

pub fn remove_project(data: &DataDir, id: &str) -> Result<bool, Thrown> {
    let _held = hold(data)?;
    let mut file = projects_to_change(data)?;
    let wanted = Value::from(id);
    let before = records(&file).len();
    let mut kept = Vec::with_capacity(before);
    for record in records(&file) {
        if !has_id(record, &wanted) {
            kept.push(record.clone());
        }
    }
    if kept.len() == before {
        return Ok(false);
    }
    file.insert("projects".into(), Value::Array(kept));
    write_projects_file(data, &file)?;
    if active_project_id(data) == wanted {
        write_active(data, &Value::Null)?;
    }
    Ok(true)
}

/// Bump `lastUsedAt` to now.
pub fn touch_project(data: &DataDir, id: &str) -> Result<(), Thrown> {
    let _held = hold(data)?;
    let mut file = projects_to_change(data)?;
    let wanted = Value::from(id);
    let mut list = records(&file).to_vec();
    for record in &mut list {
        if has_id(record, &wanted) {
            if let Some(map) = record.as_object_mut() {
                map.insert("lastUsedAt".into(), js::now_iso().into());
            }
            file.insert("projects".into(), Value::Array(list));
            return write_projects_file(data, &file);
        }
    }
    Ok(())
}

/// `getActiveProjectId`: whatever `projectId` holds, or `null`.
pub fn active_project_id(data: &DataDir) -> Value {
    match read_json(&active_file(data)) {
        Stored::Read(value) => value.get("projectId").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn write_active(data: &DataDir, id: &Value) -> Result<(), Thrown> {
    let text = json::stringify_pretty(&value!({ "projectId": id }));
    fsx::keep_unreadable(&active_file(data), Value::is_object).map_err(Thrown)?;
    write(&active_file(data), &text)
}

pub fn set_active_project_id(data: &DataDir, id: &Value) -> Result<(), Thrown> {
    let _held = lock();
    write_active(data, id)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyWorkDir {
    pub ok: bool,
    pub absolute_path: String,
    pub exists: bool,
    pub is_directory: bool,
    pub readable: bool,
    pub error: Option<String>,
}

pub fn verify_work_dir(ctx: &Ctx, raw: &str) -> VerifyWorkDir {
    let absolute_path = nodefs::resolve(&ctx.server_dir, raw);
    let mut out = VerifyWorkDir {
        ok: false,
        absolute_path,
        exists: false,
        is_directory: false,
        readable: false,
        error: None,
    };
    let Ok(meta) = fs::metadata(&out.absolute_path) else {
        out.error = Some("Path does not exist.".into());
        return out;
    };
    out.exists = true;
    if !meta.is_dir() {
        out.error = Some("Path is not a directory.".into());
        return out;
    }
    out.is_directory = true;
    out.readable = true;
    out.ok = true;
    out
}

/// The `workDir` of every registered project.
pub fn work_dirs(data: &DataDir) -> Vec<String> {
    projects::work_dirs(data)
}
