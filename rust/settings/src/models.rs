//! `models.ts`: the model list from the provider, its fallbacks and the small
//! rules that choose from it.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{LazyLock, MutexGuard};

use marvin_base::{fsx, js, json, models as facts};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::auth::{self, Secret};
use crate::frontmatter::re;
use crate::{Cache, Ctx, HttpError, js_string};

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    pub display_name: Value,
    /// One of [`facts::TIERS`], or `other`.
    pub tier: &'static str,
    pub created_at: Value,
    pub live: bool,
    pub context_window: Option<Value>,
    pub pricing: Option<Value>,
}

impl Model {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".into(), self.id.clone().into());
        map.insert("displayName".into(), self.display_name.clone());
        map.insert("tier".into(), self.tier.into());
        map.insert("createdAt".into(), self.created_at.clone());
        map.insert("live".into(), self.live.into());
        map.insert("efforts".into(), facts::efforts(&self.id).into());
        if let Some(v) = &self.context_window {
            map.insert("contextWindow".into(), v.clone());
        }
        if let Some(v) = &self.pricing {
            map.insert("pricing".into(), v.clone());
        }
        Value::Object(map)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelList {
    pub models: Vec<Model>,
    /// `anthropic-api` or `fallback`.
    pub source: &'static str,
    pub error: Option<String>,
    pub fetched_at: String,
}

impl ModelList {
    pub fn to_json(&self) -> Value {
        json!({
            "models": self.models.iter().map(Model::to_json).collect::<Vec<_>>(),
            "source": self.source,
            "error": self.error,
            "fetchedAt": self.fetched_at,
        })
    }
}

fn pinned(id: &str, name: &str, tier: &'static str) -> Model {
    Model {
        id: id.into(),
        display_name: name.into(),
        tier,
        created_at: Value::Null,
        live: false,
        context_window: None,
        pricing: None,
    }
}

pub fn fallback_models(provider: &str) -> Vec<Model> {
    if provider == "openrouter" {
        vec![
            pinned(
                "anthropic/claude-fable-5.2",
                "Claude Fable 5.2 (OpenRouter)",
                "fable",
            ),
            pinned(
                "anthropic/claude-opus-5.6",
                "Claude Opus 5.6 (OpenRouter)",
                "opus",
            ),
            pinned(
                "anthropic/claude-sonnet-5.6",
                "Claude Sonnet 5.6 (OpenRouter)",
                "sonnet",
            ),
            pinned(
                "anthropic/claude-haiku-5.5",
                "Claude Haiku 5.5 (OpenRouter)",
                "haiku",
            ),
        ]
    } else {
        vec![
            pinned("claude-fable-5-2", "Claude Fable 5.2", "fable"),
            pinned("claude-opus-5-6", "Claude Opus 5.6", "opus"),
            pinned("claude-sonnet-5-6", "Claude Sonnet 5.6", "sonnet"),
            pinned("claude-haiku-5-5", "Claude Haiku 5.5", "haiku"),
            pinned("claude-haiku-4-5-20251001", "Claude Haiku 4.5", "haiku"),
        ]
    }
}

pub fn active_provider(ctx: &Ctx) -> &'static str {
    match auth::read_config(ctx) {
        Some(c) if c.mode == "api-key" && c.provider == "openrouter" => "openrouter",
        _ => "anthropic",
    }
}

pub fn is_bare_anthropic_id(id: &str) -> bool {
    id.get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("claude-"))
        && !id.contains('/')
}

pub fn tier_for(id: &str) -> &'static str {
    let lower = id.to_lowercase();
    facts::TIERS
        .into_iter()
        .find(|t| lower.contains(t))
        .unwrap_or("other")
}

/// V8's sort of a short array (under 64, and every list here is): the first
/// run is kept, or reversed, and the rest is put in by binary search. It also
/// answers the same as V8 when the comparison is not consistent.
pub(crate) fn insertion_sort<T>(items: &mut [T], cmp: impl Fn(&T, &T) -> Ordering) {
    let len = items.len();
    if len < 2 {
        return;
    }
    let descending = cmp(&items[1], &items[0]) == Ordering::Less;
    let mut run = 2;
    while run < len && (cmp(&items[run], &items[run - 1]) == Ordering::Less) == descending {
        run += 1;
    }
    if descending {
        items[..run].reverse();
    }
    for i in run..len {
        let (mut left, mut right) = (0, i);
        while left < right {
            let middle = (left + right) / 2;
            if cmp(&items[i], &items[middle]) == Ordering::Less {
                right = middle;
            } else {
                left = middle + 1;
            }
        }
        items[left..=i].rotate_right(1);
    }
}

pub fn newest_of_tier(models: &[Model], tier: &str) -> Option<String> {
    let mut ranked: Vec<&Model> = models.iter().filter(|m| m.tier == tier).collect();
    let at = |m: &Model| match &m.created_at {
        v if marvin_base::json::truthy(Some(v)) => {
            js::date_parse(&js_string(Some(v))).map(|n| n as f64)
        }
        _ => Some(0.0),
    };
    insertion_sort(&mut ranked, |a, b| {
        if a.live != b.live {
            return if a.live {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        match (at(a), at(b)) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            _ => Ordering::Equal,
        }
    });
    ranked.first().map(|m| m.id.clone())
}

/// ADR-0096: never a bare Anthropic id to OpenRouter.
pub fn ensure_provider_model_id(id: &str, catalogue: &[Model], provider: &str) -> String {
    if id.is_empty() || provider != "openrouter" || !is_bare_anthropic_id(id) {
        return id.to_string();
    }
    let tier = tier_for(id);
    let prefixed: Vec<Model> = catalogue
        .iter()
        .filter(|m| m.id.contains('/'))
        .cloned()
        .collect();
    let from_live = newest_of_tier(&prefixed, tier);
    let Some(to) = from_live
        .clone()
        .or_else(|| newest_of_tier(&fallback_models("openrouter"), tier))
    else {
        return id.to_string();
    };
    telemetry(json!({
        "kind": "model.provider.rewrite",
        "provider": provider,
        "from": id,
        "to": to,
        "source": if from_live.is_some() { "live-catalogue" } else { "fallback" },
        "at": js::now_iso(),
    }));
    to
}

static DATED: LazyLock<Regex> = LazyLock::new(|| re(r"-\d{8}$"));
static VERSION: LazyLock<Regex> = LazyLock::new(|| re(r"(\d)-(\d{1,2})(-|$)"));

/// The model that a tab, a message or `MARVIN_MODEL` names, under the name that
/// the provider in use has for it. It is never replaced by another model: one
/// that the provider does not list is refused, with what to do.
pub fn named_in_provider(ctx: &Ctx, id: &str, list: &ModelList) -> Result<String, String> {
    let provider = active_provider(ctx);
    if provider != "openrouter" || !is_bare_anthropic_id(id) {
        return Ok(id.into());
    }
    let (base, window) = id.split_at(id.find('[').unwrap_or(id.len()));
    let base = DATED.replace(base, "");
    let slug = format!("anthropic/{}", VERSION.replace(&base, "${1}.${2}${3}")).to_lowercase();
    // The built-in list has only the newest of each tier, so it cannot say that
    // a model is missing.
    if list.models != fallback_models(provider) && !list.models.iter().any(|m| m.id == slug) {
        return Err(format!(
            "OpenRouter does not list the model {id}, so nothing was sent. Pick another model for this tab, then send the message again."
        ));
    }
    let to = format!("{slug}{window}");
    telemetry(json!({
        "kind": "model.provider.rewrite",
        "provider": provider,
        "from": id,
        "to": to,
        "source": "named",
        "at": js::now_iso(),
    }));
    Ok(to)
}

pub(crate) fn telemetry(entry: Value) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "[marvin.telemetry] {entry}");
}

fn headers_for(credential: Secret, provider: Option<&str>) -> Vec<(&'static str, Secret)> {
    let bearer = || Secret::new(format!("Bearer {}", credential.expose()));
    if provider == Some("openrouter") {
        return vec![("Authorization", bearer())];
    }
    let version = ("anthropic-version", Secret::new("2023-06-01"));
    if auth::is_oauth_token(credential.expose()) {
        return vec![("Authorization", bearer()), version];
    }
    vec![("x-api-key", credential), version]
}

fn auth_headers(ctx: &Ctx, now_ms: i64) -> Option<Vec<(&'static str, Secret)>> {
    if let Some(cfg) = auth::read_config(ctx)
        && cfg.mode == "api-key"
        && let Some(key) = &cfg.api_key
    {
        return Some(headers_for(
            Secret::new(js::trim(key.expose())),
            Some(cfg.provider),
        ));
    }
    let var = |name: &str| ctx.var(name).map(js::trim).filter(|v| !v.is_empty());
    if let Some(oauth) = var("CLAUDE_CODE_OAUTH_TOKEN").filter(|k| auth::is_oauth_token(k)) {
        return Some(headers_for(Secret::new(oauth), None));
    }
    if let Some(key) = var("ANTHROPIC_API_KEY") {
        return Some(headers_for(Secret::new(key), None));
    }
    auth::read_host_token(ctx, now_ms).map(|token| headers_for(token, None))
}

const TIMEOUT_MS: u64 = 6000;

/// One page of `/v1/models` into `out`; the id to continue after.
fn page(body: &[u8], out: &mut Vec<Model>) -> Result<Option<String>, String> {
    let body: Value =
        serde_json::from_slice(body).map_err(|_| "the models response is not JSON".to_string())?;
    if body.is_null() {
        return Err("Cannot read properties of null (reading 'data')".into());
    }
    let data = match body.get("data") {
        Some(Value::Array(items)) => items,
        _ => return Err("body.data is not iterable".into()),
    };
    for m in data {
        if m.is_null() {
            return Err("Cannot read properties of null (reading 'id')".into());
        }
        let Some(id) = m.get("id").and_then(Value::as_str) else {
            return Err(match m.get("id") {
                None => "Cannot read properties of undefined (reading 'toLowerCase')",
                Some(Value::Null) => "Cannot read properties of null (reading 'toLowerCase')",
                Some(_) => "id.toLowerCase is not a function",
            }
            .into());
        };
        let given = |k: &str| m.get(k).filter(|v| !v.is_null());
        let efforts = &m["capabilities"]["effort"];
        let runs = |level: &&str| efforts[*level]["supported"] == true;
        facts::note_efforts(id, facts::EFFORT_LEVELS.into_iter().filter(runs).collect());
        let created_at = match given("created_at") {
            Some(v) => v.clone(),
            None if marvin_base::json::truthy(m.get("created")) => {
                let seconds = match m.get("created") {
                    Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
                    Some(Value::Bool(_)) => 1.0,
                    other => js::number(&js_string(other)),
                };
                let ms = seconds * 1000.0;
                if ms.is_nan() || ms.abs() > 8.64e15 {
                    return Err("Invalid time value".into());
                }
                js::iso(ms.trunc() as i64).into()
            }
            None => Value::Null,
        };
        out.push(Model {
            id: id.to_string(),
            display_name: given("display_name")
                .or_else(|| given("name"))
                .cloned()
                .unwrap_or_else(|| id.into()),
            tier: tier_for(id),
            created_at,
            live: true,
            context_window: given("context_length")
                .or_else(|| given("max_input_tokens"))
                .cloned(),
            pricing: m.get("pricing").cloned(),
        });
    }
    let last = body.get("last_id");
    Ok(
        (marvin_base::json::truthy(body.get("has_more")) && marvin_base::json::truthy(last))
            .then(|| js_string(last)),
    )
}

fn sort_live(models: &mut [Model]) {
    let order = |tier: &str| {
        let at = facts::TIERS.iter().position(|t| *t == tier);
        at.unwrap_or(facts::TIERS.len())
    };
    insertion_sort(models, |a, b| {
        order(a.tier)
            .cmp(&order(b.tier))
            .then_with(|| js_compare(&b.created_at, &a.created_at))
            .then_with(|| js::locale_compare(&a.id, &b.id))
    });
}

/// `<` and `>` of two `createdAt ?? ""` values: as text when both are text,
/// as numbers otherwise, and neither way when one is no number.
fn js_compare(a: &Value, b: &Value) -> Ordering {
    let number = |v: &Value| match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        other => js::number(&js_string(Some(other))),
    };
    let text = |v: &Value| match v {
        Value::Null => Some(String::new()),
        Value::String(s) => Some(s.clone()),
        Value::Array(_) | Value::Object(_) => Some(js_string(Some(v))),
        _ => None,
    };
    match (text(a), text(b)) {
        (Some(x), Some(y)) => js::cmp_utf16(&x, &y),
        _ => number(a).partial_cmp(&number(b)).unwrap_or(Ordering::Equal),
    }
}

/// `listModels()`: always asks, and what it learns is kept. The error never
/// carries what was sent.
pub fn list_models(ctx: &Ctx) -> ModelList {
    let key = sign_in(ctx);
    let list = fetch_models(ctx);
    // A list asked for under another sign-in says nothing about this one.
    if sign_in(ctx) == key {
        let keep = catalogue(ctx.cache)
            .0
            .entry(key)
            .or_default()
            .remember(&list, js::now_ms());
        if keep {
            store_list(ctx, &list);
        }
    }
    list
}

fn fetch_models(ctx: &Ctx) -> ModelList {
    let status = auth::anthropic_auth(ctx);
    let now = js::now_ms();
    let fetched_at = js::iso(now);
    let fallback = |error: String| ModelList {
        models: fallback_models(active_provider(ctx)),
        source: "fallback",
        error: Some(error),
        fetched_at: fetched_at.clone(),
    };
    let Some(headers) = auth_headers(ctx, now) else {
        return fallback(if status.mode == "host-credentials" {
            "could not read the Claude Code token from the macOS Keychain (item missing, expired, \
             or access declined); using fallback list. Approve the Keychain prompt, or run \
             `claude auth login` to refresh."
                .into()
        } else {
            "no credentials available to query the models API".into()
        });
    };
    let unsendable = |c: char| matches!(c, '\0' | '\r' | '\n') || u32::from(c) > 0xff;
    if headers.iter().any(|(_, v)| {
        v.expose()
            .trim_end_matches([' ', '\t', '\r', '\n'])
            .contains(unsendable)
    }) {
        // The original's message here quotes the whole header, key included.
        return fallback("the stored credential is not a valid header value".into());
    }
    let mut collected = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..10 {
        let openrouter = active_provider(ctx) == "openrouter";
        let url = if openrouter {
            "https://openrouter.ai/api/v1/models".to_string()
        } else {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("limit", "100");
            if let Some(after) = &after {
                query.append_pair("after_id", after);
            }
            format!("https://api.anthropic.com/v1/models?{}", query.finish())
        };
        let left = TIMEOUT_MS.saturating_sub((js::now_ms() - now).max(0) as u64);
        let (status, body) = match ctx.http.get(&url, &headers, left) {
            Ok(answer) => answer,
            Err(HttpError::Timeout) => return fallback("This operation was aborted".into()),
            Err(HttpError::Failed) => return fallback("fetch failed".into()),
        };
        // A token that is refused is not kept for its five minutes.
        if status == 401 || status == 403 {
            auth::forget_host_token(ctx);
        }
        if !(200..300).contains(&status) {
            return fallback(format!("anthropic /v1/models returned {status}"));
        }
        match page(&body, &mut collected) {
            Ok(Some(next)) => after = Some(next),
            Ok(None) => break,
            Err(e) => return fallback(e),
        }
    }
    sort_live(&mut collected);
    if collected.is_empty() {
        return fallback("empty response from /v1/models".into());
    }
    ModelList {
        models: collected,
        source: "anthropic-api",
        error: None,
        fetched_at,
    }
}

const CACHE_TTL_MS: i64 = 10 * 60 * 1000;
/// How long a failed refresh is remembered.
const RETRY_MS: i64 = 60 * 1000;

/// The sign-ins seen and what is known of each one's list. In memory only.
#[derive(Default)]
pub(crate) struct Catalogue(HashMap<SignIn, Known>);

/// A digest of a sign-in. Never logged or stored.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignIn([u8; 32]);

#[derive(Default)]
struct Known {
    live: Option<(ModelList, i64)>,
    failed: Option<(String, i64)>,
    refreshing: bool,
}

impl Known {
    fn due(&self, now: i64) -> bool {
        !self.refreshing
            && self
                .failed
                .as_ref()
                .is_none_or(|(_, at)| now - at >= RETRY_MS)
    }

    /// `true` when the list is a live one worth keeping.
    fn remember(&mut self, list: &ModelList, now: i64) -> bool {
        if list.source == "anthropic-api" {
            self.live = Some((list.clone(), now));
            self.failed = None;
            !list.models.is_empty()
        } else {
            self.failed = Some((list.error.clone().unwrap_or_default(), now));
            false
        }
    }
}

/// The last live list, in the data folder. Nothing of the sign-in goes in it.
const STORE_FILE: &str = "model-list.json";
const STORE_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The id ends up in the program's argv.
fn is_stored_id(id: &str) -> bool {
    id.len() <= 200
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/[]-".contains(c))
}

/// One stored entry, rebuilt from the fields we know. Never `live`: the account
/// it was fetched with may not be this one.
fn stored_model(raw: &Value) -> Option<Model> {
    let id = raw["id"].as_str().filter(|id| is_stored_id(id))?;
    let name = raw.get("displayName").filter(|v| v.is_string())?;
    let tier = raw["tier"].as_str()?;
    let tier = facts::TIERS
        .into_iter()
        .chain(["other"])
        .find(|t| *t == tier)?;
    let created = raw
        .get("createdAt")
        .filter(|v| v.is_null() || v.is_string())?;
    let price = &raw["pricing"];
    let pricing = (price["prompt"].is_string() && price["completion"].is_string()).then(|| {
        let mut kept = Map::new();
        for key in [
            "prompt",
            "completion",
            "input_cache_read",
            "input_cache_write",
        ] {
            if let Some(v) = price.get(key).filter(|v| v.is_string()) {
                kept.insert(key.into(), v.clone());
            }
        }
        Value::Object(kept)
    });
    Some(Model {
        id: id.into(),
        display_name: name.clone(),
        tier,
        created_at: created.clone(),
        live: false,
        context_window: raw.get("contextWindow").filter(|v| v.is_number()).cloned(),
        pricing,
    })
}

fn parse_store(text: &str) -> Option<(String, Vec<Model>)> {
    let raw: Value = serde_json::from_str(text).ok()?;
    if raw["version"].as_f64() != Some(1.0) {
        return None;
    }
    let fetched_at = raw["fetchedAt"].as_str()?.to_string();
    let models: Option<Vec<Model>> = raw["models"].as_array()?.iter().map(stored_model).collect();
    models.filter(|m| !m.is_empty()).map(|m| (fetched_at, m))
}

/// The stored list, if there is one for the active provider. A file that is not
/// ours is set aside.
fn stored_list(ctx: &Ctx) -> Option<(String, Vec<Model>)> {
    let path = ctx.data_file(STORE_FILE);
    // A pipe, a device or a huge file is not read at all.
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > STORE_MAX_BYTES {
        return None;
    }
    let text = fsx::read_text(&path).ok()?;
    let Some(held) = parse_store(&text) else {
        let mut aside = path.clone().into_os_string();
        aside.push(format!(".damaged-{}", js::now_ms()));
        let _ = std::fs::rename(&path, aside);
        return None;
    };
    // Only OpenRouter ids carry a vendor prefix.
    let slugs = active_provider(ctx) == "openrouter";
    held.1
        .iter()
        .all(|m| m.id.contains('/') == slugs)
        .then_some(held)
}

/// A failed write leaves the next start with only the built-in list.
fn store_list(ctx: &Ctx, list: &ModelList) {
    let models: Vec<Value> = list
        .models
        .iter()
        .map(|m| {
            let mut entry = m.to_json();
            if let Some(entry) = entry.as_object_mut() {
                entry.shift_remove("live");
                entry.shift_remove("efforts");
            }
            entry
        })
        .collect();
    let held = json!({ "version": 1, "fetchedAt": list.fetched_at, "models": models });
    let path = ctx.data_file(STORE_FILE);
    let _ = std::fs::create_dir_all(ctx.data_dir);
    let _ = fsx::write_atomic(&path, format!("{}\n", json::stringify_pretty(&held)));
}

/// A digest of every sign-in that can be seen without asking the keychain.
fn sign_in(ctx: &Ctx) -> SignIn {
    let cfg = auth::read_config(ctx);
    let cfg = cfg.as_ref();
    let parts = json!([
        cfg.map(|c| c.mode),
        cfg.map(|c| c.provider),
        cfg.and_then(|c| c.api_key.as_ref()).map(Secret::expose),
        cfg.and_then(|c| c.saved_at.as_deref()),
        ctx.var("CLAUDE_CODE_OAUTH_TOKEN"),
        ctx.var("ANTHROPIC_API_KEY"),
        auth::host_login_blocked(ctx),
    ]);
    SignIn(Sha256::digest(parts.to_string()).into())
}

fn catalogue<'a>(cache: &'a Cache) -> MutexGuard<'a, Catalogue> {
    cache.models.lock().unwrap_or_else(|e| e.into_inner())
}

/// The user may have just signed in: the next read asks again.
pub fn forget_failures(ctx: &Ctx) {
    for known in catalogue(ctx.cache).0.values_mut() {
        known.failed = None;
    }
}

/// The list without waiting for it where it can be asked elsewhere: the last
/// live one of this sign-in, else the built-in one, while at most one refresh
/// runs for a list older than ten minutes. Where nothing can ask elsewhere it
/// is asked here, with no lock held.
pub fn list_models_cached(ctx: &Ctx) -> ModelList {
    let now = js::now_ms();
    let key = sign_in(ctx);
    let (held, mut failure, due) = {
        let mut all = catalogue(ctx.cache);
        let known = all.0.entry(key).or_default();
        let fresh = known
            .live
            .as_ref()
            .is_some_and(|(_, at)| now - at < CACHE_TTL_MS);
        let due = !fresh && known.due(now);
        known.refreshing |= due;
        (
            known.live.as_ref().map(|(list, _)| list.clone()),
            known.failed.as_ref().map(|(error, _)| error.clone()),
            due,
        )
    };
    if due {
        let asked = Asked(ctx.cache, key);
        if !ctx.http.refresh_elsewhere(ctx, key) {
            let list = list_models(ctx);
            drop(asked);
            if list.source == "anthropic-api" {
                return list;
            }
            failure = list.error;
        } else {
            // The refresh that runs elsewhere takes the mark down.
            std::mem::forget(asked);
        }
    }
    held.unwrap_or_else(|| {
        let (fetched_at, models) = stored_list(ctx)
            .unwrap_or_else(|| (js::iso(now), fallback_models(active_provider(ctx))));
        ModelList {
            models,
            source: "fallback",
            error: Some(failure.unwrap_or_else(|| "the model list has not arrived yet".into())),
            fetched_at,
        }
    })
}

/// Takes down the mark of a running refresh, also after a panic.
struct Asked<'a>(&'a Cache, SignIn);

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        if let Some(known) = catalogue(self.0).0.get_mut(&self.1) {
            known.refreshing = false;
        }
    }
}

/// The work of one refresh, for [`Http::refresh_elsewhere`]. Blocking.
pub fn refresh_models(ctx: &Ctx, asked: SignIn) {
    let _asked = Asked(ctx.cache, asked);
    list_models(ctx);
}

/// `latestForTier` over a list already in hand.
pub fn latest_for_tier(ctx: &Ctx, list: &ModelList, tier: &str) -> Option<String> {
    newest_of_tier(&list.models, tier)
        // An empty id is no answer, as in the original.
        .filter(|id| !id.is_empty())
        .or_else(|| newest_of_tier(&fallback_models(active_provider(ctx)), tier))
}

pub fn fallback_newest_of_tier(ctx: &Ctx, tier: &str) -> Option<String> {
    newest_of_tier(&fallback_models(active_provider(ctx)), tier)
}

/// The model of a turn that chose none, which the status shows as well.
pub fn resolve_default_model(ctx: &Ctx) -> String {
    let list = list_models_cached(ctx);
    if let Some(named) = ctx
        .var("MARVIN_MODEL")
        .map(js::trim)
        .filter(|v| !v.is_empty())
    {
        // One that the provider lacks is shown as it is, and its turn is refused.
        return named_in_provider(ctx, named, &list).unwrap_or_else(|_| named.into());
    }
    let id = latest_for_tier(ctx, &list, "opus")
        .or_else(|| fallback_newest_of_tier(ctx, "opus"))
        .unwrap_or_else(|| "claude-opus-5-6".into());
    ensure_provider_model_id(&id, &list.models, active_provider(ctx))
}

pub fn default_model_is_live(ctx: &Ctx) -> bool {
    ctx.var("MARVIN_MODEL")
        .map(js::trim)
        .is_none_or(str::is_empty)
        // The fallback list has an opus too; only an entry the API returned
        // counts (as in 1.4.2).
        && list_models_cached(ctx)
            .models
            .iter()
            .any(|m| m.live && m.tier == "opus")
}

/// `contextWindowFor`.
pub fn context_window_for(list: &ModelList, model_id: &str) -> f64 {
    if model_id.is_empty() {
        return 200_000.0;
    }
    let listed = list
        .models
        .iter()
        .find(|m| m.id == model_id)
        .and_then(|m| m.context_window.as_ref())
        // A window sent as text counts when it reads as a number.
        .and_then(|w| w.as_f64().or_else(|| w.as_str().map(js::number)))
        .filter(|w| *w > 0.0);
    facts::context_window(model_id, listed)
}

/// `estimateCostFromPricing`: `usage` is the SDK's token counts.
pub fn estimate_cost_from_pricing(pricing: &Value, usage: &Value) -> Option<f64> {
    let price = |v: Option<&Value>| {
        let n = match v {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) => js::number(s),
            Some(Value::Bool(b)) => f64::from(u8::from(*b)),
            _ => 0.0,
        };
        if n.is_nan() { 0.0 } else { n }
    };
    let prompt = price(pricing.get("prompt"));
    let completion = price(pricing.get("completion"));
    let cache = |k: &str| pricing.get(k).map_or(prompt, |v| price(Some(v)));
    let tokens = |k: &str| usage.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let cost = tokens("input_tokens") * prompt
        + tokens("cache_read_input_tokens") * cache("input_cache_read")
        + tokens("cache_creation_input_tokens") * cache("input_cache_write")
        + tokens("output_tokens") * completion;
    (cost > 0.0).then_some(cost)
}

pub fn calculate_estimated_cost(list: &ModelList, model_id: &str, usage: &Value) -> Option<f64> {
    if model_id.is_empty() || usage.is_null() {
        return None;
    }
    let pricing = list
        .models
        .iter()
        .find(|m| m.id == model_id)?
        .pricing
        .as_ref()?;
    estimate_cost_from_pricing(pricing, usage)
}

#[cfg(test)]
mod catalogue_tests {
    use super::*;

    #[test]
    fn a_failure_is_remembered_for_a_short_time_and_one_asks_at_a_time() {
        let mut known = Known::default();
        assert!(known.due(0));
        known.refreshing = true;
        assert!(!known.due(0));
        known.refreshing = false;
        known.failed = Some(("x".into(), 1000));
        assert!(!known.due(1000 + RETRY_MS - 1));
        assert!(known.due(1000 + RETRY_MS));
    }
}
