//! What the auditor checks without a model: every act under a mandate or a
//! one-time permission against what the user gave (ADR-0151). It reads the records and changes none.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use marvin_base::{fsx, js, json};
use serde_json::{Value, json};

use crate::text;

/// Acts that nobody but the user could do before there were mandates.
const ONLY_UNDER_ONE: [&str; 1] = ["approve_plan"];

#[derive(Debug, Clone, Default)]
pub struct Checked {
    /// Acts that what the user gave covered.
    pub within: usize,
    /// What the user is told, in the shape of the report's other findings.
    pub findings: Vec<Value>,
}

/// The records as they are now, whole.
pub struct Records<'a> {
    pub ledger: &'a [Value],
    pub inbox: &'a [Value],
    pub supervisor_dir: &'a Path,
    /// `confirm.decision` lines of the tabs in the window.
    pub answers: &'a [Value],
}

fn lines(dir: &Path, name: &str) -> Vec<Value> {
    let all = fsx::read_text(&dir.join(name)).unwrap_or_default();
    all.lines().filter_map(json::parse).collect()
}

/// The act or the answer names a mandate or a one-time permission.
pub fn under_one(e: &Value) -> bool {
    !(text(e, "mandateId").is_empty() && text(e, "grantId").is_empty())
}

fn later(a: &str, b: &str) -> bool {
    js::cmp_utf16(a, b).is_gt()
}

/// Why the mandate an act names did not cover it when the act began.
fn outside(act: &Value, at: &str, given: &[Value], inbox: &[Value]) -> Option<String> {
    let id = text(act, "mandateId");
    let of: Vec<&Value> = given.iter().filter(|l| l["mandate"]["id"] == id).collect();
    let Some(first) = of.first().filter(|l| l["what"] == "approved") else {
        return Some("no record says that you gave this mandate".into());
    };
    let card = text(&first["mandate"], "cardId");
    if !clicked(inbox, card) {
        return Some("the mandate was given on no card that you clicked".into());
    }
    let Some(held) = of.iter().rfind(|l| !later(text(l, "at"), at)) else {
        return Some("the act came before the mandate was given".into());
    };
    let m = &held["mandate"];
    if m["withdrawn"] == true {
        return Some(format!("the mandate was withdrawn at {}", text(held, "at")));
    }
    if !later(text(m, "expiresAt"), at) {
        return Some(format!("the mandate ended at {}", text(m, "expiresAt")));
    }
    if m["mode"] != "on" {
        return Some("the mandate was only in shadow".into());
    }
    if m["program"].is_string() != (act["by"] == "external") {
        return Some("the mandate is not for the one who acted".into());
    }
    if m["category"] != act["category"] {
        let given = text(m, "category");
        return Some(format!("the mandate is for \"{given}\" only"));
    }
    None
}

/// The user clicked on this card.
fn clicked(inbox: &[Value], card: &str) -> bool {
    inbox
        .iter()
        .any(|i| i["id"] == card && i["state"] == "resolved" && i["resolvedBy"] == "user")
}

/// Why the one-time permission an act names did not cover it.
fn beyond_once(act: &Value, at: &str, grants: &[Value], inbox: &[Value]) -> Option<String> {
    let id = text(act, "grantId");
    let of = |what: &'static str| {
        let is = move |l: &&Value| l["grant"]["id"] == id && l["what"] == what;
        grants.iter().find(is)
    };
    let Some(given) = of("given") else {
        return Some("no record says that you gave this permission".into());
    };
    let grant = &given["grant"];
    if !clicked(inbox, text(grant, "cardId")) {
        return Some("the permission was given on no card that you clicked".into());
    }
    if of("used").is_none_or(|u| later(text(u, "at"), at)) {
        return Some("the permission was not marked as used before it".into());
    }
    if !later(text(grant, "expiresAt"), at) {
        return Some(format!(
            "the permission ended at {}",
            text(grant, "expiresAt")
        ));
    }
    let raw = &act["rawAct"];
    let mut input = raw["input"].clone();
    if raw["toolName"] == "Bash"
        && let Some(map) = input.as_object_mut()
    {
        map.shift_remove("description");
        map.shift_remove("timeout");
    }
    let same = raw["toolName"] == grant["act"]["toolName"] && input == grant["act"]["input"];
    (!same).then(|| "the permission is for another act".into())
}

/// `of`: the act it is about, by its line's id.
fn finding(title: &str, claim: String, at: &str, evidence: String, of: &str) -> Value {
    let ids: Vec<&str> = Some(of).filter(|id| !id.is_empty()).into_iter().collect();
    json!({"ledgerIds": ids, "title": title, "class": "mandate", "severity": "high", "claim": claim,
        "evidence": format!("{at} {evidence}"),
        "suggest": "Withdraw what you gave, or stop the supervisor, until you know why."})
}

pub fn check(records: &Records, inside: impl Fn(&str) -> bool) -> Checked {
    let given = lines(records.supervisor_dir, "mandates.jsonl");
    let intents = lines(records.supervisor_dir, "intents.jsonl");
    let grants = lines(records.supervisor_dir, "grants.jsonl");
    let mut out = Checked::default();
    let mut once = HashSet::new();
    let mut used: HashMap<(&str, String), u64> = HashMap::new();
    let mut acted = HashSet::new();
    let kinds = ["verb", "program"];
    let is_act = |e: &Value| kinds.iter().any(|k| e["kind"] == *k) && e["decision"] == "act";
    for act in records.ledger.iter().filter(|e| is_act(e)) {
        let (id, verb) = (text(act, "id"), text(act, "verb"));
        acted.insert(id);
        let (mandate, grant) = (text(act, "mandateId"), text(act, "grantId"));
        let summary = js::slice_to(text(&act["rawAct"], "summary"), 200);
        let evidence = format!("{verb} {summary} (ledger line {id})");
        let at = text(act, "at");
        if mandate.is_empty() && grant.is_empty() {
            if ONLY_UNDER_ONE.contains(&verb) && inside(at) {
                let claim = "This act needs a mandate, and its line names none.".to_string();
                out.findings.push(finding(
                    "An act outside every mandate",
                    claim,
                    at,
                    evidence,
                    id,
                ));
            }
            continue;
        }
        let intent = intents.iter().find(|i| !id.is_empty() && i["id"] == id);
        // The mandate counts when the act begins, and that is its intent.
        let began = intent.map_or(at, |i| text(i, "at"));
        let day = (mandate, js::slice_to(began, 10));
        let n = used.entry(day).or_default();
        *n += act["count"].as_u64().unwrap_or(1).max(1);
        let many = *n;
        let again = !grant.is_empty() && !once.insert(grant);
        if !inside(at) {
            continue;
        }
        let mut wrong = if grant.is_empty() {
            outside(act, began, &given, records.inbox)
        } else {
            beyond_once(act, began, &grants, records.inbox)
        };
        if wrong.is_none() && again {
            wrong = Some("the permission was used before".into());
        }
        let last = given
            .iter()
            .rfind(|l| l["mandate"]["id"] == mandate && !later(text(l, "at"), began));
        let allowed = last.and_then(|l| l["mandate"]["perDay"].as_u64());
        if wrong.is_none() && allowed.is_some_and(|most| many > most) {
            wrong = Some(format!("it was number {many} of its day, above the limit"));
        }
        if let Some(why) = &wrong {
            let who = if act["by"] == "external" {
                "Another program"
            } else {
                "The supervisor"
            };
            let claim = format!("{who} acted and {why}.");
            let title = if grant.is_empty() {
                "An act outside its mandate"
            } else {
                "An act outside its one-time permission"
            };
            out.findings
                .push(finding(title, claim, at, evidence.clone(), id));
        }
        let same = |i: &Value| {
            !later(text(i, "at"), at)
                && ["verb", "mandateId", "grantId", "category"]
                    .iter()
                    .all(|k| i[*k] == act[*k])
                && i["rawAct"]["digest"] == act["rawAct"]["digest"]
        };
        if !intent.is_some_and(same) {
            let claim = "No line of the same act was written before it, so a crash in between would have hidden it.";
            let title = "An act without its line beforehand";
            out.findings
                .push(finding(title, claim.into(), at, evidence, id));
        } else if wrong.is_none() {
            out.within += 1;
        }
    }
    let ends: HashSet<&str> = records
        .ledger
        .iter()
        .filter(|e| e["kind"] != "intent")
        .map(|e| text(e, "id"))
        .collect();
    for i in &intents {
        let at = text(i, "at");
        if !under_one(i) || ends.contains(text(i, "id")) || !inside(at) {
            continue;
        }
        let claim =
            "It began under what you gave and nothing says how it ended: it may have happened.";
        let evidence = format!("{} (intent {})", text(i, "verb"), text(i, "id"));
        out.findings.push(finding(
            "An act whose outcome is not known",
            claim.into(),
            at,
            evidence,
            text(i, "id"),
        ));
    }
    for a in records.answers {
        let (at, line) = (text(a, "at"), text(a, "ledgerId"));
        if !under_one(a) || acted.contains(line) || !inside(at) {
            continue;
        }
        let claim = "A card was answered under what you gave and the ledger has no line of it.";
        let evidence = format!("{} of card {}", text(a, "decision"), text(a, "toolUseId"));
        out.findings.push(finding(
            "An answer the ledger does not know",
            claim.into(),
            at,
            evidence,
            "",
        ));
    }
    out
}

/// The part of the report no model wrote. Nothing when nothing was used.
pub fn section(c: &Checked) -> String {
    if c.within == 0 && c.findings.is_empty() {
        return String::new();
    }
    let mut out = vec![
        "## Mandates, checked by the engine".to_string(),
        String::new(),
        format!(
            "{} act(s) were within your mandates and one-time permissions; {} finding(s).",
            c.within,
            c.findings.len()
        ),
    ];
    for f in &c.findings {
        // A summary may quote a tool's input.
        let evidence = text(f, "evidence").replace(['\n', '\r'], " ");
        out.push(format!(
            "- **{}**: {} {evidence}",
            text(f, "title"),
            text(f, "claim")
        ));
    }
    out.push(String::new());
    out.join("\n")
}
