//! Scoring and one run of the loop (`practice.ts`).
//!
//! Transcripts are read with no lock held; the ledger is then read again, the
//! sessions applied to it and written under its lock, so what the user did to
//! it while the run was reading is not overwritten.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;

use marvin_base::{fsx, js};
use marvin_graph::areas::Areas;
use marvin_sessions::listing::list_sessions;
use serde_json::{Map, Value, json};

use crate::extract::{self, Occurrence};
use crate::{Store, broken, num, number, round, text, texts};

/// A finding not seen in this many sessions read since leaves the list. It
/// comes back when it is seen again.
const SEEN_WITHIN: f64 = 50.0;

/// A larger transcript is skipped and named.
pub const MAX_TRANSCRIPT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RUNS_KEPT: usize = 60;
const DAY_MS: f64 = 86_400_000.0;
/// ADR-0156 rule 7: a failure in a smaller share of the sessions in which it
/// was possible is no regression. Two failures are always more than this in up
/// to a hundred sessions, so only a long clock is judged differently.
pub const REGRESSED_MIN_SHARE: f64 = 0.02;

/// `Math.min` and `Math.max`: `NaN` wins.
fn least(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}
fn most(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
fn thousandth(v: f64) -> f64 {
    round(most(0.0, least(1.0, v)) * 1000.0) / 1000.0
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoreInput<'a> {
    pub kind: &'a str,
    pub distinct_sessions: f64,
    pub cost_total: f64,
    pub rate: Option<f64>,
    pub sessions_since_last_seen: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Factors {
    pub recurrence: f64,
    pub cost: f64,
    pub rate: f64,
    pub reliability: f64,
    pub actionability: f64,
    pub decay: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub recurrence: f64,
    pub cost: f64,
    pub rate: f64,
    pub reliability: f64,
    pub actionability: f64,
    pub decay: f64,
}

impl Weights {
    pub fn of(value: &Value) -> Weights {
        let w = |k: &str| number(value.get(k));
        Weights {
            recurrence: w("recurrence"),
            cost: w("cost"),
            rate: w("rate"),
            reliability: w("reliability"),
            actionability: w("actionability"),
            decay: w("decay"),
        }
    }

    pub fn to_json(self) -> Value {
        json!({
            "recurrence": num(self.recurrence), "cost": num(self.cost), "rate": num(self.rate),
            "reliability": num(self.reliability), "actionability": num(self.actionability),
            "decay": num(self.decay),
        })
    }
}

pub fn has_template(kind: &str) -> bool {
    texts::get().templates[kind].is_object()
}

pub fn score_factors(input: &ScoreInput, config: &Value) -> Factors {
    let scale = match config["costScale"].get(input.kind) {
        None | Some(Value::Null) => 1.0,
        some => number(some),
    };
    let per = if input.distinct_sessions > 0.0 {
        input.cost_total / input.distinct_sessions
    } else {
        0.0
    };
    Factors {
        recurrence: least(1.0, (1.0 + input.distinct_sessions).log2() / 9f64.log2()),
        cost: least(1.0, per / scale),
        rate: input.rate.unwrap_or(1.0),
        reliability: number(texts::get().reliability.get(input.kind)),
        actionability: if has_template(input.kind) { 1.0 } else { 0.2 },
        decay: 1.0 - 0.9f64.powf(most(0.0, input.sessions_since_last_seen)),
    }
}

pub fn score_with_weights(f: &Factors, w: &Weights) -> f64 {
    thousandth(
        w.recurrence * f.recurrence
            + w.cost * f.cost
            + w.rate * f.rate
            + w.reliability * f.reliability
            + w.actionability * f.actionability
            - w.decay * f.decay,
    )
}

/// Recurrence, cost and rate alone: the part the transcripts supply.
pub fn evidence_with_weights(f: &Factors, w: &Weights) -> f64 {
    let denom = w.recurrence + w.cost + w.rate;
    if denom <= 0.0 {
        return 0.0;
    }
    thousandth((w.recurrence * f.recurrence + w.cost * f.cost + w.rate * f.rate) / denom)
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    pub now_ms: i64,
    /// A transcript changed more recently than this is the live session.
    pub live_grace_ms: f64,
    /// Ignore watermarks and read every transcript again.
    pub force: bool,
    /// `schedule`, `manual` or `backtest`.
    pub trigger: Option<&'static str>,
    /// The project's areas; absent, they are read from its code graph.
    pub areas: Option<Arc<Areas>>,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            now_ms: js::now_ms(),
            live_grace_ms: 5.0 * 60.0 * 1000.0,
            force: false,
            trigger: None,
            areas: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Report {
    pub record: Value,
    /// Session id and what of it was not counted.
    pub left_out: Vec<(String, String)>,
}

#[derive(Debug)]
struct Entry {
    fingerprint: String,
    count: f64,
    cost: f64,
    last_at: String,
    detail: String,
    first_at: String,
}

#[derive(Debug)]
struct Ingested {
    session_id: String,
    mtime: f64,
    size: u64,
    occurrences: usize,
    entries: Vec<Entry>,
}

fn later(a: &str, b: &str) -> bool {
    js::cmp_utf16(a, b) == Ordering::Greater
}

fn group(occurrences: Vec<Occurrence>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for occ in occurrences {
        let i = *at.entry(occ.fingerprint.clone()).or_insert_with(|| {
            entries.push(Entry {
                fingerprint: occ.fingerprint.clone(),
                count: 0.0,
                cost: 0.0,
                last_at: occ.at.clone(),
                detail: occ.detail.clone(),
                first_at: occ.at.clone(),
            });
            entries.len() - 1
        });
        let Some(e) = entries.get_mut(i) else {
            continue;
        };
        e.count += 1.0;
        e.cost += occ.cost;
        if later(&occ.at, &e.last_at) {
            e.last_at = occ.at.clone();
            e.detail = occ.detail;
        }
        if later(&e.first_at, &occ.at) {
            e.first_at = occ.at;
        }
    }
    entries
}

/// An extractor bump or a forced run: every count is to be made again.
fn reset_for(ledger: &mut Value, force: bool) {
    let version = texts::get().extractor_version;
    if ledger["extractorVersion"].as_u64() != Some(version) {
        ledger["watermarks"] = json!({});
        for f in values_mut(&mut ledger["findings"]) {
            let state = text(f, "state");
            if matches!(state, "observed" | "proposed" | "report" | "practice") {
                f["sessions"] = json!({});
                f["state"] = "observed".into();
            }
            f["extractorVersion"] = version.into();
        }
        ledger["extractorVersion"] = version.into();
    }
    if force {
        ledger["watermarks"] = json!({});
    }
}

/// Whether every record a pass walks over is one.
fn records(ledger: &Value) -> bool {
    let finding = |f: &Value| {
        f.get("sessions")
            .and_then(Value::as_object)
            .is_some_and(|s| s.values().all(|e| !e.is_null()))
    };
    ledger["findings"].is_object()
        && values_of(&ledger["findings"]).all(finding)
        && ledger["watermarks"].is_object()
        && ledger["runs"].is_array()
}

fn values_of(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_object().into_iter().flat_map(Map::values)
}

fn values_mut(value: &mut Value) -> impl Iterator<Item = &mut Value> {
    value
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.iter_mut().map(|(_, v)| v))
        .filter(|v| v.is_object())
}

pub(crate) fn object<'a>(value: &'a mut Value, key: &str) -> Option<&'a mut Map<String, Value>> {
    let map = value.as_object_mut()?;
    let inner = map.entry(key).or_insert_with(|| json!({}));
    if !inner.is_object() {
        *inner = json!({});
    }
    inner.as_object_mut()
}

pub(crate) fn empty_finding(id: &str, kind: &str, at: &str) -> Value {
    json!({
        "id": id, "kind": kind, "polarity": texts::get().polarity[kind], "state": "observed",
        "extractorVersion": texts::get().extractor_version, "firstSeen": at, "lastSeen": at,
        "sessions": {}, "distinctSessions": 0, "costTotal": 0, "rate": null, "value": 0,
    })
}

/// Replaces the session's entry in every finding, so a session that grew is
/// counted again and never twice.
fn apply(ledger: &mut Value, s: &Ingested, touched: &mut HashSet<String>) {
    let Some(findings) = object(ledger, "findings") else {
        return;
    };
    for f in findings.values_mut() {
        if let Some(sessions) = f.get_mut("sessions").and_then(Value::as_object_mut) {
            sessions.shift_remove(&s.session_id);
        }
    }
    for e in &s.entries {
        let Some(kind) = texts::kind_of(&e.fingerprint) else {
            continue;
        };
        let f = findings
            .entry(e.fingerprint.clone())
            .or_insert_with(|| empty_finding(&e.fingerprint, kind, &e.first_at));
        if !f.is_object() {
            continue;
        }
        if let Some(sessions) = object(f, "sessions") {
            sessions.insert(
                s.session_id.clone(),
                json!({
                    "count": num(e.count), "cost": num(e.cost), "lastAt": e.last_at,
                    "detail": e.detail, "mtime": num(s.mtime),
                }),
            );
        }
        if later(text(f, "firstSeen"), &e.first_at) {
            f["firstSeen"] = e.first_at.clone().into();
        }
        if later(&e.last_at, text(f, "lastSeen")) {
            f["lastSeen"] = e.last_at.clone().into();
        }
        touched.insert(e.fingerprint.clone());
    }
    if let Some(watermarks) = object(ledger, "watermarks") {
        watermarks.insert(
            s.session_id.clone(),
            json!({ "mtime": num(s.mtime), "size": s.size }),
        );
    }
}

/// The sessions of a finding.
pub(crate) fn entries(f: &Value) -> impl Iterator<Item = &Value> {
    f.get("sessions")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
}

/// Session id to the time of its last occurrence.
fn last_times(f: &Value) -> HashMap<String, f64> {
    let sessions = f.get("sessions").and_then(Value::as_object);
    sessions
        .into_iter()
        .flatten()
        .map(|(id, e)| (id.clone(), crate::date_ms(e.get("lastAt"))))
        .collect()
}

/// The failure's share of the later sessions in which it was possible: those
/// with it or with its paired success; without a pair, all of them.
fn share_of_chances(
    f: &Value,
    done_right: Option<&HashMap<String, f64>>,
    accepted: f64,
    sessions_after: f64,
) -> f64 {
    let failed: HashSet<String> = last_times(f)
        .into_iter()
        .filter(|(_, at)| *at > accepted)
        .map(|(id, _)| id)
        .collect();
    let failures = failed.len() as f64;
    let chances = match done_right {
        None => most(sessions_after, failures),
        Some(right) => {
            let only_right = right
                .iter()
                .filter(|(id, at)| **at > accepted && !failed.contains(*id))
                .count();
            failures + only_right as f64
        }
    };
    if chances > 0.0 {
        failures / chances
    } else {
        0.0
    }
}

pub(crate) fn remove(f: &mut Value, keys: &[&str]) {
    if let Some(map) = f.as_object_mut() {
        for key in keys {
            map.shift_remove(*key);
        }
    }
}

struct Counts {
    new: u64,
    recurring: u64,
    proposed: u64,
    confirmed: u64,
    regressed: u64,
}

impl Store {
    /// One run over a project's transcripts. It writes the ledger and nothing
    /// else.
    pub fn run(&self, project_id: &str, options: &RunOptions) -> Result<Report, io::Error> {
        let wall = js::now_ms();
        let started = options.now_ms;
        let config = self.config();
        let mut seen = self.ledger(project_id);
        reset_for(&mut seen, options.force);
        let files = list_sessions(&self.data, project_id)
            .map_err(|_| io::Error::other("the sessions cannot be listed"))?;
        let areas = options.areas.clone().or_else(|| self.areas(project_id));
        let extract_options = extract::Options {
            turn_overbudget_usd: number(config["thresholds"].get("turnOverbudgetUsd")),
            areas: areas.as_deref(),
        };

        let mut left_out = Vec::new();
        let mut ingested = Vec::new();
        let mut skipped_live = 0u64;
        for file in files {
            let Some(path) = self.data.session_file(project_id, &file.session_id) else {
                continue;
            };
            let (mtime, size) = std::fs::metadata(&path)
                .map_or((file.mtime_ms as f64, file.bytes), |m| {
                    (fsx::mtime_ms(&m), m.len())
                });
            if (started as f64) - mtime < options.live_grace_ms {
                skipped_live += 1;
                continue;
            }
            let mark = &seen["watermarks"][&file.session_id];
            if mark["mtime"].as_f64() == Some(mtime) && mark["size"].as_u64() == Some(size) {
                continue;
            }
            if size > MAX_TRANSCRIPT_BYTES {
                left_out.push((file.session_id, format!("{size} bytes, not read")));
                continue;
            }
            match extract::read_session(&file.session_id, &path) {
                Err(e) => left_out.push((file.session_id, format!("not read: {}", e.kind()))),
                Ok((session, note)) => {
                    if let Some(note) = note {
                        left_out.push((file.session_id.clone(), note));
                    }
                    let found = extract::extract_all(&session, &extract_options);
                    ingested.push(Ingested {
                        session_id: file.session_id,
                        mtime,
                        size,
                        occurrences: found.len(),
                        entries: group(found),
                    });
                }
            }
        }

        let record = self.update_ledger(project_id, |ledger| {
            let before: HashMap<String, String> = ledger["findings"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, f)| (id.clone(), text(f, "state").to_string()))
                .collect();
            reset_for(ledger, options.force);
            if !records(ledger) {
                return (Err(broken()), false);
            }
            let mut touched = HashSet::new();
            for s in &ingested {
                apply(ledger, s, &mut touched);
            }
            // A watermark this run wrote again is one again.
            if values_of(&ledger["watermarks"]).any(Value::is_null) {
                return (Err(broken()), false);
            }
            let counts = self.finish(project_id, ledger, &config, started, &before, &touched);
            let trigger =
                options
                    .trigger
                    .unwrap_or(if options.force { "backtest" } else { "manual" });
            let record = json!({
                "at": js::iso(started),
                "durationMs": js::now_ms() - wall,
                "sessionsRead": ingested.len(),
                "sessionsSkippedLive": skipped_live,
                "occurrences": ingested.iter().map(|s| s.occurrences).sum::<usize>(),
                "findingsNew": counts.new,
                "recurring": counts.recurring,
                "proposed": counts.proposed,
                "confirmed": counts.confirmed,
                "regressed": counts.regressed,
                "trigger": trigger,
            });
            if let Some(runs) = ledger["runs"].as_array_mut() {
                runs.push(record.clone());
                let over = runs.len().saturating_sub(MAX_RUNS_KEPT);
                runs.drain(..over);
            }
            (Ok(record), true)
        })??;
        Ok(Report { record, left_out })
    }

    /// Rescores every finding, moves the states and verifies the rules.
    fn finish(
        &self,
        project_id: &str,
        ledger: &mut Value,
        config: &Value,
        started: i64,
        before: &HashMap<String, String>,
        touched: &HashSet<String>,
    ) -> Counts {
        let cutoff = started as f64 - number(config.get("windowDays")) * DAY_MS;
        for f in values_mut(&mut ledger["findings"]) {
            if let Some(sessions) = f.get_mut("sessions").and_then(Value::as_object_mut) {
                sessions.retain(|_, e| {
                    let old = number(e.get("mtime")) < cutoff;
                    !old
                });
            }
        }
        let mut processed: Vec<f64> = ledger["watermarks"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, w)| number(w.get("mtime")))
            .filter(|m| *m >= cutoff)
            .collect();
        processed.sort_by(f64::total_cmp);
        let after = |t: f64| (processed.len() - processed.partition_point(|m| *m <= t)) as f64;

        let mut counts = Counts {
            new: 0,
            recurring: 0,
            proposed: 0,
            confirmed: 0,
            regressed: 0,
        };
        let rules = self.rules();
        let now = js::iso(started);
        let weights = Weights::of(&config["weights"]);
        let limit = |k: &str| number(config["thresholds"].get(k));
        let (min_sessions, min_value, min_evidence) = (
            limit("minSessions"),
            limit("minValue"),
            limit("minEvidence"),
        );
        let verify_window = number(config.get("verifyWindow"));

        let ids: Vec<String> = ledger["findings"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for id in ids {
            // The paired success is read before the finding is borrowed.
            let kind = ledger["findings"][&id]["kind"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let done_right = texts::get().success_pair[&kind].as_str().map(|pair| {
                let name = format!("{pair}{}", id.get(kind.len()..).unwrap_or_default());
                last_times(&ledger["findings"][&name])
            });
            let paired = done_right.as_ref().map(|d| d.len() as f64);
            let Some(findings) = object(ledger, "findings") else {
                break;
            };
            let Some(f) = findings.get_mut(&id).filter(|f| f.is_object()) else {
                continue;
            };
            let distinct = entries(f).count() as f64;
            let cost_total = entries(f).fold(0.0, |a, s| a + number(s.get("cost")));
            let last_mtime = entries(f).fold(0.0, |a, s| most(a, number(s.get("mtime"))));
            let since = if crate::truthy_number(last_mtime) {
                after(last_mtime)
            } else {
                0.0
            };
            let rate = paired.and_then(|success| {
                let total = distinct + success;
                (total > 0.0).then_some(distinct / total)
            });
            f["distinctSessions"] = num(distinct);
            f["costTotal"] = num(cost_total);
            f["sessionsSinceLastSeen"] = num(since);
            f["rate"] = rate.map_or(Value::Null, num);
            let factors = score_factors(
                &ScoreInput {
                    kind: &kind,
                    distinct_sessions: distinct,
                    cost_total,
                    rate,
                    sessions_since_last_seen: since,
                },
                config,
            );
            let value = score_with_weights(&factors, &weights);
            let evidence = evidence_with_weights(&factors, &weights);
            f["value"] = num(value);
            f["evidence"] = num(evidence);

            if !before.contains_key(&id) {
                counts.new += 1;
            } else if touched.contains(&id) {
                counts.recurring += 1;
            }

            // Kept with nothing left to count only while a rule hangs off it.
            if distinct == 0.0 && text(f, "ruleId").is_empty() {
                findings.shift_remove(&id);
                continue;
            }
            if text(f, "polarity") == "success" {
                f["state"] = if distinct >= min_sessions {
                    "practice".into()
                } else {
                    "observed".into()
                };
                continue;
            }

            // A fingerprint with an active rule belongs to that rule's
            // verification, not to the proposals.
            if text(f, "ruleId").is_empty()
                && matches!(text(f, "state"), "observed" | "proposed" | "report")
                && let Some(owner) = rules.iter().find(|r| {
                    let scope = &r["scope"]["projectId"];
                    text(r, "status") == "active"
                        && !marvin_base::json::truthy(r.get("builtin"))
                        && text(r, "fingerprint") == id
                        && (scope.is_null() || scope.as_str() == Some(project_id))
                })
            {
                f["state"] = "active".into();
                f["ruleId"] = owner["id"].clone();
                f["acceptedAt"] = owner["acceptedAt"].clone();
                remove(f, &["proposedAt"]);
            }

            // What nobody has seen for long is no longer worth a decision.
            let crossed = distinct >= min_sessions
                && value >= min_value
                && evidence >= min_evidence
                && since < SEEN_WITHIN;
            let template = has_template(&kind);
            // A finding back in the pool is judged in the same run.
            let promote = |f: &mut Value, counts: &mut Counts| {
                if !crossed {
                    f["state"] = "observed".into();
                    remove(f, &["proposedAt"]);
                } else if !template {
                    f["state"] = "report".into();
                } else if text(f, "state") != "proposed" {
                    f["state"] = "proposed".into();
                    f["proposedAt"] = now.clone().into();
                    counts.proposed += 1;
                }
            };
            match text(f, "state") {
                "observed" | "proposed" | "report" => promote(f, &mut counts),
                "dismissed" => {
                    let floor = f["dismissedAtSessions"].as_f64().unwrap_or(0.0) * 2.0;
                    if floor > 0.0 && distinct >= floor {
                        f["state"] = "observed".into();
                        remove(f, &["dismissedAt", "dismissReason", "dismissedAtSessions"]);
                        promote(f, &mut counts);
                    }
                }
                "fixed" | "active" | "regressed" | "confirmed" => {
                    let rule_id = text(f, "ruleId");
                    let rule = (!rule_id.is_empty())
                        .then(|| {
                            rules
                                .iter()
                                .find(|r| text(r, "id") == rule_id && text(r, "status") == "active")
                        })
                        .flatten();
                    if rule.is_none() && text(f, "fixedAt").is_empty() {
                        f["state"] = "observed".into();
                        remove(
                            f,
                            &["ruleId", "acceptedAt", "sessionsAfter", "recurrenceAfter"],
                        );
                        promote(f, &mut counts);
                        continue;
                    }
                    // What was changed last is what is judged; a missing date
                    // is no number, and the other one counts.
                    let fixed = crate::date_ms(f.get("fixedAt"));
                    let accepted = rule.map_or(fixed, |rule| {
                        crate::date_ms(rule.get("acceptedAt")).max(fixed)
                    });
                    let sessions_after = after(accepted);
                    // An occurrence after acceptance, not a file touched after it.
                    let recurrence = entries(f)
                        .filter(|s| crate::date_ms(s.get("lastAt")) > accepted)
                        .count() as f64;
                    let hits_before = distinct - recurrence;
                    let processed_before = processed.len() as f64 - sessions_after;
                    f["sessionsAfter"] = num(sessions_after);
                    f["recurrenceAfter"] = num(recurrence);
                    if !f["baseline"].is_object() && processed_before > 0.0 && accepted.is_finite()
                    {
                        f["baseline"] = json!({
                            "at": js::iso(accepted as i64),
                            "hits": num(hits_before),
                            "sessions": num(processed_before),
                            "rate": num(hits_before / processed_before),
                        });
                    }
                    let rate_before = (f["baseline"]["sessions"].as_f64().unwrap_or(0.0) > 0.0)
                        .then(|| number(f["baseline"].get("rate")));
                    let rate_after = if sessions_after > 0.0 {
                        recurrence / sessions_after
                    } else {
                        0.0
                    };
                    f["rateAfter"] = num(rate_after);
                    // Regressed is a rate, not one hit. With no baseline the
                    // question is whether it would be proposed today.
                    let regressed = recurrence >= 2.0
                        && share_of_chances(f, done_right.as_ref(), accepted, sessions_after)
                            >= REGRESSED_MIN_SHARE
                        && match rate_before {
                            None => crossed,
                            Some(before) => before == 0.0 || rate_after >= before / 2.0,
                        };
                    let state = if regressed {
                        counts.regressed += u64::from(text(f, "state") != "regressed");
                        "regressed"
                    } else if sessions_after >= verify_window {
                        counts.confirmed += u64::from(text(f, "state") != "confirmed");
                        "confirmed"
                    } else if rule.is_some() && accepted != fixed {
                        "active"
                    } else {
                        "fixed"
                    };
                    f["state"] = state.into();
                }
                _ => {}
            }
        }
        counts
    }
}
