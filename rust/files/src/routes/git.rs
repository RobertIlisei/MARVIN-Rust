//! `/api/git/*` but the commit message, which asks a model. Mutating routes
//! check CSRF in the front door first, and share one token ledger.

use std::path::Path;
use std::sync::Arc;

use marvin_base::{js, sha1};
use marvin_policy::argv_guards::{
    is_safe_commit_message, is_safe_pathspec, is_safe_ref, is_safe_remote,
};
use marvin_policy::exec::{RunGitErr, RunGitError, RunGitOk, RunGitOptions, run_git};
use marvin_policy::git_write_confirm_registry::ConfirmRegistry;
use marvin_policy::git_write_policy::{
    DiscardMode, GitOp, GitWriteClass, OpenOperation, PullStrategy, PushForce, StashAction,
    git_write_policy,
};
use marvin_policy::parse_porcelain_v2::parse_porcelain_v2;
use serde_json::{Map, Value, json};

use crate::ctx::Ctx;
use crate::fs_sandbox;
use crate::git_confirm_gate::{confirm_gate, severity};
use crate::git_remote_errors::remote_error_response;
use crate::nodefs;
use crate::reply::{Reply, Step, stop};
use crate::routes::{Query, body_of};

const DEFAULT_REMOTE: &str = "origin";
const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;
/// A patch as git makes it, by no program that a repository names.
const PATCH: [&str; 3] = ["diff", "--no-ext-diff", "--no-textconv"];

pub type Git = Result<RunGitOk, RunGitErr>;

/// What a mutating route is given.
pub struct Request {
    pub ctx: Arc<Ctx>,
    pub confirms: ConfirmRegistry,
    /// The `x-marvin-confirmed` header.
    pub token: Option<String>,
    pub body: Vec<u8>,
}

impl Request {
    fn gate(&self, op: &GitOp, root: &str) -> Step<()> {
        confirm_gate(&self.confirms, self.token.as_deref(), op, root)
    }

    fn body(&self) -> Step<Value> {
        body_of(&self.body, "invalid JSON body")
    }
}

fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

async fn git(ctx: &Ctx, root: &str, argv: &[&str], timeout_ms: u32) -> Git {
    git_with(ctx, root, argv, timeout_ms, None).await
}

/// For argv that names files the user picked: `[id]`, `a*` or `:(top)` is then
/// that file and never a pattern.
async fn git_literal(ctx: &Ctx, root: &str, argv: &[&str], timeout_ms: u32) -> Git {
    let mut env = ctx.env.clone();
    env.retain(|(name, _)| name != "GIT_LITERAL_PATHSPECS");
    env.push(("GIT_LITERAL_PATHSPECS".into(), "1".into()));
    let options = RunGitOptions {
        timeout_ms: Some(f64::from(timeout_ms)),
        stdin: None,
        env: Some(env),
    };
    run_git(root, argv, options).await
}

/// git refuses a path that leaves the repository with a message that carries the
/// repository's absolute path: that is the caller's mistake, said plainly.
fn outside_repository(e: &RunGitErr) -> Option<Reply> {
    let stderr = stderr_of(e);
    (stderr.contains("is outside repository") || stderr.contains("is outside the repository")).then(
        || {
            Reply::json(
                400,
                &json!({
                    "error": "path-outside-repository",
                    "reason": "That path is outside the repository.", "message": "That path is outside the repository.",
                }),
            )
        },
    )
}

/// Any of git's three ways of saying that nothing is staged, on either stream.
fn nothing_to_commit(e: &RunGitErr) -> bool {
    let said = format!(
        "{}\n{}",
        e.stdout.as_deref().unwrap_or_default(),
        stderr_of(e)
    );
    [
        "nothing to commit",
        "nothing added to commit",
        "no changes added to commit",
    ]
    .iter()
    .any(|words| said.contains(words))
}

async fn git_with(
    ctx: &Ctx,
    root: &str,
    argv: &[&str],
    timeout_ms: u32,
    stdin: Option<String>,
) -> Git {
    let options = RunGitOptions {
        timeout_ms: Some(f64::from(timeout_ms)),
        stdin,
        env: Some(ctx.env.clone()),
    };
    run_git(root, argv, options).await
}

fn error_name(error: RunGitError) -> &'static str {
    match error {
        RunGitError::ForbiddenFlag => "forbidden-flag",
        RunGitError::Timeout => "timeout",
        RunGitError::SpawnFailed => "spawn-failed",
        RunGitError::BufferOverflow => "buffer-overflow",
        RunGitError::NonZeroExit => "non-zero-exit",
    }
}

/// `"stderr" in res ? res.stderr : res.detail`.
fn stderr_or_detail(e: &RunGitErr) -> &str {
    e.stderr.as_deref().unwrap_or(&e.detail)
}

fn stderr_of(e: &RunGitErr) -> &str {
    e.stderr.as_deref().unwrap_or_default()
}

/// `{ error, detail: stderr || res.detail }` with 502.
fn failed(e: &RunGitErr) -> Reply {
    let detail = if stderr_of(e).is_empty() {
        &e.detail
    } else {
        stderr_of(e)
    };
    Reply::json(
        502,
        &json!({ "error": error_name(e.error), "detail": detail }),
    )
}

/// The trimmed output, or nothing when empty.
fn text(value: &str) -> Option<&str> {
    Some(js::trim(value)).filter(|s| !s.is_empty())
}

fn string<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key).and_then(Value::as_str)
}

/// A non-empty string property.
fn filled<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    string(body, key).filter(|s| !s.is_empty())
}

fn flag(body: &Value, key: &str) -> bool {
    body.get(key) == Some(&Value::Bool(true))
}

/// The folder a git route works in.
async fn root_of(ctx: &Arc<Ctx>, cwd: &str) -> Step<String> {
    let (ctx, cwd) = (ctx.clone(), cwd.to_string());
    let named = cwd.clone();
    let checked = tokio::task::spawn_blocking(move || {
        fs_sandbox::check_fs_path(&ctx, &cwd, &cwd, true, true)
    })
    .await;
    match checked {
        Ok(Ok(Ok(check))) if check.is_directory => Ok(check.absolute_path),
        Ok(Ok(Ok(_))) => stop(Reply::error(400, marvin_base::projects::NOT_A_FOLDER)),
        Ok(Ok(Err(e))) => stop(fs_sandbox::refused(400, e.error, &named)),
        Ok(Err(why)) => Err(why.into()),
        Err(_) => stop(Reply::thrown()),
    }
}

async fn inside_work_tree(ctx: &Ctx, root: &str) -> bool {
    git(ctx, root, &["rev-parse", "--is-inside-work-tree"], 2000)
        .await
        .is_ok_and(|r| js::trim(&r.stdout) == "true")
}

fn not_a_repo() -> Reply {
    Reply::ok(&json!({ "enabled": false, "reason": "not-a-git-repo" }))
}

fn required<'a>(query: &'a Query, key: &str) -> Option<&'a str> {
    query.get(key).filter(|v| !v.is_empty())
}

// ── What a commit would take ────────────────────────────────────────────────

/// Whether this is a work tree, and where git keeps what it has begun: each
/// linked worktree has its own.
const PROBE: [&str; 14] = [
    "rev-parse",
    "--is-inside-work-tree",
    "--git-path",
    "rebase-merge",
    "--git-path",
    "rebase-apply",
    "--git-path",
    "rebase-apply/applying",
    "--git-path",
    "MERGE_HEAD",
    "--git-path",
    "CHERRY_PICK_HEAD",
    "--git-path",
    "REVERT_HEAD",
];

fn inside(probe: &str) -> bool {
    probe.lines().next().map(js::trim) == Some("true")
}

/// From the answer to `PROBE`. A rebase stops with the others' marks too.
fn open_operation(root: &str, probe: &str) -> Option<OpenOperation> {
    let there: Vec<bool> = probe
        .lines()
        .skip(1)
        .map(|path| Path::new(root).join(path).exists())
        .collect();
    let is = |n: usize| there.get(n) == Some(&true);
    match () {
        () if is(2) => Some(OpenOperation::Am),
        () if is(0) || is(1) => Some(OpenOperation::Rebase),
        () if is(3) => Some(OpenOperation::Merge),
        () if is(4) => Some(OpenOperation::CherryPick),
        () if is(5) => Some(OpenOperation::Revert),
        () => None,
    }
}

/// What a commit made now would take: the branch and its commit, what is open,
/// and each staged entry with its content. Changes that are not staged are not
/// in it. `raw` is `git status --porcelain=v2 --branch -z`.
fn commit_state(raw: &str, operation: Option<OpenOperation>) -> String {
    let mut parts = vec![operation.map_or(String::new(), |o| json!(o).to_string())];
    let mut records = raw.split('\0');
    while let Some(record) = records.next() {
        let fields = |n: usize| record.splitn(n, ' ').collect::<Vec<_>>();
        let kind = record.chars().next();
        let from = match kind {
            Some('2') => records.next().unwrap_or_default(),
            _ => "",
        };
        let staged = |f: &[&str]| f.get(1).is_some_and(|xy| !xy.starts_with('.'));
        let kept: Vec<&str> = match kind {
            Some('#') if record.starts_with("# branch.oid ") => vec![record],
            Some('#') if record.starts_with("# branch.head ") => vec![record],
            // 1 XY sub mH mI mW hH hI path, and for a rename a score before the path.
            Some('1') => Some(fields(9))
                .filter(|f| staged(f))
                .map(|f| {
                    [4, 7, 8]
                        .iter()
                        .filter_map(|i| f.get(*i).copied())
                        .collect()
                })
                .unwrap_or_default(),
            Some('2') => Some(fields(10))
                .filter(|f| staged(f))
                .map(|f| {
                    [4, 7, 9]
                        .iter()
                        .filter_map(|i| f.get(*i).copied())
                        .collect()
                })
                .unwrap_or_default(),
            Some('u') => vec![record],
            _ => Vec::new(),
        };
        if !kept.is_empty() {
            parts.push(kept.join(" "));
            parts.push(from.to_string());
        }
    }
    sha1::hex(parts.join("\0").as_bytes())
}

// ── Reads ───────────────────────────────────────────────────────────────────

pub async fn status(ctx: Arc<Ctx>, query: Query, if_none_match: Option<String>) -> Reply {
    answer(status_step(ctx, query, if_none_match).await)
}

async fn status_step(ctx: Arc<Ctx>, query: Query, seen: Option<String>) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let root = root_of(&ctx, cwd).await?;
    let probe = git(&ctx, &root, &PROBE, 2000).await;
    let operation = match probe {
        Err(e) if e.error != RunGitError::NonZeroExit => {
            return Ok(Reply::ok(&json!({
                "enabled": false,
                "reason": "probe-failed",
                "error": error_name(e.error),
            })));
        }
        Ok(probe) if inside(&probe.stdout) => open_operation(&root, &probe.stdout),
        _ => return Ok(not_a_repo()),
    };
    let argv = ["status", "--porcelain=v2", "--branch", "-z"];
    let out = match git(&ctx, &root, &argv, 5000).await {
        Ok(out) => out,
        Err(e) => {
            return Ok(Reply::json(
                502,
                &json!({
                    "enabled": true,
                    "error": error_name(e.error),
                    "detail": stderr_or_detail(&e),
                }),
            ));
        }
    };
    let named = operation.map(|o| json!(o));
    let hash = match &named {
        Some(name) => sha1::hex(format!("{}\0{name}", out.stdout).as_bytes()),
        None => sha1::hex(out.stdout.as_bytes()),
    };
    let etag = format!("W/\"{}\"", hash.get(..16).unwrap_or_default());
    if seen.as_deref() == Some(etag.as_str()) {
        return Ok(Reply::new(304, Vec::new()).header("etag", etag));
    }
    let mut body = Map::new();
    body.insert("enabled".into(), true.into());
    if let Ok(Value::Object(parsed)) = serde_json::to_value(parse_porcelain_v2(&out.stdout)) {
        body.extend(parsed);
    }
    let state = commit_state(&out.stdout, operation);
    body.insert("commitState".into(), state.into());
    if let Some(name) = named {
        body.insert("operation".into(), name);
    }
    Ok(Reply::ok(&Value::Object(body)).header("etag", etag))
}

pub async fn diff(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(diff_step(ctx, query).await)
}

async fn diff_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let mode = query
        .get("mode")
        .filter(|m| matches!(*m, "staged" | "head"))
        .unwrap_or("working");
    let (Some(cwd), Some(path)) = (required(&query, "cwd"), required(&query, "path")) else {
        return stop(Reply::error(400, "cwd and path required"));
    };
    if !is_safe_pathspec(path) {
        return stop(invalid_path(path));
    }
    let root = root_of(&ctx, cwd).await?;
    let which: &[&str] = match mode {
        "staged" => &["--cached"],
        "head" => &["HEAD"],
        _ => &[],
    };
    let numstat = [&["diff"], which, &["--numstat", "--", path]].concat();
    let binary = git_literal(&ctx, &root, &numstat, 5000)
        .await
        .is_ok_and(|r| {
            r.stdout
                .split('\n')
                .find(|l| !js::trim(l).is_empty())
                .is_some_and(|l| l.starts_with("-\t-\t"))
        });
    let body = |diff: &str, binary: bool, truncated: bool| {
        Reply::ok(&json!({
            "path": path,
            "mode": mode,
            "diff": diff,
            "binary": binary,
            "truncated": truncated,
        }))
    };
    if binary {
        return Ok(body("", true, false));
    }
    let argv = [&PATCH, which, &["--no-color", "--", path]].concat();
    Ok(match git_literal(&ctx, &root, &argv, 10_000).await {
        Ok(out) if out.stdout.len() > MAX_DIFF_BYTES => body("", false, true),
        Ok(out) => body(&out.stdout, false, false),
        Err(e) if e.error == RunGitError::BufferOverflow => body("", false, true),
        Err(e) => outside_repository(&e).unwrap_or_else(|| {
            Reply::json(
                502,
                &json!({ "error": error_name(e.error), "detail": stderr_or_detail(&e) }),
            )
        }),
    })
}

/// `Number.parseInt(raw, 10)`.
fn parse_int(raw: &str) -> Option<f64> {
    let s = js::trim(raw);
    let (sign, rest) = match s.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, s.strip_prefix('+').unwrap_or(s)),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<f64>().ok().map(|n| sign * n)
}

/// The `limit` of a log: the default for anything that is not a positive number.
fn clamp_limit(raw: Option<&str>, default: u32, max: u32) -> u32 {
    match raw.and_then(parse_int) {
        Some(n) if n.is_finite() && n > 0.0 => n.min(f64::from(max)) as u32,
        _ => default,
    }
}

fn nul_fields(line: &str) -> impl Iterator<Item = &str> {
    line.split('\0')
}

pub async fn log(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(log_step(ctx, query).await)
}

async fn log_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let limit = clamp_limit(query.get("limit"), 50, 500);
    let path = query.get("path");
    if let Some(path) = path.filter(|p| !is_safe_pathspec(p)) {
        return stop(invalid_path(path));
    }
    let root = root_of(&ctx, cwd).await?;
    if !inside_work_tree(&ctx, &root).await {
        return Ok(not_a_repo());
    }
    let count = format!("-n{limit}");
    let mut argv = vec![
        "log",
        &count,
        "--pretty=format:%H%x00%h%x00%an%x00%ae%x00%aI%x00%s",
        "--no-color",
    ];
    if let Some(path) = path.filter(|p| !p.is_empty()) {
        argv.extend(["--", path]);
    }
    let out = match git_literal(&ctx, &root, &argv, 8000).await {
        Ok(out) => out,
        Err(e) if stderr_of(&e).contains("does not have any commits") => {
            return Ok(Reply::ok(&json!({ "enabled": true, "commits": [] })));
        }
        Err(e) => {
            return Ok(Reply::json(
                502,
                &json!({
                    "enabled": true,
                    "error": error_name(e.error),
                    "detail": stderr_or_detail(&e),
                }),
            ));
        }
    };
    let commits: Vec<Value> = out
        .stdout
        .split('\n')
        .filter_map(|line| {
            let mut f = nul_fields(line);
            let sha = f.next().filter(|s| !s.is_empty())?;
            let short = f.next().filter(|s| !s.is_empty())?;
            let mut next = || f.next().unwrap_or_default();
            Some(json!({
                "sha": sha,
                "shortSha": short,
                "author": next(),
                "email": next(),
                "date": next(),
                "subject": next(),
            }))
        })
        .collect();
    Ok(Reply::ok(&json!({ "enabled": true, "commits": commits })))
}

pub async fn graph(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(graph_step(ctx, query).await)
}

/// The names in a `%D` decoration, `HEAD -> main` as both.
/// `full` names are `refs/heads/…`; the pane shows them as git's short ones.
fn short_ref(full: &str) -> String {
    if let Some(tag) = full.strip_prefix("tag: refs/tags/") {
        return format!("tag: {tag}");
    }
    let short = ["refs/heads/", "refs/remotes/"]
        .iter()
        .find_map(|kind| full.strip_prefix(kind));
    short.unwrap_or(full).to_string()
}

fn decorations(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    if js::trim(raw).is_empty() {
        return out;
    }
    for part in raw.split(", ") {
        let name = js::trim(part);
        if name.is_empty() || name.ends_with("/HEAD") {
            continue;
        }
        match name.split_once(" -> ") {
            Some((from, to)) => out.extend([js::trim(from), js::trim(to)]),
            None => out.push(name),
        }
    }
    out
}

async fn graph_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let limit = clamp_limit(query.get("limit"), 100, 1000);
    let all = query.get("all") != Some("0");
    let root = root_of(&ctx, cwd).await?;
    if !inside_work_tree(&ctx, &root).await {
        return Ok(not_a_repo());
    }
    let count = format!("-n{limit}");
    let mut argv = vec![
        "log",
        &count,
        "--topo-order",
        "--date-order",
        "--pretty=format:%H%x00%h%x00%an%x00%aI%x00%cr%x00%D%x00%P%x00%s",
        "--no-color",
        "--decorate=full",
    ];
    if all {
        argv.push("--all");
    }
    let empty = || Reply::ok(&json!({ "enabled": true, "commits": [] }));
    let out = match git(&ctx, &root, &argv, 10_000).await {
        Ok(out) => out,
        Err(e)
            if stderr_of(&e).contains("does not have any commits")
                || stderr_of(&e).contains("bad default revision") =>
        {
            return Ok(empty());
        }
        Err(e) => {
            let detail = if stderr_of(&e).is_empty() {
                &e.detail
            } else {
                stderr_of(&e)
            };
            return Ok(Reply::json(
                502,
                &json!({ "enabled": true, "error": error_name(e.error), "detail": detail }),
            ));
        }
    };
    let commits: Vec<Value> = out
        .stdout
        .split('\n')
        .filter_map(|line| {
            let mut f = nul_fields(line);
            let sha = f.next().filter(|s| !s.is_empty())?;
            let short = f.next().filter(|s| !s.is_empty())?;
            let mut next = || f.next().unwrap_or_default();
            let (author, date, relative) = (next(), next(), next());
            let (refs, parents, subject) = (next(), next(), next());
            let refs = decorations(refs);
            let remote = refs.iter().filter(|r| r.starts_with("refs/remotes/"));
            Some(json!({
                "sha": sha,
                "shortSha": short,
                "author": author,
                "date": date,
                "relativeDate": relative,
                "refs": refs.iter().map(|r| short_ref(r)).collect::<Vec<_>>(),
                "remoteRefs": remote.map(|r| short_ref(r)).collect::<Vec<_>>(),
                "parents": parents.split(' ').filter(|p| !p.is_empty()).collect::<Vec<_>>(),
                "subject": subject,
            }))
        })
        .collect();
    Ok(Reply::ok(&json!({ "enabled": true, "commits": commits })))
}

const LOCAL_FMT: &str = "%(refname:short)%00%(HEAD)%00%(upstream:short)%00%(upstream:track)%00%(objectname:short)%00%(authorname)%00%(committerdate:relative)%00%(contents:subject)";
const REF_FMT: &str = "%(refname)%00%(refname:short)%00%(objectname:short)%00%(authorname)%00%(*authorname)%00%(committerdate:relative)%00%(*committerdate:relative)%00%(contents:subject)%00%(*contents:subject)";

fn filled_or_null(value: Option<&str>) -> Value {
    value
        .filter(|s| !s.is_empty())
        .map_or(Value::Null, Value::from)
}

/// The number after `word ` in an `upstream:track`.
fn counted(track: &str, word: &str) -> f64 {
    track
        .match_indices(word)
        .find_map(|(i, _)| {
            let rest = track.get(i + word.len()..)?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .unwrap_or(0.0)
}

fn local_branches(raw: &str) -> Vec<Value> {
    raw.split('\n')
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\0').collect();
            let at = |i: usize| f.get(i).copied();
            let name = at(0).filter(|s| !s.is_empty())?;
            let upstream = at(2).filter(|s| !s.is_empty());
            let track = at(3).unwrap_or_default();
            let (ahead, behind) = if track == "[gone]" || (track.is_empty() && upstream.is_none()) {
                (Value::Null, Value::Null)
            } else {
                (
                    counted(track, "ahead ").into(),
                    counted(track, "behind ").into(),
                )
            };
            Some(json!({
                "name": name,
                "isCurrent": at(1) == Some("*"),
                "upstream": filled_or_null(upstream),
                "ahead": ahead,
                "behind": behind,
                "sha": filled_or_null(at(4)),
                "author": filled_or_null(at(5)),
                "relativeDate": filled_or_null(at(6)),
                "subject": filled_or_null(at(7)),
            }))
        })
        .collect()
}

fn other_refs(raw: &str) -> Vec<Value> {
    raw.split('\n')
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\0').collect();
            let at = |i: usize| f.get(i).copied();
            let full = at(0).filter(|s| !s.is_empty())?;
            let name = at(1).filter(|s| !s.is_empty())?;
            if full.ends_with("/HEAD") {
                return None;
            }
            let pick =
                |a: usize, b: usize| filled_or_null(at(a).filter(|s| !s.is_empty()).or(at(b)));
            Some(json!({
                "name": name,
                "sha": filled_or_null(at(2)),
                "author": pick(3, 4),
                "relativeDate": pick(5, 6),
                "subject": pick(7, 8),
            }))
        })
        .collect()
}

pub async fn branches(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(branches_step(ctx, query).await)
}

async fn branches_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let root = root_of(&ctx, cwd).await?;
    if !inside_work_tree(&ctx, &root).await {
        return Ok(not_a_repo());
    }
    let list = |format: &'static str, under: &'static str| {
        let (ctx, root) = (&ctx, &root);
        async move {
            let argv = [
                "for-each-ref",
                "--sort=-committerdate",
                "--format",
                format,
                under,
            ];
            git(ctx, root, &argv, 5000).await
        }
    };
    let (locals, remotes, tags, head) = tokio::join!(
        list(LOCAL_FMT, "refs/heads/"),
        list(REF_FMT, "refs/remotes/"),
        list(REF_FMT, "refs/tags/"),
        git(&ctx, &root, &["symbolic-ref", "--short", "HEAD"], 1000),
    );
    let Ok(locals) = locals else {
        return Ok(Reply::json(
            502,
            &json!({ "enabled": true, "error": "list-locals-failed" }),
        ));
    };
    let mut current = head.ok().and_then(|h| text(&h.stdout).map(str::to_string));
    let detached = current.is_none();
    if detached {
        let short = git(&ctx, &root, &["rev-parse", "--short", "HEAD"], 1000).await;
        current = short.ok().and_then(|s| text(&s.stdout).map(str::to_string));
    }
    let refs = |r: Git| r.map(|r| other_refs(&r.stdout)).unwrap_or_default();
    Ok(Reply::ok(&json!({
        "enabled": true,
        "current": current,
        "detached": detached,
        "locals": local_branches(&locals.stdout),
        "remotes": refs(remotes),
        "tags": refs(tags),
    })))
}

#[derive(Default)]
struct Worktree {
    path: String,
    head: Option<String>,
    branch: Option<String>,
    detached: bool,
    locked: bool,
}

fn parse_worktrees(raw: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    let mut current: Option<Worktree> = None;
    for line in raw.split('\n') {
        let line = js::trim(line);
        if line.is_empty() {
            out.extend(current.take());
            continue;
        }
        if let Some(path) = line.strip_prefix("worktree ") {
            current = Some(Worktree {
                path: path.to_string(),
                ..Worktree::default()
            });
        } else if let Some(cur) = current.as_mut() {
            if let Some(head) = line.strip_prefix("HEAD ") {
                cur.head = Some(head.to_string());
            } else if let Some(name) = line.strip_prefix("branch ") {
                let name = name.strip_prefix("refs/heads/").unwrap_or(name);
                cur.branch = Some(name.to_string());
            } else if line == "detached" {
                cur.detached = true;
            } else if line == "locked" || line.starts_with("locked ") {
                cur.locked = true;
            }
        }
    }
    out.extend(current);
    out
}

async fn describe(
    ctx: &Ctx,
    path: &str,
    is_main: bool,
    is_current: bool,
    known: Option<&Worktree>,
) -> Value {
    let status = git(ctx, path, &["status", "--porcelain"], 8000).await;
    let dirty: i64 = match status {
        Ok(s) => s
            .stdout
            .split('\n')
            .filter(|l| !js::trim(l).is_empty())
            .count() as i64,
        Err(_) => -1,
    };
    let (mut branch, mut head, mut detached) = match known {
        Some(w) => (w.branch.clone(), w.head.clone(), w.detached),
        None => (None, None, false),
    };
    if known.is_none() {
        let (b, h) = tokio::join!(
            git(ctx, path, &["symbolic-ref", "--short", "HEAD"], 1500),
            git(ctx, path, &["rev-parse", "HEAD"], 1500),
        );
        branch = b.ok().and_then(|b| text(&b.stdout).map(str::to_string));
        detached = branch.is_none();
        head = h.ok().and_then(|h| text(&h.stdout).map(str::to_string));
    }
    let name = Some(nodefs::basename(path))
        .filter(|n| !n.is_empty())
        .unwrap_or(path);
    json!({
        "path": path,
        "name": name,
        "branch": branch,
        "head": head,
        "detached": detached,
        "isCurrent": is_current,
        "isMain": is_main,
        "dirtyCount": dirty,
        "locked": known.is_some_and(|w| w.locked),
    })
}

pub async fn repos(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(repos_step(ctx, query).await)
}

async fn repos_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let root = root_of(&ctx, cwd).await?;
    let top = git(&ctx, &root, &["rev-parse", "--show-toplevel"], 2000).await;
    let Some(top) = top.ok().and_then(|t| text(&t.stdout).map(str::to_string)) else {
        return Ok(not_a_repo());
    };
    let list = git(&ctx, &root, &["worktree", "list", "--porcelain"], 5000).await;
    let repos = match list {
        Err(_) => vec![describe(&ctx, &top, true, true, None).await],
        Ok(list) => {
            // Side by side, in the order git listed them.
            let tasks: Vec<_> = parse_worktrees(&list.stdout)
                .into_iter()
                .enumerate()
                .map(|(i, w)| {
                    let (ctx, current) = (ctx.clone(), w.path == top);
                    tokio::spawn(
                        async move { describe(&ctx, &w.path, i == 0, current, Some(&w)).await },
                    )
                })
                .collect();
            let mut repos = Vec::with_capacity(tasks.len());
            for task in tasks {
                let Ok(repo) = task.await else {
                    return stop(Reply::thrown());
                };
                repos.push(repo);
            }
            repos
        }
    };
    Ok(Reply::ok(&json!({ "enabled": true, "repos": repos })))
}

/// The folder of a stash route, which must be a repository.
async fn stash_root(ctx: &Arc<Ctx>, cwd: &str) -> Step<String> {
    let root = root_of(ctx, cwd).await?;
    if !inside_work_tree(ctx, &root).await {
        return stop(not_a_repo());
    }
    Ok(root)
}

/// The `N` of the first `stash@{N}`.
fn stash_index(name: &str) -> Option<f64> {
    name.match_indices("stash@{").find_map(|(i, m)| {
        let rest = name.get(i + m.len()..)?;
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        if rest.get(end..end + 1) != Some("}") {
            return None;
        }
        rest.get(..end)?.parse().ok()
    })
}

pub async fn stash_list(ctx: Arc<Ctx>, query: Query) -> Reply {
    answer(stash_list_step(ctx, query).await)
}

async fn stash_list_step(ctx: Arc<Ctx>, query: Query) -> Step<Reply> {
    let Some(cwd) = required(&query, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    let root = stash_root(&ctx, cwd).await?;
    let argv = ["stash", "list", "--pretty=format:%gd%x00%gs%x00%cr%x00%H"];
    let raw = git(&ctx, &root, &argv, 5000)
        .await
        .map(|r| r.stdout)
        .unwrap_or_default();
    let mut entries = Vec::new();
    for line in raw.split('\n').filter(|l| !js::trim(l).is_empty()) {
        let mut f = nul_fields(line);
        let Some(name) = f.next().filter(|s| !s.is_empty()) else {
            continue;
        };
        let index = stash_index(name).unwrap_or(entries.len() as f64);
        let mut next = || f.next().unwrap_or_default();
        entries.push(json!({
            "ref": name,
            "index": index,
            "message": next(),
            "relativeDate": next(),
            "sha": next(),
        }));
    }
    Ok(Reply::ok(&json!({ "enabled": true, "entries": entries })))
}

// ── Mutations ───────────────────────────────────────────────────────────────

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    let items = value?.as_array()?;
    items
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// An op as the confirm route read it. `shown` stands for a number the policy's
/// whole numbers cannot hold: its text belongs in the reason, and the op minted
/// for it must never equal one a route builds.
struct Parsed {
    op: GitOp,
    shown: Option<(i64, String)>,
}

/// A JSON number as a count: itself when whole, else a stand-in no route ever
/// computes, chosen so the policy decides as it would on the number.
fn count(value: f64, positive: i64, other: i64) -> (i64, Option<(i64, String)>) {
    if value.fract() == 0.0 && value.abs() < 9e15 {
        return (value as i64, None);
    }
    let stand_in = if value > 0.0 { positive } else { other };
    (stand_in, Some((stand_in, js::number_to_string(value))))
}

fn parse_git_op(raw: Option<&Value>) -> Option<Parsed> {
    let r = raw?.as_object()?;
    let kind = r.get("kind")?.as_str()?;
    let string = |key: &str| r.get(key).and_then(Value::as_str).map(str::to_string);
    let boolean = |key: &str| r.get(key).and_then(Value::as_bool);
    // `undefined` or a boolean; anything else refuses the op.
    let optional = |key: &str| match r.get(key) {
        None => Some(None),
        Some(v) => v.as_bool().map(Some),
    };
    let paths = || strings(r.get("paths")).filter(|p| !p.is_empty());
    let mut shown = None;
    let op = match kind {
        "stage" => GitOp::Stage { paths: paths()? },
        "unstage" => GitOp::Unstage { paths: paths()? },
        "discard" => GitOp::Discard {
            paths: paths()?,
            mode: match r.get("mode")?.as_str()? {
                "working" => DiscardMode::Working,
                "staged" => DiscardMode::Staged,
                "untracked" => DiscardMode::Untracked,
                _ => return None,
            },
        },
        "commit" => GitOp::Commit {
            message: string("message")?,
            amend: boolean("amend")?,
            has_pushed_head: boolean("hasPushedHead")?,
            operation: match r.get("operation") {
                None => None,
                Some(v) => Some(serde_json::from_value(v.clone()).ok()?),
            },
        },
        "branch-create" => GitOp::BranchCreate {
            name: string("name")?,
            from: string("from")?,
        },
        "branch-switch" => GitOp::BranchSwitch {
            name: string("name")?,
            working_tree_clean: boolean("workingTreeClean")?,
            detach: optional("detach")?,
        },
        "branch-delete" => GitOp::BranchDelete {
            name: string("name")?,
            merged: boolean("merged")?,
            is_current: boolean("isCurrent")?,
        },
        "push" => {
            let branch = string("branch")?;
            let force = match r.get("force")?.as_str()? {
                "none" => PushForce::None,
                "with-lease" => PushForce::WithLease,
                "plain" => PushForce::Plain,
                _ => return None,
            };
            let (upstream_ahead, text) = count(r.get("upstreamAhead")?.as_f64()?, i64::MAX, -1);
            shown = text;
            GitOp::Push {
                force,
                branch,
                upstream_ahead,
                set_upstream: optional("setUpstream")?,
            }
        }
        "pull" => GitOp::Pull {
            strategy: match r.get("strategy")?.as_str()? {
                "ff-only" => PullStrategy::FfOnly,
                "rebase" => PullStrategy::Rebase,
                "merge" => PullStrategy::Merge,
                _ => return None,
            },
        },
        "fetch" => GitOp::Fetch {
            remote: string("remote")?,
        },
        "stash" => {
            let action = match r.get("action")?.as_str()? {
                "push" => StashAction::Push,
                "pop" => StashAction::Pop,
                "apply" => StashAction::Apply,
                "drop" => StashAction::Drop,
                _ => return None,
            };
            let (entry_count, _) = count(r.get("entryCount")?.as_f64()?, -1, -1);
            GitOp::Stash {
                action,
                entry_count,
            }
        }
        _ => return None,
    };
    Some(Parsed { op, shown })
}

pub async fn confirm(req: Request) -> Reply {
    answer(confirm_step(req).await)
}

async fn confirm_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let parsed = parse_git_op(body.get("op"));
    let (Some(cwd), Some(Parsed { mut op, shown })) = (filled(&body, "cwd"), parsed) else {
        return stop(Reply::error(400, "cwd and a valid op required"));
    };
    let root = root_of(&req.ctx, cwd).await?;
    let mut decision = git_write_policy(&op);
    if let Some((stand_in, text)) = shown {
        decision.reason = decision.reason.replace(&stand_in.to_string(), &text);
        if let GitOp::Push { upstream_ahead, .. } = &mut op {
            *upstream_ahead = -1;
        }
    }
    match decision.class {
        GitWriteClass::Deny => {
            return Ok(Reply::json(
                403,
                &json!({ "error": "policy-deny", "reason": decision.reason }),
            ));
        }
        GitWriteClass::Auto => {
            return Ok(Reply::json(
                400,
                &json!({ "error": "policy-auto", "reason": decision.reason }),
            ));
        }
        GitWriteClass::Confirm => {}
    }
    let Ok(minted) = req.confirms.mint(op, &root) else {
        return stop(Reply::thrown());
    };
    Ok(Reply::ok(&json!({
        "token": minted.token,
        "expiresIn": minted.expires_in,
        "severity": severity(&decision),
        "reason": decision.reason,
    })))
}

/// Whether HEAD is already on the upstream branch.
async fn pushed_head(ctx: &Ctx, root: &str) -> bool {
    if git(ctx, root, &["rev-parse", "--abbrev-ref", "@{u}"], 2000)
        .await
        .is_err()
    {
        return false;
    }
    let argv = ["merge-base", "--is-ancestor", "HEAD", "@{u}"];
    git(ctx, root, &argv, 2000).await.is_ok()
}

pub async fn commit(req: Request) -> Reply {
    answer(commit_step(req).await)
}

async fn commit_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let message = string(&body, "message").unwrap_or_default().to_string();
    let amend = flag(&body, "amend");
    let Some(cwd) = filled(&body, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    if !amend && !is_safe_commit_message(&message) {
        return stop(bad_message());
    }
    if amend && !message.is_empty() && !is_safe_commit_message(&message) {
        return stop(bad_message());
    }
    let root = root_of(&req.ctx, cwd).await?;
    let has_pushed_head = pushed_head(&req.ctx, &root).await;
    // The last look before the commit. What git is told to do in the moment
    // between the two is not seen: git has no commit that names what it expects.
    let operation = match body.get("expected") {
        None => None,
        Some(expected) => {
            let operation = match git(&req.ctx, &root, &PROBE, 2000).await {
                Ok(probe) => open_operation(&root, &probe.stdout),
                Err(e) => return Ok(failed(&e)),
            };
            let argv = [
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--untracked-files=no",
            ];
            let now = match git(&req.ctx, &root, &argv, 5000).await {
                Ok(out) => commit_state(&out.stdout, operation),
                Err(e) => return Ok(failed(&e)),
            };
            if expected.as_str() != Some(now.as_str()) {
                let reason = "The repository changed since it was shown. Nothing was committed.";
                return Ok(because(409, "state-changed", reason));
            }
            operation
        }
    };
    let op = GitOp::Commit {
        message: message.clone(),
        amend,
        has_pushed_head,
        operation,
    };
    req.gate(&op, &root)?;
    let mut argv = vec!["commit"];
    if amend {
        argv.push("--amend");
    }
    if amend && message.is_empty() {
        argv.push("--no-edit");
    } else {
        argv.extend(["-F", "-"]);
    }
    let stdin = Some(message).filter(|m| !m.is_empty());
    Ok(
        match git_with(&req.ctx, &root, &argv, 15_000, stdin).await {
            Ok(_) => Reply::ok(&json!({
                "ok": true,
                "amend": amend,
                "hasPushedHead": has_pushed_head,
            })),
            Err(e) if nothing_to_commit(&e) => Reply::json(
                409,
                &json!({ "error": "nothing-to-commit", "reason": "Nothing is staged to commit.", "message": "Nothing is staged to commit." }),
            ),
            Err(e) => failed(&e),
        },
    )
}

/// The string elements of `paths`, which the others are dropped from.
fn path_list(body: &Value) -> Option<Vec<String>> {
    let items = body.get("paths")?.as_array()?;
    let paths: Vec<String> = items
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    (!paths.is_empty()).then_some(paths)
}

fn guard_paths(paths: &[String]) -> Step<()> {
    match paths.iter().find(|p| !is_safe_pathspec(p)) {
        Some(p) => stop(invalid_path(p)),
        None => Ok(()),
    }
}

/// A code, and the sentence the panes show for it.
fn because(status: u16, error: &str, reason: &str) -> Reply {
    Reply::json(status, &json!({ "error": error, "reason": reason }))
}

fn invalid_path(path: &str) -> Reply {
    let reason = format!("This path cannot be given to git: {path}");
    Reply::json(
        400,
        &json!({ "error": "invalid-pathspec", "reason": reason, "path": path }),
    )
}

fn no_branch(name: &str) -> Reply {
    let reason = format!("There is no branch \"{name}\" (any more).");
    Reply::json(
        404,
        &json!({ "error": "branch-not-found", "reason": reason, "name": name }),
    )
}

fn bad_message() -> Reply {
    let reason = "A commit message needs text, and at most 16 KB of it.";
    because(400, "invalid-message", reason)
}

/// Run `argv` then the paths; the answer counts them.
async fn on_paths(
    req: &Request,
    root: &str,
    argv: &[&str],
    paths: &[String],
    done: Value,
) -> Reply {
    let mut argv = argv.to_vec();
    argv.extend(paths.iter().map(String::as_str));
    match git_literal(&req.ctx, root, &argv, 10_000).await {
        Ok(_) => Reply::ok(&done),
        Err(e) => outside_repository(&e).unwrap_or_else(|| {
            Reply::json(
                502,
                &json!({ "error": error_name(e.error), "detail": stderr_or_detail(&e) }),
            )
        }),
    }
}

async fn index_step(req: Request, staging: bool) -> Step<Reply> {
    let body = req.body()?;
    let (Some(cwd), Some(paths)) = (filled(&body, "cwd"), path_list(&body)) else {
        return stop(Reply::error(400, "cwd and non-empty paths[] required"));
    };
    guard_paths(&paths)?;
    let root = root_of(&req.ctx, cwd).await?;
    let op = if staging {
        GitOp::Stage {
            paths: paths.clone(),
        }
    } else {
        GitOp::Unstage {
            paths: paths.clone(),
        }
    };
    req.gate(&op, &root)?;
    let (argv, key): (&[&str], &str) = if staging {
        (&["add", "--"], "staged")
    } else {
        (&["restore", "--staged", "--"], "unstaged")
    };
    let mut done = Map::new();
    done.insert("ok".into(), true.into());
    done.insert(key.into(), paths.len().into());
    Ok(on_paths(&req, &root, argv, &paths, done.into()).await)
}

pub async fn stage(req: Request) -> Reply {
    answer(index_step(req, true).await)
}

pub async fn unstage(req: Request) -> Reply {
    answer(index_step(req, false).await)
}

pub async fn discard(req: Request) -> Reply {
    answer(discard_step(req).await)
}

async fn discard_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let mode = match string(&body, "mode") {
        Some("working") => Some(("working", DiscardMode::Working)),
        Some("staged") => Some(("staged", DiscardMode::Staged)),
        Some("untracked") => Some(("untracked", DiscardMode::Untracked)),
        _ => None,
    };
    let (Some(cwd), Some(paths), Some((name, mode))) =
        (filled(&body, "cwd"), path_list(&body), mode)
    else {
        return stop(Reply::error(400, "cwd, paths[], mode required"));
    };
    guard_paths(&paths)?;
    let root = root_of(&req.ctx, cwd).await?;
    let op = GitOp::Discard {
        paths: paths.clone(),
        mode,
    };
    req.gate(&op, &root)?;
    let argv: &[&str] = match mode {
        DiscardMode::Staged => &["restore", "--staged", "--"],
        DiscardMode::Untracked => &["clean", "-f", "-d", "--"],
        DiscardMode::Working => &["restore", "--"],
    };
    let done = json!({ "ok": true, "discarded": paths.len(), "mode": name });
    Ok(on_paths(&req, &root, argv, &paths, done).await)
}

fn invalid_ref(field: Option<&str>, value: &str) -> Reply {
    let reason = format!("Git does not take \"{value}\" as a branch name.");
    let body = match field {
        Some(field) => {
            json!({ "error": "invalid-ref", "reason": reason, "field": field, "value": value })
        }
        None => json!({ "error": "invalid-ref", "reason": reason, "value": value }),
    };
    Reply::json(400, &body)
}

fn cwd_and_name(body: &Value) -> Step<(&str, &str)> {
    match (filled(body, "cwd"), filled(body, "name")) {
        (Some(cwd), Some(name)) => Ok((cwd, name)),
        _ => stop(Reply::error(400, "cwd and name required")),
    }
}

pub async fn branch_create(req: Request) -> Reply {
    answer(branch_create_step(req).await)
}

async fn branch_create_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let from = filled(&body, "from").unwrap_or("HEAD");
    let (cwd, name) = cwd_and_name(&body)?;
    if !is_safe_ref(name) {
        return stop(invalid_ref(Some("name"), name));
    }
    if from != "HEAD" && !is_safe_ref(from) {
        return stop(invalid_ref(Some("from"), from));
    }
    let root = root_of(&req.ctx, cwd).await?;
    let op = GitOp::BranchCreate {
        name: name.into(),
        from: if from == "HEAD" { "main" } else { from }.into(),
    };
    req.gate(&op, &root)?;
    Ok(
        match git(&req.ctx, &root, &["branch", name, from], 5000).await {
            Ok(_) => Reply::ok(&json!({ "ok": true, "name": name, "from": from })),
            Err(e) if stderr_of(&e).contains("already exists") => {
                let reason = format!("A branch \"{name}\" is there already.");
                Reply::json(
                    409,
                    &json!({ "error": "branch-exists", "reason": reason, "name": name }),
                )
            }
            Err(e) => failed(&e),
        },
    )
}

pub async fn branch_switch(req: Request) -> Reply {
    answer(branch_switch_step(req).await)
}

async fn branch_switch_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let detach = flag(&body, "detach");
    let (cwd, name) = cwd_and_name(&body)?;
    if !is_safe_ref(name) {
        return stop(invalid_ref(None, name));
    }
    let root = root_of(&req.ctx, cwd).await?;
    let argv = ["status", "--porcelain", "--untracked-files=no"];
    let Ok(probe) = git(&req.ctx, &root, &argv, 3000).await else {
        return stop(because(
            502,
            "status-probe-failed",
            "Git could not say whether there are uncommitted changes, so nothing was done.",
        ));
    };
    let op = GitOp::BranchSwitch {
        name: name.into(),
        working_tree_clean: js::trim(&probe.stdout).is_empty(),
        detach: Some(detach),
    };
    req.gate(&op, &root)?;
    let argv: &[&str] = if detach {
        &["switch", "--detach", name]
    } else {
        &["switch", name]
    };
    Ok(match git(&req.ctx, &root, argv, 5000).await {
        Ok(_) => Reply::ok(&json!({ "ok": true, "name": name, "detached": detach })),
        Err(e) => {
            let stderr = stderr_of(&e);
            let lower = stderr.to_ascii_lowercase();
            if stderr.contains("did not match any file") || stderr.contains("invalid reference") {
                no_branch(name)
            } else if lower.contains("would be overwritten")
                || lower.contains("commit your changes or stash them")
            {
                let detail = format!(
                    "git refused: uncommitted changes touch files that differ on `{name}`. Stash them (Source Control ▸ ⋯ ▸ Stash), switch, then pop."
                );
                Reply::json(
                    409,
                    &json!({
                        "error": "local-changes-would-be-overwritten",
                        "detail": detail,
                        "stderr": stderr,
                    }),
                )
            } else {
                failed(&e)
            }
        }
    })
}

pub async fn branch_delete(req: Request) -> Reply {
    answer(branch_delete_step(req).await)
}

async fn branch_delete_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let force = flag(&body, "force");
    let (cwd, name) = cwd_and_name(&body)?;
    if !is_safe_ref(name) {
        return stop(invalid_ref(None, name));
    }
    let root = root_of(&req.ctx, cwd).await?;
    let list = ["branch", "--list", name];
    let (head, listed, merged_list) = tokio::join!(
        git(&req.ctx, &root, &["symbolic-ref", "--short", "HEAD"], 1500),
        git(&req.ctx, &root, &list, 3000),
        git(&req.ctx, &root, &["branch", "--merged"], 3000),
    );
    // git refuses to delete a branch another worktree holds (`+`) with either
    // flag, so there is nothing to confirm.
    if listed.is_ok_and(|l| l.stdout.starts_with("+ ")) {
        return stop(Reply::json(
            409,
            &json!({
                "error": "branch-in-other-worktree",
                "reason": "That branch is checked out in another worktree. Remove the worktree or switch it to another branch first.",
                "name": name,
            }),
        ));
    }
    let is_current = head.is_ok_and(|h| js::trim(&h.stdout) == name);
    let merged = merged_list.is_ok_and(|m| {
        m.stdout.split('\n').any(|line| {
            let rest = line.strip_prefix('*').unwrap_or(line);
            let line = if rest.starts_with(char::is_whitespace) {
                rest
            } else {
                line
            };
            js::trim(line) == name
        })
    });
    let op = GitOp::BranchDelete {
        name: name.into(),
        merged,
        is_current,
    };
    req.gate(&op, &root)?;
    let forced = force || !merged;
    let argv = ["branch", if forced { "-D" } else { "-d" }, name];
    Ok(match git(&req.ctx, &root, &argv, 5000).await {
        Ok(_) => Reply::ok(&json!({
            "ok": true,
            "name": name,
            "merged": merged,
            "forced": forced,
        })),
        Err(e) if stderr_of(&e).contains("not found") => no_branch(name),
        Err(e) => failed(&e),
    })
}

fn invalid_remote(remote: &str) -> Reply {
    let reason = format!("Git does not take \"{remote}\" as the name of a remote.");
    Reply::json(
        400,
        &json!({ "error": "invalid-remote", "reason": reason, "value": remote }),
    )
}

/// `res.stderr ?? res.detail`.
fn remote_failed(e: &RunGitErr) -> Reply {
    remote_error_response(stderr_or_detail(e))
}

/// How many commits the upstream has that HEAD has not.
async fn upstream_ahead(ctx: &Ctx, root: &str) -> i64 {
    if git(ctx, root, &["rev-parse", "--abbrev-ref", "@{u}"], 1500)
        .await
        .is_err()
    {
        return 0;
    }
    let argv = ["rev-list", "--count", "HEAD..@{u}"];
    let Ok(behind) = git(ctx, root, &argv, 3000).await else {
        return 0;
    };
    match parse_int(&behind.stdout) {
        Some(n) if n > 0.0 => n as i64,
        _ => 0,
    }
}

pub async fn push(req: Request) -> Reply {
    answer(push_step(req).await)
}

async fn push_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let remote = filled(&body, "remote").unwrap_or(DEFAULT_REMOTE);
    let branch = filled(&body, "branch");
    let lease = flag(&body, "forceWithLease");
    let set_upstream = flag(&body, "setUpstream");
    let Some(cwd) = filled(&body, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    if !is_safe_remote(remote) {
        return stop(invalid_remote(remote));
    }
    if let Some(branch) = branch
        && !is_safe_ref(branch)
    {
        return stop(invalid_ref(Some("branch"), branch));
    }
    let root = root_of(&req.ctx, cwd).await?;
    let branch = match branch {
        Some(branch) => branch.to_string(),
        None => {
            let head = git(&req.ctx, &root, &["symbolic-ref", "--short", "HEAD"], 1500).await;
            let Some(name) = head.ok().and_then(|h| text(&h.stdout).map(str::to_string)) else {
                return stop(Reply::json(
                    409,
                    &json!({
                        "error": "detached-head",
                        "reason": "No branch is checked out. Check out a branch before pushing.",
                        "remedy": "check out a branch before pushing",
                    }),
                ));
            };
            name
        }
    };
    let ahead = if set_upstream {
        0
    } else {
        upstream_ahead(&req.ctx, &root).await
    };
    let op = GitOp::Push {
        force: if lease {
            PushForce::WithLease
        } else {
            PushForce::None
        },
        branch: branch.clone(),
        upstream_ahead: ahead,
        set_upstream: Some(set_upstream),
    };
    req.gate(&op, &root)?;
    let mut argv = vec!["push"];
    if lease {
        argv.push("--force-with-lease");
    }
    if set_upstream {
        argv.push("--set-upstream");
    }
    argv.extend([remote, branch.as_str()]);
    Ok(match git(&req.ctx, &root, &argv, 90_000).await {
        Ok(out) => Reply::ok(&json!({
            "ok": true,
            "remote": remote,
            "branch": branch,
            "forced": lease,
            "setUpstream": set_upstream,
            "note": text(&out.stderr),
        })),
        Err(e) => remote_failed(&e),
    })
}

pub async fn pull(req: Request) -> Reply {
    answer(pull_step(req).await)
}

async fn pull_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let strategy = match string(&body, "strategy") {
        Some("ff-only") => Some(("ff-only", PullStrategy::FfOnly)),
        Some("rebase") => Some(("rebase", PullStrategy::Rebase)),
        Some("merge") => Some(("merge", PullStrategy::Merge)),
        _ => None,
    };
    let (Some(cwd), Some((name, strategy))) = (filled(&body, "cwd"), strategy) else {
        return stop(Reply::error(400, "cwd and strategy required"));
    };
    let root = root_of(&req.ctx, cwd).await?;
    let Ok(probe) = git(&req.ctx, &root, &["status", "--porcelain"], 3000).await else {
        return stop(because(
            502,
            "status-probe-failed",
            "Git could not say whether there are uncommitted changes, so nothing was done.",
        ));
    };
    if !js::trim(&probe.stdout).is_empty() {
        return stop(Reply::json(
            409,
            &json!({
                "error": "dirty-working-tree",
                "reason": "There are uncommitted changes. Commit or discard them before pulling.",
                "remedy": "commit or discard changes before pulling",
            }),
        ));
    }
    req.gate(&GitOp::Pull { strategy }, &root)?;
    let argv: &[&str] = match strategy {
        PullStrategy::FfOnly => &["pull", "--ff-only"],
        PullStrategy::Rebase => &["pull", "--rebase"],
        PullStrategy::Merge => &["pull", "--no-rebase", "--no-ff"],
    };
    Ok(match git(&req.ctx, &root, argv, 90_000).await {
        Ok(out) => Reply::ok(&json!({
            "ok": true,
            "strategy": name,
            "note": text(&out.stdout).or_else(|| text(&out.stderr)),
        })),
        Err(e) => remote_failed(&e),
    })
}

pub async fn fetch(req: Request) -> Reply {
    answer(fetch_step(req).await)
}

async fn fetch_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let remote = filled(&body, "remote").unwrap_or(DEFAULT_REMOTE);
    let Some(cwd) = filled(&body, "cwd") else {
        return stop(Reply::error(400, "cwd required"));
    };
    if !is_safe_remote(remote) {
        return stop(invalid_remote(remote));
    }
    let root = root_of(&req.ctx, cwd).await?;
    req.gate(
        &GitOp::Fetch {
            remote: remote.into(),
        },
        &root,
    )?;
    Ok(
        match git(&req.ctx, &root, &["fetch", remote], 60_000).await {
            Ok(out) => Reply::ok(&json!({
                "ok": true,
                "remote": remote,
                "note": text(&out.stderr),
            })),
            Err(e) => remote_failed(&e),
        },
    )
}

pub async fn stash(req: Request) -> Reply {
    answer(stash_step(req).await)
}

async fn stash_step(req: Request) -> Step<Reply> {
    let body = req.body()?;
    let action = match string(&body, "action") {
        Some("push") => Some(("push", StashAction::Push)),
        Some("pop") => Some(("pop", StashAction::Pop)),
        Some("apply") => Some(("apply", StashAction::Apply)),
        Some("drop") => Some(("drop", StashAction::Drop)),
        _ => None,
    };
    let (Some(cwd), Some((name, action))) = (filled(&body, "cwd"), action) else {
        return stop(Reply::error(
            400,
            "cwd and action (push|pop|apply|drop) required",
        ));
    };
    let message = string(&body, "message").and_then(|m| text(m));
    if message.is_some_and(|m| !is_safe_commit_message(m)) {
        return stop(bad_message());
    }
    let index = body
        .get("index")
        .and_then(Value::as_f64)
        .filter(|n| n.fract() == 0.0 && (0.0..1000.0).contains(n));
    let untracked = flag(&body, "includeUntracked");
    let root = stash_root(&req.ctx, cwd).await?;
    let argv = ["stash", "list", "--pretty=format:%gd"];
    let entries = git(&req.ctx, &root, &argv, 5000).await.map_or(0, |r| {
        r.stdout
            .split('\n')
            .filter(|l| !js::trim(l).is_empty())
            .count() as i64
    });
    let op = GitOp::Stash {
        action,
        entry_count: entries,
    };
    req.gate(&op, &root)?;
    let mut argv = vec!["stash", name];
    let wanted = index.map(|n| format!("stash@{{{}}}", n as u64));
    if action == StashAction::Push {
        if untracked {
            argv.push("--include-untracked");
        }
        if let Some(message) = message {
            argv.extend(["-m", message]);
        }
    } else if let Some(wanted) = &wanted {
        argv.push(wanted);
    }
    Ok(match git(&req.ctx, &root, &argv, 15_000).await {
        Ok(out) => Reply::ok(&json!({
            "ok": true,
            "action": name,
            "note": text(&out.stdout).or_else(|| text(&out.stderr)),
        })),
        Err(e) if stderr_of(&e).contains("No local changes") => {
            because(409, "nothing-to-stash", "There is nothing to stash.")
        }
        Err(e) => failed(&e),
    })
}
