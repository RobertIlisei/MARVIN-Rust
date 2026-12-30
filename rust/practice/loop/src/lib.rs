//! The practice loop (`practice.ts`, `practice-extractors.ts`, `practice-fit.ts`,
//! `practice-draft.ts`), the session auditor, skill discovery and the commit
//! message route.
//!
//! The loop reads transcripts and writes only below `<data>/practice/`. A rule
//! is created, changed or adopted only by the verbs the user's click reaches;
//! a run never touches `rules.json`.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub mod actions;
pub mod audit;
pub mod audit_mandates;
pub mod audit_supervisor;
pub mod choice;
pub mod commit;
pub mod corrections;
pub mod discover;
pub mod draft;
pub mod extract;
pub mod fit;
pub mod model;
pub mod own;
pub mod project_line;
pub mod routes;
pub mod run;
pub mod schedule;
pub mod texts;
pub mod trial;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{file_lock, fsx, js, json};
use marvin_practice::{Rules, store};
use serde_json::{Map, Value};

/// The practice files of one data folder.
pub struct Store {
    pub data: DataDir,
    pub rules: Arc<Rules>,
    areas: marvin_graph::areas::Cache,
    memo: marvin_graph::read::Memo,
    env: Vec<(String, String)>,
}

impl Store {
    pub fn new(data: DataDir) -> Store {
        let rules = Arc::new(Rules::new(&data.0));
        Store {
            data,
            rules,
            areas: Default::default(),
            memo: Default::default(),
            env: std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect(),
        }
    }

    /// The areas of a project, from its code graph.
    pub fn areas(&self, project_id: &str) -> Option<Arc<marvin_graph::areas::Areas>> {
        let dir = draft::work_dir(self, project_id)?;
        let path = dir.join("graphify-out/graph.json");
        marvin_graph::areas::discover(&self.areas, &self.memo, &self.env, path.to_str()?)
    }

    pub fn dir(&self) -> PathBuf {
        self.data.0.join("practice")
    }

    fn config_path(&self) -> PathBuf {
        self.dir().join("config.json")
    }

    /// Nothing for an id that may not name a folder.
    pub fn ledger_path(&self, project_id: &str) -> Option<PathBuf> {
        is_safe_project_dir(project_id).then(|| self.dir().join(project_id).join("ledger.json"))
    }

    /// Every project that has a ledger on disk.
    pub fn ledger_projects(&self) -> Vec<String> {
        let dir = self.dir();
        fsx::read_dir_names(&dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|name| {
                let project = dir.join(name);
                std::fs::symlink_metadata(&project).is_ok_and(|m| m.is_dir())
                    && project.join("ledger.json").exists()
            })
            .collect()
    }

    pub fn config(&self) -> Value {
        self.config_of(read_json(&self.config_path()))
    }

    fn config_of(&self, held: Option<Value>) -> Value {
        let raw = held.unwrap_or_else(|| Value::Object(Map::new()));
        let defaults = &texts::get().default_config;
        let mut out = json::spread(defaults);
        // ADR-0136: opt-in; an install whose loop ran before there was a choice
        // keeps it on.
        out.insert(
            "enabled".into(),
            (!self.ledger_projects().is_empty()).into(),
        );
        // One damaged value costs that value, never the whole of it.
        out.extend(like(defaults, &raw));
        for key in ["weights", "thresholds", "costScale"] {
            let mut merged = json::spread(&defaults[key]);
            merged.extend(like(&defaults[key], &out[key]));
            // Every value of the three is a number, known or not.
            merged.retain(|_, v| v.is_number());
            if key == "thresholds" {
                whole(&mut merged, &defaults[key], "minSessions");
            }
            out.insert(key.into(), Value::Object(merged));
        }
        for key in ["hour", "verifyWindow", "windowDays"] {
            whole(&mut out, defaults, key);
        }
        if out.get("fit").is_some_and(|fit| !is_fit(fit)) {
            out.remove("fit");
        }
        Value::Object(out)
    }

    pub fn write_config(&self, patch: &Value) -> io::Result<Value> {
        let _held = file_lock::hold(&self.config_path())?;
        let next = self.config_of(store::read(&self.config_path())?);
        let mut merged = json::spread(&next);
        merged.extend(json::spread(patch));
        for key in ["weights", "thresholds", "costScale"] {
            let mut part = json::spread(&next[key]);
            part.extend(json::spread(&patch[key]));
            merged.insert(key.into(), Value::Object(part));
        }
        let hour = round(number(merged.get("hour"))).clamp(0.0, 23.0);
        merged.insert("hour".into(), num(hour));
        let window = round(number(merged.get("windowDays")));
        merged.insert("windowDays".into(), num(window.max(1.0)));
        let merged = Value::Object(merged);
        store::write(&self.config_path(), &merged)?;
        Ok(merged)
    }

    /// ADR-0136: a ledger without a stored choice means on, so the first one of
    /// this machine is written with the choice beside it.
    fn stay_off(&self) -> io::Result<()> {
        if !self.ledger_projects().is_empty() {
            return Ok(());
        }
        let path = self.config_path();
        let _held = file_lock::hold(&path)?;
        let held = fsx::read_to_change(&path, Value::is_object).map_err(io::Error::other)?;
        let mut raw = json::spread(&held.unwrap_or_default());
        if raw.get("enabled").is_some_and(Value::is_boolean) {
            return Ok(());
        }
        raw.insert("enabled".into(), false.into());
        store::write(&path, &Value::Object(raw))
    }

    /// The ledger of a project; a new one when there is none or it is no JSON.
    /// What is in a file that is JSON stays, whatever its shape.
    pub fn ledger(&self, project_id: &str) -> Value {
        let held = self.ledger_path(project_id).and_then(|p| read_json(&p));
        ledger_of(project_id, held)
    }

    /// Read, change and write a ledger with no other writer in between.
    /// `change` says whether to write. The file written is the asked
    /// project's, whatever the `projectId` inside it says.
    pub fn update_ledger<T>(
        &self,
        project_id: &str,
        change: impl FnOnce(&mut Value) -> (T, bool),
    ) -> io::Result<T> {
        let path = self
            .ledger_path(project_id)
            .ok_or_else(|| io::Error::other("unsafe project id"))?;
        let _held = file_lock::hold(&path)?;
        let mut ledger = ledger_of(project_id, store::read(&path)?);
        let (answer, changed) = change(&mut ledger);
        if changed {
            self.stay_off()?;
            store::write(&path, &ledger)?;
        }
        Ok(answer)
    }

    pub fn rules(&self) -> Vec<Value> {
        self.rules.read()
    }
}

/// Where the original's pass throws on a ledger, and so leaves the file.
pub(crate) fn broken() -> io::Error {
    io::Error::other("Cannot convert undefined or null to object")
}

pub(crate) fn new_ledger(project_id: &str) -> Value {
    serde_json::json!({
        "version": 1,
        "projectId": project_id,
        "extractorVersion": texts::get().extractor_version,
        "watermarks": {},
        "findings": {},
        "runs": [],
    })
}

/// What `held` says, without the values that are of another kind than the
/// default of the same name.
fn like(defaults: &Value, held: &Value) -> Map<String, Value> {
    let mut held = json::spread(held);
    held.retain(|key, v| {
        defaults
            .get(key)
            .is_none_or(|d| std::mem::discriminant(d) == std::mem::discriminant(v))
    });
    held
}

fn whole(held: &mut Map<String, Value>, defaults: &Value, key: &str) {
    let n = num(round(number(held.get(key))));
    let n = if n.is_i64() { n } else { defaults[key].clone() };
    held.insert(key.into(), n);
}

/// Where the weights came from, as `apply_fit` writes it.
fn is_fit(fit: &Value) -> bool {
    ["at", "method"].iter().all(|k| fit[*k].is_string())
        && ["samples", "labelled"].iter().all(|k| fit[*k].is_i64())
        && fit["rho"].is_number()
}

fn ledger_of(project_id: &str, held: Option<Value>) -> Value {
    match held {
        None => new_ledger(project_id),
        Some(l) if l.is_object() => l,
        Some(_) => serde_json::json!({ "projectId": project_id }),
    }
}

fn read_json(path: &std::path::Path) -> Option<Value> {
    fsx::read_text(path).ok().and_then(|t| json::parse(&t))
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A field as the original's arithmetic sees it: `NaN` when it is no number.
pub(crate) fn number(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(f64::NAN)
}

/// `Math.round`.
pub(crate) fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// A number as `JSON.stringify` writes it: whole values without a point,
/// `NaN` as `null`.
pub(crate) fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() <= 9_007_199_254_740_991.0 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

pub(crate) fn date_ms(value: Option<&Value>) -> f64 {
    value
        .and_then(Value::as_str)
        .and_then(js::date_parse)
        .map_or(f64::NAN, |ms| ms as f64)
}

pub(crate) fn truthy_number(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}
