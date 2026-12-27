//! `practice-fit.ts`: score weights fitted to what happened to past findings.
//! Coordinate descent over a fixed grid; only `apply` writes.

use marvin_base::js;
use marvin_base::paths::is_safe_project_dir;
use serde_json::{Value, json};

use crate::run::{Factors, ScoreInput, Weights, score_factors, score_with_weights};
use crate::{Store, number, round, text, texts};

pub const MIN_LABELLED: usize = 8;
const GRID: [f64; 12] = [
    0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.55, 0.6,
];

#[derive(Debug, Clone)]
pub struct Sample {
    pub factors: Factors,
    pub label: Option<f64>,
    pub cost_share: f64,
}

fn label_of(state: &str) -> Option<f64> {
    match state {
        "confirmed" | "fixed" => Some(1.0),
        "regressed" => Some(0.5),
        "dismissed" => Some(0.0),
        _ => None,
    }
}

fn rank(xs: &[f64]) -> Vec<f64> {
    let mut order: Vec<(f64, usize)> = xs.iter().copied().zip(0..).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![0.0; xs.len()];
    let mut i = 0;
    for tie in order.chunk_by(|a, b| a.0 == b.0) {
        let r = (2 * i + tie.len() - 1) as f64 / 2.0 + 1.0;
        for (_, at) in tie {
            if let Some(slot) = out.get_mut(*at) {
                *slot = r;
            }
        }
        i += tie.len();
    }
    out
}

pub fn spearman(a: &[f64], b: &[f64]) -> f64 {
    if a.len() != b.len() || a.len() < 3 {
        return 0.0;
    }
    let (ra, rb) = (rank(a), rank(b));
    let n = a.len() as f64;
    let mean = |r: &[f64]| r.iter().sum::<f64>() / n;
    let (ma, mb) = (mean(&ra), mean(&rb));
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for (x, y) in ra.iter().zip(&rb) {
        let (x, y) = (x - ma, y - mb);
        num += x * y;
        da += x * x;
        db += y * y;
    }
    let den: f64 = f64::sqrt(da * db);
    if den == 0.0 { 0.0 } else { num / den }
}

/// The five weights that add up; decay is left alone.
fn positive(w: &mut Weights) -> [&mut f64; 5] {
    [
        &mut w.recurrence,
        &mut w.cost,
        &mut w.rate,
        &mut w.reliability,
        &mut w.actionability,
    ]
}

fn normalise(mut w: Weights) -> Weights {
    let mut sum: f64 = positive(&mut w).iter().map(|x| **x).sum();
    if sum == 0.0 || sum.is_nan() {
        sum = 1.0;
    }
    for x in positive(&mut w) {
        *x = round(*x / sum * 1000.0) / 1000.0;
    }
    w
}

pub fn fit_weights(samples: &[Sample], current: Weights) -> Value {
    let labelled = samples.iter().filter(|s| s.label.is_some()).count();
    let use_labels = labelled >= MIN_LABELLED;
    let pool: Vec<&Sample> = samples
        .iter()
        .filter(|s| !use_labels || s.label.is_some())
        .collect();
    let target: Vec<f64> = pool
        .iter()
        .map(|s| s.label.filter(|_| use_labels).unwrap_or(s.cost_share))
        .collect();
    let objective = |w: &Weights| {
        let scores: Vec<f64> = pool
            .iter()
            .map(|s| score_with_weights(&s.factors, w))
            .collect();
        spearman(&scores, &target)
    };
    let before = objective(&current);
    let mut best = normalise(current);
    let mut best_rho = objective(&best);
    for _ in 0..3 {
        for k in 0..5 {
            for v in GRID {
                let mut candidate = best;
                if let Some(x) = positive(&mut candidate).into_iter().nth(k) {
                    *x = v;
                }
                let candidate = normalise(candidate);
                let rho = objective(&candidate);
                if rho > best_rho + 1e-9 {
                    best_rho = rho;
                    best = candidate;
                }
            }
        }
    }
    let three = |x: f64| crate::num(round(x * 1000.0) / 1000.0);
    json!({
        "weights": best.to_json(),
        "method": if use_labels { "spearman-labels" } else { "rank-cost-share" },
        "samples": samples.len(),
        "labelled": labelled,
        "rhoBefore": three(before),
        "rhoAfter": three(best_rho),
        "current": current.to_json(),
    })
}

impl Store {
    /// The failure findings of the named projects, or of every one with a
    /// ledger. A name that is no project folder is left out.
    pub fn fit_samples(&self, project_ids: &[String], config: &Value) -> Vec<Sample> {
        let named = if project_ids.is_empty() {
            self.ledger_projects()
        } else {
            let safe = project_ids.iter().filter(|p| is_safe_project_dir(p));
            safe.cloned().collect()
        };
        let mut raw = Vec::new();
        for project in named {
            let ledger = self.ledger(&project);
            for f in ledger["findings"]
                .as_object()
                .into_iter()
                .flat_map(serde_json::Map::values)
            {
                let kind = text(f, "kind");
                if texts::get().polarity[kind] != "failure" {
                    continue;
                }
                let factors = score_factors(
                    &ScoreInput {
                        kind,
                        distinct_sessions: number(f.get("distinctSessions")),
                        cost_total: number(f.get("costTotal")),
                        rate: f["rate"].as_f64(),
                        sessions_since_last_seen: f["sessionsSinceLastSeen"]
                            .as_f64()
                            .unwrap_or(0.0),
                    },
                    config,
                );
                let scale = match config["costScale"].get(kind) {
                    None | Some(Value::Null) => 1.0,
                    some => number(some),
                };
                raw.push((
                    factors,
                    label_of(text(f, "state")),
                    number(f.get("costTotal")) / scale,
                ));
            }
        }
        let mut total: f64 = raw.iter().fold(0.0, |a, r| a + r.2);
        if total == 0.0 || total.is_nan() {
            total = 1.0;
        }
        raw.into_iter()
            .map(|(factors, label, cost)| Sample {
                factors,
                label,
                cost_share: cost / total,
            })
            .collect()
    }

    pub fn fit(&self, project_ids: &[String]) -> Value {
        let config = self.config();
        let samples = self.fit_samples(project_ids, &config);
        fit_weights(&samples, Weights::of(&config["weights"]))
    }

    /// The user's click on the fitted weights.
    pub fn apply_fit(&self, fit: &Value) -> std::io::Result<Value> {
        self.write_config(&json!({
            "weights": fit["weights"],
            "fit": {
                "at": js::now_iso(), "samples": fit["samples"], "labelled": fit["labelled"],
                "method": fit["method"], "rho": fit["rhoAfter"],
            },
        }))
    }
}
