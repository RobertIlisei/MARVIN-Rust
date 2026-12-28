//! The pane's verbs and its read model (`practice.ts`). Only these create,
//! change or adopt a rule, and each is reached by the user's click alone.

use std::collections::HashSet;
use std::io;

use marvin_base::{js, json, path_glob};
use serde_json::{Map, Value, json};

use crate::run::{empty_finding, entries, has_template, object, remove};
use crate::{Store, num, number, text, texts};

const TIERS: [&str; 3] = ["prompt", "nudge", "deny"];
const RULE_SKILLS_MAX: usize = 10;
const DAY_MS: f64 = 86_400_000.0;

#[derive(Debug)]
pub enum Refused {
    /// Why the verb does not apply.
    No(String),
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Self {
        Refused::Io(e)
    }
}

fn no<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused::No(why.into()))
}

#[derive(Debug, Default, Clone)]
pub struct Approve<'a> {
    pub tier: Option<&'a str>,
    pub message: Option<&'a str>,
    pub global: bool,
}

#[derive(Debug, Default, Clone)]
pub struct NewSkillRule {
    pub skills: Vec<Value>,
    /// Globs against the commit's files; absent is every commit.
    pub paths: Option<Value>,
    pub tier: Option<String>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub global: bool,
}

#[derive(Debug, Default, Clone)]
pub struct RulePatch<'a> {
    pub tier: Option<&'a str>,
    pub status: Option<&'a str>,
    pub message: Option<&'a str>,
    pub global: Option<bool>,
}

fn base36(mut n: u128) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    out.reverse();
    String::from_utf8_lossy(&out).into_owned()
}

fn new_rule_id() -> String {
    use std::hash::{BuildHasher as _, RandomState};
    let random = base36(u128::from(RandomState::new().hash_one(js::now_ms())));
    format!(
        "rule-{}-{}",
        base36(js::now_ms().max(0) as u128),
        random.chars().take(5).collect::<String>()
    )
}

fn metrics() -> Value {
    json!({ "fired": 0, "lastFiredAt": null, "bypasses": 0 })
}

/// `message.trim() || fallback`, clamped.
fn words(given: Option<&str>, fallback: &str, max: usize) -> String {
    let given = given.map(js::trim).filter(|m| !m.is_empty());
    js::slice_to(given.unwrap_or(fallback), max)
}

/// The finding's share of the sessions still in the window, right now.
fn baseline(store: &Store, ledger: &Value, f: &Value, now_ms: i64) -> Value {
    let cutoff = now_ms as f64 - number(store.config().get("windowDays")) * DAY_MS;
    let inside = |m: f64| m >= cutoff && m <= now_ms as f64;
    let sessions = ledger["watermarks"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, w)| inside(number(w.get("mtime"))))
        .count();
    let hits = entries(f)
        .filter(|e| inside(number(e.get("mtime"))))
        .count();
    let rate = if sessions > 0 {
        hits as f64 / sessions as f64
    } else {
        0.0
    };
    json!({ "at": js::iso(now_ms), "hits": hits, "sessions": sessions, "rate": num(rate) })
}

/// Starts the verification clock of a finding.
fn accept(f: &mut Value, rule_id: &Value, now: &str) {
    f["state"] = "active".into();
    f["ruleId"] = rule_id.clone();
    f["acceptedAt"] = now.into();
    f["sessionsAfter"] = 0.into();
    f["recurrenceAfter"] = 0.into();
}

impl Store {
    fn ledger_verb<T>(
        &self,
        project_id: &str,
        verb: impl FnOnce(&mut Value) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        self.update_ledger(project_id, |ledger| {
            let answer = verb(ledger);
            let changed = answer.is_ok();
            (answer, changed)
        })?
    }

    pub fn approve(
        &self,
        project_id: &str,
        finding_id: &str,
        options: &Approve,
    ) -> Result<Value, Refused> {
        self.ledger_verb(project_id, |ledger| {
            let Some(f) = ledger["findings"].get(finding_id).filter(|f| f.is_object()) else {
                return no(format!("unknown finding {finding_id}"));
            };
            let kind = text(f, "kind");
            let template = &texts::get().templates[kind];
            if !template.is_object() {
                return no(format!("{kind} is report-only — no rule template"));
            }
            if matches!(text(f, "state"), "active" | "confirmed") {
                return no("already has an active rule");
            }
            let now = js::now_iso();
            let mut message = words(options.message, text(template, "message"), 1200);
            if let Some(rest) = finding_id.strip_prefix("hook.deny.repeated:") {
                let gate = rest.split(':').next().unwrap_or_default();
                message = message.replacen("One of MARVIN's gates", &format!("The {gate} gate"), 1);
            }
            let rule = json!({
                "id": new_rule_id(),
                "fingerprint": finding_id,
                "title": template["title"],
                "tier": options.tier.map_or_else(|| template["tier"].clone(), Value::from),
                "trigger": template["trigger"],
                "message": message,
                "status": "active",
                "scope": { "projectId": if options.global { Value::Null } else { project_id.into() } },
                "provenance": {
                    "findingId": finding_id,
                    "distinctSessions": f["distinctSessions"],
                    "costTotal": f["costTotal"],
                    "value": f["value"],
                },
                "metrics": metrics(),
                "createdAt": now,
                "acceptedAt": now,
                "updatedAt": now,
            });
            self.rules.update(|rules| {
                rules.push(rule.clone());
                ((), true)
            })?;
            let base = baseline(self, ledger, f, js::date_parse(&now).unwrap_or_default());
            let f = &mut ledger["findings"][finding_id];
            accept(f, &rule["id"], &now);
            f["baseline"] = base;
            // The rule's clock replaces the fix's.
            remove(f, &["rateAfter", "fixedAt", "fixNote"]);
            Ok(rule)
        })
    }

    /// ADR-0138: a rule that asks for a skill on a commit. The trigger is built
    /// here, never taken from the caller.
    pub fn create_skill_rule(
        &self,
        project_id: &str,
        spec: &NewSkillRule,
    ) -> Result<Value, Refused> {
        let mut skills: Vec<String> = Vec::new();
        for s in spec.skills.iter().filter_map(Value::as_str).map(js::trim) {
            if marvin_settings::brief::is_skill_name(s) && !skills.iter().any(|k| k == s) {
                skills.push(s.to_string());
            }
        }
        skills.truncate(RULE_SKILLS_MAX);
        if skills.is_empty() {
            return no("name at least one skill");
        }
        let paths = spec
            .paths
            .as_ref()
            .map_or_else(Vec::new, path_glob::sanitize_globs);
        let asked = spec.paths.as_ref().and_then(Value::as_array);
        if asked.is_some_and(|a| !a.is_empty()) && paths.is_empty() {
            return no("no usable path pattern");
        }
        let tier = if spec.tier.as_deref() == Some("nudge") {
            "nudge"
        } else {
            "deny"
        };
        let at = if paths.is_empty() {
            String::new()
        } else {
            format!(" touching {}", paths.join(", "))
        };
        let quoted: Vec<String> = skills.iter().map(|s| format!("`{s}`")).collect();
        let calls: Vec<String> = skills
            .iter()
            .map(|s| format!("`Skill {{ skill: \"{s}\" }}`"))
            .collect();
        let mut trigger = json!({
            "tool": "^Bash$",
            "field": "command",
            "pattern": "\\bgit\\b[^|;&\\n]*\\bcommit\\b",
        });
        if !paths.is_empty() {
            trigger["paths"] = paths.into();
        }
        trigger["requireSkillThisSession"] = skills.clone().into();
        let title = words(
            spec.title.as_deref(),
            &format!("Run {} before a commit{at}", skills.join(" or ")),
            200,
        );
        let message = words(
            spec.message.as_deref(),
            &format!(
                "practice rule: this commit{at} needs {}, and it has not run this session. Run {} first, act on what it says, then commit.",
                quoted.join(" or "),
                calls.join(" or ")
            ),
            1200,
        );
        let now = js::now_iso();
        let rule = json!({
            "id": new_rule_id(),
            "fingerprint": js::slice_to(&format!("manual:skill:{}", skills.join("+")), 120),
            "title": title,
            "tier": tier,
            "trigger": trigger,
            "message": message,
            "status": "active",
            "scope": { "projectId": if spec.global { Value::Null } else { project_id.into() } },
            "provenance": { "findingId": "manual", "distinctSessions": 0, "costTotal": 0, "value": 0 },
            "metrics": metrics(),
            "createdAt": now,
            "acceptedAt": now,
            "updatedAt": now,
        });
        self.rules.update(|rules| {
            rules.push(rule.clone());
            ((), true)
        })?;
        Ok(rule)
    }

    /// "I changed MARVIN's code for this": verified like a rule, without one.
    pub fn mark_fixed(
        &self,
        project_id: &str,
        finding_id: &str,
        note: &str,
    ) -> Result<(), Refused> {
        self.ledger_verb(project_id, |ledger| {
            let now = js::now_iso();
            let Some(f) = ledger["findings"]
                .get(finding_id)
                .filter(|f| f.is_object() && text(f, "polarity") != "success")
            else {
                return no("unknown or success finding");
            };
            let base = baseline(self, ledger, f, js::date_parse(&now).unwrap_or_default());
            let f = &mut ledger["findings"][finding_id];
            f["state"] = "fixed".into();
            f["fixedAt"] = now.into();
            f["fixNote"] = js::slice_to(js::trim(note), 300).into();
            f["sessionsAfter"] = 0.into();
            f["recurrenceAfter"] = 0.into();
            f["baseline"] = base;
            remove(
                f,
                &[
                    "rateAfter",
                    "dismissedAt",
                    "dismissReason",
                    "dismissedAtSessions",
                ],
            );
            Ok(())
        })
    }

    /// The same transition recurrence makes, asked for by the user. `true` when
    /// the dismissal had retired a rule, which stays retired.
    pub fn undismiss(&self, project_id: &str, finding_id: &str) -> Result<bool, Refused> {
        self.ledger_verb(project_id, |ledger| {
            let Some(f) = ledger["findings"]
                .get_mut(finding_id)
                .filter(|f| f.is_object())
            else {
                return no("no such finding");
            };
            if text(f, "state") != "dismissed" {
                return no(format!(
                    "{finding_id} is {}, not dismissed",
                    text(f, "state")
                ));
            }
            let had_rule = !text(f, "dismissReason").is_empty() && f.get("ruleId").is_none();
            f["state"] = "observed".into();
            remove(f, &["dismissedAt", "dismissReason", "dismissedAtSessions"]);
            Ok(had_rule)
        })
    }

    pub fn dismiss(&self, project_id: &str, finding_id: &str, reason: &str) -> Result<(), Refused> {
        self.ledger_verb(project_id, |ledger| {
            let Some(f) = ledger["findings"]
                .get_mut(finding_id)
                .filter(|f| f.is_object())
            else {
                return no("unknown finding");
            };
            // Nothing would verify the rule any more, so it goes.
            let rule_id = text(f, "ruleId").to_string();
            if !rule_id.is_empty() {
                self.patch_rule(
                    &rule_id,
                    &RulePatch {
                        status: Some("retired"),
                        ..RulePatch::default()
                    },
                )?;
                remove(
                    f,
                    &["ruleId", "acceptedAt", "sessionsAfter", "recurrenceAfter"],
                );
            }
            f["state"] = "dismissed".into();
            remove(f, &["fixedAt", "fixNote"]);
            f["dismissedAt"] = js::now_iso().into();
            f["dismissReason"] = js::slice_to(js::trim(reason), 300).into();
            f["dismissedAtSessions"] = f["distinctSessions"].clone();
            Ok(())
        })
    }

    /// One tier up, and verification starts again. Never automatic.
    pub fn escalate(&self, project_id: &str, finding_id: &str) -> Result<Value, Refused> {
        self.ledger_verb(project_id, |ledger| {
            let rule_id = text(&ledger["findings"][finding_id], "ruleId").to_string();
            if rule_id.is_empty() {
                return no("no rule to escalate");
            }
            let now = js::now_iso();
            let rule = self.rules.update(|rules| {
                let Some(rule) = rules.iter_mut().find(|r| text(r, "id") == rule_id) else {
                    return (no("rule not found"), false);
                };
                let at = TIERS.iter().position(|t| *t == text(rule, "tier"));
                let next = at.map_or(0, |i| i + 1);
                let Some(tier) = TIERS.get(next) else {
                    return (no("already at the top tier"), false);
                };
                rule["tier"] = (*tier).into();
                rule["acceptedAt"] = now.clone().into();
                rule["updatedAt"] = now.clone().into();
                rule["metrics"] = metrics();
                (Ok(rule.clone()), true)
            })??;
            let f = &mut ledger["findings"][finding_id];
            f["state"] = "active".into();
            f["acceptedAt"] = now.into();
            f["sessionsAfter"] = 0.into();
            f["recurrenceAfter"] = 0.into();
            Ok(rule)
        })
    }

    fn patch_rule(&self, rule_id: &str, patch: &RulePatch) -> io::Result<Option<Value>> {
        self.rules.update(|rules| {
            let Some(rule) = rules
                .iter_mut()
                .find(|r| r.is_object() && text(r, "id") == rule_id)
            else {
                return (None, false);
            };
            let now = js::now_iso();
            if let Some(tier) = patch.tier.filter(|t| *t != text(rule, "tier")) {
                rule["tier"] = tier.into();
                rule["acceptedAt"] = now.clone().into();
                rule["metrics"] = metrics();
            }
            if let Some(status) = patch.status {
                rule["status"] = status.into();
            }
            if let Some(message) = patch.message.map(js::trim).filter(|m| !m.is_empty()) {
                rule["message"] = js::slice_to(message, 1200).into();
            }
            if let Some(global) = patch.global
                && !json::truthy(rule.get("builtin"))
                && rule["scope"].is_object()
                && (global || rule["scope"]["projectId"].is_null())
            {
                rule["scope"]["projectId"] = Value::Null;
            }
            rule["updatedAt"] = now.into();
            (Some(rule.clone()), true)
        })
    }

    pub fn update_rule(&self, rule_id: &str, patch: &RulePatch) -> Result<Value, Refused> {
        match self.patch_rule(rule_id, patch)? {
            Some(rule) => Ok(rule),
            None => no("unknown rule"),
        }
    }

    /// "Clear the findings": the rules stay and the next run reads everything.
    pub fn reset_ledger(&self, project_id: &str) -> io::Result<()> {
        self.update_ledger(project_id, |ledger| {
            *ledger = crate::new_ledger(project_id);
            ((), true)
        })
    }

    /// The built-in rows, seeded when missing. Only the pane's read calls this.
    pub fn ensure_builtin_rules(&self) -> io::Result<Vec<Value>> {
        self.rules.update(|rules| {
            let now = js::now_iso();
            let mut changed = false;
            for id in marvin_practice::BUILTIN_RULE_IDS {
                if rules.iter().any(|r| text(r, "id") == id) {
                    continue;
                }
                let seed = &texts::get().seeds[id];
                let nudge = matches!(
                    id,
                    "builtin:graph-pointer" | "builtin:go-ahead" | "builtin:prose-question"
                );
                rules.push(json!({
                    "id": id,
                    "builtin": true,
                    "fingerprint": seed["fingerprint"],
                    "title": seed["title"],
                    "tier": if nudge { "nudge" } else { "deny" },
                    "trigger": null,
                    "message": seed["message"],
                    "status": "active",
                    "scope": { "projectId": null },
                    "provenance": { "findingId": seed["fingerprint"], "distinctSessions": 0, "costTotal": 0, "value": 0 },
                    "metrics": metrics(),
                    "createdAt": now,
                    "acceptedAt": now,
                    "updatedAt": now,
                }));
                changed = true;
            }
            (rules.clone(), changed)
        })
    }

    pub fn view(&self, project_id: &str) -> io::Result<Value> {
        self.ensure_builtin_rules()?;
        let ledger = self.ledger(project_id);
        let mut findings: Vec<Value> = ledger["findings"]
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .filter(|f| f.is_object())
            .map(|f| {
                let kind = text(f, "kind");
                let mut f = f.clone();
                let unit = texts::get().units[kind].clone();
                if !unit.is_null() {
                    f["unit"] = unit;
                }
                f["template"] = has_template(kind).into();
                f
            })
            .collect();
        findings.sort_by(|a, b| {
            let by = |k: &str| number(b.get(k)) - number(a.get(k));
            let value = by("value");
            let order = if crate::truthy_number(value) {
                value
            } else {
                by("distinctSessions")
            };
            order.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
        });
        let rules: Vec<Value> = self
            .rules()
            .into_iter()
            .filter(|r| {
                let scope = &r["scope"]["projectId"];
                r["scope"].is_object() && (scope.is_null() || scope.as_str() == Some(project_id))
            })
            .map(|mut r| {
                if json::truthy(r.get("builtin"))
                    || r["scope"]["projectId"].is_null()
                    || text(&r, "status") != "active"
                {
                    return r;
                }
                let fingerprint = text(&r, "fingerprint").to_string();
                if text(&ledger["findings"][&fingerprint], "state") != "confirmed" {
                    return r;
                }
                let confirmed = 1 + self.confirmed_elsewhere(project_id, &fingerprint);
                if confirmed >= 2 {
                    r["suggestGlobal"] = true.into();
                }
                r["confirmedIn"] = confirmed.into();
                r
            })
            .collect();
        let runs = ledger["runs"].as_array().map_or(&[][..], Vec::as_slice);
        let recent: Vec<Value> = runs.iter().rev().take(20).cloned().collect();
        Ok(json!({
            "projectId": project_id,
            "config": self.config(),
            "sessionsSeen": ledger["watermarks"].as_object().map_or(0, Map::len),
            "starters": self.starters(project_id, &rules),
            "findings": findings,
            "rules": rules,
            "runs": recent,
            "lastRun": runs.last(),
        }))
    }

    /// Cold start: rules confirmed in the user's other projects, offered here.
    pub fn starters(&self, project_id: &str, here: &[Value]) -> Vec<Value> {
        let present: HashSet<&str> = here
            .iter()
            .filter(|r| text(r, "status") == "active")
            .map(|r| text(r, "fingerprint"))
            .collect();
        let mut out: Vec<(String, Value, Vec<String>)> = Vec::new();
        for r in self.rules() {
            let Some(scope) = r["scope"]["projectId"].as_str() else {
                continue;
            };
            let fingerprint = text(&r, "fingerprint");
            if json::truthy(r.get("builtin"))
                || text(&r, "status") != "active"
                || scope == project_id
                || present.contains(fingerprint)
                || text(&self.ledger(scope)["findings"][fingerprint], "state") != "confirmed"
            {
                continue;
            }
            match out.iter_mut().find(|o| o.0 == fingerprint) {
                Some(o) => {
                    if !o.2.iter().any(|p| p == scope) {
                        o.2.push(scope.to_string());
                    }
                }
                None => out.push((
                    fingerprint.to_string(),
                    json!({
                        "ruleId": r["id"], "fingerprint": fingerprint, "title": r["title"],
                        "tier": r["tier"], "message": r["message"],
                    }),
                    vec![scope.to_string()],
                )),
            }
        }
        out.sort_by_key(|o| std::cmp::Reverse(o.2.len()));
        out.into_iter()
            .map(|(_, mut rule, confirmed)| {
                rule["confirmedIn"] = confirmed.into();
                rule
            })
            .collect()
    }

    /// Copy a rule proven elsewhere into this project; its clock starts now.
    pub fn adopt(&self, project_id: &str, rule_id: &str) -> Result<Value, Refused> {
        self.ledger_verb(project_id, |ledger| {
            if !ledger["findings"].is_object() {
                return Err(crate::broken().into());
            }
            let now = js::now_iso();
            let rule = self.rules.update(|rules| {
                let Some(source) = rules
                    .iter()
                    .find(|r| {
                        text(r, "id") == rule_id
                            && text(r, "status") == "active"
                            && !json::truthy(r.get("builtin"))
                    })
                    .cloned()
                else {
                    return (no("unknown or retired rule"), false);
                };
                let taken = rules.iter().any(|r| {
                    let scope = &r["scope"]["projectId"];
                    text(r, "status") == "active"
                        && text(r, "fingerprint") == text(&source, "fingerprint")
                        && (scope.as_str() == Some(project_id) || scope.is_null())
                });
                if taken {
                    return (
                        no("this project already has a rule for that finding"),
                        false,
                    );
                }
                let mut rule = source.clone();
                rule["id"] = new_rule_id().into();
                rule["scope"] = json!({ "projectId": project_id });
                let mut provenance = json::spread(&source["provenance"]);
                provenance.insert("findingId".into(), source["fingerprint"].clone());
                rule["provenance"] = provenance.into();
                rule["metrics"] = metrics();
                for key in ["createdAt", "acceptedAt", "updatedAt"] {
                    rule[key] = now.clone().into();
                }
                rules.push(rule.clone());
                (Ok(rule), true)
            })??;
            // Verification tracks it before this project has the finding.
            let fingerprint = text(&rule, "fingerprint").to_string();
            if let Some(kind) = texts::kind_of(&fingerprint)
                && let Some(findings) = object(ledger, "findings")
            {
                let f = findings
                    .entry(fingerprint.clone())
                    .or_insert_with(|| empty_finding(&fingerprint, kind, &now));
                accept(f, &rule["id"], &now);
            }
            Ok(rule)
        })
    }

    fn confirmed_elsewhere(&self, project_id: &str, fingerprint: &str) -> usize {
        self.ledger_projects()
            .iter()
            .filter(|p| *p != project_id)
            .filter(|p| text(&self.ledger(p)["findings"][fingerprint], "state") == "confirmed")
            .count()
    }
}
