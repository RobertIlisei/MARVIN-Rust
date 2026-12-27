//! The port's side of the unit run in `difftest/units.py`: one request per
//! input line, one answer per output line, marked with `\x01`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use marvin_settings::auth::Secret;
use marvin_settings::*;
use serde_json::{Map, Value, json};

struct Stubs(Mutex<Map<String, Value>>);

impl Http for Stubs {
    fn get(
        &self,
        url: &str,
        _: &[(&'static str, Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        let map = self.0.lock().map_err(|_| HttpError::Failed)?;
        let hit = map.iter().find(|(part, _)| url.contains(part.as_str()));
        let pair = hit
            .and_then(|(_, v)| v.as_array())
            .ok_or(HttpError::Failed)?;
        let status = pair.first().and_then(Value::as_u64).unwrap_or(0) as u16;
        let body = pair.get(1).and_then(Value::as_str).unwrap_or_default();
        Ok((status, body.as_bytes().to_vec()))
    }
}

struct NoKeychain;

impl Keychain for NoKeychain {
    fn read(&self) -> Option<Secret> {
        Some(Secret::new(
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-fake-token-000000000000"}}"#,
        ))
    }
}

fn text<'a>(q: &'a Value, key: &str) -> &'a str {
    q.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn pairs(v: Option<&Value>) -> Vec<(String, String)> {
    v.and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect()
}

fn ok(value: impl Into<Value>) -> Value {
    json!({ "ok": value.into() })
}

fn thrown() -> Value {
    json!({ "thrown": true })
}

fn attempt<T: Into<Value>, E>(result: Result<T, E>) -> Value {
    result.map_or_else(|_| thrown(), ok)
}

fn with_stale(mut item: Value) -> Value {
    if let Some(map) = item.as_object_mut()
        && map.get("stale").is_some_and(Value::is_null)
    {
        map.shift_remove("stale");
    }
    item
}

fn run(ctx: &Ctx, q: &Value, stubs: &Stubs) -> Value {
    let wd = PathBuf::from(text(q, "wd"));
    let dir = PathBuf::from(text(q, "dir"));
    match text(q, "op") {
        "parse" => strings(q.get("texts"))
            .iter()
            .map(|t| {
                let f = frontmatter::parse(t);
                let mut out = Map::new();
                if let Some(name) = f.name {
                    out.insert("name".into(), name.into());
                }
                if let Some(description) = f.description {
                    out.insert("description".into(), description.into());
                }
                Value::Object(out)
            })
            .collect::<Vec<_>>()
            .into(),
        "index" => {
            let full = skills::build_index(ctx, &wd).map(|i| {
                let mut v = i.to_json();
                if let Some(map) = v.as_object_mut() {
                    map.insert("detectedAt".into(), "<TS>".into());
                }
                v
            });
            let active = skills::compute_active(ctx, &wd)
                .map(|(active, explicit, _)| json!({ "active": active, "explicit": explicit }));
            let overrides: Result<Value, ()> =
                Ok(skills::overrides_for(ctx, &wd, &[]).unwrap_or(Value::Null));
            json!({
                "full": attempt(full),
                "active": attempt(active),
                "block": ok(skills::active_block(ctx, &wd)),
                "overrides": attempt(overrides),
                "enabled": skills::read_enabled(&wd),
                "catalog": ok(slash::filesystem_catalog(ctx, &wd).iter().map(slash::Command::to_json).collect::<Vec<_>>()),
            })
        }
        "plugins" => json!({
            "installed": attempt(plugin_loader::list_installed(ctx, &wd)),
            "catalog": attempt(plugin_installer::catalog(ctx)),
            "chosen": plugin_loader::read_enabled(&wd),
            "off": ok(Value::Object(plugin_loader::user_plugins_off(ctx, None))),
        }),
        "load" => attempt(
            plugin_loader::load_enabled(ctx, text(q, "wd"), &mut HashSet::new()).map(|l| {
                json!({
                    "plugins": l.plugins.iter().map(|p| show(p)).collect::<Vec<_>>(),
                    "mcp": l.mcp_servers,
                    "loaded": l.loaded,
                    "skipped": l.skipped.iter().map(|s| s.0.clone()).collect::<Vec<_>>(),
                })
            }),
        ),
        "commands" => {
            let null = Value::Null;
            let captured = slash::normalise(q.get("raw").unwrap_or(&null));
            let files = slash::normalise(q.get("files").unwrap_or(&null));
            let all = slash::merge(&captured, &files);
            let limit = q.get("limit").and_then(Value::as_u64).unwrap_or(60) as usize;
            let queries = strings(q.get("queries"));
            let list = |c: &[slash::Command]| -> Vec<Value> {
                c.iter().map(slash::Command::to_json).collect()
            };
            json!({
                "captured": list(&captured),
                "all": list(&all),
                "hits": queries.iter().map(|x| list(&slash::filter(&all, x, limit))).collect::<Vec<_>>(),
                "expand": queries.iter().map(|x| slash::expand_native(x)).collect::<Vec<_>>(),
            })
        }
        "profiles" => {
            let config = profiles::read_project(&wd);
            let run: HashSet<String> = strings(q.get("run")).into_iter().collect();
            let evidence = profiles::Evidence {
                run: run.clone(),
                run_at: pairs(q.get("runAt")).into_iter().collect::<HashMap<_, _>>(),
                edited_at: pairs(q.get("editedAt")),
            };
            let files = strings(q.get("files"));
            let close = text(q, "stage") == "close";
            let items = profiles::evaluate(&config, close, &files, &evidence);
            let rows: Vec<Value> = items.iter().map(|i| with_stale(i.to_json())).collect();
            let first: Vec<Vec<Value>> = files
                .iter()
                .map(|f| {
                    profiles::evaluate_first(&config, f, &run)
                        .iter()
                        .map(|i| {
                            let v = i.to_json();
                            json!([v["skill"], v["profile"], v["state"]])
                        })
                        .collect()
                })
                .collect();
            let described: Vec<String> = items.iter().map(profiles::describe).collect();
            let (strict, optional) = brief::read_project_strict(&wd);
            let config = json!({
                "profiles": config.profiles.iter().map(|p| json!({
                    "name": p.name, "paths": p.paths, "first": p.first,
                    "beforeCommit": p.before_commit, "afterLastEdit": p.after_last_edit,
                })).collect::<Vec<_>>(),
                "close": config.close,
            });
            json!({
                "config": config,
                "rows": rows,
                "first": first,
                "described": described,
                "start": brief::read_project_first(&wd),
                "strict": { "strict": strict, "optional": optional },
            })
        }
        "honeycomb" => {
            let read = honeycomb::read_config(ctx, Some(&wd)).map(|r| {
                let mut config = Map::new();
                config.insert(
                    "apiKey".into(),
                    honeycomb::redact_api_key(r.config.api_key.expose()).into(),
                );
                config.insert("environment".into(), r.config.environment.clone().into());
                if let Some(d) = &r.config.dataset {
                    config.insert("dataset".into(), d.clone().into());
                }
                config.insert("apiUrl".into(), r.config.api_url.clone().into());
                let path = r.path.as_deref().map(show);
                json!({ "source": r.source, "path": path, "config": config })
            });
            let (env, status) = honeycomb::telemetry_env(ctx, Some(&wd), ctx.env);
            let env: Map<String, Value> = env
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.expose().into()))
                .collect();
            let mut out = json!({
                "read": ok(read),
                "status": ok(honeycomb::config_status(ctx, Some(&wd))),
                "telemetry": ok(json!({ "env": env, "status": status })),
            });
            if let Some(w) = q.get("write") {
                let written = honeycomb::write_config(&honeycomb::WriteInput {
                    work_dir: &wd,
                    api_key: text(w, "apiKey"),
                    environment: text(w, "environment"),
                    dataset: w.get("dataset").and_then(Value::as_str),
                    api_url: w.get("apiUrl").and_then(Value::as_str),
                });
                out["write"] = ok(match written {
                    Ok(path) => json!({ "ok": true, "path": show(&path) }),
                    Err(e) => {
                        let mut r = json!({ "ok": false, "error": e.error });
                        if let Some(d) = e.detail {
                            r["detail"] = d.into();
                        }
                        r
                    }
                });
            }
            if q.get("remove").is_some_and(|v| v == true) {
                out["removed"] = ok(json!({ "removed": honeycomb::delete_config(&wd) }));
            }
            if let Some(key) = q.get("probe").and_then(Value::as_str) {
                let found = honeycomb::probe(ctx, &Secret::new(key), &honeycomb::CANDIDATE_URLS);
                out["probe"] = ok(honeycomb::probe_result(&found));
            }
            out
        }
        "auth" => {
            let overlay = pairs(q.get("overlay"));
            let proxy = Secret::new("P");
            let child =
                auth::subprocess_env(ctx, &overlay, ("X_UNUSED", "1"), &proxy).map(|changes| {
                    let mut env: HashMap<String, String> = ctx.env.clone();
                    for (k, v) in changes {
                        match v {
                            Some(v) => env.insert(k, v),
                            None => env.remove(&k),
                        };
                    }
                    let mut names: Vec<String> = [
                        "ANTHROPIC_API_KEY",
                        "ANTHROPIC_AUTH_TOKEN",
                        "ANTHROPIC_BASE_URL",
                        "ANTHROPIC_CUSTOM_HEADERS",
                        "CLAUDE_CODE_OAUTH_TOKEN",
                    ]
                    .map(String::from)
                    .into_iter()
                    .chain(overlay.iter().map(|(k, _)| k.clone()))
                    .collect();
                    names.sort();
                    let out: Map<String, Value> = names
                        .into_iter()
                        .map(|n| {
                            let v = env
                                .get(&n)
                                .map(|v| v.replace("X-Marvin-Proxy: P", "X-Marvin-Proxy: <P>"));
                            (n, v.into())
                        })
                        .collect();
                    Value::Object(out)
                });
            // The marker the caller passes in is read through `getMarvinDataDir`,
            // which closes the folder to other users.
            {
                use std::os::unix::fs::PermissionsExt;
                let closed = std::fs::Permissions::from_mode(0o700);
                let _ = std::fs::set_permissions(ctx.data_dir, closed);
            }
            json!({
                "auth": ok(auth::anthropic_auth(ctx).to_json()),
                "status": ok(auth::config_status(ctx)),
                "child": attempt(child),
            })
        }
        "models" => {
            let mut list = models::list_models(ctx);
            list.fetched_at = "<TS>".into();
            // Each side words an unreadable answer its own way.
            if list.error.as_deref() == Some("the models response is not JSON") {
                list.error = Some("the answer is not JSON".into());
            }
            // The original's cache is cleared before the listing, which does
            // not fill it; what follows does.
            let ids = strings(q.get("ids"));
            let default = models::resolve_default_model(ctx);
            let live = models::default_model_is_live(ctx);
            let ensure: Vec<String> = ids
                .iter()
                .map(|id| {
                    models::ensure_provider_model_id(id, &list.models, models::active_provider(ctx))
                })
                .collect();
            let cached = models::list_models_cached(ctx);
            let windows: Vec<Value> = ids
                .iter()
                .map(|id| {
                    number(models::context_window_for(
                        &models::list_models_cached(ctx),
                        id,
                    ))
                })
                .collect();
            let costs: Vec<Value> = ids
                .iter()
                .map(|id| {
                    models::calculate_estimated_cost(
                        &models::list_models_cached(ctx),
                        id,
                        &q["usage"],
                    )
                    .map_or(Value::Null, number)
                })
                .collect();
            let tiers = ["opus", "sonnet", "haiku", "other"];
            let latest: Vec<Option<String>> = tiers
                .iter()
                .map(|t| models::latest_for_tier(ctx, &cached, t))
                .collect();
            let fallback: Vec<Option<String>> = tiers
                .iter()
                .map(|t| models::fallback_newest_of_tier(ctx, t))
                .collect();
            json!({
                "list": list.to_json(),
                "default": ok(default),
                "live": ok(live),
                "ids": ids.iter().map(|id| models::is_bare_anthropic_id(id)).collect::<Vec<_>>(),
                "ensure": ok(ensure),
                "window": ok(windows),
                "cost": ok(costs),
                "latest": ok(latest),
                "fallback": ok(fallback),
                "roles": ok(roles::describe(ctx)),
                "efforts": ok(Value::Object(roles::read_efforts(ctx))),
            })
        }
        "url" => strings(q.get("raws"))
            .iter()
            .map(|raw| {
                let parsed = skill_installer::parse_git_url(raw).map(|u| {
                    let mut out = json!({ "cloneUrl": u.clone_url });
                    if let Some(b) = u.branch {
                        out["branch"] = b.into();
                    }
                    if let Some(s) = u.subpath {
                        out["subpath"] = s.into();
                    }
                    out
                });
                json!([parsed, plugin_installer::derive_market_name(raw)])
            })
            .collect::<Vec<_>>()
            .into(),
        "discover" => {
            let skills: Vec<Value> = skill_installer::discover(&dir)
                .into_iter()
                .map(|s| json!({ "name": s.name, "description": s.description, "dir": show(&s.dir) }))
                .collect();
            let market = skill_installer::read_marketplace(&dir)
                .map(|(name, plugins)| json!({ "name": name, "plugins": plugins }));
            ok(json!({ "skills": skills, "market": market }))
        }
        "hash" => attempt(provenance::hash_tree(&dir)),
        "copy" => {
            let (src, dest) = (Path::new(text(q, "src")), Path::new(text(q, "dest")));
            let done = if q.get("filtered").is_some_and(|v| v == true) {
                copy::cp_filtered(src, dest, &["hooks", ".git"])
            } else {
                copy::cp_sync(src, dest)
            };
            attempt(done.map(|()| true))
        }
        other => {
            let _ = stubs;
            json!({ "unknown": other })
        }
    }
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

fn main() {
    let base: HashMap<String, String> = std::env::vars().collect();
    let home = PathBuf::from(&base["HOME"]);
    let data = PathBuf::from(&base["MARVIN_DATA_DIR"]);
    let cwd = std::env::current_dir().unwrap_or_default();
    let keychain = NoKeychain;
    let token_cache = Cache::default();
    let out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(q) = serde_json::from_str::<Value>(&line) else {
            let _ = writeln!(
                out.lock(),
                "\x01{}",
                json!({ "crash": "unreadable request" })
            );
            continue;
        };
        let mut env = base.clone();
        env.extend(pairs(q.get("env")));
        let stubs = Stubs(Mutex::new(
            q.get("stubs")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        ));
        // The original clears its model cache before a `models` request.
        let fresh = Cache::default();
        let ctx = Ctx {
            data_dir: &data,
            home: &home,
            cwd: &cwd,
            env: &env,
            macos: cfg!(target_os = "macos"),
            keychain: &keychain,
            http: &stubs,
            cache: if text(&q, "op") == "models" {
                &fresh
            } else {
                &token_cache
            },
        };
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&ctx, &q, &stubs)));
        let reply = match caught {
            Ok(value) => json!({ "value": value }),
            Err(_) => json!({ "crash": "panic" }),
        };
        let mut out = out.lock();
        let _ = writeln!(out, "\x01{reply}");
        let _ = out.flush();
    }
}
