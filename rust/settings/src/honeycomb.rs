//! `honeycomb-config.ts`, the pure part of `honeycomb-telemetry.ts` and the
//! `/api/honeycomb/test` answer.
//!
//! The user-global file is read from the data folder, as the original does
//! since 1.4.2 (RUST-002: never `~/.marvin` from here).

use std::fs;
use std::path::{Path, PathBuf};

use marvin_base::{js, json};
use serde_json::{Map, Value, json};

use crate::auth::Secret;
use crate::{Ctx, HttpError, git, njoin, project_write, show, tail};

pub const DEFAULT_API_URL: &str = "https://api.honeycomb.io";
pub const EU_API_URL: &str = "https://api.eu1.honeycomb.io";
pub const CANDIDATE_URLS: [&str; 2] = [DEFAULT_API_URL, EU_API_URL];

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub api_key: Secret,
    pub environment: String,
    pub dataset: Option<String>,
    pub api_url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub config: Config,
    /// `env`, `workdir` or `global`.
    pub source: &'static str,
    pub path: Option<PathBuf>,
}

/// `…` between the first six and the last four units.
pub fn redact_api_key(key: &str) -> String {
    if js::len(key) <= 8 {
        "****".into()
    } else {
        format!("{}…{}", js::slice_to(key, 6), tail(key, 4))
    }
}

/// HTTPS on a subdomain of `honeycomb.io`, the dot included.
pub fn is_valid_api_url(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".honeycomb.io"))
    })
}

/// `^[A-Za-z0-9._-]{1,128}$`.
pub fn is_valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A stored file. Values that are not strings read as no config.
fn read_file(path: &Path) -> Option<Config> {
    let parsed = crate::read_json(path)?;
    let text = |k: &str| parsed.get(k).and_then(Value::as_str);
    let api_key = text("apiKey").filter(|k| !k.is_empty())?;
    let environment = text("environment").filter(|e| !e.is_empty())?;
    let api_url = match parsed.get("apiUrl") {
        None | Some(Value::Null) => DEFAULT_API_URL,
        Some(v) => v.as_str()?,
    };
    if !is_valid_api_url(api_url) || !is_valid_name(environment) {
        return None;
    }
    let dataset = match parsed.get("dataset") {
        None => None,
        Some(v) => Some(v.as_str().filter(|d| is_valid_name(d))?),
    };
    Some(Config {
        api_key: Secret::new(api_key),
        environment: environment.into(),
        dataset: dataset.map(str::to_string),
        api_url: api_url.into(),
    })
}

pub fn work_dir_path(work_dir: &Path) -> PathBuf {
    njoin(work_dir, &[".marvin", "honeycomb.json"])
}

pub fn global_path(ctx: &Ctx) -> PathBuf {
    ctx.data_file("honeycomb.json")
}

/// The project's file when it may be used (not a link, not one git tracks),
/// else why not. A committed file came with the repository.
fn usable_project_config(ctx: &Ctx, work_dir: &Path) -> (Option<PathBuf>, Option<String>) {
    if !work_dir_path(work_dir).exists() {
        return (None, None);
    }
    let file = match project_write::marvin_file(work_dir, "honeycomb.json") {
        Ok(file) => file,
        Err(e) => {
            let notice = format!("{} honeycomb.json is not used.", e.message());
            return (None, Some(notice));
        }
    };
    if git::is_tracked(ctx, &file) {
        let notice = "honeycomb.json is committed in this repository, so it is not used.";
        return (None, Some(notice.into()));
    }
    (Some(file), None)
}

/// Environment, then the project's file, then the global one.
pub fn read_config(ctx: &Ctx, work_dir: Option<&Path>) -> Option<Resolved> {
    let var = |k: &str| ctx.var(k).map(js::trim);
    if let (Some(key), Some(environment)) = (
        var("HONEYCOMB_API_KEY").filter(|v| !v.is_empty()),
        var("HONEYCOMB_ENVIRONMENT").filter(|v| !v.is_empty()),
    ) {
        let api_url = var("HONEYCOMB_API_URL")
            .filter(|v| !v.is_empty())
            .unwrap_or(DEFAULT_API_URL);
        let dataset = var("HONEYCOMB_DATASET").filter(|d| !d.is_empty());
        if !is_valid_api_url(api_url)
            || !is_valid_name(environment)
            || dataset.is_some_and(|d| !is_valid_name(d))
        {
            return None;
        }
        return Some(Resolved {
            config: Config {
                api_key: Secret::new(key),
                environment: environment.into(),
                dataset: dataset.map(str::to_string),
                api_url: api_url.into(),
            },
            source: "env",
            path: None,
        });
    }
    if let Some(dir) = work_dir
        && let (Some(path), _) = usable_project_config(ctx, dir)
        && let Some(config) = read_file(&path)
    {
        return Some(Resolved {
            config,
            source: "workdir",
            path: Some(path),
        });
    }
    let path = global_path(ctx);
    read_file(&path).map(|config| Resolved {
        config,
        source: "global",
        path: Some(path),
    })
}

/// `honeycombConfigStatus`.
pub fn config_status(ctx: &Ctx, work_dir: Option<&Path>) -> Value {
    let found = read_config(ctx, work_dir);
    let mut out = Map::new();
    if let Some(notice) = work_dir.and_then(|d| usable_project_config(ctx, d).1) {
        out.insert("notice".into(), notice.into());
    }
    let rest = match found {
        None => json!({
            "configured": false,
            "source": "none",
            "apiKeyMasked": null,
            "environment": null,
            "dataset": null,
            "apiUrl": DEFAULT_API_URL,
            "path": work_dir.map(|d| show(&work_dir_path(d))),
        }),
        Some(r) => json!({
            "configured": true,
            "source": r.source,
            "apiKeyMasked": redact_api_key(r.config.api_key.expose()),
            "environment": r.config.environment,
            "dataset": r.config.dataset,
            "apiUrl": r.config.api_url,
            "path": r.path.map(|p| show(&p)),
        }),
    };
    if let Value::Object(rest) = rest {
        out.extend(rest);
    }
    Value::Object(out)
}

pub struct WriteInput<'a> {
    pub work_dir: &'a Path,
    pub api_key: &'a str,
    pub environment: &'a str,
    pub dataset: Option<&'a str>,
    pub api_url: Option<&'a str>,
}

#[derive(Debug, PartialEq)]
pub struct WriteRefusal {
    pub error: &'static str,
    pub detail: Option<String>,
}

fn refusal(error: &'static str, detail: Option<&str>) -> WriteRefusal {
    WriteRefusal {
        error,
        detail: detail.map(str::to_string),
    }
}

/// `<workDir>/.marvin/honeycomb.json`, mode 0600.
pub fn write_config(input: &WriteInput) -> Result<PathBuf, WriteRefusal> {
    let api_key = js::trim(input.api_key);
    let environment = js::trim(input.environment);
    let dataset = input.dataset.map(js::trim);
    let api_url = input
        .api_url
        .map(js::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(DEFAULT_API_URL);
    let charset = "must match [A-Za-z0-9._-] (1-128 chars)";
    if api_key.is_empty() {
        return Err(refusal("empty-api-key", None));
    }
    if environment.is_empty() {
        return Err(refusal("empty-environment", None));
    }
    if !is_valid_name(environment) {
        return Err(refusal("invalid-environment", Some(charset)));
    }
    let dataset = dataset.filter(|d| !d.is_empty());
    if dataset.is_some_and(|d| !is_valid_name(d)) {
        return Err(refusal("invalid-dataset", Some(charset)));
    }
    if !is_valid_api_url(api_url) {
        return Err(refusal(
            "invalid-api-url",
            Some("must be https:// on a honeycomb.io host"),
        ));
    }
    let mut payload = Map::new();
    payload.insert("apiKey".into(), api_key.into());
    payload.insert("environment".into(), environment.into());
    if let Some(dataset) = dataset {
        payload.insert("dataset".into(), dataset.into());
    }
    payload.insert("apiUrl".into(), api_url.into());
    let text = json::stringify_pretty(&Value::Object(payload));
    project_write::write(input.work_dir, "honeycomb.json", &text, Some(0o600))
        .map_err(|e| refusal("io-error", Some(&format!("Error: {}", e.message()))))
}

/// Removes the project's file only.
pub fn delete_config(work_dir: &Path) -> bool {
    project_write::marvin_file(work_dir, "honeycomb.json")
        .is_ok_and(|target| target.exists() && fs::remove_file(target).is_ok())
}

/// The pure `computeHoneycombTelemetryEnv`: what a turn adds to its
/// environment, and the status. `inherited` is the turn's environment so far.
pub fn telemetry_env(
    ctx: &Ctx,
    work_dir: Option<&Path>,
    inherited: &std::collections::HashMap<String, String>,
) -> (Vec<(&'static str, Secret)>, Value) {
    let user = inherited
        .get("OTEL_EXPORTER_OTLP_HEADERS")
        .is_some_and(|v| !v.is_empty());
    if user {
        let endpoint = inherited.get("OTEL_EXPORTER_OTLP_ENDPOINT");
        let status = json!({ "active": true, "source": "user-override", "endpoint": endpoint, "dataset": null });
        return (Vec::new(), status);
    }
    let Some(r) = read_config(ctx, work_dir) else {
        let status =
            json!({ "active": false, "source": "none", "endpoint": null, "dataset": null });
        return (Vec::new(), status);
    };
    let dataset = r.config.dataset.as_deref().unwrap_or("claude-code");
    let endpoint = r.config.api_url.as_str();
    let env = vec![
        ("CLAUDE_CODE_ENABLE_TELEMETRY", "1".to_string()),
        ("OTEL_METRICS_EXPORTER", "otlp".into()),
        ("OTEL_LOGS_EXPORTER", "otlp".into()),
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf".into()),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.into()),
        (
            "OTEL_EXPORTER_OTLP_HEADERS",
            format!(
                "x-honeycomb-team={},x-honeycomb-dataset={dataset}",
                r.config.api_key.expose()
            ),
        ),
        ("OTEL_SERVICE_NAME", "claude-code".into()),
        (
            "OTEL_RESOURCE_ATTRIBUTES",
            format!(
                "honeycomb.environment={},honeycomb.dataset={dataset}",
                r.config.environment
            ),
        ),
    ];
    let status =
        json!({ "active": true, "source": r.source, "endpoint": endpoint, "dataset": dataset });
    (
        env.into_iter().map(|(k, v)| (k, Secret::new(v))).collect(),
        status,
    )
}

/// Why one cluster did not accept the key.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeFail {
    /// The status, or nothing for a network error.
    pub status: Option<u16>,
    pub detail: String,
}

impl ProbeFail {
    fn attempt(&self, api_url: &str) -> Value {
        let status = self.status.map_or(json!("network-error"), |s| json!(s));
        if self.detail.is_empty() {
            json!({ "apiUrl": api_url, "status": status })
        } else {
            json!({ "apiUrl": api_url, "status": status, "detail": self.detail })
        }
    }
}

/// `GET <apiUrl>/1/auth`.
pub fn probe_at(ctx: &Ctx, key: &Secret, api_url: &str) -> Result<Value, ProbeFail> {
    let base = api_url.strip_suffix('/').unwrap_or(api_url);
    let network = |detail: &str| ProbeFail {
        status: None,
        detail: detail.into(),
    };
    let value = key.expose().trim_matches([' ', '\t', '\r', '\n']);
    if value
        .chars()
        .any(|c| matches!(c, '\0' | '\r' | '\n') || u32::from(c) > 0xff)
    {
        // The original's message here quotes the key.
        return Err(network("the API key is not a valid header value"));
    }
    let headers = [
        ("X-Honeycomb-Team", Secret::new(value)),
        ("User-Agent", Secret::new("marvin/0.0.1")),
    ];
    let target = format!("{base}/1/auth");
    // As `fetch` words a URL it cannot read.
    if url::Url::parse(&target).is_err() {
        return Err(network(&format!("Failed to parse URL from {target}")));
    }
    let (status, body) = ctx.http.get(&target, &headers, 6000).map_err(|e| {
        network(match e {
            HttpError::Timeout => "The operation was aborted due to timeout",
            HttpError::Failed => "fetch failed",
        })
    })?;
    // A redirect would carry the key along; `fetch` is told to fail on one.
    if (300..400).contains(&status) {
        return Err(network("fetch failed"));
    }
    if status == 401 {
        return Err(ProbeFail {
            status: Some(401),
            detail: "unauthorized".into(),
        });
    }
    if !(200..300).contains(&status) {
        return Err(ProbeFail {
            status: Some(status),
            detail: format!("upstream {status}"),
        });
    }
    serde_json::from_slice(&body).map_err(|_| network("the answer is not JSON"))
}

#[derive(Debug)]
pub struct Probe {
    /// `apiUrl`, `team`, `environment`, `apiKeyAccess` of the first cluster
    /// that accepted the key.
    pub found: Option<(String, Value)>,
    pub attempts: Vec<Value>,
    pub last: Option<ProbeFail>,
}

/// `probeHoneycombKey`: the clusters in order.
pub fn probe(ctx: &Ctx, key: &Secret, candidates: &[&str]) -> Probe {
    let mut out = Probe {
        found: None,
        attempts: Vec::new(),
        last: None,
    };
    for api_url in candidates.iter().filter(|u| is_valid_api_url(u)) {
        match probe_at(ctx, key, api_url) {
            Ok(payload) => {
                let named = |k: &str| {
                    let at = |f: &str| {
                        payload
                            .get(k)
                            .and_then(|v| v.get(f))
                            .cloned()
                            .unwrap_or(Value::Null)
                    };
                    json!({ "name": at("name"), "slug": at("slug") })
                };
                let access = payload
                    .get("api_key_access")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                out.found = Some((
                    api_url.to_string(),
                    json!({ "team": named("team"), "environment": named("environment"), "api_key_access": access }),
                ));
                return out;
            }
            Err(fail) => {
                out.attempts.push(fail.attempt(api_url));
                out.last = Some(fail);
            }
        }
    }
    out
}

/// The result as the original's `HoneycombProbeResult`.
pub fn probe_result(probe: &Probe) -> Value {
    if let Some((api_url, payload)) = &probe.found {
        return json!({
            "ok": true,
            "apiUrl": api_url,
            "team": payload["team"],
            "environment": payload["environment"],
            "apiKeyAccess": payload["api_key_access"],
        });
    }
    let all_unauthorized = probe.attempts.iter().all(|a| a["status"] == 401);
    let last = probe.last.as_ref();
    let kind = if all_unauthorized {
        "unauthorized"
    } else if last.is_some_and(|l| l.status.is_none()) {
        "network-error"
    } else {
        "upstream-error"
    };
    let mut out = Map::new();
    out.insert("ok".into(), false.into());
    out.insert("error".into(), kind.into());
    if let Some(status) = last.and_then(|l| l.status) {
        out.insert("status".into(), status.into());
    }
    if let Some(detail) = last.map(|l| &l.detail).filter(|d| !d.is_empty()) {
        out.insert("detail".into(), detail.clone().into());
    }
    out.insert("attempts".into(), probe.attempts.clone().into());
    Value::Object(out)
}

/// The success body of the test route; `None` where the original throws.
fn success(
    api_url: &str,
    payload: &Value,
    configured_environment: &str,
    source: &str,
    configured_url: Option<&str>,
) -> Option<Value> {
    if payload.is_null() {
        return None;
    }
    let at = |k: &str, f: &str| {
        payload
            .get(k)
            .and_then(|v| v.get(f))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let name = at("environment", "name");
    let matches = if !json::truthy(Some(&name)) || configured_environment.is_empty() {
        false
    } else {
        name.as_str()?.to_lowercase() == configured_environment.to_lowercase()
    };
    let mut out = Map::new();
    out.insert("ok".into(), true.into());
    out.insert("source".into(), source.into());
    out.insert("apiUrl".into(), api_url.into());
    out.insert("regionFallback".into(), configured_url.is_some().into());
    if let Some(configured) = configured_url {
        out.insert("suggestedApiUrl".into(), api_url.into());
        if !configured.is_empty() {
            out.insert("configuredApiUrl".into(), configured.into());
        }
    }
    out.insert(
        "team".into(),
        json!({ "name": at("team", "name"), "slug": at("team", "slug") }),
    );
    out.insert(
        "environment".into(),
        json!({ "name": name, "slug": at("environment", "slug"), "matchesConfigured": matches }),
    );
    out.insert(
        "apiKeyPermissions".into(),
        payload
            .get("api_key_access")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!({})),
    );
    Some(Value::Object(out))
}

/// The test route after the folder check: status and body, or `None` where the
/// original throws.
pub fn test(ctx: &Ctx, work_dir: &Path, body: &Value) -> Option<(u16, Value)> {
    let text = |k: &str| body.get(k).and_then(Value::as_str).map(js::trim);
    // The key is only ever sent to Honeycomb. Saved URLs are checked on read.
    if text("apiUrl").is_some_and(|u| !u.is_empty() && !is_valid_api_url(u)) {
        let detail = "must be https:// on a honeycomb.io host";
        return Some((400, json!({ "error": "invalid-api-url", "detail": detail })));
    }
    let (key, configured_url, configured_environment, source) = match text("apiKey")
        .filter(|k| !k.is_empty())
    {
        Some(key) => (
            Secret::new(key),
            text("apiUrl")
                .filter(|u| !u.is_empty())
                .unwrap_or(DEFAULT_API_URL)
                .to_string(),
            text("environment").unwrap_or_default().to_string(),
            "inline",
        ),
        None => {
            let Some(r) = read_config(ctx, Some(work_dir)) else {
                return Some((
                    404,
                    json!({ "error": "not-configured", "hint": "save a config first, or pass apiKey in the request body" }),
                ));
            };
            (
                r.config.api_key,
                r.config.api_url,
                r.config.environment,
                r.source,
            )
        }
    };
    let first = match probe_at(ctx, &key, &configured_url) {
        Ok(payload) => {
            return success(
                &configured_url,
                &payload,
                &configured_environment,
                source,
                None,
            )
            .map(|v| (200, v));
        }
        Err(fail) => fail,
    };
    match first.status {
        Some(401) => {
            let others: Vec<&str> = CANDIDATE_URLS
                .into_iter()
                .filter(|u| *u != configured_url)
                .collect();
            let fallback = probe(ctx, &key, &others);
            if let Some((api_url, _)) = &fallback.found {
                let payload = &fallback.found.as_ref()?.1;
                return success(
                    api_url,
                    payload,
                    &configured_environment,
                    source,
                    Some(&configured_url),
                )
                .map(|v| (200, v));
            }
            let mut attempts = vec![json!({ "apiUrl": configured_url, "status": 401 })];
            attempts.extend(fallback.attempts);
            Some((
                401,
                json!({
                    "ok": false,
                    "error": "unauthorized",
                    "hint": "the API key was rejected by every Honeycomb cluster we tried — rotate it, or check you copied the whole key",
                    "attempts": attempts,
                }),
            ))
        }
        None => Some((
            502,
            json!({
                "ok": false,
                "error": "network-error",
                "hint": "couldn't reach Honeycomb — check connectivity",
                "detail": first.detail,
            }),
        )),
        Some(status) => Some((
            502,
            json!({
                "ok": false,
                "error": "upstream-error",
                "status": status,
                "hint": "Honeycomb's /1/auth endpoint returned a non-2xx",
                "detail": first.detail,
            }),
        )),
    }
}
