//! `texts.json`: the prompts and tables of the practice loop. `kinds.json` is
//! laid over it: what is added or changed, and the plain sentences.

use std::sync::LazyLock;

use marvin_base::json;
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
    /// A sentence without internal names for every kind and built-in gate.
    pub say: Value,
    /// What the rule of a kind asks for, in a sentence for the user.
    pub rule: Value,
    /// What a user can do about a kind that proposes no rule.
    pub advice: Value,
    /// Kinds that only MARVIN's developers can act on.
    pub about_marvin: Vec<String>,
    pub draft_prompt: String,
    pub auditor_prompt: String,
    pub supervisor_auditor_prompt: String,
    pub discover_prompt: String,
}

pub const RAW: &str = include_str!("../texts.json");
const OVER: &str = include_str!("../kinds.json");

fn strings(v: &Value) -> impl Iterator<Item = String> + '_ {
    let all = v.as_array().into_iter().flatten();
    all.filter_map(|k| k.as_str().map(str::to_string))
}

static TEXTS: LazyLock<Texts> = LazyLock::new(|| {
    // INFALLIBLE: the file is part of the build and a test reads every field.
    let v: Value = serde_json::from_str(RAW).unwrap_or_default();
    let over: Value = serde_json::from_str(OVER).unwrap_or_default();
    let table = |k: &str| {
        let mut out = json::spread(&v[k]);
        out.extend(json::spread(&over[k]));
        Value::Object(out)
    };
    let mut default_config = v["defaultConfig"].clone();
    let mut scale = json::spread(&default_config["costScale"]);
    scale.extend(json::spread(&over["costScale"]));
    default_config["costScale"] = scale.into();
    let string = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Texts {
        default_config,
        reliability: table("reliability"),
        templates: table("templates"),
        seeds: v["seeds"].clone(),
        kinds: strings(&v["kinds"])
            .chain(strings(&over["kinds"]))
            .collect(),
        polarity: table("polarity"),
        success_pair: v["successPair"].clone(),
        units: table("units"),
        extractor_version: over["extractorVersion"].as_u64().unwrap_or_default(),
        say: over["say"].clone(),
        rule: over["rule"].clone(),
        advice: over["advice"].clone(),
        about_marvin: strings(&over["aboutMarvin"]).collect(),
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

/// What the rule of a finding asks for, in a sentence for the user.
pub(crate) fn rule_say(fingerprint: &str) -> Option<String> {
    let (kind, name) = fingerprint.split_once(':').unwrap_or((fingerprint, ""));
    let say = get().rule[kind].as_str()?;
    Some(say.replace("{name}", name))
}

/// The template of the rule a finding becomes, about the finding's own skill.
pub(crate) fn template_of(finding: &Value) -> Value {
    let template = &get().templates[crate::text(finding, "kind")];
    let raw = template.to_string();
    let name = crate::text(finding, "id").split_once(':');
    let Some((_, name)) = name.filter(|_| raw.contains("{name")) else {
        return template.clone();
    };
    // A skill's name has no character that JSON would have to escape.
    let raw = raw
        .replace("{name as a pattern}", &name.replace('.', "\\\\."))
        .replace("{name}", name);
    serde_json::from_str(&raw).unwrap_or(Value::Null)
}
