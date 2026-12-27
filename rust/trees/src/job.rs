//! `integration-job.ts`: the one integration a project can run at a time, and
//! how far it got.

use marvin_base::js;
use serde_json::{Map, Value, json};

use crate::paths::canonical;
use crate::{Trees, lock};

const JOB_TTL_MS: i64 = 10 * 60_000;

#[derive(Debug, Clone)]
pub struct Job {
    pub fields: Map<String, Value>,
}

impl Job {
    fn running(&self) -> bool {
        self.fields.get("running") == Some(&Value::Bool(true))
    }

    fn finished_at(&self) -> Option<i64> {
        js::date_parse(self.fields.get("finishedAt")?.as_str()?)
    }
}

/// What a step reports; `None` leaves the field, `Some(Value::Null)` removes
/// it as an `undefined` does in JSON.
pub type Patch<'a> = &'a [(&'a str, Value)];

impl Trees {
    pub fn integration_job(&self, work_dir: &str) -> Option<Value> {
        self.integration_job_at(work_dir, js::now_ms())
    }

    /// [`Trees::integration_job`] as it reads at `now_ms`.
    pub fn integration_job_at(&self, work_dir: &str, now_ms: i64) -> Option<Value> {
        let key = canonical(work_dir);
        let mut jobs = lock(&self.inner.jobs);
        let job = jobs.get(&key)?;
        if !job.running() && job.finished_at().is_some_and(|at| now_ms - at > JOB_TTL_MS) {
            jobs.remove(&key);
            return None;
        }
        Some(Value::Object(job.fields.clone()))
    }

    /// `None` when one is already running.
    pub fn start_integration_job(&self, work_dir: &str, kind: &str, total: usize) -> Option<Value> {
        let key = canonical(work_dir);
        let mut jobs = lock(&self.inner.jobs);
        if jobs.get(&key).is_some_and(Job::running) {
            return None;
        }
        let now = js::now_iso();
        let ms = js::now_ms();
        let value = json!({"id": format!("{kind}-{ms}"), "kind": kind, "phase": "preparing",
            "done": 0, "total": total, "startedAt": now, "updatedAt": now, "running": true});
        let fields = value.as_object().cloned().unwrap_or_default();
        jobs.insert(key, Job { fields });
        Some(value)
    }

    pub fn note_integration_progress(&self, work_dir: &str, patch: Patch) {
        let mut jobs = lock(&self.inner.jobs);
        let Some(job) = jobs.get_mut(&canonical(work_dir)) else {
            return;
        };
        if !job.running() {
            return;
        }
        apply(&mut job.fields, patch);
        job.fields.insert("updatedAt".into(), js::now_iso().into());
    }

    pub fn finish_integration_job(
        &self,
        work_dir: &str,
        ok: bool,
        summary: &str,
        branch: Option<&str>,
    ) {
        let mut jobs = lock(&self.inner.jobs);
        let Some(job) = jobs.get_mut(&canonical(work_dir)) else {
            return;
        };
        let now = js::now_iso();
        let fields = &mut job.fields;
        fields.insert("running".into(), false.into());
        fields.insert("finishedAt".into(), now.clone().into());
        fields.insert("updatedAt".into(), now.into());
        fields.insert("ok".into(), ok.into());
        fields.insert("summary".into(), summary.into());
        fields.shift_remove("current");
        if let Some(branch) = branch {
            fields.insert("branch".into(), branch.into());
        }
    }
}

fn apply(fields: &mut Map<String, Value>, patch: Patch) {
    for (key, value) in patch {
        if value.is_null() {
            fields.shift_remove(*key);
        } else {
            fields.insert((*key).to_string(), value.clone());
        }
    }
}
