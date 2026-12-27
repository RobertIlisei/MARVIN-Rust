//! `session-redaction.test.ts`. Every value is made up and put together here.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::time::Instant;

use marvin_base::paths::DataDir;
use marvin_sessions::secrets::contains_secret_shape;
use marvin_sessions::transcript::append_session_turn;
use serde_json::{Value, json};

fn saved(text: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let data = DataDir(dir.path().to_path_buf());
    append_session_turn(
        &data,
        "p",
        "s",
        &json!({"type": "turn.user", "message": text}),
    )
    .unwrap();
    let raw = std::fs::read_to_string(data.session_file("p", "s").unwrap()).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    parsed["message"].as_str().unwrap().to_string()
}

fn fill_from(length: usize, alphabet: &str) -> String {
    let letters: Vec<char> = alphabet.chars().collect();
    (0..length)
        .map(|i| letters[(i * 7) % letters.len()])
        .collect()
}

fn fill(length: usize) -> String {
    fill_from(length, "aB3dE5fG7hJ9kL1mN")
}

#[test]
fn tokens_never_reach_the_transcript() {
    let hex = |n| fill_from(n, "0123456789abcdef");
    let gitlab = [
        "glpat", "gldt", "glrt", "glrtr", "glcbt", "gljsrt", "glptt", "glft", "glimt", "glagent",
        "glwt", "gloas", "glsoat", "glffct", "glhcat",
    ];
    let mut tokens: Vec<String> = gitlab
        .iter()
        .map(|p| [p, "-", &fill(20)].concat())
        .collect();
    tokens.extend([
        ["glpat", "-", &fill(27), ".01.", &fill_from(9, "0a1b2c")].concat(),
        ["glcbt", "-", "64_", &fill(20)].concat(),
        ["_gitlab_session", "=", &hex(32)].concat(),
        ["github", "_pat_", &fill(22), "_", &fill(59)].concat(),
        ["AI", "za", &fill_from(35, "aB3-dE5_fG7")].concat(),
        ["sk-", "proj-", &fill(60), "_", &fill(20)].concat(),
        ["sk-", "svcacct-", &fill(40)].concat(),
        ["sk-", "admin-", &fill(40)].concat(),
        ["sk-", &fill(20), "T3Blbk", "FJ", &fill(20)].concat(),
        ["sk-", "or-v1-", &hex(64)].concat(),
        ["sk_", "live_", &fill(24)].concat(),
        ["sk_", "test_", &fill(99)].concat(),
        ["rk_", "live_", &fill(24)].concat(),
        ["rk_", "test_", &fill(24)].concat(),
        ["sk_", "org_", "live_", &fill(24)].concat(),
        ["whsec", "_", &fill(32)].concat(),
    ]);
    let around = [
        ("", ""),
        ("TOKEN=", "\n"),
        ("{\"key\":\"", "\"}"),
        ("use ", "."),
        ("(", ")"),
        ("https://h.example/?k=", "&x=1"),
    ];
    for token in &tokens {
        for (before, after) in around {
            assert_eq!(
                saved(&format!("{before}{token}{after}")),
                format!("{before}[REDACTED]{after}"),
                "{token}"
            );
        }
        assert!(contains_secret_shape(&format!("use {token}")), "{token}");
    }
}

fn body() -> [String; 3] {
    let line = fill_from(64, "aB3dE5fG7hJ9kL1mN+/");
    [line.clone(), line, [&fill(30), "=="].concat()]
}

fn pem(newline: &str, kind: &str) -> String {
    let mut lines = vec![["-----BEGIN ", kind, "PRIVATE KEY-----"].concat()];
    lines.extend(body());
    lines.push(["-----END ", kind, "PRIVATE KEY-----"].concat());
    lines.join(newline)
}

#[test]
fn private_keys_go_with_their_body() {
    for (kind, newline) in [
        ("", "\n"),
        ("RSA ", "\n"),
        ("ENCRYPTED ", "\r\n"),
        ("", "\\n"),
        ("", "\\\\n"),
    ] {
        assert_eq!(
            saved(&format!("before {} after", pem(newline, kind))),
            "before [REDACTED] after"
        );
    }
}

#[test]
fn a_key_in_a_service_account_file() {
    let file = serde_json::to_string_pretty(&json!({"type": "service_account", "project_id": "demo", "private_key": format!("{}\n", pem("\n", "")), "client_email": "a@demo.iam.gserviceaccount.com"})).unwrap();
    let out = saved(&file);
    for line in body() {
        assert!(!out.contains(&line));
    }
    assert!(out.contains("\"project_id\": \"demo\""));
    assert!(out.contains("\"client_email\": \"a@demo.iam.gserviceaccount.com\""));
}

#[test]
fn a_key_numbered_or_cut_off() {
    let key = pem("\n", "");
    let numbered: Vec<String> = key
        .split('\n')
        .enumerate()
        .map(|(i, l)| format!("{:>6}\t{l}", i + 1))
        .collect();
    let cut: Vec<&str> = key.split('\n').take(3).collect();
    for text in [numbered.join("\n"), cut.join("\n")] {
        let out = saved(&text);
        for line in &body()[..2] {
            assert!(!out.contains(line.as_str()), "{out}");
        }
    }
}

#[test]
fn a_mention_keeps_the_prose() {
    let text = [
        "the file starts with -----BEGIN ",
        "PRIVATE KEY----- and then the key itself",
    ]
    .concat();
    assert_eq!(
        saved(&text),
        "the file starts with [REDACTED] and then the key itself"
    );
}

#[test]
fn a_password_inside_an_address() {
    let pw = fill(12);
    for (text, expected) in [
        (
            format!("postgres://app:{pw}@db.internal:5432/x"),
            "postgres://app:[REDACTED]@db.internal:5432/x",
        ),
        (
            format!("git clone https://oauth2:{pw}@gitlab.com/a/b.git"),
            "git clone https://oauth2:[REDACTED]@gitlab.com/a/b.git",
        ),
        (
            format!("redis://:{pw}@localhost"),
            "redis://:[REDACTED]@localhost",
        ),
        (
            format!("\"jdbc:postgresql://u:{pw}@h/x\""),
            "\"jdbc:postgresql://u:[REDACTED]@h/x\"",
        ),
        (
            format!("amqp://u:p@{pw}@[::1]:5672"),
            "amqp://u:[REDACTED]@[::1]:5672",
        ),
        (
            format!("https://u:pass@{pw}@h/x"),
            "https://u:[REDACTED]@h/x",
        ),
        (
            format!("mongodb+srv://u%40x:{pw}%21@c.example.net"),
            "mongodb+srv://u%40x:[REDACTED]@c.example.net",
        ),
    ] {
        assert_eq!(saved(&text), expected);
        assert!(contains_secret_shape(&text));
        assert_eq!(saved(expected), expected);
    }
}

#[test]
fn harmless_text_is_kept() {
    for text in [
        "ed47ece7f3a1b2c4d5e6f708192a3b4c5d6e7f80 perf(watch): ask git",
        "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
        "sha512-Qm9iIGxpa2VzIGxvbmcgYmFzZTY0IHN0cmluZ3MgaW4gbG9ja2ZpbGVz==",
        "the glpat- prefix and glrt-short",
        "const glpatToken = readToken()",
        "whsec_test_secret",
        "sk_live_ and rk_test_ keys",
        "STRIPE_WEBHOOK_SECRET=whsec_xxx",
        "sk-loading-spinner-container-with-a-long-name",
        "task-proj-planning-for-the-next-quarter-of-work",
        "AIzaShort",
        "risk_live_view",
        "pi_3MtwBwLkdIwHu7ix28a3tqPa",
        "http://localhost:3000/a@b",
        "http://localhost:3000?mail=a@b.example",
        "https://example.com:443/@scope/pkg",
        "git@gitlab.com:group/repo.git",
        "ssh://git@host:22/x",
        "docker://alpine:3.18@sha256:abcdef",
        "npm:@scope/pkg@1.0.0",
        "https://user@host/x",
        "http://a:80 mail b@c.example",
        "postgres://app:${DB_PASSWORD}@db/x",
        "postgres://app:$DB_PASSWORD@db/x",
        "https://oauth2:<token>@gitlab.com/x",
        "postgres://u:{password}@h",
        "postgres://%s:%s@%s/x",
        "https://u:***@h",
        "https://user:password@host/x",
        "https://user:pass@h",
        "https://u:[REDACTED]@h",
    ] {
        assert_eq!(saved(text), text);
        assert!(!contains_secret_shape(text), "{text}");
    }
}

#[test]
fn a_large_tool_result_is_still_cheap_to_clean() {
    let texts = [
        "a".repeat(4_000_000),
        "://a:".repeat(800_000),
        "sk-".repeat(1_000_000),
        "0123456789abcdef".repeat(250_000),
        "const x = fetch('http://localhost:3000/api'); // glpat- AIza\n".repeat(60_000),
        "-----BEGIN PRIVATE KEY----- ".repeat(140_000),
    ];
    for text in &texts {
        let from = Instant::now();
        contains_secret_shape(text);
        saved(text);
        // A debug build of the pattern engine is several times slower.
        let limit = if cfg!(debug_assertions) { 60 } else { 5 };
        assert!(from.elapsed().as_secs() < limit, "{}", &text[..20]);
    }
}
