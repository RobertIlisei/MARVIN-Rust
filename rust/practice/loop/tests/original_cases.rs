//! The original's extractor cases (`practice.test.ts`, `practice-v10.test.ts`):
//! every transcript, plan and todo list they use, with the original's whole
//! answer. Written by `difftest/record.sh`; the words are invented there.

#![allow(clippy::unwrap_used)]

use marvin_graph::areas::{Area, Areas};
use marvin_practice::{classify_plan, plan_steps_of};
use marvin_practice_loop::extract::{self, Options, parse_session};
use serde_json::{Value, json};

fn areas(v: &Value) -> Option<Areas> {
    let words = |v: &Value| {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect()
    };
    Some(Areas {
        file_count: v["fileCount"].as_u64()? as usize,
        areas: v["areas"]
            .as_array()?
            .iter()
            .map(|a| Area {
                name: a["name"].as_str().unwrap_or_default().into(),
                files: a["files"].as_u64().unwrap_or_default() as usize,
                vocab: words(&a["vocab"]),
                structural: words(&a["structural"]),
            })
            .collect(),
    })
}

#[test]
fn the_originals_cases_answer_as_there() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/cases.json")).unwrap();
    assert!(cases.len() >= 100);
    let mut wrong = Vec::new();
    for case in &cases {
        let (got, want) = match case["fn"].as_str().unwrap() {
            "extract" => {
                let id = case["id"].as_str().unwrap();
                let session = parse_session(id, case["raw"].as_str().unwrap());
                let areas = areas(&case["opts"]["areas"]);
                let options = Options {
                    turn_overbudget_usd: case["opts"]["turnOverbudgetUsd"].as_f64().unwrap_or(10.0),
                    areas: areas.as_ref(),
                };
                let got: Vec<Value> = extract::extract_all(&session, &options)
                    .iter()
                    .map(|o| o.to_json(id))
                    .collect();
                (json!(got), case["answer"].clone())
            }
            "plan" => {
                let steps: Vec<String> = serde_json::from_value(case["steps"].clone()).unwrap();
                let plan = classify_plan(&steps, areas(&case["areas"]).as_ref());
                let got = json!({
                    "shape": plan.shape.as_str(), "layersPerStep": plan.layers_per_step,
                    "layers": plan.layers, "firstCrossStep": plan.first_cross_step,
                });
                (got, case["answer"].clone())
            }
            _ => (json!(plan_steps_of(&case["todos"])), case["answer"].clone()),
        };
        if got != want {
            wrong.push(format!("{}\n  got  {got}\n  want {want}", case["test"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_texts_are_the_originals() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if !here.join("../../../sidecar").exists() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("texts.json");
    let run = std::process::Command::new("node")
        .arg(here.join("gen_texts.mjs"))
        .arg(&out)
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap();
    assert_eq!(read(&out), read(&here.join("texts.json")));
}
