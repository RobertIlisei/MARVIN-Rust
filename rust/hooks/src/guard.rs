//! What the closing turn still owes (`workflow-guard.ts`).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use indexmap::IndexSet;
use marvin_base::js;
use serde_json::Value;

use crate::texts;
use crate::util::{BOL, fancy, fill, re};

pub const OWN_CONSEQUENCE_MAX_BLOCKS: u32 = 2;
const LABEL_UNITS: usize = 120;
const LABELS_MAX: usize = 20;

fn label(item: &Value, untitled: &str) -> String {
    let text = |key| {
        item.get(key)
            .and_then(Value::as_str)
            .map(js::trim)
            .filter(|s| !s.is_empty())
    };
    let label = text("content").or_else(|| text("activeForm"));
    js::slice_to(label.unwrap_or(untitled), LABEL_UNITS)
}

fn open(item: &Value) -> bool {
    (item.is_object() || item.is_array())
        && item.get("status").and_then(Value::as_str) != Some("completed")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The items of a `TodoWrite` payload that are not completed.
pub fn open_todos(todos: &Value) -> Vec<String> {
    list(todos)
        .iter()
        .filter(|t| open(t))
        .take(LABELS_MAX)
        .map(|t| label(t, "(untitled item)"))
        .collect()
}

/// The open steps of the active plan, or of every plan when none is.
pub fn open_plan_steps(state: &Value) -> Vec<String> {
    let plans: Vec<&Value> = list(&state["plans"])
        .iter()
        .filter(|p| p.is_object() || p.is_array())
        .collect();
    let active: Vec<&Value> = match state.get("activePlanId").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => plans
            .iter()
            .filter(|p| p.get("id").and_then(Value::as_str) == Some(id))
            .copied()
            .collect(),
        _ => Vec::new(),
    };
    let scope = if active.is_empty() { plans } else { active };
    scope
        .iter()
        .flat_map(|p| list(&p["steps"]))
        .filter(|s| open(s))
        .take(LABELS_MAX)
        .map(|s| label(s, "(untitled step)"))
        .collect()
}

/// A `## Scope of Done` section with bullets and none of them ticked.
pub fn scope_of_done_entirely_unticked(markdown: &str) -> bool {
    static SECTION: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        let ws = js::WS;
        let end = r"[\n\r\x{2028}\x{2029}]";
        fancy(&format!(
            r"(?:\A|(?<={end}))#{{1,6}}{ws}+(?:[sS][cC][oO][pP][eE] [oO][fF] [dD][oO][nN][eE])(?![0-9A-Za-z_])[^\n]*\n([\s\S]*?)(?=(?<={end})#{{1,6}}{ws}|\z)"
        ))
    });
    static UNTICKED: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"{BOL}{ws}*[-*]{ws}*\[{ws}\]", ws = js::WS)));
    static TICKED: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"{BOL}{ws}*[-*]{ws}*\[[xX]\]", ws = js::WS)));
    let section = SECTION
        .captures(markdown)
        .ok()
        .flatten()
        .and_then(|c| c.get(1))
        .map_or("", |m| m.as_str());
    UNTICKED.is_match(section) && !TICKED.is_match(section)
}

pub fn merge_open_items(spine: &[String], batch: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    spine
        .iter()
        .chain(batch)
        .filter(|label| {
            let key = js::trim(label).to_lowercase();
            !key.is_empty() && seen.insert(key)
        })
        .take(LABELS_MAX)
        .cloned()
        .collect()
}

const GENERIC_BASENAMES: [&str; 21] = [
    "index.ts",
    "index.tsx",
    "index.js",
    "route.ts",
    "page.tsx",
    "layout.tsx",
    "types.ts",
    "utils.ts",
    "README.md",
    "package.json",
    "tsconfig.json",
    "pom.xml",
    "build.gradle",
    "Makefile",
    "INDEX.md",
    "CHANGELOG.md",
    "settings.json",
    "config.ts",
    "main.ts",
    "App.tsx",
    "app.ts",
];

/// The names a backlog item would use for what this branch touched.
pub fn own_change_tokens(files: &[String], branch: Option<&str>) -> Vec<String> {
    static ADR: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"(?:^|/)docs/(?:adr|decisions)/([0-9]{4})-"));
    static MARVIN: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(^|/)\.marvin/"));
    let mut out: IndexSet<String> = IndexSet::new();
    for f in files {
        let rel = f.strip_prefix("./").unwrap_or(f);
        if let Some(adr) = ADR.captures(rel) {
            out.insert(format!("ADR-{}", &adr[1]));
            continue;
        }
        if MARVIN.is_match(rel) {
            continue;
        }
        out.insert(rel.to_string());
        let base = rel.rsplit('/').next().unwrap_or(rel);
        if js::len(base) >= 8 && !GENERIC_BASENAMES.contains(&base) {
            out.insert(base.to_string());
        }
        let stem = match base.rfind('.') {
            Some(i) if i + 1 < base.len() => base.get(..i).unwrap_or(base),
            _ => base,
        };
        if js::len(stem) >= 10 && stem.contains(|c: char| c.is_ascii_uppercase()) {
            out.insert(stem.to_string());
        }
    }
    if let Some(branch) = branch.filter(|b| js::len(b) >= 12) {
        out.insert(branch.to_string());
    }
    out.into_iter().collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedItem {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnConsequence {
    pub id: String,
    pub title: String,
    pub because: String,
}

/// The parked items that name something this branch changed.
pub fn own_change_consequences(
    items: &[ParkedItem],
    files: &[String],
    branch: Option<&str>,
) -> Vec<OwnConsequence> {
    let tokens: Vec<(String, regex::Regex)> = own_change_tokens(files, branch)
        .into_iter()
        .filter_map(|t| {
            let flags = if t.starts_with("ADR-") { "i" } else { "" };
            let pattern = format!(
                "(^|[^A-Za-z0-9_])(?{flags}-u:{})($|[^A-Za-z0-9_])",
                regex::escape(&t)
            );
            regex::Regex::new(&pattern).ok().map(|re| (t, re))
        })
        .collect();
    items
        .iter()
        .filter_map(|item| {
            let text = format!("{}\n{}", item.title, item.body);
            let (token, _) = tokens.iter().find(|(_, re)| re.is_match(&text))?;
            // An empty first hit counts as none, as in the original.
            if token.is_empty() {
                return None;
            }
            Some(OwnConsequence {
                id: item.id.clone(),
                title: js::slice_to(&item.title, 100),
                because: token.clone(),
            })
        })
        .take(12)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handover {
    pub who: String,
    pub reason: String,
}

/// `Handed over: <id> to <who> — <reason>` lines, the first per id.
pub fn parse_handovers(text: &str) -> HashMap<String, Handover> {
    static LINE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        let ws = js::WS;
        let nws = format!("[^{}", ws.trim_start_matches('['));
        let dot = js::DOT;
        let end = r"(?=[\n\r\x{2028}\x{2029}]|\z)";
        fancy(&format!(
            r"{BOL}{ws}*(?:[-*>]{ws}+)?(?:\*\*)?(?:[hH][aA][nN][dD][eE][dD] [oO][vV][eE][rR])(?:\*\*)?{ws}*:(?:\*\*)?{ws}*`?([A-Za-z0-9][A-Za-z0-9._-]*)`?{ws}+(?:[tT][oO]){ws}+({nws}{dot}*?){ws}+(?:—|–|--?){ws}+({nws}{dot}{{2,}}){end}"
        ))
    });
    let mut out = HashMap::new();
    for m in LINE.captures_iter(text).map_while(Result::ok) {
        let group = |i| m.get(i).map_or("", |g| g.as_str());
        out.entry(group(1).to_string()).or_insert_with(|| Handover {
            who: js::trim(group(2)).to_string(),
            reason: js::trim(group(3)).to_string(),
        });
    }
    out
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Partition {
    pub ask: Vec<OwnConsequence>,
    pub handed_over: Vec<(OwnConsequence, Handover)>,
    pub bypassed: Vec<OwnConsequence>,
}

pub fn partition_own_consequences(
    own: &[OwnConsequence],
    final_text: &str,
    blocks: &HashMap<String, u32>,
    max_blocks: u32,
) -> Partition {
    let handovers = parse_handovers(final_text);
    let mut out = Partition::default();
    for item in own {
        if let Some(h) = handovers.get(&item.id) {
            out.handed_over.push((item.clone(), h.clone()));
        } else if blocks.get(&item.id).copied().unwrap_or(0) >= max_blocks {
            out.bypassed.push(item.clone());
        } else {
            out.ask.push(item.clone());
        }
    }
    out
}

#[derive(Debug, Default, Clone)]
pub struct WorkflowGap {
    pub open_todos: Vec<String>,
    pub unticked_adrs: Vec<String>,
    pub open_conditions: Vec<String>,
    pub untagged_close: bool,
    pub own_consequences: Vec<OwnConsequence>,
}

pub fn has_workflow_gap(gap: &WorkflowGap) -> bool {
    !gap.open_todos.is_empty()
        || !gap.unticked_adrs.is_empty()
        || !gap.open_conditions.is_empty()
        || !gap.own_consequences.is_empty()
}

fn quoted(list: &[String]) -> String {
    let quoted: Vec<String> = list.iter().map(|t| format!("\"{t}\"")).collect();
    quoted.join(", ")
}

/// The reason and the prompt of the turn that reconciles.
pub fn build_reconcile_prompt(gap: &WorkflowGap) -> (String, String) {
    let mut lines = Vec::new();
    if !gap.open_todos.is_empty() {
        lines.push(fill(texts::R_TODOS, &[&quoted(&gap.open_todos)]));
    }
    if !gap.unticked_adrs.is_empty() {
        lines.push(fill(texts::R_ADRS, &[&gap.unticked_adrs.join(", ")]));
    }
    if !gap.open_conditions.is_empty() {
        lines.push(format!(
            "{}{}",
            texts::R_CONDITIONS,
            quoted(&gap.open_conditions)
        ));
    }
    let own = &gap.own_consequences;
    if !own.is_empty() {
        let names: Vec<String> = own
            .iter()
            .map(|o| format!("`{}` (names {})", o.id, o.because))
            .collect();
        lines.push(format!("{}{}", texts::R_OWN, names.join(", ")));
    }
    let mut prompt = fill(texts::R_PROMPT, &[&lines.join("\n")]);
    if gap.untagged_close {
        prompt.push_str(texts::R_UNTAGGED);
    }
    if !gap.open_conditions.is_empty() {
        prompt.push_str(texts::R_CONDITION_HOW);
    }
    if !own.is_empty() {
        let max = OWN_CONSEQUENCE_MAX_BLOCKS.to_string();
        prompt.push_str(&fill(texts::R_OWN_HOW, &[&max]));
    }
    let reason = if !own.is_empty() {
        texts::R_REASON_OWN
    } else if !gap.open_conditions.is_empty() {
        texts::R_REASON_CONDITIONS
    } else {
        texts::R_REASON_PLAIN
    };
    (reason.to_string(), prompt)
}
