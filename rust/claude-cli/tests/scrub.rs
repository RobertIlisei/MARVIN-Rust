//! Committed recordings and fixtures carry nothing about an account or a machine.

use std::path::Path;

use serde_json::Value;

fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("fixtures").flatten() {
        if entry.path().is_dir() {
            files(&entry.path(), out);
        } else {
            out.push(entry.path());
        }
    }
}

/// `name@host.tld`, without pulling in a regex library.
fn has_email(text: &str) -> bool {
    text.match_indices('@').any(|(at, _)| {
        let local = text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        let host: String = text[at + 1..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || ".-".contains(*c))
            .collect();
        local
            && host
                .trim_end_matches('.')
                .rsplit_once('.')
                .is_some_and(|(name, tld)| {
                    !name.is_empty()
                        && tld.len() >= 2
                        && tld.chars().all(|c| c.is_ascii_alphabetic())
                })
    })
}

fn accounts<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k == "account" {
                    out.push(x);
                }
                accounts(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| accounts(x, out)),
        _ => {}
    }
}

#[test]
fn fixtures_are_clean() {
    let mut all = Vec::new();
    files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        &mut all,
    );
    assert!(all.len() >= 23, "{all:?}");
    let user = std::env::var("USER").unwrap_or_default();
    for path in all {
        let text = std::fs::read_to_string(&path).expect("fixture");
        assert!(!has_email(&text), "e-mail address in {}", path.display());
        for bad in [
            "claude.ai/code",
            "session_01",
            "sk-ant",
            "organizationUuid",
            "organization_uuid",
            "accountUuid",
            "emailAddress",
            "messaging_socket_path",
            "/private/tmp/claude-",
        ] {
            assert!(!text.contains(bad), "{bad} in {}", path.display());
        }
        let home_paths = text
            .match_indices("/Users/")
            .filter(|(i, _)| !text[*i..].starts_with("/Users/user/"));
        assert_eq!(home_paths.count(), 0, "a home path in {}", path.display());
        if user.len() > 3 && user != "user" {
            assert!(!text.contains(&user), "the user name in {}", path.display());
        }
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let Some(inner) = entry["line"]
                .as_str()
                .and_then(|l| serde_json::from_str::<Value>(l).ok())
            else {
                continue;
            };
            let mut found = Vec::new();
            accounts(&inner, &mut found);
            for account in found {
                assert_eq!(
                    account,
                    &serde_json::json!({"subscriptionType": "redacted"}),
                    "{}",
                    path.display()
                );
            }
        }
    }
}
