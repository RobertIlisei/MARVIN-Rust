//! The pane's verbs and its read model (`practice.ts`). Only these create,
//! change or adopt a rule, and each is reached by the user's click alone.

use std::collections::HashSet;
use std::io;

use marvin_base::{js, json, path_glob};
use serde_json::{Map, Value, json};

use marvin_practice::sets::NOT_OWN;

use crate::choice;
use crate::run::{empty_finding, entries, has_template, object, remove};
use crate::{Store, draft, num, number, own, project_line, text, texts};

const TEXT_CHANGED: &str =
    "The rule's text changed after it was shown. Read the new text and approve again.";
const ONLY_ADVICE: &str = "MARVIN cannot see when this rule is broken, so it can only be advice";
const TIERS: [&str; 3] = ["prompt", "nudge", "deny"];
const ONLY_REMINDS: &str = "MARVIN cannot see that this rule was met, so it can only remind";
const RULE_SKILLS_MAX: usize = 10;
pub(crate) const UNKNOWN_RULE: &str = "unknown rule";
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
    /// The words the user was shown: the rule gets these or none.
    pub rule_text: Option<&'a Value>,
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
    /// Of a rule the user wrote: `always` or `twice`.
    pub brake: Option<&'a str>,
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

/// Whether a rule of the user's does something of its own at this level.
fn has_level(rule: &Value, tier: &str) -> bool {
    let mut rule = rule.clone();
    rule["tier"] = tier.into();
    marvin_practice::effective_tier(&rule) == tier
}

/// Why it cannot work there.
fn refuses_level(rule: &Value, tier: &str) -> Option<&'static str> {
    (!has_level(rule, tier)).then_some(if rule["trigger"].is_object() {
        ONLY_REMINDS
    } else {
        ONLY_ADVICE
    })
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

/// Where a finding stood before the user put it aside, for an undo.
fn keep_state(f: &mut Value) {
    if !matches!(text(f, "state"), "dismissed" | "fixed") {
        f["stateBefore"] = f["state"].clone();
    }
}

/// The kind whose rule is the user's own sentence.
const CORRECTION: &str = "user.correction";

/// The detail of the newest occurrence.
fn latest_words(f: &Value) -> &str {
    entries(f)
        .max_by(|a, b| js::cmp_utf16(text(a, "lastAt"), text(b, "lastAt")))
        .map_or("", |e| text(e, "detail"))
}

/// The words the rule of a finding stops or reminds with: the user's own, or
/// the ones MARVIN proposes.
fn rule_text(f: &Value, own: Option<&str>) -> String {
    let kind = text(f, "kind");
    let template = texts::template_of(f);
    let proposed = text(&template, "message");
    let proposed = match text(f, "id").strip_prefix("hook.deny.repeated:") {
        _ if kind == CORRECTION => latest_words(f).to_string(),
        Some(rest) => {
            let gate = rest.split(':').next().unwrap_or_default();
            proposed.replacen("One of MARVIN's gates", &format!("The {gate} gate"), 1)
        }
        None => proposed.to_string(),
    };
    words(own, &proposed, 1200)
}

/// Whether a finding has a rule that stands.
fn has_rule(f: &Value) -> bool {
    matches!(text(f, "state"), "active" | "confirmed")
}

/// What the pane says about a finding, and where a rule for it can work.
fn describe(f: &mut Value, ledger: &Value) {
    let t = texts::get();
    let kind = text(f, "kind").to_string();
    let name = text(f, "id")
        .split_once(':')
        .map_or("", |(_, rest)| rest)
        .to_string();
    if let Some(say) = t.say[&kind].as_str() {
        f["say"] = say
            .replace("{name}", &name)
            .replace("{words}", latest_words(f))
            .into();
    }
    if t.advice[&kind].is_string() {
        f["advice"] = t.advice[&kind].clone();
    }
    if t.about_marvin.contains(&kind) {
        f["aboutMarvin"] = true.into();
    }
    let template = texts::template_of(f);
    let trigger = Some(&template["trigger"]).filter(|t| t.is_object());
    let mut places = Vec::new();
    if template.is_object() {
        places.push("prompt");
        if trigger.is_some() {
            places.push("nudge");
        }
        if marvin_practice::has_discharge(trigger) {
            places.push("deny");
        }
        places.push("file");
        f["recommended"] = template["tier"].clone();
        f["ruleSay"] = texts::rule_say(text(f, "id")).into();
        if !has_rule(f) {
            f["ruleText"] = rule_text(f, None).into();
            f["tier"] = template["tier"].clone();
        }
    }
    f["places"] = places.into();
    if kind == "plan.horizontal" {
        let compared = compared(ledger);
        let side = |k: &str| {
            let (bad, all) = (&compared[k]["trouble"], &compared[k]["sessions"]);
            format!("{bad} of {all}")
        };
        let advice = text(&t.advice, &kind)
            .replace("{with}", &side("with"))
            .replace("{without}", &side("without"));
        f["advice"] = advice.into();
        f["compared"] = compared;
    }
}

/// What the pane says about a rule of the user's: its levels, what holds in
/// place of one it does not have, and what it asks for in plain words.
fn own_row(r: &mut Value) {
    let levels = ["deny", "nudge", "prompt"].map(|t| (t, has_level(r, t)));
    let levels = levels.into_iter().filter(|(_, has)| *has);
    r["levels"] = levels.map(|(t, _)| t).collect::<Vec<_>>().into();
    let works = marvin_practice::effective_tier(r).to_string();
    if works != text(r, "tier") {
        let does = if works == "nudge" {
            "It reminds"
        } else {
            "It is advice"
        };
        r["note"] = choice::missing(text(r, "tier"), does).into();
        r["tier"] = works.into();
    }
    // The sentence is about MARVIN's own words, not about the user's.
    let id = text(r, "fingerprint");
    if let Some(kind) = texts::kind_of(id)
        && let Some(say) = texts::rule_say(id)
        && rule_text(&json!({ "id": id, "kind": kind }), None) == text(r, "message")
    {
        r["ruleSay"] = say.into();
    }
}

/// Whether the sessions with such a plan ended worse, by more than chance: two
/// standard errors, with at least twenty sessions on each side.
fn ends_worse(compared: &Value) -> bool {
    let of = |side: &str, k: &str| number(compared[side].get(k));
    let (n, m) = (of("with", "sessions"), of("without", "sessions"));
    if n < 20.0 || m < 20.0 {
        return false;
    }
    let (bad, other) = (of("with", "trouble"), of("without", "trouble"));
    let all = (bad + other) / (n + m);
    let error = (all * (1.0 - all) * (1.0 / n + 1.0 / m)).sqrt();
    bad / n - other / m > 2.0 * error
}

/// How sessions with a plan by layers ended beside sessions with one that
/// starts end to end, by the failures of the same ledger. A session with both
/// says nothing.
fn compared(ledger: &Value) -> Value {
    const TROUBLE: [&str; 5] = [
        "plan.stale",
        "scope.met.missing",
        "turn.stalled",
        "review.ignored",
        "command.retried",
    ];
    let of = |id: &str| -> HashSet<&str> {
        let sessions = ledger["findings"][id]["sessions"].as_object();
        sessions
            .into_iter()
            .flat_map(|m| m.keys().map(String::as_str))
            .collect()
    };
    let (a, b) = (of("plan.horizontal"), of("plan.vertical"));
    let trouble: HashSet<&str> = TROUBLE.iter().flat_map(|id| of(id)).collect();
    let side = |own: &HashSet<&str>, other: &HashSet<&str>| {
        let only: Vec<&&str> = own.difference(other).collect();
        let bad = only.iter().filter(|s| trouble.contains(**s)).count();
        json!({ "sessions": only.len(), "trouble": bad })
    };
    json!({ "with": side(&a, &b), "without": side(&b, &a) })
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
            let template = texts::template_of(f);
            let in_file = options.tier == Some("file");
            if !in_file && !self.rules.own_rules_work(project_id) {
                return no(NOT_OWN);
            }
            if !template.is_object() {
                return no(format!("{kind} is report-only — no rule template"));
            }
            if has_rule(f) {
                return no("already has an active rule");
            }
            let now = js::now_iso();
            let title = if kind == CORRECTION {
                latest_words(f).into()
            } else {
                template["title"].clone()
            };
            let message = rule_text(f, options.message);
            if options
                .rule_text
                .is_some_and(|shown| shown.as_str().map(js::trim) != Some(js::trim(&message)))
            {
                return no(TEXT_CHANGED);
            }
            let rule = json!({
                "id": new_rule_id(),
                "fingerprint": finding_id,
                "title": title,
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
            if let Some(why) = refuses_level(&rule, text(&rule, "tier")) {
                return no(why);
            }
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
        if !self.rules.own_rules_work(project_id) {
            return no(NOT_OWN);
        }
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

    /// ADR-0156 rule 4: a rule the user wrote.
    pub fn create_own_rule(&self, project_id: &str, spec: &own::OwnRule) -> Result<Value, Refused> {
        let mut rule = own::build(spec).map_err(Refused::No)?;
        if text(&rule, "tier") != "file" && !self.rules.own_rules_work(project_id) {
            return no(NOT_OWN);
        }
        let now = js::now_iso();
        let scope = if spec.global {
            Value::Null
        } else {
            project_id.into()
        };
        let row = json!({
            "id": new_rule_id(),
            "fingerprint": format!("manual:own:{}", js::slice_to(text(&rule, "title"), 100)),
            "status": "active",
            "scope": { "projectId": scope },
            "provenance": { "findingId": "manual", "distinctSessions": 0, "costTotal": 0, "value": 0 },
            "metrics": metrics(),
            "createdAt": now,
            "acceptedAt": now,
            "updatedAt": now,
        });
        for (key, value) in json::spread(&row) {
            rule[key] = value;
        }
        self.rules.update(|rules| {
            let same = |r: &Value| {
                text(r, "status") == "active"
                    && ["message", "form", "scope"]
                        .iter()
                        .all(|k| r[*k] == rule[*k])
            };
            if rules.iter().any(same) {
                return (no("you already have this rule"), false);
            }
            rules.push(rule.clone());
            (Ok(rule.clone()), true)
        })?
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
            keep_state(f);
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

    /// Takes a dismissal or "solved" back: the finding stands where it stood,
    /// and the next run judges it. `true` when the dismissal had retired a
    /// rule, which stays retired.
    pub fn undismiss(&self, project_id: &str, finding_id: &str) -> Result<bool, Refused> {
        self.ledger_verb(project_id, |ledger| {
            let Some(f) = ledger["findings"]
                .get_mut(finding_id)
                .filter(|f| f.is_object())
            else {
                return no("no such finding");
            };
            let state = text(f, "state").to_string();
            if state != "dismissed" && state != "fixed" {
                return no(format!(
                    "{finding_id} is {state}, not dismissed or marked solved"
                ));
            }
            let retired = text(f, "retiredRuleId");
            let still_retired = !retired.is_empty()
                && self
                    .rules()
                    .iter()
                    .any(|r| text(r, "id") == retired && text(r, "status") == "retired");
            let before = text(f, "stateBefore").to_string();
            f["state"] = if !text(f, "ruleId").is_empty() {
                "active".into()
            } else if matches!(before.as_str(), "proposed" | "report") {
                before.into()
            } else {
                "observed".into()
            };
            if state == "fixed" {
                remove(f, &["baseline", "rateAfter"]);
                if text(f, "ruleId").is_empty() {
                    remove(f, &["sessionsAfter", "recurrenceAfter"]);
                }
            }
            remove(
                f,
                &[
                    "dismissedAt",
                    "dismissReason",
                    "dismissedAtSessions",
                    "fixedAt",
                    "fixNote",
                    "stateBefore",
                    "retiredRuleId",
                ],
            );
            Ok(still_retired)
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
            keep_state(f);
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
                f["retiredRuleId"] = rule_id.into();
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
            if !self.rules.own_rules_work(project_id) {
                return no(NOT_OWN);
            }
            let now = js::now_iso();
            let rule = self.rules.update(|rules| {
                let Some(rule) = rules.iter_mut().find(|r| text(r, "id") == rule_id) else {
                    return (no("rule not found"), false);
                };
                // The project's file is advice, as the prompt is.
                let at = TIERS.iter().position(|t| *t == text(rule, "tier"));
                let Some(tier) = TIERS.get(at.unwrap_or(0) + 1) else {
                    return (no("already at the top tier"), false);
                };
                if let Some(why) = refuses_level(rule, tier) {
                    return (no(why), false);
                }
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
            // "Always" without a way out is read as "twice" by the gate too.
            let ends = marvin_practice::has_discharge(Some(&rule["trigger"]));
            if let Some(brake) = patch.brake.filter(|b| *b != "always" || ends)
                && !json::truthy(rule.get("builtin"))
            {
                rule["brake"] = brake.into();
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
        let rules = self.rules();
        // The level a row has already is no change of it.
        if let Some(row) = rules.iter().find(|r| text(r, "id") == rule_id)
            && let Some(tier) = patch.tier.filter(|t| *t != text(row, "tier"))
            && let Some(why) = if json::truthy(row.get("builtin")) {
                marvin_practice::sets::refuses_level(rule_id, tier)
            } else {
                refuses_level(row, tier)
            }
        {
            return no(why);
        }
        match self.patch_rule(rule_id, patch)? {
            Some(rule) => Ok(rule),
            None => no(UNKNOWN_RULE),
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
                rules.push(json!({
                    "id": id,
                    "builtin": true,
                    "fingerprint": seed["fingerprint"],
                    "title": seed["title"],
                    "tier": marvin_practice::sets::working(id).map_or("deny", |w| w.tier),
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
        // Rules that cannot be read are said, and the rest is still shown.
        let unreadable = self.ensure_builtin_rules().err().map(|e| e.to_string());
        let kept = self
            .rules
            .kept()
            .map(|(file, at)| json!({ "file": file.to_string_lossy(), "at": js::iso(at) }));
        let dir = draft::work_dir(self, project_id);
        let ledger = self.ledger(project_id);
        let mut off_findings = 0;
        let mut findings: Vec<Value> = ledger["findings"]
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .filter(|f| f.is_object())
            // What was said once is no finding to look at.
            .filter(|f| text(f, "kind") != CORRECTION || text(f, "state") != "observed")
            .filter(|f| {
                let rule = choice::rule_of(text(f, "id"));
                let shown = rule.is_none_or(|id| !self.rules.gate(project_id, id).off);
                off_findings += usize::from(!shown);
                shown
            })
            .filter(|f| {
                text(f, "kind") != "plan.horizontal"
                    || !matches!(text(f, "state"), "observed" | "report")
                    || text(f, "state") == "report" && ends_worse(&compared(&ledger))
            })
            .map(|f| {
                let kind = text(f, "kind");
                let mut f = f.clone();
                describe(&mut f, &ledger);
                if text(&f, "polarity") != "success"
                    && let Some(rule) = choice::covered_by(self, project_id, &f)
                {
                    f["coveredBy"] = rule;
                }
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
                let id = text(&r, "id");
                if json::truthy(r.get("builtin"))
                    && Some(text(&r, "message")) == marvin_practice::builtin_seed_message(id)
                {
                    r["message"] = marvin_practice::builtin_shown_message(id).into();
                }
                let say = &texts::get().say[text(&r, "id")];
                if say.is_string() {
                    r["say"] = say.clone();
                }
                if !json::truthy(r.get("builtin"))
                    && text(&r, "status") == "active"
                    && let Some(file) = dir
                        .as_deref()
                        .and_then(|dir| project_line::holds(dir, text(&r, "message")))
                {
                    r["inFile"] = file.into();
                }
                if !json::truthy(r.get("builtin")) {
                    own_row(&mut r);
                }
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
        let mut view = json!({
            "projectId": project_id,
            "config": self.config(),
            "sessionsSeen": ledger["watermarks"].as_object().map_or(0, Map::len),
            "starters": self.starters(project_id, &rules),
            "findings": findings,
            "rules": rules,
            "runs": recent,
            "lastRun": runs.last(),
            "rulesKept": kept,
            "rulesUnreadable": unreadable,
            // Findings about a rule that is off here: no failure of anything.
            "offFindings": off_findings,
        });
        for (key, value) in choice::view(self, project_id) {
            view[key] = value;
        }
        Ok(view)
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
            if !self.rules.own_rules_work(project_id) {
                return no(NOT_OWN);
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
