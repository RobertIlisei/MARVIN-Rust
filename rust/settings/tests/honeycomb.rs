//! honeycomb-config.test.ts and the pure cases of honeycomb-telemetry.test.ts
//! (the process-environment form belongs to the turn engine).
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use common::{Fixture, mode, read_json, write};
use marvin_settings::honeycomb::*;
use serde_json::{Value, json};

#[test]
fn redacts_to_the_first_six_and_last_four() {
    let out = redact_api_key("hcbik_0123456789abcdefghij");
    assert!(out.starts_with("hcbik_") && out.ends_with("ghij") && out.contains('…'));
    assert!(!out.contains("56789abcdef"));
}

#[test]
fn redacts_short_input_entirely() {
    assert_eq!(redact_api_key("short"), "****");
}

fn input<'a>(wd: &'a Path, api_key: &'a str, environment: &'a str) -> WriteInput<'a> {
    WriteInput {
        work_dir: wd,
        api_key,
        environment,
        dataset: None,
        api_url: None,
    }
}

fn set(wd: &Path, api_key: &str, environment: &str) -> PathBuf {
    write_config(&input(wd, api_key, environment)).unwrap()
}

fn setup() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let wd = f.project("p");
    (f, wd)
}

#[test]
fn writes_the_json_and_returns_the_path() {
    let (_f, wd) = setup();
    let mut i = input(&wd, "hcbik_test_0123456789", "prod");
    i.dataset = Some("svc");
    let body = read_json(&write_config(&i).unwrap());
    assert_eq!(
        body,
        json!({ "apiKey": "hcbik_test_0123456789", "environment": "prod", "dataset": "svc", "apiUrl": DEFAULT_API_URL })
    );
}

#[test]
fn writes_with_mode_0600() {
    let (_f, wd) = setup();
    assert_eq!(mode(&set(&wd, "hcbik_abc", "prod")), 0o600);
}

fn refused<'a>(wd: &'a Path, f: impl FnOnce(&mut WriteInput<'a>)) -> Option<&'static str> {
    let mut i = input(wd, "hcbik_abc", "prod");
    f(&mut i);
    write_config(&i).err().map(|e| e.error)
}

#[test]
fn rejects_a_foreign_or_plain_api_url() {
    let (_f, wd) = setup();
    for url in ["https://evil.example.com", "http://api.honeycomb.io"] {
        let got = refused(&wd, |i| i.api_url = Some(url));
        assert_eq!(got, Some("invalid-api-url"), "{url}");
    }
}

#[test]
fn accepts_the_eu_url() {
    let (_f, wd) = setup();
    assert_eq!(refused(&wd, |i| i.api_url = Some(EU_API_URL)), None);
}

#[test]
fn rejects_lookalike_domains() {
    let (_f, wd) = setup();
    for host in [
        "evilhoneycomb",
        "myhoneycomb",
        "api-honeycomb",
        "attackerhoneycomb",
    ] {
        let url = format!("https://{host}.io");
        let mut i = input(&wd, "hcbik_abc", "prod");
        i.api_url = Some(&url);
        assert_eq!(
            write_config(&i).unwrap_err().error,
            "invalid-api-url",
            "{url}"
        );
    }
}

#[test]
fn rejects_environment_names_that_inject_headers() {
    let (_f, wd) = setup();
    for env in [
        "prod,x-honeycomb-team=attacker",
        "prod\nX-Injected: evil",
        "prod=attacker",
        "prod rm -rf",
        "prod;injected",
    ] {
        assert_eq!(
            refused(&wd, |i| i.environment = env),
            Some("invalid-environment")
        );
    }
}

#[test]
fn rejects_dataset_names_that_inject_headers() {
    let (_f, wd) = setup();
    let got = refused(&wd, |i| {
        i.dataset = Some("claude-code,x-honeycomb-team=attacker")
    });
    assert_eq!(got, Some("invalid-dataset"));
}

#[test]
fn accepts_the_benign_charset() {
    let (_f, wd) = setup();
    let got = refused(&wd, |i| {
        i.environment = "prod.eu_west-1";
        i.dataset = Some("claude-code.v1_beta-42");
    });
    assert_eq!(got, None);
}

#[test]
fn rejects_empty_key_or_environment() {
    let (_f, wd) = setup();
    for (key, env) in [("", "prod"), ("hcbik_abc", ""), ("   ", "prod")] {
        assert!(write_config(&input(&wd, key, env)).is_err());
    }
}

fn env_config(f: &mut Fixture) {
    f.set("HONEYCOMB_API_KEY", "hcbik_env");
    f.set("HONEYCOMB_ENVIRONMENT", "prod");
}

#[test]
fn picks_up_the_variables() {
    let (mut f, wd) = setup();
    env_config(&mut f);
    f.set("HONEYCOMB_DATASET", "svc");
    let r = read_config(&f.ctx(), Some(&wd)).unwrap();
    assert_eq!(r.source, "env");
    assert_eq!(r.config.api_key.expose(), "hcbik_env");
    assert_eq!(r.config.environment, "prod");
    assert_eq!(r.config.dataset.as_deref(), Some("svc"));
}

#[test]
fn variables_beat_the_project_file() {
    let (mut f, wd) = setup();
    set(&wd, "hcbik_file", "staging");
    env_config(&mut f);
    let r = read_config(&f.ctx(), Some(&wd)).unwrap();
    assert_eq!((r.source, r.config.api_key.expose()), ("env", "hcbik_env"));
}

#[test]
fn a_key_without_an_environment_is_not_set() {
    let (mut f, wd) = setup();
    f.set("HONEYCOMB_API_KEY", "hcbik_env");
    set(&wd, "hcbik_file", "staging");
    assert_eq!(read_config(&f.ctx(), Some(&wd)).unwrap().source, "workdir");
}

#[test]
fn a_bad_url_variable_rejects_the_variables() {
    let (mut f, wd) = setup();
    env_config(&mut f);
    f.set("HONEYCOMB_API_URL", "https://evil.example.com");
    assert!(read_config(&f.ctx(), Some(&wd)).is_none());
}

#[test]
fn nothing_configured() {
    let (f, wd) = setup();
    assert!(read_config(&f.ctx(), Some(&wd)).is_none());
}

#[test]
fn reads_the_project_file() {
    let (f, wd) = setup();
    set(&wd, "hcbik_file", "prod");
    let r = read_config(&f.ctx(), Some(&wd)).unwrap();
    assert_eq!(
        (r.source, r.config.api_key.expose()),
        ("workdir", "hcbik_file")
    );
    assert!(r.path.unwrap().ends_with(".marvin/honeycomb.json"));
}

fn file_is_refused(text: &str) {
    let (f, wd) = setup();
    write(&wd.join(".marvin/honeycomb.json"), text);
    assert!(read_config(&f.ctx(), Some(&wd)).is_none());
}

#[test]
fn rejects_a_file_without_a_key() {
    file_is_refused(r#"{"environment":"prod"}"#);
}

#[test]
fn rejects_a_file_with_a_bad_url() {
    file_is_refused(r#"{"apiKey":"hcbik_x","environment":"prod","apiUrl":"http://honeycomb.io"}"#);
}

#[test]
fn a_broken_file_is_nothing() {
    file_is_refused("{ not json");
}

#[test]
fn delete_removes_the_file() {
    let (f, wd) = setup();
    set(&wd, "hcbik_abc", "prod");
    assert!(delete_config(&wd));
    assert!(read_config(&f.ctx(), Some(&wd)).is_none());
}

#[test]
fn delete_of_nothing_removes_nothing() {
    let (_f, wd) = setup();
    assert!(!delete_config(&wd));
}

#[test]
fn the_status_never_holds_the_key() {
    let (f, wd) = setup();
    set(&wd, "hcbik_super_secret_key_0123456789abcdef", "prod");
    let status = config_status(&f.ctx(), Some(&wd));
    assert_eq!(status["configured"], true);
    assert!(
        !status
            .to_string()
            .contains("super_secret_key_0123456789abcdef")
    );
    let masked = status["apiKeyMasked"].as_str().unwrap();
    assert!(masked.starts_with("hcbik_") && masked.contains('…'));
}

#[test]
fn the_status_of_nothing() {
    let (f, wd) = setup();
    let status = config_status(&f.ctx(), Some(&wd));
    assert_eq!(status["configured"], false);
    assert_eq!(status["apiKeyMasked"], Value::Null);
    assert_eq!(status["source"], "none");
}

// honeycomb-telemetry.test.ts
fn telemetry(
    f: &Fixture,
    wd: &Path,
    inherited: &[(&str, &str)],
) -> (HashMap<&'static str, String>, Value) {
    let inherited = inherited
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let (env, status) = telemetry_env(&f.ctx(), Some(wd), &inherited);
    (
        env.into_iter()
            .map(|(k, v)| (k, v.expose().to_string()))
            .collect(),
        status,
    )
}

fn file(wd: &Path, config: Value) {
    write(&wd.join(".marvin/honeycomb.json"), &config.to_string());
}

#[test]
fn inactive_without_a_config() {
    let (f, wd) = setup();
    let (env, status) = telemetry(&f, &wd, &[]);
    assert!(env.is_empty());
    assert_eq!(
        (status["active"].as_bool(), status["source"].as_str()),
        (Some(false), Some("none"))
    );
}

#[test]
fn the_full_variable_set_for_a_project_file() {
    let (f, wd) = setup();
    file(
        &wd,
        json!({ "apiKey": "hcbik_test_key", "environment": "prod", "dataset": "marvin-traces" }),
    );
    let (env, status) = telemetry(&f, &wd, &[]);
    assert_eq!(
        status,
        json!({ "active": true, "source": "workdir", "endpoint": DEFAULT_API_URL, "dataset": "marvin-traces" })
    );
    assert_eq!(env["CLAUDE_CODE_ENABLE_TELEMETRY"], "1");
    assert_eq!(env["OTEL_METRICS_EXPORTER"], "otlp");
    assert_eq!(env["OTEL_LOGS_EXPORTER"], "otlp");
    assert_eq!(env["OTEL_EXPORTER_OTLP_PROTOCOL"], "http/protobuf");
    assert_eq!(env["OTEL_EXPORTER_OTLP_ENDPOINT"], DEFAULT_API_URL);
    assert!(env["OTEL_EXPORTER_OTLP_HEADERS"].contains("x-honeycomb-team=hcbik_test_key"));
    assert!(env["OTEL_EXPORTER_OTLP_HEADERS"].contains("x-honeycomb-dataset=marvin-traces"));
    assert!(env["OTEL_RESOURCE_ATTRIBUTES"].contains("honeycomb.environment=prod"));
}

#[test]
fn the_eu_endpoint() {
    let (f, wd) = setup();
    file(
        &wd,
        json!({ "apiKey": "hcbik_eu", "environment": "prod", "apiUrl": EU_API_URL }),
    );
    let (env, status) = telemetry(&f, &wd, &[]);
    assert_eq!(status["endpoint"], EU_API_URL);
    assert_eq!(env["OTEL_EXPORTER_OTLP_ENDPOINT"], EU_API_URL);
}

#[test]
fn the_default_dataset() {
    let (f, wd) = setup();
    file(
        &wd,
        json!({ "apiKey": "hcbik_nodefault", "environment": "prod" }),
    );
    let (env, status) = telemetry(&f, &wd, &[]);
    assert_eq!(status["dataset"], "claude-code");
    assert!(env["OTEL_EXPORTER_OTLP_HEADERS"].contains("x-honeycomb-dataset=claude-code"));
}

#[test]
fn user_set_headers_win() {
    let (f, wd) = setup();
    file(
        &wd,
        json!({ "apiKey": "hcbik_ignored", "environment": "prod" }),
    );
    let (env, status) = telemetry(
        &f,
        &wd,
        &[
            ("OTEL_EXPORTER_OTLP_HEADERS", "x-vendor-headers=user-set"),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otel.user.example"),
        ],
    );
    assert!(env.is_empty());
    assert_eq!(status["source"], "user-override");
    assert_eq!(status["active"], true);
    assert_eq!(status["endpoint"], "https://otel.user.example");
}

#[test]
fn two_projects_do_not_mix() {
    let f = Fixture::new();
    let (a, b) = (f.project("a"), f.project("b"));
    file(
        &a,
        json!({ "apiKey": "hcbik_A", "environment": "prod", "dataset": "ds-A" }),
    );
    file(
        &b,
        json!({ "apiKey": "hcbik_B", "environment": "staging", "dataset": "ds-B" }),
    );
    for (wd, mark) in [(&a, "A"), (&b, "B")] {
        let (env, _) = telemetry(&f, wd, &[]);
        let headers = &env["OTEL_EXPORTER_OTLP_HEADERS"];
        assert!(
            headers.contains(&format!("hcbik_{mark}")) && headers.contains(&format!("ds-{mark}"))
        );
    }
}
