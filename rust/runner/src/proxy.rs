//! The OpenRouter proxy route, without its transport: who may call it, what is
//! sent on, and the one answer it gives itself.

use marvin_settings::auth::{PROXY_TOKEN_HEADER, Secret};

pub const UPSTREAM: &str = "https://openrouter.ai/api";
const PREFIX: &str = "/api/proxy/openrouter";
const FAKE_PREFIX: &str = "sk-ant-api03-";

/// Compares without stopping at the first difference.
pub fn token_ok(presented: Option<&str>, expected: &Secret) -> bool {
    let expected = expected.expose().as_bytes();
    presented.is_some_and(|p| {
        p.len() == expected.len()
            && p.bytes()
                .zip(expected)
                .fold(0u8, |diff, (a, b)| diff | (a ^ b))
                == 0
    })
}

/// The path at OpenRouter, without the leading slash.
pub fn upstream_path(path: &str) -> String {
    let rest = path.strip_prefix(PREFIX).unwrap_or(path);
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if rest.starts_with("v1") {
        rest.into()
    } else if rest.is_empty() {
        "v1/messages".into()
    } else {
        format!("v1/{rest}")
    }
}

/// OpenRouter has no token count; a rough one is better than none.
pub fn counted(path: &str, body: &str) -> Option<u64> {
    (path == "v1/messages/count_tokens")
        .then(|| (marvin_base::js::len(body) as u64).div_ceil(4).max(1))
}

/// Is this caller's header sent on? Not the host, not the key, not the token.
pub fn forwarded(name: &str) -> bool {
    // Those of the hop end here: the body is sent on anew.
    ![
        "host",
        "x-api-key",
        PROXY_TOKEN_HEADER,
        "connection",
        "keep-alive",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "expect",
    ]
    .iter()
    .any(|h| h.eq_ignore_ascii_case(name))
}

/// The key as OpenRouter takes it.
pub fn bearer(x_api_key: &str) -> String {
    let key = x_api_key.strip_prefix(FAKE_PREFIX).unwrap_or(x_api_key);
    format!("Bearer {key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_minted_token_passes() {
        let token = Secret::new("abc123".to_string());
        assert!(token_ok(Some("abc123"), &token));
        for wrong in [
            None,
            Some(""),
            Some("abc12"),
            Some("abc1234"),
            Some("abc124"),
        ] {
            assert!(!token_ok(wrong, &token), "{wrong:?}");
        }
    }

    #[test]
    fn the_path_and_the_estimate() {
        for (path, sent) in [
            ("/api/proxy/openrouter/v1/messages", "v1/messages"),
            ("/api/proxy/openrouter/messages", "v1/messages"),
            ("/api/proxy/openrouter/", "v1/messages"),
            ("/api/proxy/openrouter", "v1/messages"),
        ] {
            assert_eq!(upstream_path(path), sent, "{path}");
        }
        let counting = "v1/messages/count_tokens";
        assert_eq!(counted(counting, ""), Some(1));
        assert_eq!(counted(counting, "123456789"), Some(3));
        assert_eq!(counted("v1/messages", "123456789"), None);
    }

    #[test]
    fn the_key_goes_as_a_bearer_and_the_token_stays_here() {
        assert_eq!(bearer("sk-ant-api03-sk-or-v1-x"), "Bearer sk-or-v1-x");
        assert_eq!(bearer("sk-or-v1-x"), "Bearer sk-or-v1-x");
        for kept in ["Host", "X-Api-Key", PROXY_TOKEN_HEADER] {
            assert!(!forwarded(kept), "{kept}");
        }
        for hop in ["Transfer-Encoding", "Connection", "TE", "Upgrade"] {
            assert!(!forwarded(hop), "{hop}");
        }
        assert!(forwarded("anthropic-version"));
    }
}
