//! `cost-accounting`, `cost-file-cache` and `cost-per-session` `.test.ts`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::fs;

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use marvin_sessions::cost::{
    CostFile, Filter, account_signals, classify_auth_mode, cost_path, cumulative_delta,
    visible_windows, window_label,
};
use serde_json::{Value, json};

struct Env {
    dir: tempfile::TempDir,
    file: CostFile,
    at: i64,
}

fn env() -> Env {
    Env {
        dir: tempfile::tempdir().unwrap(),
        file: CostFile::default(),
        at: js::now_ms(),
    }
}

impl Env {
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn record(&self, input: Value) -> Option<Value> {
        self.file
            .record_turn_cost(&self.data(), &input, "id-1", self.at)
            .unwrap()
    }
    fn summary(&self, project: Option<&str>, session: Option<&str>) -> Value {
        let filter = Filter {
            project_id: project,
            session_id: session,
        };
        self.file.summarize(&self.data(), filter, self.at).unwrap()
    }
    fn all(&self) -> Value {
        self.summary(None, None)
    }
    fn raw(&self) -> String {
        fs::read_to_string(cost_path(&self.data())).unwrap()
    }
}

fn near(got: &Value, want: f64) {
    let got = got.as_f64().unwrap();
    assert!((got - want).abs() < 1e-6, "{got} != {want}");
}

/// Every field of `want` is in `got` with the same value.
fn has(got: &Value, want: Value) {
    // As the wire and the file carry it: `46`, not `46.0`.
    let got = &json::parse(&json::stringify(got)).unwrap();
    for (k, v) in want.as_object().unwrap() {
        assert_eq!(&got[k], v, "{k} in {got}");
    }
}

fn opus(cost: f64, out: u64) -> Value {
    json!({"claude-opus-5-5": {"inputTokens": 10, "outputTokens": out, "cacheReadInputTokens": 1000, "cacheCreationInputTokens": 100, "costUSD": cost, "costBasis": "list"}})
}

fn sdk_turn(session: &str, total: f64, mode: &str) -> Value {
    json!({"projectId": "p", "authMode": mode, "sdk": {"sessionId": session, "totalCostUsd": total}})
}

#[test]
fn cumulative_delta_first_growth_and_reset() {
    for (current, baseline, want) in [
        (4.73, None, 4.73),
        (11.83, Some(11.73), 0.1),
        (0.4, Some(32.3), 0.4),
    ] {
        near(&json!(cumulative_delta(current, baseline)), want);
    }
}

#[test]
fn records_each_turns_share_not_the_running_total() {
    let env = env();
    for t in [8.53f64, 11.73, 11.83, 28.7, 32.32] {
        env.record(json!({
            "projectId": "p", "marvinSessionId": "m1", "authMode": "subscription", "model": "claude-opus-5-5",
            "tokenUsage": {"input_tokens": 1, "output_tokens": 1},
            "sdk": {"sessionId": "sdk-1", "totalCostUsd": t, "modelUsage": opus(t, (t * 1000.0).round() as u64)},
        }));
    }
    let s = env.summary(Some("p"), None);
    near(&s["lifetime"]["costUsd"], 32.32);
    assert_eq!(s["lifetime"]["turns"], 5);
    let rows = s["byModel"]["today"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    has(
        &rows[0],
        json!({"model": "claude-opus-5-5", "authMode": "subscription", "turns": 5, "outputTokens": 32320}),
    );
    near(&rows[0]["costUsd"], 32.32);
}

#[test]
fn a_zeroed_total_never_becomes_the_baseline() {
    let env = env();
    env.record(sdk_turn("z", 5.0, "subscription"));
    let mut crash = sdk_turn("z", 0.0, "subscription");
    crash["tokenUsage"] = json!({"input_tokens": 1});
    env.record(crash);
    env.record(sdk_turn("z", 5.5, "subscription"));
    near(&env.all()["lifetime"]["costUsd"], 5.5);
}

#[test]
fn two_sdk_sessions_keep_separate_baselines() {
    let env = env();
    for (s, total) in [("a", 1.0), ("b", 5.0), ("a", 1.5)] {
        env.record(sdk_turn(s, total, "anthropic-api"));
    }
    near(&env.all()["lifetime"]["costUsd"], 6.5);
}

#[test]
fn a_session_already_running_starts_its_chain_as_unknown() {
    let env = env();
    let legacy = json!({"entries": [{"at": js::iso(env.at), "projectId": "p", "marvinSessionId": "m1", "costUsd": 28.7, "inputTokens": 1, "outputTokens": 1, "cacheCreationTokens": 0, "cacheReadTokens": 0}]});
    fs::write(cost_path(&env.data()), legacy.to_string()).unwrap();
    let turn = |total: f64| json!({"projectId": "p", "marvinSessionId": "m1", "authMode": "subscription", "sdk": {"sessionId": "sdk-1", "totalCostUsd": total}});
    has(
        &env.record(turn(32.32)).unwrap(),
        json!({"costUsd": 0, "costKind": "unknown"}),
    );
    near(&env.record(turn(33.0)).unwrap()["costUsd"], 0.68);
    let s = env.all();
    near(&s["lifetime"]["costUsd"], 0.68);
    assert_eq!(s["lifetime"]["unpricedTurns"], 1);
    has(&s["legacy"], json!({"costUsd": 28.7, "turns": 1}));
}

#[test]
fn everything_about_a_turn_is_recorded() {
    let env = env();
    let entry = env
        .record(json!({
            "projectId": "p", "marvinSessionId": "m", "authMode": "subscription",
            "model": "claude-opus-5-5", "advisorModel": "claude-fable-5-1",
            "tokenUsage": {"input_tokens": 46, "output_tokens": 12058, "cache_creation_input_tokens": 79837, "cache_read_input_tokens": 3363298,
                "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 79837}},
            "sdk": {"sessionId": "s", "totalCostUsd": 1.555, "modelUsage": opus(1.553, 12058)},
        }))
        .unwrap();
    has(
        &entry,
        json!({"v": 2, "id": "id-1", "model": "claude-opus-5-5", "advisorModel": "claude-fable-5-1", "authMode": "subscription", "sdkSessionId": "s", "cacheWrite5mTokens": 0, "cacheWrite1hTokens": 79837, "costKind": "api-equivalent"}),
    );
    near(&entry["costUsd"], 1.555);
    assert!(env.raw().contains("\"inputTokens\": 46,"), "{}", env.raw());
    has(
        &env.all()["today"],
        json!({"inputTokens": 46, "cacheReadTokens": 3363298, "cacheCreationTokens": 79837, "cacheWrite1hTokens": 79837}),
    );
}

#[test]
fn an_entry_without_a_model_reads_as_unknown() {
    let env = env();
    env.record(json!({"projectId": "p", "costUsd": 0.2, "tokenUsage": {"input_tokens": 1}}));
    has(
        &env.all()["byModel"]["today"][0],
        json!({"model": "unknown model", "authMode": "unknown"}),
    );
}

#[test]
fn auth_modes_are_never_one_unlabelled_total() {
    let env = env();
    env.record(sdk_turn("a", 2.0, "subscription"));
    env.record(sdk_turn("b", 0.5, "anthropic-api"));
    let by = env.all()["today"]["byAuthMode"].clone();
    near(&by["subscription"]["costUsd"], 2.0);
    near(&by["anthropic-api"]["costUsd"], 0.5);
    assert_eq!(by.as_object().unwrap().len(), 2);
}

#[test]
fn an_unpriced_key_turn_is_an_estimate() {
    let env = env();
    let mut turn = sdk_turn("a", 1.0, "anthropic-api");
    turn["sdk"]["modelUsage"] =
        json!({"claude-new": {"costUSD": 1, "outputTokens": 5, "costBasis": "unknown"}});
    assert_eq!(env.record(turn).unwrap()["costKind"], "estimate");
}

#[test]
fn openrouter_uses_our_estimate_and_keeps_the_sdk_figure_aside() {
    let env = env();
    let entry = env
        .record(json!({"projectId": "p", "authMode": "openrouter", "model": "z-ai/glm-5", "estimateUsd": 0.33,
            "sdk": {"sessionId": "o", "totalCostUsd": 4.21, "modelUsage": {"z-ai/glm-5": {"costUSD": 4.21, "outputTokens": 900}}}}))
        .unwrap();
    has(
        &entry,
        json!({"costUsd": 0.33, "costKind": "estimate", "sdkCostUsd": 4.21}),
    );
    let row = env.all()["byModel"]["today"][0].clone();
    has(
        &row,
        json!({"model": "z-ai/glm-5", "authMode": "openrouter", "estimated": true}),
    );
    near(&row["costUsd"], 0.33);
}

#[test]
fn openrouter_with_no_price_records_an_unknown_cost() {
    let env = env();
    let entry = env
        .record(json!({"projectId": "p", "authMode": "openrouter", "model": "x/y", "estimateUsd": null, "sdk": {"sessionId": "o", "totalCostUsd": 4.21}}))
        .unwrap();
    has(
        &entry,
        json!({"costUsd": 0, "costKind": "unknown", "sdkCostUsd": 4.21}),
    );
    has(
        &env.all()["today"]["byAuthMode"]["openrouter"],
        json!({"costUsd": 0, "unpricedTurns": 1}),
    );
}

fn classify(mode: &str, provider: Option<&str>, signals: Value) -> String {
    let signals = signals.as_object().cloned().unwrap_or_default();
    serde_json::to_value(classify_auth_mode(Some((mode, provider)), &signals))
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn auth_mode_from_marvins_status_alone() {
    let key = |k: &str| json!({"apiKeySource": k});
    for (mode, provider, signals, want) in [
        ("api-key", Some("openrouter"), Value::Null, "openrouter"),
        ("api-key", Some("anthropic"), Value::Null, "anthropic-api"),
        ("oauth", None, Value::Null, "subscription"),
        ("host-credentials", None, key("none"), "subscription"),
        ("host-credentials", None, Value::Null, "subscription"),
        (
            "host-credentials",
            None,
            key("/login managed key"),
            "anthropic-api",
        ),
        (
            "host-credentials",
            None,
            key("ANTHROPIC_API_KEY"),
            "anthropic-api",
        ),
        ("host-credentials", None, key("something-new"), "other"),
        ("none", None, Value::Null, "other"),
    ] {
        assert_eq!(
            classify(mode, provider, signals.clone()),
            want,
            "{mode} {signals}"
        );
    }
}

#[test]
fn the_sdks_account_info_beats_the_environment() {
    assert_eq!(
        classify("host-credentials", None, json!({"apiProvider": "gateway"})),
        "gateway"
    );
    for p in [
        "bedrock",
        "vertex",
        "foundry",
        "anthropicAws",
        "anthropicGoogleCloud",
        "mantle",
    ] {
        assert_eq!(
            classify("api-key", Some("anthropic"), json!({"apiProvider": p})),
            "cloud-provider"
        );
    }
    let plan =
        json!({"apiProvider": "firstParty", "subscriptionType": "ultra", "apiKeySource": "none"});
    assert_eq!(classify("api-key", Some("anthropic"), plan), "subscription");
    let key = json!({"apiProvider": "firstParty", "subscriptionType": "max", "apiKeySource": "ANTHROPIC_API_KEY"});
    assert_eq!(classify("host-credentials", None, key), "anthropic-api");
    let proxy = json!({"apiProvider": "firstParty", "apiKeySource": "ANTHROPIC_API_KEY"});
    assert_eq!(classify("api-key", Some("openrouter"), proxy), "openrouter");
}

#[test]
fn account_signals_drop_email_and_organization() {
    let info = json!({"email": "someone@example.com", "organization": "Org", "subscriptionType": "ultra", "tokenSource": "claude.ai", "apiKeySource": "none", "apiProvider": "firstParty"});
    let want = json!({"subscriptionType": "ultra", "tokenSource": "claude.ai", "apiKeySource": "none", "apiProvider": "firstParty"});
    assert_eq!(Value::Object(account_signals(&info)), want);
    assert!(account_signals(&Value::Null).is_empty());
    assert!(account_signals(&json!({"subscriptionType": 7})).is_empty());
}

#[test]
fn the_latest_account_per_project_without_the_email() {
    let env = env();
    for (project, info) in [
        (
            "p",
            json!({"email": "someone@example.com", "subscriptionType": "max", "apiProvider": "firstParty"}),
        ),
        (
            "p",
            json!({"email": "someone@example.com", "subscriptionType": "ultra", "apiProvider": "firstParty"}),
        ),
        ("q", json!({"apiProvider": "gateway"})),
    ] {
        env.file
            .record_account_info(&env.data(), project, &info, env.at)
            .unwrap();
    }
    assert!(!env.raw().contains("someone@example.com"));
    has(
        &env.summary(Some("p"), None)["account"],
        json!({"subscriptionType": "ultra", "apiProvider": "firstParty"}),
    );
    has(
        &env.summary(Some("q"), None)["account"],
        json!({"apiProvider": "gateway"}),
    );
    assert_eq!(env.summary(Some("nobody"), None)["account"], Value::Null);
}

#[test]
fn a_corrupt_file_is_moved_aside() {
    let env = env();
    let torn = "{\"entries\":[{\"at\":\"2026-";
    fs::write(cost_path(&env.data()), torn).unwrap();
    env.record(json!({"projectId": "p", "costUsd": 1, "tokenUsage": {"input_tokens": 1}}));
    let names: Vec<String> = fs::read_dir(env.dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let aside: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("cost-tracker.json.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(
        fs::read_to_string(env.dir.path().join(aside[0])).unwrap(),
        torn
    );
    let file: Value = serde_json::from_str(&env.raw()).unwrap();
    assert_eq!(file["entries"].as_array().unwrap().len(), 1);
    assert!(!names.iter().any(|n| n.ends_with(".tmp")));
}

fn at(iso: &str) -> i64 {
    js::date_parse(iso).unwrap()
}

fn types(views: &Value) -> Vec<String> {
    views
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["type"].as_str().unwrap().to_string())
        .collect()
}

fn visible(windows: &[Value]) -> Vec<String> {
    let refs: Vec<&Value> = windows.iter().collect();
    let got = visible_windows(&refs, None, at("2026-10-31T12:00:00Z"));
    types(&serde_json::to_value(got.unwrap()).unwrap())
}

#[test]
fn a_refilled_window_not_reported_since_is_dropped() {
    let sec = |iso: &str| at(iso) / 1000;
    let windows = [
        json!({"type": "five_hour", "status": "allowed", "utilization": 0.3, "resetsAt": sec("2026-10-31T09:00:00Z"), "at": "2026-10-31T08:00:00Z"}),
        json!({"type": "seven_day", "status": "allowed", "utilization": 0.5, "resetsAt": sec("2026-11-03T00:00:00Z"), "at": "2026-10-31T08:00:00Z"}),
    ];
    assert_eq!(visible(&windows), ["seven_day"]);
    let windows = [
        json!({"type": "five_hour", "status": "allowed", "resetsAt": sec("2026-10-31T09:00:00Z"), "at": "2026-10-31T11:00:00Z"}),
        json!({"type": "overage", "status": "allowed", "at": "2026-10-01T00:00:00Z"}),
    ];
    assert_eq!(visible(&windows), ["five_hour", "overage"]);
}

fn rate(env: &Env, info: Value) {
    env.file
        .record_claude_rate_limit(&env.data(), &info, env.at)
        .unwrap();
}

#[test]
fn a_window_absent_from_the_newest_report_is_marked() {
    let env = env();
    let window = |u: f64| json!({"utilization": u, "resetsAt": 4_000_000_000u64});
    rate(
        &env,
        json!({"status": "allowed", "rateLimitType": "five_hour", "unifiedWindows": {"five_hour": window(0.2), "seven_day": window(0.4)}}),
    );
    rate(
        &env,
        json!({"status": "allowed", "rateLimitType": "five_hour", "unifiedWindows": {"seven_day": window(0.41), "seven_day_overage_included": {"utilization": 0.1}}}),
    );
    let got: Vec<(Value, Value)> = env.all()["claudeRateLimits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["type"].clone(), w["inLatestReport"].clone()))
        .collect();
    let want = [
        ("five_hour", false),
        ("seven_day", true),
        ("seven_day_overage_included", true),
    ]
    .map(|(t, b)| (json!(t), json!(b)));
    assert_eq!(got, want);
}

#[test]
fn a_headline_only_event_marks_nothing_absent() {
    let env = env();
    rate(
        &env,
        json!({"status": "allowed", "rateLimitType": "five_hour", "utilization": 0.2}),
    );
    assert_eq!(
        env.all()["claudeRateLimits"][0]["inLatestReport"],
        Value::Null
    );
}

#[test]
fn every_window_carries_its_last_reported_time() {
    let env = env();
    rate(
        &env,
        json!({"status": "allowed", "rateLimitType": "seven_day", "utilization": 0.4}),
    );
    assert!(at(env.all()["claudeRateLimits"][0]["at"].as_str().unwrap()) > 0);
}

#[test]
fn window_labels() {
    for (kind, label) in [
        ("five_hour", "current session"),
        ("seven_day", "current week (all models)"),
        ("seven_day_overage_included", "current week (incl. overage)"),
        ("seven_day_opus", "current week (Opus)"),
        ("seven_day_sonnet", "current week (Sonnet)"),
        ("seven_day_fable", "current week (Fable)"),
        ("thirty_day", "30-day window"),
        ("five_hour_opus", "current session (Opus)"),
        ("14_days", "14-day window"),
        ("some_new_thing", "some new thing"),
    ] {
        assert_eq!(window_label(kind), label);
    }
}

fn plain(env: &Env, project: &str, session: Option<&str>, cost: f64) {
    let mut turn =
        json!({"projectId": project, "costUsd": cost, "tokenUsage": {"input_tokens": 1}});
    if let Some(s) = session {
        turn["marvinSessionId"] = s.into();
    }
    env.record(turn);
}

fn totals(env: &Env) -> Vec<(String, u64, f64)> {
    env.file.session_totals(&env.data(), "p").unwrap()
}

#[test]
fn our_writes_are_never_parsed_again() {
    let env = env();
    plain(&env, "p", Some("a"), 0.25);
    plain(&env, "p", Some("a"), 0.5);
    rate(
        &env,
        json!({"status": "allowed", "rateLimitType": "five_hour", "utilization": 0.4}),
    );
    plain(&env, "p", Some("b"), 1.0);
    for _ in 0..5 {
        totals(&env);
    }
    env.summary(Some("p"), None);
    assert_eq!(env.file.parses(), 0);
    assert_eq!(
        totals(&env),
        [("a".to_string(), 2, 0.75), ("b".to_string(), 1, 1.0)]
    );
    assert_eq!(env.summary(Some("p"), None)["lifetime"]["turns"], 3);
    assert_eq!(types(&env.all()["claudeRateLimits"]), ["five_hour"]);
}

#[test]
fn a_file_changed_by_another_writer_is_read_once() {
    let env = env();
    plain(&env, "p", Some("a"), 0.25);
    let entry = json!({"id": "x", "v": 2, "at": js::iso(env.at), "projectId": "p", "marvinSessionId": "z", "costUsd": 3, "inputTokens": 1, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0});
    fs::write(
        cost_path(&env.data()),
        json!({"entries": [entry]}).to_string(),
    )
    .unwrap();
    assert_eq!(totals(&env), [("z".to_string(), 1, 3.0)]);
    totals(&env);
    env.summary(Some("p"), None);
    assert_eq!(env.file.parses(), 1);
    plain(&env, "p", Some("z"), 1.0);
    assert_eq!(totals(&env), [("z".to_string(), 2, 4.0)]);
    assert_eq!(env.file.parses(), 1);
}

#[test]
fn a_missing_file_is_not_served_from_the_cache() {
    let env = env();
    plain(&env, "p", Some("a"), 0.25);
    fs::remove_file(cost_path(&env.data())).unwrap();
    assert!(totals(&env).is_empty());
    assert_eq!(env.file.parses(), 0);
}

#[test]
fn per_session_totals_ignore_untagged_entries() {
    let env = env();
    plain(&env, "p", Some("a"), 0.1);
    plain(&env, "p", Some("a"), 0.2);
    plain(&env, "p", Some("b"), 1.0);
    plain(&env, "p", None, 5.0);
    plain(&env, "other", Some("a"), 9.0);
    let got = totals(&env);
    assert_eq!(got.len(), 2);
    assert_eq!((got[0].0.as_str(), got[0].1), ("a", 2));
    near(&json!(got[0].2), 0.3);
    assert_eq!(got[1], ("b".to_string(), 1, 1.0));
    assert_eq!(env.summary(Some("p"), Some("a"))["lifetime"]["turns"], 2);
    let project = env.summary(Some("p"), None);
    assert_eq!(project["lifetime"]["turns"], 4);
    near(&project["lifetime"]["costUsd"], 6.3);
}

/// §5.2: turns that end at the same moment each keep their entry.
#[test]
fn turns_recorded_at_once_are_all_kept() {
    let env = env();
    std::thread::scope(|scope| {
        for n in 0..24 {
            let env = &env;
            scope.spawn(move || {
                let input = json!({"projectId": "p", "costUsd": 1.0});
                env.file
                    .record_turn_cost(&env.data(), &input, &format!("id-{n}"), env.at)
                    .unwrap();
            });
        }
    });
    let file = json::parse(&env.raw()).unwrap();
    assert_eq!(file["entries"].as_array().unwrap().len(), 24);
}

/// A second copy of a 41 MB ledger per turn end is several hundred megabytes.
#[test]
fn a_write_keeps_the_entries_it_already_holds() {
    let env = env();
    env.record(sdk_turn("one", 1.0, "subscription"));
    let first = || env.file.read(&env.data()).unwrap().entries()[0].clone();
    let before = first();
    env.record(sdk_turn("one", 2.0, "subscription"));
    assert!(std::sync::Arc::ptr_eq(&before, &first()));
    assert_eq!(env.file.parses(), 0);
}

/// The TypeScript engine reads the same file: what is written is what
/// `JSON.stringify(file, null, 2)` gives, unknown fields and their order
/// included.
#[test]
fn the_file_is_written_as_the_original_writes_it() {
    let env = env();
    let written = json!({
        "zzTop": {"kept": [1, {"deep": null}]},
        "entries": [
            {"id": "a", "v": 2, "at": "2026-01-05T10:00:00.000Z", "costUsd": 0.1, "zz": [], "10": 1, "2": "two"},
            "not an entry",
            {"id": "b", "costUsd": 1e21, "text": "ă \u{1} \" /"},
            {}
        ],
        "accounts": {}
    });
    fs::write(cost_path(&env.data()), written.to_string()).unwrap();
    env.record(json!({"projectId": "p", "costUsd": 1.5}));
    let read = json::parse(&env.raw()).unwrap();
    assert_eq!(env.raw(), json::stringify_pretty(&read));
    let mut kept = read.clone();
    kept["entries"].as_array_mut().unwrap().pop();
    assert_eq!(kept, written);
    assert!(env.raw().starts_with("{\n  \"zzTop\""), "the order is kept");
    assert_eq!(env.file.parses(), 1);
}

/// What `change` answers while the file cannot be read; it is there as before.
fn unreadable<T>(file: &std::path::Path, change: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let allow = |mode| std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
    let before = std::fs::read(file).unwrap();
    allow(0o000).unwrap();
    let answer = change();
    allow(0o600).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before, "{}", file.display());
    answer
}

#[test]
fn a_ledger_that_cannot_be_read_is_never_replaced() {
    let env = env();
    env.record(json!({"projectId": "p", "costUsd": 1, "tokenUsage": {"input_tokens": 1}}));
    let file = cost_path(&env.data());
    let refused = unreadable(&file, || {
        // Another engine's: this one has read nothing yet.
        CostFile::default()
            .record_account_info(
                &env.data(),
                "p",
                &json!({"subscriptionType": "ultra"}),
                env.at,
            )
            .unwrap_err()
    });
    assert!(
        refused
            .to_string()
            .contains("cost-tracker.json cannot be read"),
        "{refused}"
    );
}
