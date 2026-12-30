//! models-tier, models-provider, context-window, estimate-cost and
//! role-models .test.ts
#![allow(clippy::unwrap_used)]

mod common;

use common::Fixture;
use marvin_settings::models::*;
use marvin_settings::roles;
use serde_json::{Value, json};

fn m(id: &str, tier: &'static str, created: Option<&str>, live: bool) -> Model {
    Model {
        id: id.into(),
        display_name: id.into(),
        tier,
        created_at: created.map_or(Value::Null, Value::from),
        live,
        context_window: None,
        pricing: None,
    }
}

fn newest(models: &[Model], tier: &str) -> Option<String> {
    newest_of_tier(models, tier)
}

// models-tier.test.ts
#[test]
fn newest_live_model_of_a_tier() {
    let models = [
        m(
            "claude-opus-4-7",
            "opus",
            Some("2026-02-01T00:00:00Z"),
            true,
        ),
        m(
            "claude-opus-4-8",
            "opus",
            Some("2026-05-01T00:00:00Z"),
            true,
        ),
        m(
            "claude-sonnet-4-6",
            "sonnet",
            Some("2026-01-01T00:00:00Z"),
            true,
        ),
    ];
    assert_eq!(newest(&models, "opus").as_deref(), Some("claude-opus-4-8"));
    assert_eq!(
        newest(&models, "sonnet").as_deref(),
        Some("claude-sonnet-4-6")
    );
}

#[test]
fn a_live_model_beats_a_fallback_entry() {
    let models = [
        m("claude-opus-4-8", "opus", None, false),
        m(
            "claude-opus-4-7",
            "opus",
            Some("2026-02-01T00:00:00Z"),
            true,
        ),
    ];
    assert_eq!(newest(&models, "opus").as_deref(), Some("claude-opus-4-7"));
}

#[test]
fn an_absent_tier_gives_nothing() {
    let models = [m("claude-sonnet-4-6", "sonnet", None, true)];
    assert_eq!(newest(&models, "haiku"), None);
}

#[test]
fn a_fallback_entry_serves_when_no_live_one_exists() {
    let models = [
        m("claude-opus-4-8", "opus", None, false),
        m(
            "claude-sonnet-4-6",
            "sonnet",
            Some("2026-01-01T00:00:00Z"),
            true,
        ),
    ];
    assert_eq!(newest(&models, "opus").as_deref(), Some("claude-opus-4-8"));
}

#[test]
fn every_tier_resolves_from_the_static_list() {
    let f = Fixture::new();
    for tier in ["opus", "sonnet", "haiku"] {
        assert!(
            fallback_newest_of_tier(&f.ctx(), tier)
                .unwrap()
                .contains(tier)
        );
    }
}

#[test]
fn an_unknown_tier_has_no_entry() {
    assert_eq!(
        fallback_newest_of_tier(&Fixture::new().ctx(), "other"),
        None
    );
}

// models-provider.test.ts
#[test]
fn fallback_ids_resolve_at_the_receiving_provider() {
    for model in fallback_models("openrouter") {
        assert!(model.id.contains('/'));
        assert!(!is_bare_anthropic_id(&model.id));
    }
    for model in fallback_models("anthropic") {
        assert!(!model.id.contains('/'));
    }
}

#[test]
fn fallbacks_cover_every_tier() {
    for provider in ["anthropic", "openrouter"] {
        let list = fallback_models(provider);
        for tier in ["fable", "opus", "sonnet", "haiku"] {
            assert!(list.iter().any(|m| m.tier == tier));
        }
    }
}

#[test]
fn fallbacks_are_not_live() {
    assert!(fallback_models("openrouter").iter().all(|m| !m.live));
}

#[test]
fn identifies_the_bare_shape_only() {
    assert!(is_bare_anthropic_id("claude-opus-5"));
    assert!(is_bare_anthropic_id("claude-sonnet-4-6"));
    assert!(!is_bare_anthropic_id("anthropic/claude-sonnet-4.5"));
    assert!(!is_bare_anthropic_id("openai/gpt-5"));
    assert!(!is_bare_anthropic_id("google/gemini-2.5-pro"));
}

fn catalogue() -> Vec<Model> {
    vec![
        m(
            "anthropic/claude-opus-4.1",
            "opus",
            Some("2026-05-01T00:00:00Z"),
            true,
        ),
        m(
            "anthropic/claude-sonnet-4.5",
            "sonnet",
            Some("2026-04-01T00:00:00Z"),
            true,
        ),
        m("openai/gpt-5", "other", Some("2026-06-01T00:00:00Z"), true),
    ]
}

fn ensure(id: &str, list: &[Model], provider: &str) -> String {
    ensure_provider_model_id(id, list, provider)
}

#[test]
fn rewrites_a_bare_id_to_the_live_slug_of_the_tier() {
    let c = catalogue();
    assert_eq!(
        ensure("claude-sonnet-5", &c, "openrouter"),
        "anthropic/claude-sonnet-4.5"
    );
    assert_eq!(
        ensure("claude-opus-5", &c, "openrouter"),
        "anthropic/claude-opus-4.1"
    );
}

#[test]
fn falls_back_to_the_static_slugs() {
    assert_eq!(
        ensure("claude-haiku-5-5", &[], "openrouter"),
        "anthropic/claude-haiku-5.5"
    );
}

#[test]
fn leaves_anthropic_alone() {
    assert_eq!(
        ensure("claude-opus-5", &catalogue(), "anthropic"),
        "claude-opus-5"
    );
}

#[test]
fn leaves_a_prefixed_id_alone() {
    let c = catalogue();
    assert_eq!(
        ensure("anthropic/claude-opus-4.1", &c, "openrouter"),
        "anthropic/claude-opus-4.1"
    );
    assert_eq!(ensure("openai/gpt-5", &c, "openrouter"), "openai/gpt-5");
}

/// `null` and `undefined` are the empty id here.
#[test]
fn passes_nothing_through() {
    assert_eq!(ensure("", &catalogue(), "openrouter"), "");
}

#[test]
fn ignores_bare_ids_in_the_catalogue() {
    let polluted = [m(
        "claude-sonnet-5",
        "sonnet",
        Some("2027-01-01T00:00:00Z"),
        true,
    )];
    assert_eq!(
        ensure("claude-sonnet-5", &polluted, "openrouter"),
        "anthropic/claude-sonnet-5.6"
    );
}

/// The built-in list names no model that is retired or about to be.
#[test]
fn the_fallback_list_names_current_models_only() {
    for (provider, prefix, dot) in [("anthropic", "", "-"), ("openrouter", "anthropic/", ".")] {
        let ids: Vec<String> = fallback_models(provider)
            .into_iter()
            .map(|m| m.id)
            .collect();
        let named = |line: &str, major: u8, minor: u8| {
            let id = format!("{prefix}claude-{line}-{major}{dot}{minor}");
            assert!(ids.contains(&id), "{id} in {ids:?}");
        };
        named("fable", 5, 2);
        named("opus", 5, 6);
        named("sonnet", 5, 6);
        named("haiku", 5, 5);
        for old in ["opus-4", "sonnet-4", "claude-3"] {
            assert!(!ids.iter().any(|id| id.contains(old)), "{old} in {ids:?}");
        }
    }
}

#[test]
fn the_effort_levels_follow_the_family() {
    let of = |id: &str| roles::effort_options(Some(id));
    let all = ["low", "medium", "high", "xhigh", "max"];
    for id in [
        "claude-fable-5-2",
        "claude-opus-4-7",
        "claude-opus-5-6",
        "claude-sonnet-5-6",
        "claude-haiku-5-5",
        "anthropic/claude-sonnet-5.6",
    ] {
        assert_eq!(of(id), all, "{id}");
    }
    assert_eq!(of("claude-opus-4-6"), ["low", "medium", "high", "max"]);
    for id in ["claude-haiku-4-5-20251001", "vendor/other-model"] {
        assert_eq!(of(id), ["low", "medium", "high"], "{id}");
    }
}

// context-window.test.ts
fn window(id: &str) -> f64 {
    let list = ModelList {
        models: fallback_models("anthropic"),
        source: "fallback",
        error: None,
        fetched_at: String::new(),
    };
    context_window_for(&list, id)
}

#[test]
fn the_1m_marker_gives_the_long_window() {
    assert_eq!(window("claude-opus-4-8[1m]"), 1_000_000.0);
    assert_eq!(window("claude-opus-4-8-1m"), 1_000_000.0);
    assert_eq!(window("CLAUDE-OPUS-4-8[1M]"), 1_000_000.0);
}

#[test]
fn standard_ids_have_200k() {
    for id in [
        "claude-opus-4-6",
        "claude-sonnet-4-6",
        "claude-haiku-4-5-20251001",
        "claude-3-opus-20240229",
        "vendor/other-model",
    ] {
        assert_eq!(window(id), 200_000.0, "{id}");
    }
}

#[test]
fn a_family_with_a_long_window_has_it_without_a_list() {
    for id in [
        "claude-fable-5-2",
        "claude-opus-4-7",
        "claude-opus-5-6",
        "claude-opus-5-20260101",
        "claude-sonnet-5",
        "claude-haiku-5-5",
        "anthropic/claude-opus-4.8",
    ] {
        assert_eq!(window(id), 1_000_000.0, "{id}");
    }
    assert_eq!(window("claude-sonnet-4-6[1m]"), 1_000_000.0);
}

#[test]
fn no_id_has_200k() {
    assert_eq!(window(""), 200_000.0);
}

// estimate-cost.test.ts
fn cost(pricing: &Value, input: u64, output: u64, write: u64, read: u64) -> Option<f64> {
    estimate_cost_from_pricing(
        pricing,
        &json!({
            "input_tokens": input, "output_tokens": output,
            "cache_creation_input_tokens": write, "cache_read_input_tokens": read,
        }),
    )
}

fn glm() -> Value {
    json!({ "prompt": "0.000000075", "completion": "0.00000025", "input_cache_read": "0.000000015" })
}

#[test]
fn cache_reads_are_billed_at_the_cache_price() {
    let c = cost(&glm(), 115_770, 36_688, 0, 4_192_896).unwrap();
    assert!((c - 0.0807).abs() < 5e-5);
}

#[test]
fn cache_writes_are_billed_at_their_price() {
    let qwen = json!({
        "prompt": "0.00000015", "completion": "0.00000047",
        "input_cache_read": "0.000000016", "input_cache_write": "0.0000002",
    });
    let c = cost(&qwen, 44_047, 4_155, 52_739, 263_265).unwrap();
    assert!((c - 0.0233).abs() < 5e-5);
}

#[test]
fn missing_cache_prices_fall_back_to_the_prompt_price() {
    let pricing = json!({ "prompt": "0.000001", "completion": "0.000003" });
    let c = cost(&pricing, 1_000_000, 0, 100_000, 100_000).unwrap();
    assert!((c - 1.2).abs() < 5e-7);
}

#[test]
fn zero_priced_usage_gives_nothing() {
    assert_eq!(cost(&glm(), 0, 0, 0, 0), None);
}

// role-models.test.ts, with the provider and catalogue the original mocks.
const ANTHROPIC: [(&str, &str); 3] = [
    ("claude-opus-5-5", "opus"),
    ("claude-sonnet-5-5", "sonnet"),
    ("claude-haiku-5-5", "haiku"),
];
const OPENROUTER: [(&str, &str); 3] = [
    ("anthropic/claude-sonnet-5.5", "sonnet"),
    ("anthropic/claude-haiku-5.5", "haiku"),
    ("qwen/qwen3-coder", "other"),
];

fn provider(f: &Fixture, openrouter: bool) {
    let path = f.data.join("auth-config.json");
    if openrouter {
        common::write(
            &path,
            r#"{"mode":"api-key","provider":"openrouter","apiKey":"not-a-key"}"#,
        );
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn resolve(f: &Fixture, role: &str, list: &[(&str, &str)], live: bool) -> Option<String> {
    let models = list
        .iter()
        .map(|&(id, tier)| {
            let tier = ["opus", "sonnet", "haiku", "other"]
                .into_iter()
                .find(|t| *t == tier);
            m(id, tier.unwrap(), None, live)
        })
        .collect();
    let mut catalogue = Some(ModelList {
        models,
        source: "anthropic-api",
        error: None,
        fetched_at: String::new(),
    });
    let ctx = f.ctx();
    roles::resolve(&ctx, role, &roles::read_models(&ctx), &mut catalogue)
}

fn pick(f: &Fixture, role: &str, model: &str) {
    roles::write_models(&f.ctx(), json!({ role: model }).as_object().unwrap()).unwrap();
}

#[test]
fn tier_roles_take_the_provider_newest() {
    let f = Fixture::new();
    for role in ["graphExtractor", "commitMessage"] {
        assert_eq!(
            resolve(&f, role, &ANTHROPIC, true).as_deref(),
            Some("claude-haiku-5-5")
        );
    }
    assert_eq!(
        resolve(&f, "sessionAuditor", &ANTHROPIC, true).as_deref(),
        Some("claude-sonnet-5-5")
    );
    provider(&f, true);
    assert_eq!(
        resolve(&f, "graphExtractor", &OPENROUTER, true).as_deref(),
        Some("anthropic/claude-haiku-5.5")
    );
    assert_eq!(
        resolve(&f, "practiceDraft", &OPENROUTER, true).as_deref(),
        Some("anthropic/claude-sonnet-5.5")
    );
}

#[test]
fn scout_and_background_inherit_and_the_advisor_is_off() {
    let f = Fixture::new();
    assert_eq!(
        resolve(&f, "scout", &ANTHROPIC, true).as_deref(),
        Some("inherit")
    );
    assert_eq!(
        resolve(&f, "backgroundModel", &ANTHROPIC, true).as_deref(),
        Some("inherit")
    );
    assert_eq!(resolve(&f, "serverAdvisor", &ANTHROPIC, true), None);
}

#[test]
fn a_pick_wins_when_the_catalogue_lists_it() {
    let f = Fixture::new();
    provider(&f, true);
    pick(&f, "scout", "qwen/qwen3-coder");
    assert_eq!(
        resolve(&f, "scout", &OPENROUTER, true).as_deref(),
        Some("qwen/qwen3-coder")
    );
}

#[test]
fn a_pick_falls_back_when_the_provider_changed() {
    let f = Fixture::new();
    pick(&f, "graphExtractor", "claude-haiku-5-5");
    provider(&f, true);
    assert_eq!(
        resolve(&f, "graphExtractor", &OPENROUTER, true).as_deref(),
        Some("anthropic/claude-haiku-5.5")
    );
}

#[test]
fn a_pick_is_kept_on_a_fallback_catalogue() {
    let f = Fixture::new();
    pick(&f, "scout", "claude-some-new-model");
    assert_eq!(
        resolve(&f, "scout", &ANTHROPIC, false).as_deref(),
        Some("claude-some-new-model")
    );
}

#[test]
fn the_advisor_is_anthropic_only() {
    let f = Fixture::new();
    pick(&f, "serverAdvisor", "claude-opus-5-5");
    assert_eq!(
        resolve(&f, "serverAdvisor", &ANTHROPIC, true).as_deref(),
        Some("claude-opus-5-5")
    );
    provider(&f, true);
    assert_eq!(resolve(&f, "serverAdvisor", &OPENROUTER, true), None);
}

#[test]
fn validation_refuses_the_four_bad_shapes() {
    let bad =
        json!({ "nope": "x", "scout": 3, "graphExtractor": "rm -rf /", "sessionAuditor": "off" });
    let Err(roles::Invalid::Errors(errors)) = roles::validate(&bad) else {
        panic!("refused");
    };
    assert_eq!(errors.len(), 4);
}

#[test]
fn validation_accepts_ids_off_and_reset() {
    let good = json!({ "scout": "anthropic/claude-haiku-5.5", "serverAdvisor": "off", "graphExtractor": null });
    assert_eq!(
        Value::Object(roles::validate(&good).unwrap()),
        json!({ "scout": "anthropic/claude-haiku-5.5", "serverAdvisor": "off" })
    );
}

#[test]
fn a_hand_edited_file_keeps_its_good_entries() {
    let f = Fixture::new();
    common::write(
        &roles::models_path(&f.ctx()),
        r#"{"version":1,"roles":{"scout":"claude-haiku-5-5","bogus":"x"}}"#,
    );
    assert_eq!(
        Value::Object(roles::read_models(&f.ctx())),
        json!({ "scout": "claude-haiku-5-5" })
    );
}

#[test]
fn an_unreadable_file_is_the_defaults() {
    let f = Fixture::new();
    common::write(&roles::models_path(&f.ctx()), "{not json");
    assert!(roles::read_models(&f.ctx()).is_empty());
}

#[test]
fn overrides_disable_the_advisor_when_off() {
    let (env, settings) = roles::turn_overrides(Some("inherit"), None);
    assert_eq!(env, json!({ "CLAUDE_CODE_DISABLE_ADVISOR_TOOL": "1" }));
    assert_eq!(settings, json!({}));
}

#[test]
fn overrides_put_the_advisor_in_the_settings() {
    let (env, settings) = roles::turn_overrides(Some("inherit"), Some("claude-fable-5-1"));
    assert_eq!(settings, json!({ "advisorModel": "claude-fable-5-1" }));
    assert!(env.get("CLAUDE_CODE_DISABLE_ADVISOR_TOOL").is_none());
}

#[test]
fn overrides_point_the_haiku_alias_at_a_background_pick() {
    let (env, _) = roles::turn_overrides(Some("anthropic/claude-haiku-5.5"), None);
    assert_eq!(
        env["ANTHROPIC_DEFAULT_HAIKU_MODEL"],
        "anthropic/claude-haiku-5.5"
    );
    assert_eq!(
        env["ANTHROPIC_SMALL_FAST_MODEL"],
        "anthropic/claude-haiku-5.5"
    );
    let (env, _) = roles::turn_overrides(Some("inherit"), None);
    assert!(env.get("ANTHROPIC_DEFAULT_HAIKU_MODEL").is_none());
}

// default-model-is-live.test.ts (1.4.2)
#[test]
fn not_live_when_the_list_is_the_built_in_one() {
    let mut f = Fixture::new();
    f.set("ANTHROPIC_API_KEY", "sk-ant-api03-not-real");
    f.http.answer("/v1/models", 401, json!("no"));
    assert!(!default_model_is_live(&f.ctx()));
}

#[test]
fn live_when_the_api_named_the_model() {
    let mut f = Fixture::new();
    f.set("ANTHROPIC_API_KEY", "sk-ant-api03-not-real");
    f.http.answer(
        "/v1/models",
        200,
        json!({ "data": [{ "id": "claude-opus-9", "display_name": "Opus 9" }], "has_more": false }),
    );
    assert!(default_model_is_live(&f.ctx()));
}
