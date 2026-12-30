//! `/api/files/{tree,content,raw,search,status,reveal}`.

use marvin_base::spawn::Start as _;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::{fsx, js};
use marvin_policy::read_git::READ_GIT_ARGS;
use serde_json::{Map, Value, json};

use crate::ctx::Ctx;
use crate::file_tree::{TreeOptions, file_tree_json};
use crate::fs_sandbox::{self, CheckErr, CheckOk, SandboxError, describe};
use crate::nodefs;
use crate::proc;
use crate::reply::{Reply, Step, stop};
use crate::routes::{Query, body_of};
use crate::shared_run::SharedRuns;

/// Cap for the in-editor preview.
pub const CONTENT_MAX: u64 = 4 * 1024 * 1024;
const RAW_MAX: u64 = 10 * 1024 * 1024;
const MAX_FILES: usize = 500;
const MAX_MATCHES_PER_FILE: u32 = 50;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(10);

/// One walk for everybody asking for the same tree.
pub type Walks = SharedRuns<Arc<Vec<u8>>>;

fn required<'a>(query: &'a Query, key: &str) -> Option<&'a str> {
    query.get(key).filter(|v| !v.is_empty())
}

fn cwd_and_path(query: &Query) -> Step<(&str, &str)> {
    match (required(query, "cwd"), required(query, "path")) {
        (Some(cwd), Some(path)) => Ok((cwd, path)),
        _ => stop(Reply::error(400, "cwd and path required")),
    }
}

fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

/// The project folder itself as the thing checked, off the async threads.
async fn check_root(ctx: Arc<Ctx>, cwd: String) -> Step<Result<CheckOk, CheckErr>> {
    let done = tokio::task::spawn_blocking(move || {
        fs_sandbox::check_fs_path(&ctx, &cwd, &cwd, true, true)
    })
    .await;
    match done {
        Ok(Ok(checked)) => Ok(checked),
        Ok(Err(why)) => Err(why.into()),
        Err(_) => stop(Reply::thrown()),
    }
}

/// `Number(process.env.X) || fallback`.
fn env_number(ctx: &Ctx, name: &str, fallback: f64) -> f64 {
    let value = ctx.var(name).map_or(f64::NAN, js::number);
    if value == 0.0 || value.is_nan() {
        fallback
    } else {
        value
    }
}

pub async fn tree(ctx: Arc<Ctx>, walks: &Walks, query: Query) -> Reply {
    // A whole number of levels; anything else (`NaN`, `Infinity`, `-1`) would
    // lift the cap, so it keeps the default.
    let depth = query
        .get("depth")
        .filter(|raw| !js::trim(raw).is_empty())
        .map(js::number)
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 0.0)
        .unwrap_or_else(|| env_number(&ctx, "MARVIN_TREE_MAX_DEPTH", 10.0));
    let Some(cwd) = required(&query, "cwd") else {
        return Reply::error(400, "cwd required");
    };
    let check = match check_root(ctx.clone(), cwd.to_string()).await {
        Ok(Ok(check)) => check,
        Ok(Err(refused)) => {
            use SandboxError::*;
            let status = match refused.error {
                NotFound => 404,
                IsDirectory | NotADirectory | SymlinkRejected | SymlinkEscapesCwd
                | PathEscapesCwd => 400,
                _ => 500,
            };
            return fs_sandbox::refused(status, refused.error, cwd);
        }
        Err(reply) => return *reply,
    };
    if !check.is_directory {
        return Reply::error(400, marvin_base::projects::NOT_A_FOLDER);
    }
    let root = check.absolute_path;
    let opts = TreeOptions {
        depth,
        max_entries: env_number(&ctx, "MARVIN_TREE_MAX_ENTRIES", f64::INFINITY),
    };
    let key = format!("{root}\0{depth}");
    let body = walks
        .join(&key, move |cancel| async move {
            let done =
                tokio::task::spawn_blocking(move || file_tree_json(&root, &opts, &cancel)).await;
            Arc::new(done.unwrap_or_default())
        })
        .await;
    match body {
        Some(body) if !body.is_empty() => {
            Reply::new(200, body.to_vec()).header("content-type", "application/json")
        }
        _ => Reply::thrown(),
    }
}

/// The first `size` bytes, zeros where the file has become shorter.
fn read_prefix(path: &str, size: u64) -> std::io::Result<Vec<u8>> {
    let mut file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.by_ref().take(size).read_to_end(&mut buf)?;
    buf.resize(size as usize, 0);
    Ok(buf)
}

fn looks_binary(buf: &[u8]) -> bool {
    let sample = &buf[..buf.len().min(4096)];
    let mut odd = 0;
    for &c in sample {
        if c == 0 {
            odd = sample.len();
            break;
        }
        if c < 9 || (c > 13 && c < 32) {
            odd += 1;
        }
    }
    !sample.is_empty() && odd as f64 / sample.len() as f64 > 0.3
}

fn refused(status: u16, check: &CheckErr, target: &str) -> Reply {
    let body = json!({
        "error": check.error.code(),
        "message": describe(check.error, target),
    });
    Reply::json(status, &body)
}

/// Blocking.
pub fn content(ctx: &Ctx, query: &Query) -> Reply {
    answer(content_step(ctx, query))
}

fn content_step(ctx: &Ctx, query: &Query) -> Step<Reply> {
    let (cwd, file) = cwd_and_path(query)?;
    let check = match fs_sandbox::check_view_path(ctx, cwd, file, None)? {
        Ok(check) => check,
        Err(e) => {
            use SandboxError::*;
            let status = match e.error {
                NotFound => 404,
                PathEscapesCwd | SymlinkRejected | SymlinkEscapesCwd | IsDirectory
                | NotRegularFile => 400,
                _ => 500,
            };
            return Ok(refused(status, &e, file));
        }
    };
    let target = check.absolute_path.as_str();
    let failed = || Reply::error(500, "failed to read");
    let Ok(stat) = fs::metadata(target) else {
        return Ok(failed());
    };
    let size = stat.len();
    let truncated = size > CONTENT_MAX;
    let Ok(buf) = read_prefix(target, size.min(CONTENT_MAX)) else {
        return Ok(failed());
    };
    let binary = looks_binary(&buf);
    let body = json!({
        "path": target,
        "size": size,
        "mtime": fsx::mtime_ms(&stat),
        "maxSize": CONTENT_MAX,
        "binary": binary,
        "truncated": truncated,
        "readOnly": check.outside_project,
        "content": if binary { Value::Null } else { String::from_utf8_lossy(&buf).into() },
    });
    Ok(Reply::ok(&body))
}

fn mime_for(path: &str) -> Option<&'static str> {
    let ext = nodefs::extname(path);
    Some(
        match ext.get(1..).unwrap_or_default().to_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "svg" => "image/svg+xml",
            "ico" => "image/x-icon",
            "bmp" => "image/bmp",
            "heic" => "image/heic",
            "pdf" => "application/pdf",
            _ => return None,
        },
    )
}

/// Blocking.
pub fn raw(ctx: &Ctx, query: &Query) -> Reply {
    answer(raw_step(ctx, query))
}

fn raw_step(ctx: &Ctx, query: &Query) -> Step<Reply> {
    let (cwd, target) = cwd_and_path(query)?;
    let check = match fs_sandbox::check_view_path(ctx, cwd, target, None)? {
        Ok(check) => check,
        Err(e) => {
            let status = match e.error {
                SandboxError::NotFound => 404,
                SandboxError::IoError => 500,
                _ => 400,
            };
            return Ok(refused(status, &e, target));
        }
    };
    let path = check.absolute_path.as_str();
    let Some(mime) = mime_for(path) else {
        return Ok(Reply::error(415, "unsupported-mime"));
    };
    let failed = |e: &std::io::Error, syscall: &str| {
        let detail = nodefs::thrown(e, syscall, &[path]);
        Reply::json(500, &json!({ "error": "io-error", "detail": detail }))
    };
    let size = match fs::metadata(path) {
        Ok(stat) => stat.len(),
        Err(e) => return Ok(failed(&e, "stat")),
    };
    if size > RAW_MAX {
        let body = json!({ "error": "too-large", "size": size, "cap": RAW_MAX });
        return Ok(Reply::json(413, &body));
    }
    match fs::read(path) {
        Ok(bytes) => Ok(Reply::new(200, bytes)
            .header("content-type", mime)
            .header("content-length", size.to_string())
            .header("cache-control", "private, max-age=30")),
        Err(e) => Ok(failed(&e, "open")),
    }
}

/// Blocking. The CSRF check comes first.
pub fn reveal(ctx: &Ctx, body: &[u8]) -> Reply {
    answer(reveal_step(ctx, body))
}

fn reveal_step(ctx: &Ctx, body: &[u8]) -> Step<Reply> {
    let body = body_of(body, "invalid JSON body")?;
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let (Some(cwd), Some(target)) = (text("cwd"), text("path")) else {
        return Ok(Reply::error(400, "cwd and path required"));
    };
    let check = match fs_sandbox::check_fs_path(ctx, cwd, target, true, true)? {
        Ok(check) => check,
        Err(e) => return Ok(fs_sandbox::refused(400, e.error, target)),
    };
    let path = check.absolute_path;
    let (platform, program, args) = if cfg!(target_os = "macos") {
        ("darwin", "open", vec!["-R".to_string(), path.clone()])
    } else {
        // No universal "select": open the folder that holds it.
        let folder = if check.is_directory {
            path.clone()
        } else {
            nodefs::dirname(&path).to_string()
        };
        ("linux", "xdg-open", vec![folder])
    };
    let child = marvin_base::spawn::command(
        program,
        ctx.env
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str()),
    )
    .args(args)
    .env_clear()
    .envs(ctx.env.iter().map(|(k, v)| (k, v)))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .process_group(0)
    .start();
    // Not waited for by the answer; reaped when it ends.
    if let Ok(mut child) = child {
        std::thread::spawn(move || child.wait());
    }
    Ok(Reply::ok(
        &json!({ "ok": true, "platform": platform, "revealed": path }),
    ))
}

struct Found {
    file: String,
    matches: Vec<Value>,
}

pub async fn search(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(search_step(ctx, query).await)
}

async fn search_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let flag = |key: &str| query.get(key) == Some("1");
    let q = query.get("q").unwrap_or_default().to_string();
    let globs: Vec<String> = query
        .get("include")
        .unwrap_or_default()
        .split(',')
        .map(|s| js::trim(s).to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    if js::trim(&q).is_empty() {
        return Ok(Reply::ok(&json!({ "results": [], "truncated": false })));
    }
    let root = match check_root(ctx.clone(), cwd.to_string()).await? {
        Ok(check) => check.absolute_path,
        Err(e) => return stop(fs_sandbox::refused(400, e.error, cwd)),
    };

    let program = ctx.var("RG_PATH").unwrap_or("rg");
    let mut command = proc::command(&ctx, program, &root);
    command.args(["--json", "--max-count"]);
    command.arg(MAX_MATCHES_PER_FILE.to_string());
    command.args(["--max-filesize", "2M", "--max-depth", "20"]);
    if !flag("caseSensitive") {
        command.arg("--ignore-case");
    }
    if flag("wholeWord") {
        command.arg("--word-regexp");
    }
    if !flag("useRegex") {
        command.arg("--fixed-strings");
    }
    for glob in &globs {
        command.args(["--glob", glob]);
    }
    command.args(["--", &q, &root]);

    let Ok(output) = proc::run(command, SEARCH_TIMEOUT).await else {
        return stop(Reply::thrown());
    };
    if output.timed_out {
        return stop(Reply::error(504, "search timed out"));
    }

    let mut found: Vec<Found> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut truncated = false;
    for line in String::from_utf8_lossy(&output.stdout).split('\n') {
        let Some(message) = serde_json::from_str::<Value>(js::trim(line)).ok() else {
            continue;
        };
        if message.get("type").and_then(Value::as_str) != Some("match") {
            continue;
        }
        let data = &message["data"];
        // A path that is not UTF-8 has no text, and the original throws on it.
        let Some(file) = data["path"]["text"].as_str() else {
            return stop(Reply::thrown());
        };
        let line_number = data["line_number"].as_u64().unwrap_or(0);
        let column = data["submatches"][0]["start"].as_u64().unwrap_or(0);
        let text = data["lines"]["text"].as_str().unwrap_or_default();
        let text = text.strip_suffix('\n').unwrap_or(text);
        if !at.contains_key(file) {
            if found.len() >= MAX_FILES {
                truncated = true;
                continue;
            }
            at.insert(file.to_string(), found.len());
            found.push(Found {
                file: file.to_string(),
                matches: Vec::new(),
            });
        }
        if let Some(entry) = at.get(file).and_then(|i| found.get_mut(*i)) {
            entry
                .matches
                .push(json!({ "line": line_number, "col": column + 1, "text": text }));
        }
    }
    let results: Vec<Value> = found
        .into_iter()
        .map(|f| {
            json!({
                "file": nodefs::relative(&root, &nodefs::resolve(&root, &f.file)),
                "matches": f.matches,
            })
        })
        .collect();
    Ok(Reply::ok(
        &json!({ "results": results, "truncated": truncated }),
    ))
}

/// Standard output and exit code; -1 for a time-out or a git that did not start.
async fn run_git(ctx: &Ctx, root: &str, args: &[&str], seconds: u64) -> (String, i32) {
    let mut command = proc::command(ctx, "git", root);
    command.args(READ_GIT_ARGS).args(args);
    match proc::run(command, Duration::from_secs(seconds)).await {
        Ok(out) => {
            let code = if out.timed_out {
                -1
            } else {
                out.code.unwrap_or(0)
            };
            (String::from_utf8_lossy(&out.stdout).into_owned(), code)
        }
        Err(_) => (String::new(), -1),
    }
}

/// `Number.parseInt(text, 10) || 0` of a count git printed.
fn count(text: Option<&str>) -> u64 {
    let text = text.unwrap_or("0");
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0)
}

pub async fn status(ctx: Arc<Ctx>, query: Query) -> Reply {
    let Some(cwd) = required(&query, "cwd") else {
        return Reply::error(400, "cwd required");
    };
    let not_git = || Reply::ok(&json!({ "isGit": false, "status": {} }));
    let root = match check_root(ctx.clone(), cwd.to_string()).await {
        Ok(Ok(check)) if check.is_directory => check.absolute_path,
        Ok(_) => return not_git(),
        Err(reply) => return *reply,
    };
    let inside = run_git(&ctx, &root, &["rev-parse", "--is-inside-work-tree"], 2).await;
    if inside.1 != 0 || js::trim(&inside.0) != "true" {
        return not_git();
    }
    let (state, branch, upstream, tracking) = tokio::join!(
        run_git(&ctx, &root, &["status", "--porcelain=v1", "-z"], 5),
        run_git(&ctx, &root, &["rev-parse", "--abbrev-ref", "HEAD"], 2),
        run_git(&ctx, &root, &["rev-parse", "--abbrev-ref", "@{u}"], 2),
        run_git(
            &ctx,
            &root,
            &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
            3
        ),
    );
    let (mut ahead, mut behind) = (0, 0);
    if tracking.1 == 0 {
        let mut parts = js::trim(&tracking.0).split_whitespace();
        ahead = count(parts.next());
        behind = count(parts.next());
    }
    let mut files = Map::new();
    // `-z` gives names as they are on disk. A rename or copy is two fields: the
    // new name, then the one it came from.
    let mut fields = state.0.split('\0');
    while let Some(field) = fields.next() {
        if field.is_empty() {
            continue;
        }
        let xy = field.get(..2).unwrap_or(field);
        if xy.contains(['R', 'C']) {
            fields.next();
        }
        let path = field.get(3..).unwrap_or_default();
        let code = js::trim(xy);
        let code = if code.is_empty() { xy } else { code };
        files.insert(nodefs::resolve(&root, path), code.into());
    }
    let named = |result: &(String, i32)| {
        if result.1 == 0 {
            Value::from(js::trim(&result.0))
        } else {
            Value::Null
        }
    };
    Reply::ok(&json!({
        "isGit": true,
        "branch": named(&branch),
        "upstream": named(&upstream),
        "ahead": ahead,
        "behind": behind,
        "status": files,
    }))
}
