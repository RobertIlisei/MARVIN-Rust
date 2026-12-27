//! `texts.json`: the original's prompts and tables, copied by `gen_texts.mjs`.

use std::sync::LazyLock;

use serde_json::Value;

pub struct Texts {
    pub default_config: Value,
    pub reliability: Value,
    pub templates: Value,
    pub seeds: Value,
    pub kinds: Vec<String>,
    pub polarity: Value,
    pub success_pair: Value,
    pub units: Value,
    pub extractor_version: u64,
    pub draft_prompt: String,
    pub auditor_prompt: String,
    pub supervisor_auditor_prompt: String,
    pub discover_prompt: String,
}

pub const RAW: &str = include_str!("../texts.json");

static TEXTS: LazyLock<Texts> = LazyLock::new(|| {
    // INFALLIBLE: the file is part of the build and a test reads every field.
    let v: Value = serde_json::from_str(RAW).unwrap_or_default();
    let string = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Texts {
        default_config: v["defaultConfig"].clone(),
        reliability: v["reliability"].clone(),
        templates: v["templates"].clone(),
        seeds: v["seeds"].clone(),
        kinds: v["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect(),
        polarity: v["polarity"].clone(),
        success_pair: v["successPair"].clone(),
        units: v["units"].clone(),
        extractor_version: v["extractorVersion"].as_u64().unwrap_or_default(),
        draft_prompt: string("draftPrompt"),
        auditor_prompt: string("auditorPrompt"),
        supervisor_auditor_prompt: string("supervisorAuditorPrompt"),
        discover_prompt: string("discoverPrompt"),
    }
});

pub fn get() -> &'static Texts {
    &TEXTS
}

/// `kindOf`: the known kind a fingerprint starts with.
pub fn kind_of(fingerprint: &str) -> Option<&str> {
    let kind = fingerprint.split(':').next().unwrap_or_default();
    get().kinds.iter().any(|k| k == kind).then_some(kind)
}
