//! `lib/csrf.ts`: what a mutating request must look like.

use axum::body::Body;
use axum::http::{HeaderMap, Response, StatusCode};
use serde_json::json;

use crate::routes::next_json;

/// As Node and `fetch` hand a header on: repeated ones joined with ", " and
/// trimmed, except `referer`, where Node keeps the first. Bytes are Latin-1.
fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    let keep = if name == "referer" { 1 } else { usize::MAX };
    let all: Vec<String> = headers
        .get_all(name)
        .iter()
        .take(keep)
        .map(|v| v.as_bytes().iter().map(|&b| char::from(b)).collect())
        .collect();
    (!all.is_empty()).then(|| all.join(", ").trim_matches([' ', '\t']).to_string())
}

/// The original adds brackets to a host that has them already, so an origin
/// written `http://[::1]` is refused. Kept as it is.
fn allowed_origin(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    let host = if value.starts_with("http://[::") || value.starts_with("https://[::") {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

fn refuse(error: &str, detail: String) -> Response<Body> {
    next_json(
        StatusCode::FORBIDDEN,
        &json!({ "error": error, "detail": detail }),
    )
}

/// The refusal, if the request is one the original would not take.
pub fn require_marvin_client(headers: &HeaderMap) -> Option<Response<Body>> {
    if header(headers, "x-marvin-client").as_deref() != Some("1") {
        return Some(refuse(
            "csrf-guard",
            "mutating routes require \"x-marvin-client: 1\" \u{2014} this forces a CORS preflight \
             so a drive-by tab at another origin cannot trigger the request"
                .into(),
        ));
    }
    require_loopback_client(headers)
}

/// For a caller that is a program on this machine and sends no
/// `x-marvin-client`: only the origin and `Sec-Fetch-Site` halves.
pub fn require_loopback_client(headers: &HeaderMap) -> Option<Response<Body>> {
    if let Some(origin) = header(headers, "origin").or_else(|| header(headers, "referer"))
        && !allowed_origin(&origin)
    {
        return Some(refuse(
            "csrf-guard-origin",
            format!("Origin \"{origin}\" not in the allowlist (localhost / 127.0.0.1 / [::1])"),
        ));
    }
    if let Some(site) = header(headers, "sec-fetch-site")
        && site != "same-origin"
        && site != "none"
    {
        return Some(refuse(
            "csrf-guard-fetch-site",
            format!("Sec-Fetch-Site \"{site}\" indicates a cross-origin request"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_are_judged_as_the_original_judges_them() {
        for ok in [
            "http://localhost:3030",
            "http://127.0.0.1",
            "http://LOCALHOST/x",
            "http://127.1",
            "http://[0:0::1]",
        ] {
            assert!(allowed_origin(ok), "{ok}");
        }
        for bad in [
            "http://[::1]:3030",
            "http://evil.example",
            "null",
            "localhost:3030",
            "file://localhost/x",
            "",
        ] {
            assert!(!allowed_origin(bad), "{bad}");
        }
    }
}
