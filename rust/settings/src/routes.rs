//! The answers of the settings routes, apart from the web framework. The app
//! checks the client header and the declared size, parses the body, and hands
//! it over.

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::{js, json, paths, projects};
use serde_json::{Value, json};

use crate::auth::Secret;
use crate::project_write::WriteError;
use crate::skill_installer::{self, Thrown};
use crate::{
    Ctx, auth, honeycomb, library, models, plugin_installer, plugin_loader, registry, roles, show,
    skills, slash,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Json(u16, Value),
    /// What a throw in the original comes out as: status 500, empty body.
    Thrown,
    /// Only the original can answer: the change must reach its memory, or the
    /// input is one this reader would answer differently.
    Forward,
}

fn ok(value: Value) -> Reply {
    Reply::Json(200, value)
}

fn failed(status: u16, error: impl Into<String>) -> Reply {
    Reply::Json(status, json!({ "error": error.into() }))
}

fn thrown<T>(result: Result<T, Thrown>, then: impl FnOnce(T) -> Reply) -> Reply {
    result.map_or(Reply::Thrown, then)
}

/// A field of the body; reading one of `null` throws.
fn get<'a>(body: &'a Value, key: &str) -> Option<&'a Value> {
    body.as_object().and_then(|o| o.get(key))
}

fn text<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    get(body, key).and_then(Value::as_str)
}

/// `typeof v === "string" && v.trim() ? v.trim() : undefined`.
fn trimmed<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    text(body, key).map(js::trim).filter(|s| !s.is_empty())
}

fn strings<'a>(body: &'a Value, key: &str) -> Option<Vec<&'a str>> {
    let list = get(body, key)?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).collect())
}

/// `validateProjectCwd` of whatever the body or the query holds.
pub fn work_dir(ctx: &Ctx, raw: Option<&Value>) -> Result<PathBuf, Reply> {
    let data = paths::DataDir(ctx.data_dir.to_path_buf());
    projects::validate_project_cwd(&data, raw.and_then(Value::as_str))
        .map(PathBuf::from)
        .map_err(|(status, message)| failed(status, message))
}

fn query_dir(ctx: &Ctx, raw: Option<&str>) -> Result<PathBuf, Reply> {
    work_dir(ctx, raw.map(Value::from).as_ref())
}

macro_rules! or_reply {
    ($e:expr) => {
        match $e {
            Ok(value) => value,
            Err(reply) => return reply,
        }
    };
}

/// A write that failed: the original throws.
macro_rules! or_thrown {
    ($e:expr) => {
        match $e {
            Ok(value) => value,
            Err(_) => return Reply::Thrown,
        }
    };
}

// ── /api/models and /api/models/roles ──

pub fn get_models(ctx: &Ctx) -> Reply {
    ok(models::list_models(ctx).to_json())
}

pub fn get_roles(ctx: &Ctx) -> Reply {
    ok(json!({ "roles": roles::describe(ctx) }))
}

/// The supervisor's choices are held by whoever runs it: with the original
/// behind the door a change to one is its to make.
pub fn put_roles(ctx: &Ctx, body: &Value) -> Reply {
    put_roles_as(ctx, body, false)
}

pub fn put_roles_as(ctx: &Ctx, body: &Value, runs_supervisor: bool) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let spread = json::spread(body);
    let input = spread.get("roles").cloned().unwrap_or(Value::Null);
    let input = if input.is_null() { json!({}) } else { input };
    let next = match roles::validate(&input) {
        Ok(next) => next,
        Err(roles::Invalid::Thrown) => return Reply::Thrown,
        Err(roles::Invalid::Errors(errors)) => return failed(400, errors.join("; ")),
    };
    if !runs_supervisor && next.get("supervisor") != roles::read_models(ctx).get("supervisor") {
        return Reply::Forward;
    }
    or_thrown!(roles::write_models(ctx, &next));
    get_roles(ctx)
}

pub fn patch_roles(ctx: &Ctx, body: &Value) -> Reply {
    patch_roles_as(ctx, body, false)
}

pub fn patch_roles_as(ctx: &Ctx, body: &Value, runs_supervisor: bool) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let Some(role) = text(body, "role").filter(|r| roles::is_role(r)) else {
        return failed(400, "role must be a known helper role");
    };
    let model = get(body, "model");
    if let Some(effort) = get(body, "effort") {
        if model.is_some() {
            return failed(400, "set model or effort, not both");
        }
        if !roles::EFFORT_ROLES.contains(&role) {
            return failed(400, format!("{role} has no effort setting"));
        }
        if !effort.is_null() && !roles::is_effort_rung(effort) {
            return failed(400, "effort must be low, medium, high, xhigh, max or null");
        }
        if !runs_supervisor && roles::read_efforts(ctx).get(role).unwrap_or(&Value::Null) != effort
        {
            return Reply::Forward;
        }
        or_thrown!(roles::set_effort(ctx, role, effort.as_str()));
        return get_roles(ctx);
    }
    let model = match model {
        Some(Value::Null) => None,
        Some(Value::String(m)) => Some(m.as_str()),
        _ => return failed(400, "model must be a model id or null"),
    };
    let model = model.filter(|m| !m.is_empty());
    if let Some(m) = model {
        let mut one = serde_json::Map::new();
        one.insert(role.into(), m.into());
        match roles::validate(&Value::Object(one)) {
            Ok(_) => {}
            Err(roles::Invalid::Thrown) => return Reply::Thrown,
            Err(roles::Invalid::Errors(errors)) => return failed(400, errors.join("; ")),
        }
    }
    let stored = roles::read_models(ctx);
    let before = stored.get(role).and_then(Value::as_str);
    if !runs_supervisor && role == "supervisor" && before != model {
        return Reply::Forward;
    }
    or_thrown!(roles::set_model(ctx, role, model));
    get_roles(ctx)
}

// ── /api/auth/config ──

pub const AUTH_MAX_BYTES: f64 = 8192.0;

pub fn get_auth(ctx: &Ctx) -> Reply {
    // Opened after `claude auth login`: the next turn asks for the models again.
    models::forget_failures(ctx);
    ok(auth::payload(ctx))
}

pub fn post_auth(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let mode = text(body, "mode");
    let Some(mode) = mode.filter(|m| matches!(*m, "cli" | "api-key")) else {
        return failed(400, "mode must be 'cli' or 'api-key'");
    };
    let key = text(body, "apiKey").filter(|k| !k.is_empty());
    if mode == "api-key" && key.is_none() {
        return failed(400, "apiKey is required when mode is api-key");
    }
    let provider = text(body, "provider").filter(|p| *p == "openrouter");
    match auth::write_config(ctx, mode, provider, key, &js::now_iso()) {
        Ok(()) => ok(auth::payload(ctx)),
        Err(auth::WriteError::Refused(message)) => failed(400, message),
        Err(auth::WriteError::Thrown) => Reply::Thrown,
    }
}

pub fn delete_auth(ctx: &Ctx) -> Reply {
    let Ok(removed) = auth::delete_config(ctx) else {
        return Reply::Thrown;
    };
    let mut body = auth::payload(ctx);
    if let Some(map) = body.as_object_mut() {
        map.insert("removed".into(), removed.into());
    }
    ok(body)
}

// ── /api/honeycomb/test ──

pub fn honeycomb_test(ctx: &Ctx, sandbox: &marvin_files::ctx::Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let Some(cwd) = text(body, "cwd").filter(|c| !c.is_empty()) else {
        return failed(400, "cwd required");
    };
    use marvin_files::fs_sandbox;
    match fs_sandbox::check_fs_path(sandbox, cwd, cwd, true, true) {
        Err(why) => failed(500, why.0),
        Ok(Err(refusal)) => outside(refusal.error, cwd),
        Ok(Ok(found)) => match honeycomb::test(ctx, Path::new(&found.absolute_path), body) {
            Some((status, value)) => Reply::Json(status, value),
            None => Reply::Thrown,
        },
    }
}

// ── /api/honeycomb/config ──

pub const HONEYCOMB_MAX_UNITS: usize = 8 * 1024;

/// The masked config and the telemetry status, as the pane reads both.
fn honeycomb_view(ctx: &Ctx, work_dir: Option<&Path>) -> Value {
    let mut view = honeycomb::config_status(ctx, work_dir);
    if let Value::Object(map) = &mut view {
        let (_, status) = honeycomb::telemetry_env(ctx, work_dir, ctx.env);
        map.insert("telemetry".into(), status);
    }
    view
}

fn outside(error: marvin_files::fs_sandbox::SandboxError, cwd: &str) -> Reply {
    let reason = marvin_files::fs_sandbox::describe(error, cwd);
    Reply::Json(400, json!({ "error": error.code(), "reason": reason }))
}

/// `validateFsPath` of a folder that is its own root.
fn own_folder(sandbox: &marvin_files::ctx::Ctx, cwd: &str) -> Result<String, Reply> {
    match marvin_files::fs_sandbox::check_fs_path(sandbox, cwd, cwd, true, true) {
        Err(why) => Err(failed(500, why.0)),
        Ok(Err(refusal)) => Err(outside(refusal.error, cwd)),
        Ok(Ok(found)) => Ok(found.absolute_path),
    }
}

pub fn get_honeycomb(ctx: &Ctx, sandbox: &marvin_files::ctx::Ctx, cwd: Option<&str>) -> Reply {
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
        return ok(honeycomb_view(ctx, None));
    };
    let dir = or_reply!(own_folder(sandbox, cwd));
    ok(honeycomb_view(ctx, Some(Path::new(&dir))))
}

pub fn post_honeycomb(ctx: &Ctx, sandbox: &marvin_files::ctx::Ctx, raw: &[u8]) -> Reply {
    let raw = String::from_utf8_lossy(raw);
    if js::len(&raw) > HONEYCOMB_MAX_UNITS {
        return failed(413, "body-too-large");
    }
    let Some(body) = json::parse(&raw) else {
        return failed(400, "invalid JSON body");
    };
    if body.is_null() {
        return Reply::Thrown;
    }
    let given = |k: &str| text(&body, k).filter(|v| !v.is_empty());
    let (Some(cwd), Some(key), Some(environment)) =
        (given("cwd"), given("apiKey"), given("environment"))
    else {
        return failed(400, "cwd, apiKey, environment required");
    };
    let dataset = text(&body, "dataset").map(js::trim);
    let asked = text(&body, "apiUrl").map(js::trim);
    let dir = or_reply!(own_folder(sandbox, cwd));
    let dir = Path::new(&dir);

    // Without a cluster of the user's own, the one that takes the key is saved.
    let picked = asked.is_some_and(|u| !u.is_empty() && u != honeycomb::DEFAULT_API_URL);
    let found = (!picked)
        .then(|| {
            let key = Secret::new(key);
            let both = [honeycomb::DEFAULT_API_URL, honeycomb::EU_API_URL];
            honeycomb::probe(ctx, &key, &both).found
        })
        .flatten()
        .map(|(url, _)| url);
    let detected = found
        .as_deref()
        .is_some_and(|u| u != honeycomb::DEFAULT_API_URL);
    let written = honeycomb::write_config(&honeycomb::WriteInput {
        work_dir: dir,
        api_key: key,
        environment,
        dataset,
        api_url: found.as_deref().or(asked),
    });
    match written {
        Err(refused) => Reply::Json(
            if refused.error == "io-error" {
                500
            } else {
                400
            },
            json!({ "error": refused.error, "detail": refused.detail }),
        ),
        Ok(path) => ok(json!({
            "ok": true,
            "path": show(&path),
            "regionAutoDetected": detected,
            "status": honeycomb_view(ctx, Some(dir)),
        })),
    }
}

pub fn delete_honeycomb(ctx: &Ctx, sandbox: &marvin_files::ctx::Ctx, cwd: Option<&str>) -> Reply {
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
        return failed(400, "cwd required");
    };
    let dir = or_reply!(own_folder(sandbox, cwd));
    let dir = Path::new(&dir);
    let removed = honeycomb::delete_config(dir);
    ok(json!({ "ok": true, "removed": removed, "status": honeycomb_view(ctx, Some(dir)) }))
}

// ── /api/skills… ──

pub const PARK_MAX_BYTES: f64 = 8192.0;
pub const ENABLE_MAX_BYTES: f64 = 16384.0;

pub fn get_skills(ctx: &Ctx, raw: Option<&str>) -> Reply {
    let dir = or_reply!(query_dir(ctx, raw));
    match skills::compute_active(ctx, &dir) {
        Ok((active, explicit, index)) => {
            let mut body = index.to_json();
            if let Some(map) = body.as_object_mut() {
                map.insert(
                    "enablement".into(),
                    json!({ "active": active, "explicit": explicit, "core": skills::CORE_SKILLS }),
                );
            }
            ok(body)
        }
        Err(message) => failed(500, format!("failed to build skills index: {message}")),
    }
}

const CONTENT_CAP: u64 = 1 << 20;

fn under(target: &Path, root: &Path) -> bool {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| paths::resolve(p));
    real(target).starts_with(real(root))
}

/// `<workDir>/.marvin/skills`, unless a link leads it out of the project.
fn project_skills_root(work_dir: &Path) -> Option<PathBuf> {
    let root = skills::project_dir(work_dir);
    let Ok(real) = fs::canonicalize(&root) else {
        // No such folder: nothing under it can be read.
        return Some(root);
    };
    let project = fs::canonicalize(work_dir).ok()?;
    (real != project && real.starts_with(project)).then_some(real)
}

pub fn get_content(ctx: &Ctx, target: Option<&str>, project: Option<&str>) -> Reply {
    let Some(target) = target.filter(|t| !t.is_empty()) else {
        return failed(400, "path required");
    };
    let target = paths::resolve(&ctx.cwd.join(target));
    let allowed = under(&target, &skills::user_global_dir(ctx))
        || project
            .filter(|w| !w.is_empty())
            .and_then(|w| project_skills_root(&ctx.cwd.join(w)))
            .is_some_and(|root| under(&target, &root));
    if !allowed {
        return failed(
            403,
            "path is not under any allowed skills root (~/.claude/skills or <workDir>/.marvin/skills)",
        );
    }
    let Ok(meta) = fs::metadata(&target) else {
        return failed(404, "not-found");
    };
    if !meta.is_file() {
        return failed(400, "not-a-file");
    }
    if meta.len() > CONTENT_CAP {
        return Reply::Json(
            413,
            json!({ "error": "too-large", "size": meta.len(), "cap": CONTENT_CAP }),
        );
    }
    match marvin_base::fsx::read_text(&target) {
        Ok(content) => ok(json!({ "path": show(&target), "size": meta.len(), "content": content })),
        Err(e) => failed(500, marvin_base::fsx::node_error(&e, "open", &target)),
    }
}

pub fn park(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let dir = or_reply!(work_dir(ctx, get(body, "workDir")));
    let note = text(body, "note").filter(|n| !n.is_empty() && js::len(n) < 500);
    let mut parked = strings(body, "parkedNames").unwrap_or_default();
    parked.truncate(50);
    let written = skills::write_audit_decision(&dir, note, &parked, &js::now_iso());
    let (path, line) = or_thrown!(written);
    ok(json!({ "ok": true, "skillsMdPath": show(&path), "line": line }))
}

pub fn unpark(ctx: &Ctx, raw: Option<&str>) -> Reply {
    let dir = or_reply!(query_dir(ctx, raw));
    ok(json!({ "ok": true, "removed": skills::clear_audit_decision(&dir) }))
}

/// A refused project write is the user's to read; a failed one throws.
fn saved(result: Result<(), WriteError>) -> Result<(), Reply> {
    result.map_err(|e| match e {
        WriteError::Refused(message) => failed(400, message),
        WriteError::Failed(message) => failed(500, message),
    })
}

/// A string field, trimmed; anything else but an absent or `null` one throws.
fn optional_text<'a>(body: &'a Value, key: &str) -> Result<Option<&'a str>, Reply> {
    match get(body, key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(js::trim(s))),
        Some(_) => Err(Reply::Thrown),
    }
}

fn is_skill_folder(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() <= 80
        && b.first()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn scaffold(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let dir = or_reply!(work_dir(ctx, get(body, "workDir")));
    let name = or_reply!(optional_text(body, "name"));
    let description = or_reply!(optional_text(body, "description"));
    let content = or_reply!(optional_text(body, "body"));
    let Some(name) = name.filter(|n| is_skill_folder(n)) else {
        return failed(400, "name must be kebab-case, 1-80 chars, [a-z0-9-]");
    };
    let Some(description) = description.filter(|d| !d.is_empty()) else {
        return failed(400, "description required");
    };
    let Some(content) = content.filter(|c| !c.is_empty()) else {
        return failed(400, "body required");
    };
    let folder = skills::project_dir(&dir).join(name);
    let file = folder.join("SKILL.md");
    if file.exists() {
        let path = show(&file);
        return Reply::Json(
            409,
            json!({ "error": "skill already exists", "path": path }),
        );
    }
    or_thrown!(crate::mkdirs(&folder));
    let escaped = description
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ");
    let text = format!("---\nname: {name}\ndescription: \"{escaped}\"\n---\n\n{content}\n");
    or_thrown!(crate::write_file(&file, text));
    ok(json!({ "ok": true, "path": show(&file), "name": name }))
}

fn project_scope(ctx: &Ctx, body: &Value) -> Result<(bool, Option<PathBuf>), Reply> {
    let project = text(body, "scope") == Some("project-local");
    let dir = if project {
        Some(work_dir(ctx, get(body, "workDir"))?)
    } else {
        None
    };
    Ok((project, dir))
}

pub fn add_skill(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let Some(url) = trimmed(body, "url") else {
        return failed(400, "`url` is required");
    };
    let (project, dir) = or_reply!(project_scope(ctx, body));
    let input = skill_installer::Add {
        url,
        project,
        work_dir: dir.as_deref(),
        only: strings(body, "only"),
        plugin: trimmed(body, "plugin"),
    };
    thrown(skill_installer::add(ctx, &input), |result| {
        let error = result["error"].as_str().unwrap_or("add failed");
        if result["ok"] == true {
            ok(result)
        } else if let Some(code) = result["code"].as_str() {
            Reply::Json(409, json!({ "error": error, "code": code }))
        } else {
            failed(400, error)
        }
    })
}

pub fn enable_skills(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let dir = or_reply!(work_dir(ctx, get(body, "workDir")));
    let Some(enabled) = strings(body, "enabled") else {
        return failed(400, "`enabled` must be an array of skill names");
    };
    let enabled: Vec<String> = enabled.into_iter().map(str::to_string).collect();
    or_reply!(saved(skills::set_enabled(&dir, &enabled, &js::now_iso())));
    let (active, explicit, _) = or_thrown!(skills::compute_active(ctx, &dir));
    ok(json!({ "ok": true, "active": active, "explicit": explicit }))
}

// ── /api/plugins… ──

pub const PLUGINS_MAX_BYTES: f64 = 16384.0;
pub const INSTALL_MAX_BYTES: f64 = 8192.0;

pub fn get_plugins(ctx: &Ctx, raw: Option<&str>) -> Reply {
    let dir = or_reply!(query_dir(ctx, raw.map(js::trim)));
    thrown(plugin_loader::list_installed(ctx, &dir), |plugins| {
        thrown(plugin_installer::catalog(ctx), |catalog| {
            let mut body = json!({ "plugins": plugins, "catalog": catalog });
            // Why the list is empty, when the registry cannot be read.
            if let (Err(problem), Some(map)) = (registry::read(ctx), body.as_object_mut()) {
                map.insert("error".into(), problem.into());
            }
            ok(body)
        })
    })
}

pub fn post_plugins(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let dir = or_reply!(work_dir(ctx, get(body, "workDir")));
    let Some(enabled) = strings(body, "enabled") else {
        return failed(400, "`enabled` must be an array of plugin names");
    };
    let enabled: Vec<String> = enabled.into_iter().map(str::to_string).collect();
    or_reply!(saved(plugin_loader::set_enabled(&dir, &enabled)));
    thrown(plugin_loader::list_installed(ctx, &dir), |plugins| {
        ok(json!({ "ok": true, "plugins": plugins }))
    })
}

fn installed(result: Value) -> Reply {
    if result["ok"] == true {
        ok(result)
    } else {
        failed(400, result["error"].as_str().unwrap_or("install failed"))
    }
}

pub fn install_plugin(ctx: &Ctx, body: &Value) -> Reply {
    if body.is_null() {
        return Reply::Thrown;
    }
    let plugin = text(body, "plugin").map(js::trim).filter(|p| !p.is_empty());
    if let Some(market) = trimmed(body, "marketplace") {
        let Some(plugin) = plugin else {
            return failed(400, "`plugin` is required with `marketplace`");
        };
        let result = plugin_installer::install_from_marketplace(ctx, market, plugin);
        return thrown(result, installed);
    }
    let Some(url) = trimmed(body, "url") else {
        return failed(400, "`url` (or `marketplace` + `plugin`) is required");
    };
    thrown(
        plugin_installer::install_from_git(ctx, url, plugin),
        installed,
    )
}

// ── /api/library… (ADR-0154) ──

pub const LIBRARY_MAX_BYTES: f64 = 65536.0;

/// The project of a request that may have none: only its own skills need one.
fn own_dir(ctx: &Ctx, raw: Option<&Value>) -> Result<Option<PathBuf>, Reply> {
    match raw.and_then(Value::as_str).map(js::trim) {
        None | Some("") => Ok(None),
        Some(dir) => work_dir(ctx, Some(&dir.into())).map(Some),
    }
}

fn no(no: library::No) -> Reply {
    Reply::Json(no.status, json!({ "error": no.message, "code": no.code }))
}

/// What was done, and the state after it.
fn after(ctx: &Ctx, dir: Option<&Path>, done: Result<Value, library::No>) -> Reply {
    match done {
        Ok(mut answer) => {
            answer["state"] = library::status(ctx, dir);
            ok(answer)
        }
        Err(e) => no(e),
    }
}

pub fn get_library(ctx: &Ctx, raw: Option<&str>) -> Reply {
    let dir = or_reply!(own_dir(ctx, raw.map(Value::from).as_ref()));
    ok(library::status(ctx, dir.as_deref()))
}

/// `{ ids?, workDir? }`
pub fn check_library(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let ids = strings(body, "ids");
    let done = library::check(ctx, dir.as_deref(), ids.as_deref());
    after(ctx, dir.as_deref(), done.map(|()| json!({ "ok": true })))
}

/// `{ id, workDir? }`
pub fn preview_library(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let Some(id) = trimmed(body, "id") else {
        return failed(400, "`id` is required");
    };
    library::preview(ctx, dir.as_deref(), id).map_or_else(no, ok)
}

/// `{ id, tree, base, replace?, workDir? }` or `{ all: [{ id, tree }], workDir? }`
pub fn apply_library(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let dir = dir.as_deref();
    if let Some(all) = get(body, "all").and_then(Value::as_array) {
        let shown: Vec<(&str, &str)> = all
            .iter()
            .filter_map(|one| Some((text(one, "id")?, text(one, "tree")?)))
            .collect();
        let results = library::apply_all(ctx, dir, &shown);
        return after(ctx, dir, Ok(json!({ "ok": true, "results": results })));
    }
    let (Some(id), Some(tree), Some(base)) =
        (text(body, "id"), text(body, "tree"), text(body, "base"))
    else {
        return failed(
            400,
            "`id`, `tree` and `base` of the version that was shown are required",
        );
    };
    let yes = library::Yes {
        id,
        tree,
        base,
        replace: get(body, "replace") == Some(&Value::Bool(true)),
    };
    let done = library::apply(ctx, dir, &yes);
    after(ctx, dir, done.map(|()| json!({ "ok": true })))
}

/// `{ id, kept, replace?, workDir? }`
pub fn library_back(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let (Some(id), Some(kept)) = (text(body, "id"), text(body, "kept")) else {
        return failed(400, "`id` and `kept` are required");
    };
    let replace = get(body, "replace") == Some(&Value::Bool(true));
    let done = library::back(ctx, dir.as_deref(), id, kept, replace);
    after(ctx, dir.as_deref(), done.map(|()| json!({ "ok": true })))
}

/// `{ id, workDir? }`
pub fn library_remove(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let Some(id) = trimmed(body, "id") else {
        return failed(400, "`id` is required");
    };
    let done = library::remove(ctx, id);
    after(ctx, dir.as_deref(), done.map(|()| json!({ "ok": true })))
}

/// `{ confirm: [ids] | true }`, `{ id, url }` or `{ compare: url }`
pub fn library_source(ctx: &Ctx, body: &Value) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let at = dir.as_deref();
    let done = if let Some(url) = trimmed(body, "compare") {
        library::compare(ctx, at, url).map(|n| json!({ "ok": true, "found": n }))
    } else if let (Some(id), Some(url)) = (trimmed(body, "id"), trimmed(body, "url")) {
        library::set_source(ctx, at, id, url).map(|()| json!({ "ok": true }))
    } else {
        let ids = match get(body, "confirm") {
            Some(Value::Bool(true)) => None,
            Some(Value::Array(_)) => strings(body, "confirm"),
            _ => return failed(400, "`confirm`, `compare` or `id` with `url` is required"),
        };
        library::confirm(ctx, at, ids.as_deref()).map(|n| json!({ "ok": true, "recorded": n }))
    };
    after(ctx, at, done)
}

/// `{ look }` or `{ id, auto?, hold?, skip?, workDir? }`. `owned` is whether
/// the request is shown to be the user's: without that nothing may be let to
/// update by itself.
pub fn library_prefs(ctx: &Ctx, body: &Value, owned: bool) -> Reply {
    let dir = or_reply!(own_dir(ctx, get(body, "workDir")));
    let flag = |key: &str| get(body, key).and_then(Value::as_bool);
    let done = if let Some(look) = flag("look") {
        library::set_look(ctx, look)
    } else {
        let Some(id) = trimmed(body, "id") else {
            return failed(400, "`id` or `look` is required");
        };
        let prefs = library::Prefs {
            auto: flag("auto"),
            hold: flag("hold"),
            skip: text(body, "skip"),
        };
        if prefs.auto == Some(true) && !owned {
            return Reply::Json(
                403,
                json!({
                    "error": "Only the MARVIN app can let something update by itself.",
                    "code": "user-only",
                }),
            );
        }
        library::set_prefs(ctx, dir.as_deref(), id, &prefs)
    };
    after(ctx, dir.as_deref(), done.map(|()| json!({ "ok": true })))
}

// ── /api/commands ──

pub struct CommandsQuery<'a> {
    pub project_id: Option<&'a str>,
    pub work_dir: Option<&'a str>,
    pub q: Option<&'a str>,
}

pub fn commands(ctx: &Ctx, query: &CommandsQuery) -> Reply {
    let Some(project_id) = query.project_id.map(js::trim).filter(|p| !p.is_empty()) else {
        return failed(400, "projectId is required");
    };
    let mut filesystem = Vec::new();
    if let Some(dir) = query.work_dir.map(js::trim).filter(|w| !w.is_empty())
        && let Ok(dir) = query_dir(ctx, Some(dir))
    {
        filesystem = slash::filesystem_catalog(ctx, &dir);
    }
    let captured = slash::read(ctx, project_id);
    let known = captured.as_ref().map_or(&[][..], |c| &c.commands);
    let all = slash::merge(known, &filesystem);
    let q = query.q.unwrap_or_default();
    let result = if q.is_empty() {
        all
    } else {
        slash::filter(&all, q, 60)
    };
    models::telemetry(json!({
        "kind": "commands.query",
        "q": q,
        "returned": result.len(),
        "top": result.iter().take(3).map(|c| c.name.clone()).collect::<Vec<_>>(),
        "at": js::now_iso(),
    }));
    ok(json!({
        "commands": result.iter().map(slash::Command::to_json).collect::<Vec<_>>(),
        "capturedAt": captured.as_ref().map(|c| c.captured_at.clone()),
        "sources": { "captured": known.len(), "filesystem": filesystem.len() },
    }))
}
