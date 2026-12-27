//! Projects, files and git, over `marvin-files`. Each mutating route checks
//! what the original's handler checks first.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, Response, StatusCode, header, request};
use bytes::Bytes;
use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::fs_write_confirm_registry::FsConfirms;
use marvin_files::reply::Reply;
use marvin_files::routes::{Query, git, projects, read, write};

use crate::config::Config;
use crate::csrf;
use crate::routes::{Answer, App, NEXT_VARY};

/// The original's process as this one has to see it.
pub fn context(config: &Config) -> Ctx {
    let server_dir = config
        .server_js
        .parent()
        .unwrap_or(std::path::Path::new("/"))
        .display()
        .to_string();
    Ctx {
        data_dir: DataDir(config.data_dir.clone()),
        server_dir,
        home: config.home.display().to_string(),
        env: crate::child::environment(config),
        trash: std::env::var("MARVIN_RUST_TRASH")
            .unwrap_or_else(|_| marvin_files::ctx::TRASH.to_string()),
    }
}

/// Types the routes send that Next's compressor leaves alone.
const UNCOMPRESSED: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/heic",
    "application/pdf",
];

pub(crate) fn response(reply: Reply) -> Response<Body> {
    let mut response = Response::new(Body::from(reply.body));
    *response.status_mut() =
        StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = response.headers_mut();
    for (name, value) in reply.headers {
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.append(HeaderName::from_static(name), value);
        }
    }
    // Next names `Accept-Encoding` only when there is a body it might encode.
    let compressible = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !UNCOMPRESSED.contains(&v));
    let vary = if compressible {
        NEXT_VARY
    } else {
        NEXT_VARY.trim_end_matches(", Accept-Encoding")
    };
    headers.append(header::VARY, HeaderValue::from_static(vary));
    response
}

/// Run a handler off the async threads; `None` goes to the original.
fn answer(
    app: Arc<App>,
    route: &'static str,
    mutates: bool,
    parts: request::Parts,
    body: Bytes,
    handler: impl FnOnce(&Ctx, &Query, &[u8]) -> Option<Reply> + Send + 'static,
) -> Answer {
    Box::pin(async move {
        if mutates && let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
            return refusal;
        }
        let ctx = context(&app.config);
        let query = Query::of(parts.uri.query());
        let bytes = body.clone();
        let done = tokio::task::spawn_blocking(move || handler(&ctx, &query, &bytes)).await;
        match done {
            Ok(Some(reply)) => response(reply),
            Ok(None) => app.original(route, parts, body).await,
            Err(_) => response(Reply::thrown()),
        }
    })
}

pub fn projects_list(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "PROJECTS", false, parts, body, |ctx, _, _| {
        projects::list(ctx)
    })
}

pub fn projects_add(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "PROJECTS_ADD", true, parts, body, |ctx, _, body| {
        projects::add(ctx, body)
    })
}

pub fn projects_remove(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(
        app,
        "PROJECTS_REMOVE",
        true,
        parts,
        body,
        |ctx, query, _| projects::remove(ctx, query),
    )
}

pub fn projects_verify(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(
        app,
        "PROJECTS_VERIFY",
        false,
        parts,
        body,
        |ctx, query, _| Some(projects::verify(ctx, query)),
    )
}

pub fn projects_active(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "PROJECTS_ACTIVE", false, parts, body, |ctx, _, _| {
        projects::active(ctx)
    })
}

pub fn projects_set_active(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(
        app,
        "PROJECTS_SET_ACTIVE",
        true,
        parts,
        body,
        |ctx, _, body| projects::set_active(ctx, body),
    )
}

/// A route that runs programs, on the async side.
fn answer_async<F>(
    app: Arc<App>,
    parts: request::Parts,
    handler: impl FnOnce(Arc<App>, Arc<Ctx>, Query) -> F + Send + 'static,
) -> Answer
where
    F: Future<Output = Reply> + Send + 'static,
{
    Box::pin(async move {
        let ctx = Arc::new(context(&app.config));
        let query = Query::of(parts.uri.query());
        response(handler(app, ctx, query).await)
    })
}

pub fn files_tree(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    answer_async(app, parts, |app, ctx, query| async move {
        read::tree(ctx, &app.walks, query).await
    })
}

pub fn files_search(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    answer_async(app, parts, |_, ctx, query| read::search(ctx, query))
}

pub fn files_status(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    answer_async(app, parts, |_, ctx, query| read::status(ctx, query))
}

pub fn files_content(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "FILES_CONTENT", false, parts, body, |ctx, query, _| {
        Some(read::content(ctx, query))
    })
}

pub fn files_raw(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "FILES_RAW", false, parts, body, |ctx, query, _| {
        Some(read::raw(ctx, query))
    })
}

pub fn files_reveal(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    answer(app, "FILES_REVEAL", true, parts, body, |ctx, _, body| {
        Some(read::reveal(ctx, body))
    })
}

/// Repeated values joined, as the original reads a header.
fn header_text(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let all: Vec<String> = headers
        .get_all(name)
        .iter()
        .map(|v| v.as_bytes().iter().map(|&b| char::from(b)).collect())
        .collect();
    (!all.is_empty()).then(|| all.join(", "))
}

type Mutation = fn(&Ctx, &FsConfirms, Option<&str>, &[u8]) -> Reply;

/// A route of the token family: CSRF, then the handler with the token sent.
fn files_write(app: Arc<App>, parts: request::Parts, body: Bytes, handler: Mutation) -> Answer {
    let token = header_text(&parts.headers, "x-marvin-confirmed");
    let confirms = app.fs_confirms.clone();
    answer(
        app,
        "FILES_WRITE",
        true,
        parts,
        body,
        move |ctx, _, body| Some(handler(ctx, &confirms, token.as_deref(), body)),
    )
}

pub fn write_confirm(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    files_write(app, parts, body, |ctx, confirms, _, body| {
        write::confirm(ctx, confirms, body)
    })
}

pub fn write_create(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    files_write(app, parts, body, write::create)
}

/// A save also tells a running turn what the user typed (ADR-0144).
pub fn write_save(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    let token = header_text(&parts.headers, "x-marvin-confirmed");
    let confirms = app.fs_confirms.clone();
    let behind = app.clone();
    answer(
        app,
        "FILES_WRITE",
        true,
        parts,
        body,
        move |ctx, _, body| {
            let reply = write::save(ctx, &confirms, token.as_deref(), body);
            if reply.status == 200 {
                behind.note_user_write(&reply.body);
            }
            Some(reply)
        },
    )
}

pub fn write_rename(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    files_write(app, parts, body, write::rename)
}

pub fn write_move(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    files_write(app, parts, body, write::move_into)
}

pub fn write_delete(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    files_write(app, parts, body, write::delete)
}

pub fn write_upload(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    let content_type = parts.headers.get(header::CONTENT_TYPE).map(|v| {
        v.as_bytes()
            .iter()
            .map(|&b| char::from(b))
            .collect::<String>()
    });
    answer(
        app,
        "FILES_WRITE",
        true,
        parts,
        body,
        move |ctx, _, body| Some(write::upload(ctx, content_type.as_deref(), body)),
    )
}

/// A read of the repository.
fn git_read<F>(
    app: Arc<App>,
    parts: request::Parts,
    handler: impl FnOnce(Arc<Ctx>, Query) -> F + Send + 'static,
) -> Answer
where
    F: Future<Output = Reply> + Send + 'static,
{
    answer_async(app, parts, |_, ctx, query| handler(ctx, query))
}

pub fn git_status(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    let seen = header_text(&parts.headers, "if-none-match");
    git_read(app, parts, |ctx, query| git::status(ctx, query, seen))
}

pub fn git_diff(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::diff)
}

pub fn git_log(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::log)
}

pub fn git_graph(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::graph)
}

pub fn git_branches(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::branches)
}

pub fn git_repos(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::repos)
}

pub fn git_stash_list(app: Arc<App>, parts: request::Parts, _: Bytes) -> Answer {
    git_read(app, parts, git::stash_list)
}

/// A mutating route: CSRF, then the handler with the family's token ledger. Run
/// on its own task: a client that goes away does not stop a git half way.
fn git_write<F>(
    app: Arc<App>,
    parts: request::Parts,
    body: Bytes,
    handler: fn(git::Request) -> F,
) -> Answer
where
    F: Future<Output = Reply> + Send + 'static,
{
    Box::pin(async move {
        if let Some(refusal) = csrf::require_marvin_client(&parts.headers) {
            return refusal;
        }
        let request = git::Request {
            ctx: Arc::new(context(&app.config)),
            confirms: app.git_confirms.clone(),
            token: header_text(&parts.headers, "x-marvin-confirmed"),
            body: body.to_vec(),
        };
        let done = tokio::spawn(handler(request)).await;
        response(done.unwrap_or_else(|_| Reply::thrown()))
    })
}

pub fn write_git_confirm(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::confirm)
}

pub fn write_git_commit(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::commit)
}

pub fn write_git_stage(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::stage)
}

pub fn write_git_unstage(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::unstage)
}

pub fn write_git_discard(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::discard)
}

pub fn write_git_branch_create(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::branch_create)
}

pub fn write_git_branch_switch(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::branch_switch)
}

pub fn write_git_branch_delete(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::branch_delete)
}

pub fn write_git_push(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::push)
}

pub fn write_git_pull(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::pull)
}

pub fn write_git_fetch(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::fetch)
}

pub fn write_git_stash(app: Arc<App>, parts: request::Parts, body: Bytes) -> Answer {
    git_write(app, parts, body, git::stash)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use axum::http::{HeaderMap, HeaderName, HeaderValue};

    use crate::csrf::require_marvin_client;

    fn refused(name: &'static str, value: &'static str) -> Option<u16> {
        let mut headers = HeaderMap::new();
        if !name.is_empty() {
            let name = HeaderName::from_bytes(name.as_bytes()).unwrap();
            headers.insert(name, HeaderValue::from_static(value));
        }
        require_marvin_client(&headers).map(|r| r.status().as_u16())
    }

    /// `csrf.test.ts`, the guard the ported routes use.
    #[test]
    fn only_the_client_header_with_its_value_passes() {
        assert_eq!(refused("x-marvin-client", "1"), None);
        assert_eq!(refused("", ""), Some(403));
        assert_eq!(refused("x-marvin-client", "0"), Some(403));
        assert_eq!(refused("X-MARVIN-CLIENT", "1"), None);
    }
}
