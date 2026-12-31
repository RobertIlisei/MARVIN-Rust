//! The HTTP handlers, behind the application's CSRF guard. The synchronous
//! ones read and write files: run them off the async threads.
//!
//! The commit-message route is [`crate::commit::route`].

use std::path::PathBuf;
use std::sync::Arc;

use marvin_base::paths::is_safe_project_dir;
use marvin_files::ci_status::{collect_ci_status, render_ci_status};
use marvin_files::ctx::Ctx;
use marvin_files::projects::{get_project, validate_project_cwd};
use marvin_files::reply::{Reply, Step, stop};
use marvin_files::routes::{Query, body_of, json_body, trimmed};
use marvin_graph::Graph;
use serde_json::{Map, Value, json};

use crate::actions::{Approve, NewSkillRule, Refused, RulePatch, UNKNOWN_RULE};
use crate::model::Host;
use crate::own::{self, OwnRule};
use crate::run::RunOptions;
use crate::{Store, audit, audit_supervisor, discover, draft, project_line, text};

/// Where a rule can work (ADR-0156 rule 1).
const PLACES: [&str; 4] = ["prompt", "nudge", "deny", "file"];
const MAX_AUDIT_BODY: usize = 8 * 1024;
const NO_TOKEN: &str = "a supervisor audit needs the per-boot capability token (ADR-0127 §5)";

pub(crate) fn answer(step: Step<Reply>) -> Reply {
    step.unwrap_or_else(|reply| *reply)
}

pub(crate) fn failed(e: impl std::fmt::Display) -> Box<Reply> {
    Box::new(Reply::json(500, &json!({ "error": e.to_string() })))
}

/// A registered project's id, from the body or the query.
pub(crate) fn project_id(store: &Store, body: &Value, query: Option<&str>) -> Step<String> {
    let query = Query::of(query);
    let raw = body["projectId"].as_str().or(query.get("projectId"));
    let id = marvin_base::js::trim(raw.unwrap_or_default()).to_string();
    let known = !id.is_empty()
        && get_project(&store.data, &Value::from(id.as_str()))
            .map_err(Box::<Reply>::from)?
            .is_some();
    if known {
        Ok(id)
    } else {
        stop(Reply::error(400, marvin_base::projects::UNKNOWN_PROJECT))
    }
}

pub(crate) fn view(store: &Store, project: &str) -> Step<Value> {
    store.view(project).map_err(failed)
}

/// `GET /api/practice`
pub fn get_practice(store: &Store, query: Option<&str>) -> Reply {
    answer((|| {
        let id = project_id(store, &Value::Null, query)?;
        Ok(Reply::ok(&view(store, &id)?).header("cache-control", "no-store"))
    })())
}

/// `POST /api/practice`: the loop's own settings.
pub fn post_practice(store: &Store, body: &[u8]) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let asked = &body["config"];
        if !asked.is_object() && !asked.is_array() {
            return Ok(Reply::ok(&json!({ "config": store.config() })));
        }
        let mut allowed = Map::new();
        if asked["enabled"].is_boolean() {
            allowed.insert("enabled".into(), asked["enabled"].clone());
        }
        for key in ["hour", "verifyWindow", "windowDays"] {
            if let Some(n) = asked[key].as_f64() {
                let n = if key == "hour" { n } else { n.max(1.0) };
                allowed.insert(key.into(), crate::num(n));
            }
        }
        for key in ["weights", "thresholds", "costScale"] {
            if marvin_base::json::truthy(asked.get(key)) {
                allowed.insert(key.into(), asked[key].clone());
            }
        }
        let config = store.write_config(&allowed.into()).map_err(failed)?;
        Ok(Reply::ok(&json!({ "config": config })))
    })())
}

fn refused(status: u16, refusal: Refused) -> Box<Reply> {
    match refusal {
        Refused::No(why) => Box::new(Reply::json(status, &json!({ "ok": false, "error": why }))),
        Refused::Io(e) => failed(e),
    }
}

/// `POST /api/practice/findings`
pub fn post_findings(store: &Store, query: Option<&str>, body: &[u8]) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let action = text(&body, "action");
        if action == "reset" {
            store.reset_ledger(&project).map_err(failed)?;
            return Ok(Reply::ok(
                &json!({ "ok": true, "view": view(store, &project)? }),
            ));
        }
        let Some(id) = trimmed(body.get("id"))?.filter(|i| !i.is_empty()) else {
            return stop(Reply::error(400, "id is required"));
        };
        let reason = || trimmed(body.get("reason")).map(Option::unwrap_or_default);
        let mut out = json!({ "ok": true });
        match action {
            "approve" => {
                let options = Approve {
                    tier: body["tier"].as_str().filter(|t| PLACES.contains(t)),
                    message: body["message"].as_str(),
                    global: body["global"] == true,
                    rule_text: body.get("ruleText"),
                };
                out["rule"] = store
                    .approve(&project, &id, &options)
                    .map_err(|e| refused(409, e))?;
            }
            "undismiss" => match store.undismiss(&project, &id) {
                Ok(still_retired) => {
                    out["view"] = view(store, &project)?;
                    if still_retired {
                        out["ruleStillRetired"] = true.into();
                    }
                    return Ok(Reply::ok(&out));
                }
                Err(Refused::No(why)) => return stop(Reply::error(409, &why)),
                Err(Refused::Io(e)) => return Err(failed(e)),
            },
            "dismiss" => store
                .dismiss(&project, &id, &reason()?)
                .map_err(|e| refused(404, e))?,
            "fixed" => store
                .mark_fixed(&project, &id, &reason()?)
                .map_err(|e| refused(404, e))?,
            "escalate" => {
                out["rule"] = store.escalate(&project, &id).map_err(|e| refused(409, e))?;
            }
            _ => {
                return stop(Reply::error(
                    400,
                    "action must be approve | dismiss | undismiss | escalate | fixed | reset",
                ));
            }
        }
        out["view"] = view(store, &project)?;
        Ok(Reply::ok(&out))
    })())
}

/// `POST /api/practice/rules`
pub fn post_rules(store: &Store, query: Option<&str>, body: &[u8]) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let done = |rule: Value| -> Step<Reply> {
            Ok(Reply::ok(
                &json!({ "ok": true, "rule": rule, "view": view(store, &project)? }),
            ))
        };
        let adopt = marvin_base::js::trim(text(&body, "adopt"));
        if !adopt.is_empty() {
            return done(store.adopt(&project, adopt).map_err(|e| refused(409, e))?);
        }
        if body["own"].is_object() {
            let rule = store.create_own_rule(&project, &own_rule(&body["own"]));
            return done(rule.map_err(|e| refused(400, e))?);
        }
        let create = &body["create"];
        if create.is_object() || create.is_array() {
            let string = |k: &str| create[k].as_str().map(str::to_string);
            let spec = NewSkillRule {
                skills: create["skills"].as_array().cloned().unwrap_or_default(),
                paths: Some(&create["paths"]).filter(|p| p.is_array()).cloned(),
                tier: string("tier"),
                title: string("title"),
                message: string("message"),
                global: create["global"] == true,
            };
            return done(
                store
                    .create_skill_rule(&project, &spec)
                    .map_err(|e| refused(400, e))?,
            );
        }
        let Some(id) = trimmed(body.get("id"))?.filter(|i| !i.is_empty()) else {
            return stop(Reply::error(400, "id is required"));
        };
        let patch = RulePatch {
            tier: body["tier"].as_str().filter(|t| PLACES.contains(t)),
            status: body["status"]
                .as_str()
                .filter(|s| ["active", "retired"].contains(s)),
            message: body["message"].as_str(),
            global: body["global"].as_bool(),
            brake: body["brake"]
                .as_str()
                .filter(|b| ["always", "twice"].contains(b)),
        };
        let warning = crate::choice::row_warning(store, &id, &patch);
        if let Some(warning) = warning.filter(|_| body["confirm"] != true) {
            return Ok(crate::choice::asks(warning));
        }
        done(store.update_rule(&id, &patch).map_err(|e| match &e {
            Refused::No(why) if why.as_str() != UNKNOWN_RULE => refused(409, e),
            _ => refused(404, e),
        })?)
    })())
}

fn own_rule(form: &Value) -> OwnRule {
    let string = |k: &str| form[k].as_str().map(str::to_string);
    OwnRule {
        text: string("text").unwrap_or_default(),
        title: string("title"),
        when: form["when"].clone(),
        check: form["check"].clone(),
        tier: string("tier"),
        brake: string("brake"),
        global: form["global"] == true,
    }
}

/// `POST /api/practice/try`: what a rule would have done. `go_on` turns false
/// when nobody waits for the answer any more.
pub fn post_try(
    store: &Store,
    query: Option<&str>,
    body: &[u8],
    go_on: &dyn Fn() -> bool,
) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let rule = if body["own"].is_object() {
            own::build(&own_rule(&body["own"])).map_err(|e| refused(400, Refused::No(e)))?
        } else {
            let id = trimmed(body.get("id"))?.unwrap_or_default();
            match store.rule_of_finding(&project, &id) {
                Some(rule) => rule,
                None => return stop(Reply::error(404, "no rule to try for that finding")),
            }
        };
        let out = store
            .try_rule(&project, &rule, marvin_base::js::now_ms(), go_on)
            .map_err(failed)?;
        Ok(Reply::ok(&out))
    })())
}

/// `POST /api/practice/project-line`: how the project's rules file would look
/// with a line, or without it. Nothing is written here.
pub fn post_line(store: &Store, query: Option<&str>, body: &[u8]) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let Some(dir) = draft::work_dir(store, &project) else {
            return stop(Reply::error(404, "the project has no folder"));
        };
        let file = body["file"].as_str();
        match project_line::preview(&dir, text(&body, "text"), file, body["remove"] == true) {
            Ok(shown) => Ok(Reply::ok(&shown)),
            Err(why) => stop(Reply::error(400, &why)),
        }
    })())
}

/// `POST /api/practice/fit`
pub fn post_fit(store: &Store, body: &[u8]) -> Reply {
    answer((|| {
        let body = json_body(body).unwrap_or_default();
        let projects: Vec<String> = body["projectIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_string))
            .collect();
        let fit = store.fit(&projects);
        if body["apply"] == true {
            let config = store.apply_fit(&fit).map_err(failed)?;
            return Ok(Reply::ok(&json!({ "fit": fit, "config": config })));
        }
        Ok(Reply::ok(&json!({ "fit": fit })))
    })())
}

/// `POST /api/practice/run`. A transcript that was not counted is named in
/// `leftOut`.
pub fn post_run(store: &Store, query: Option<&str>, body: &[u8]) -> Reply {
    answer((|| {
        let body = json_body(body).unwrap_or_default();
        let project = project_id(store, &body, query)?;
        let options = RunOptions {
            force: body["force"] == true,
            trigger: Some(if marvin_base::json::truthy(body.get("force")) {
                "backtest"
            } else {
                "manual"
            }),
            ..RunOptions::default()
        };
        let report = store.run(&project, &options).map_err(failed)?;
        let mut out = json!({ "run": report.record, "view": view(store, &project)? });
        if !report.left_out.is_empty() {
            out["leftOut"] = report
                .left_out
                .iter()
                .map(|(session, why)| json!({ "sessionId": session, "reason": why }))
                .collect();
        }
        Ok(Reply::ok(&out))
    })())
}

/// `POST /api/practice/draft`
pub async fn post_draft(store: &Store, host: &Host<'_>, query: Option<&str>, body: &[u8]) -> Reply {
    let asked = (|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let Some(id) = trimmed(body.get("id"))?.filter(|i| !i.is_empty()) else {
            return stop(Reply::error(400, "id is required"));
        };
        Ok((project, id))
    })();
    let (project, id) = match asked {
        Ok(a) => a,
        Err(reply) => return *reply,
    };
    let out = draft::draft(store, host, &project, &id, None).await;
    if out["ok"] != true {
        return Reply::json(422, &json!({ "ok": false, "error": out["error"] }));
    }
    Reply::ok(&json!({
        "ok": true, "message": out["message"], "rationale": out["rationale"],
        "costUsd": out["costUsd"],
    }))
}

/// `POST /api/skills/discover`
pub async fn post_discover(host: &Host<'_>, files: &Ctx, body: &[u8]) -> Reply {
    let asked: Step<(String, Option<String>)> = (|| {
        let body = body_of(body, "Invalid JSON body")?;
        let dir = project_dir(files, body["workDir"].as_str())?;
        Ok((dir, body["model"].as_str().map(str::to_string)))
    })();
    let (dir, model) = match asked {
        Ok(a) => a,
        Err(reply) => return *reply,
    };
    match discover::discover(host, &dir, model.as_deref()).await {
        Ok(payload) => Reply::ok(&payload),
        Err(e) => Reply::error(500, &format!("discovery failed: {e}")),
    }
}

fn project_dir(files: &Ctx, raw: Option<&str>) -> Step<String> {
    match validate_project_cwd(files, raw) {
        Err(why) => Err(why.into()),
        Ok(Err((status, why))) => stop(Reply::error(status, why)),
        Ok(Ok(dir)) => Ok(dir),
    }
}

/// `GET /api/audit`: the reports of a project's sessions or, for whoever holds
/// the `token`, the last check of the supervisor. `folder` is where that is
/// kept for a project.
pub fn get_audit(
    files: &Ctx,
    query: Option<&str>,
    folder: impl Fn(&str) -> PathBuf,
    token: bool,
) -> Reply {
    answer((|| {
        let query = Query::of(query);
        let param = |k: &str| {
            query
                .get(k)
                .map(marvin_base::js::trim)
                .filter(|v| !v.is_empty())
        };
        if param("target") == Some("supervisor") {
            if !token {
                return Err(Box::new(Reply::error(403, NO_TOKEN)));
            }
            let project = param("projectId").filter(|p| is_safe_project_dir(p));
            let Some(project) = project else {
                return Err(Box::new(Reply::error(400, "invalid projectId")));
            };
            let last = audit_supervisor::last(&folder(project));
            return Ok(Reply::ok(&json!({ "last": last })));
        }
        let dir = project_dir(files, query.get("workDir").map(marvin_base::js::trim))?;
        if let Some(path) = param("path") {
            return Ok(match audit::read_report(&dir, path) {
                None => Reply::error(404, "report not found"),
                Some(report) => Reply::ok(&json!({ "report": report, "path": path })),
            });
        }
        let reports = audit::list_reports(&dir, param("sessionId"));
        Ok(Reply::ok(&json!({ "reports": reports })))
    })())
}

/// What the application holds that an audit reads.
pub struct Surroundings<'a> {
    pub files: &'a Ctx,
    pub graph: &'a Arc<Graph>,
    /// The session's changed files, from its checkpoints.
    pub changed: &'a (dyn Fn(&str, &str) -> Vec<Value> + Send + Sync),
    /// The supervisor's ledger (oldest first), inbox and folder of a project.
    #[allow(clippy::type_complexity)]
    pub supervisor: &'a (dyn Fn(&str) -> (Vec<Value>, Vec<Value>, PathBuf) + Send + Sync),
    /// Whether the request carried the per-boot capability token.
    pub token: bool,
}

fn iso_date(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    static SHAPE: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}(T[0-9:.]+Z?)?$").ok()
    });
    SHAPE.as_ref().is_some_and(|r| r.is_match(s))
}

fn result(out: Value) -> Reply {
    if out["ok"] == true {
        Reply::ok(&out)
    } else {
        Reply::json(400, &json!({ "error": out["error"] }))
    }
}

/// `POST /api/audit`: a session's audit, or the supervisor's.
pub async fn post_audit(
    store: &Store,
    host: &Host<'_>,
    around: &Surroundings<'_>,
    body: &[u8],
) -> Reply {
    if body.len() > MAX_AUDIT_BODY {
        return Reply::error(413, "body too large");
    }
    let body = match body_of(body, "invalid JSON body") {
        Ok(b) => b,
        Err(reply) => return *reply,
    };
    let graph = |cwd: &str| {
        marvin_graph::mcp::graph_server(Arc::clone(around.graph), cwd.into(), cwd.into())
    };
    let model = Some(marvin_base::js::trim(text(&body, "model"))).filter(|m| !m.is_empty());
    let id = |k: &str| marvin_base::js::trim(text(&body, k)).to_string();
    let project = id("projectId");

    if body["target"] == "supervisor" {
        if !around.token {
            return Reply::error(403, NO_TOKEN);
        }
        if !is_safe_project_dir(&project) {
            return Reply::error(400, "invalid projectId");
        }
        let work_dir = match get_project(&store.data, &Value::from(project.as_str())) {
            Err(why) => return *Box::<Reply>::from(why),
            Ok(None) => return Reply::error(404, marvin_base::projects::UNKNOWN_PROJECT),
            Ok(Some(p)) => text(&p, "workDir").to_string(),
        };
        for key in ["since", "until"] {
            if body.get(key).is_some_and(|v| !iso_date(v)) {
                return Reply::error(400, &format!("{key} must be an ISO date"));
            }
        }
        let (ledger, inbox, supervisor_dir) = (around.supervisor)(&project);
        let request = audit_supervisor::Request {
            project_id: &project,
            cwd: &work_dir,
            since: body["since"].as_str(),
            until: body["until"].as_str(),
            model,
            ledger,
            inbox,
            supervisor_dir,
        };
        return result(audit_supervisor::run(store, host, &graph, request).await);
    }

    let dir = match project_dir(around.files, body["workDir"].as_str()) {
        Ok(d) => d,
        Err(reply) => return *reply,
    };
    let session = id("sessionId");
    if project.is_empty() || session.is_empty() {
        return Reply::error(400, "`projectId` and `sessionId` are required");
    }
    if !marvin_base::paths::is_safe_id(&session) || !is_safe_project_dir(&project) {
        return Reply::error(
            400,
            "nothing to audit — this session has no recorded messages yet.",
        );
    }
    let ci = render_ci_status(&collect_ci_status(around.files, &dir));
    let request = audit::Request {
        project_id: &project,
        session_id: &session,
        cwd: &dir,
        changed: (around.changed)(&project, &session),
        model,
    };
    result(audit::run(store, host, &graph, &ci, request).await)
}
