//! auth-host-login.test.ts, and what the port adds about credentials.
#![allow(clippy::unwrap_used)]

mod common;

use common::Fixture;
use marvin_settings::auth::{self, Secret};

const KEYCHAIN: &str = r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat-fake"}}"#;

fn fixture() -> Fixture {
    let f = Fixture::new();
    common::write(&f.home.join(".claude/.credentials.json"), "{}");
    *f.keychain.0.lock().unwrap() = Some(KEYCHAIN.into());
    f
}

fn environment(f: &Fixture) -> Result<Vec<(String, Option<String>)>, &'static str> {
    let token = Secret::new("t");
    auth::subprocess_env(&f.ctx(), &[], ("CHILD", "1"), &token)
}

fn value<'a>(env: &'a [(String, Option<String>)], key: &str) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.as_deref())
}

#[test]
fn the_switch_stops_detection_and_says_why() {
    let mut f = fixture();
    f.set("MARVIN_USE_HOST_CREDENTIALS", "0");
    let status = auth::anthropic_auth(&f.ctx());
    assert_eq!(status.mode, "none");
    assert!(
        status
            .error
            .unwrap()
            .contains("MARVIN_USE_HOST_CREDENTIALS=0")
    );
}

/// The original also checks that its runner starts no CLI; that part is the
/// turn engine's.
#[test]
fn the_switch_refuses_a_subprocess_environment() {
    let mut f = fixture();
    f.set("MARVIN_USE_HOST_CREDENTIALS", "0");
    assert!(
        environment(&f)
            .unwrap_err()
            .contains("MARVIN_USE_HOST_CREDENTIALS=0")
    );
}

#[test]
fn the_switch_keeps_off_the_keychain() {
    let mut f = fixture();
    f.set("MARVIN_USE_HOST_CREDENTIALS", "0");
    assert!(auth::read_host_token(&f.ctx(), 0).is_none());
    f.env.remove("MARVIN_USE_HOST_CREDENTIALS");
    let token = auth::read_host_token(&f.ctx(), 0).unwrap();
    assert_eq!(token.expose(), "sk-ant-oat-fake");
}

#[test]
fn the_default_a_cli_choice_and_an_api_key_are_unchanged() {
    let mut f = fixture();
    assert_eq!(auth::anthropic_auth(&f.ctx()).mode, "host-credentials");
    assert!(environment(&f).is_ok());
    f.set("MARVIN_USE_HOST_CREDENTIALS", "0");
    f.set("ANTHROPIC_API_KEY", "sk-ant-api03-not-real");
    assert_eq!(auth::anthropic_auth(&f.ctx()).mode, "api-key");
    let env = environment(&f).unwrap();
    assert_eq!(
        value(&env, "ANTHROPIC_API_KEY"),
        Some("sk-ant-api03-not-real")
    );
    f.env.remove("ANTHROPIC_API_KEY");
    common::write(&f.data.join("auth-config.json"), r#"{"mode":"cli"}"#);
    assert_eq!(auth::anthropic_auth(&f.ctx()).mode, "host-credentials");
    assert!(environment(&f).is_ok());
}

#[test]
fn a_secret_does_not_print() {
    assert_eq!(
        format!("{:?}", Secret::new("sk-ant-api03-zzz")),
        "Secret(..)"
    );
    let f = fixture();
    common::write(
        &f.data.join("auth-config.json"),
        r#"{"mode":"api-key","apiKey":"sk-ant-api03-ABCDEFGHIJKLMNOP"}"#,
    );
    let config = format!("{:?}", auth::read_config(&f.ctx()));
    assert!(!config.contains("ABCDEFGH"));
}

#[test]
fn the_stored_key_is_private_and_masked() {
    let f = fixture();
    let ctx = f.ctx();
    let key = "  sk-ant-api03-ABCDEFGHIJKLMNOP ";
    auth::write_config(&ctx, "api-key", None, Some(key), "2026-01-02T03:04:05.006Z").unwrap();
    let path = auth::config_path(&ctx);
    assert_eq!(common::mode(&path), 0o600);
    assert_eq!(
        common::read(&path),
        "{\n  \"mode\": \"api-key\",\n  \"apiKey\": \"sk-ant-api03-ABCDEFGHIJKLMNOP\",\n  \"savedAt\": \"2026-01-02T03:04:05.006Z\"\n}"
    );
    let status = auth::config_status(&ctx).to_string();
    assert!(status.contains("…MNOP") && !status.contains("ABCD"));
    assert!(!auth::payload(&ctx).to_string().contains("ABCDEFGH"));
}
