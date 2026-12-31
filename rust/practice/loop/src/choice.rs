//! Which working rules a project has (ADR-0158): what the pane shows about
//! them, and the one request that changes them.

use marvin_files::reply::{Reply, stop};
use marvin_files::routes::body_of;
use marvin_practice::BuiltinGate;
use marvin_practice::sets::{
    Change, Choice, Set, Start, WORKING_RULES, Working, is_counted, levels,
};
use serde_json::{Map, Value, json};

use crate::actions::RulePatch;
use crate::routes::{answer, failed, project_id};
use crate::{Store, text, texts};

const REVIEW: &str = "builtin:ship-review";
/// What the user reads before the review before a commit goes off.
pub const NO_REVIEW: &str = "Without this rule nothing reviews a commit that changes sign-in, \
    credentials, CI or migrations. MARVIN's own protection stays on: it still asks before it \
    pushes or merges, and it still guards your secrets.";

/// And before it stops only twice.
pub const REVIEW_GIVES_WAY: &str = "With this a commit that changes sign-in, credentials, CI or \
    migrations passes without a review after two refusals in a turn. As built it waits for the \
    review. MARVIN's own protection stays on: it still asks before it pushes or merges, and it \
    still guards your secrets.";

/// How well the review holds on sign-in, credentials, CI and migrations.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    None,
    Twice,
    Always,
}

fn hold(gate: &BuiltinGate) -> Hold {
    match gate.brake.as_deref() {
        _ if !gate.stops() => Hold::None,
        Some("twice") => Hold::Twice,
        _ => Hold::Always,
    }
}

/// What to say when a change makes the review hold less.
fn weaker(before: Hold, after: Hold) -> Option<&'static str> {
    (after < before).then_some(match after {
        Hold::None => NO_REVIEW,
        _ => REVIEW_GIVES_WAY,
    })
}

/// What to say when an edit of the review's row in the rule table makes it hold
/// less. That row is the rule wherever the table counts.
pub(crate) fn row_warning(store: &Store, id: &str, patch: &RulePatch) -> Option<&'static str> {
    if id != REVIEW {
        return None;
    }
    let before = store.rules.builtin(id);
    let mut after = before.clone();
    if let Some(tier) = patch.tier {
        after.tier = tier.into();
    }
    if let Some(status) = patch.status {
        after.off = status == "retired";
    }
    weaker(hold(&before), hold(&after))
}

/// The 409 that asks the user for a second word.
pub(crate) fn asks(warning: &str) -> Reply {
    Reply::json(
        409,
        &json!({ "ok": false, "error": warning, "needsConfirm": true }),
    )
}

/// The working rule a finding is about, by the id of the finding.
pub(crate) fn rule_of(id: &str) -> Option<&'static str> {
    let mut parts = id.split(':');
    let kind = parts.next().unwrap_or_default();
    Some(match kind {
        "hook.deny.repeated" => match parts.next().unwrap_or_default() {
            "graphify-first" => "builtin:graphify-first",
            "graph-drift" => "builtin:graph-drift-deny",
            "advisor-on-adr-trigger" => "builtin:advisor-on-adr",
            "advisor-verdict" => "builtin:advisor-verdict",
            "ship-review" => REVIEW,
            "ship-impact" => "builtin:ship-impact",
            "graph-pointer" => "builtin:graph-pointer",
            "plan-spine" => "builtin:plan-spine",
            "skills-first" => "builtin:skills-first",
            _ => return None,
        },
        "graph.first.skipped" | "graph.first.followed" => "builtin:graphify-first",
        "ship.unreviewed" | "ship.reviewed" | "review.ignored" | "review.acted" => REVIEW,
        "scope.met.missing" | "scope.met.present" => "builtin:scope-met",
        "plan.stale" | "plan.kept" | "turn.stalled" | "turn.continued" => "builtin:plan-upkeep",
        "plan.horizontal" | "plan.vertical" => "builtin:plan-first",
        "skill.named.unused" => "builtin:skills-named",
        "skill.bypassed" | "skill.invoked" => "builtin:skill-moments",
        "command.retried" | "command.adapted" => "builtin:command-retry",
        _ => return None,
    })
}

/// The working rule that already takes care of a finding, as the pane says it.
/// Advice does not, and the review rule does not see what became of what a
/// review found. Beside a rule of the user's a reminder is not enough.
pub(crate) fn covered_by(store: &Store, project: &str, f: &Value) -> Option<Value> {
    let id = text(f, "id");
    let rule = rule_of(id).filter(|_| !id.starts_with("review."))?;
    let gate = store.rules.gate(project, rule);
    let reminds = !gate.off && gate.tier == "nudge" && text(f, "ruleId").is_empty();
    (gate.stops() || reminds).then(|| texts::get().say[rule].clone())
}

/// What holds in place of a level the user chose and the rule does not have.
fn instead(level: &str, gate: &BuiltinGate, w: &Working) -> String {
    let does = match (gate.tier.as_str(), w.passes) {
        ("prompt", _) => "It is advice",
        ("nudge", _) => "It reminds",
        _ if gate.always() => "It stops every time",
        (_, "session") => "It stops twice in a session",
        (_, "twice") => "It stops up to twice per turn",
        _ => "It stops once per turn",
    };
    missing(level, does)
}

pub(crate) fn missing(level: &str, does: &str) -> String {
    let level = match level {
        "deny" => "Stop",
        "nudge" => "Remind",
        _ => "Advice",
    };
    format!("“{level}” isn't available for this rule. {does}. You can switch it off.")
}

fn shown(choice: Choice) -> Value {
    json!({ "set": choice.set.as_str(), "from": choice.from.as_str(), "chosen": choice.chosen })
}

/// The projects with a session: a new default is not theirs.
fn known_projects(store: &Store) -> Vec<String> {
    let Ok(folders) = std::fs::read_dir(store.data.0.join("sessions")) else {
        return Vec::new();
    };
    let has_session = |dir: &std::path::Path| {
        std::fs::read_dir(dir).is_ok_and(|files| {
            files
                .flatten()
                .any(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        })
    };
    let mut out: Vec<String> = folders
        .flatten()
        .filter(|d| has_session(&d.path()))
        .filter_map(|d| d.file_name().into_string().ok())
        .collect();
    out.sort();
    out
}

/// What the read model of the pane says about the choice.
pub(crate) fn view(store: &Store, project: &str) -> Map<String, Value> {
    let rules = &store.rules;
    let choice = rules.choice(project);
    let counts = rules.counts(project);
    let working: Vec<Value> = WORKING_RULES
        .iter()
        .map(|w| {
            let gate = rules.gate(project, w.id);
            let count = counts.get(w.id).unwrap_or(&Value::Null);
            json!({
                "id": w.id,
                "say": texts::get().say[w.id],
                "on": !gate.off,
                "tier": gate.tier,
                "builtTier": w.tier,
                "levels": levels(w.id),
                "note": rules
                    .missing_level(project, w.id)
                    .filter(|_| !gate.off)
                    .map(|level| instead(&level, &gate, w)),
                "passes": w.passes,
                "canAlways": w.can_always,
                "brake": gate.brake,
                "message": gate.message,
                "fired": count["fired"].as_f64().unwrap_or(0.0),
                "bypasses": count["bypasses"].as_f64().unwrap_or(0.0),
                "counted": is_counted(w.id, &gate.tier),
                "since": count["since"],
            })
        })
        .collect();
    let default = rules.default_choice();
    let damaged = rules.sets_damaged(project);
    let ask = !choice.chosen && default.is_none() && !damaged && known_projects(store).is_empty();
    let mut out = Map::new();
    for (key, value) in [
        ("choice", shown(choice)),
        ("defaultChoice", default.map_or(Value::Null, shown)),
        ("ask", ask.into()),
        ("working", working.into()),
        ("setsDamaged", damaged.into()),
    ] {
        out.insert(key.into(), value);
    }
    out
}

fn change_of(raw: &Value) -> Change<'_> {
    Change {
        on: raw["on"].as_bool(),
        tier: raw["tier"].as_str(),
        brake: raw["brake"].as_str(),
        message: raw["message"].as_str(),
    }
}

/// `POST /api/practice/set`: choose the rules of a project (`set`, `from`;
/// with `default` also for new projects), or change one of MARVIN's rules in
/// the user's own list (`change`). `dryRun` only says what would change. When
/// the review before a commit ends, `confirm` has to be there.
pub fn post_set(store: &Store, query: Option<&str>, body: &[u8]) -> Reply {
    answer((|| {
        let body = body_of(body, "invalid JSON")?;
        let project = project_id(store, &body, query)?;
        let rules = &store.rules;
        let done = || {
            let view = crate::routes::view(store, &project)?;
            Ok(Reply::ok(&json!({ "ok": true, "view": view })))
        };
        let dry = body["dryRun"] == true;
        let confirmed = body["confirm"] == true;

        let raw = &body["change"];
        if raw.is_object() {
            let (id, change) = (text(raw, "id"), change_of(raw));
            let warning = (id == REVIEW)
                .then(|| {
                    let after = rules.gate_after(&project, id, &change);
                    weaker(hold(&rules.gate(&project, id)), hold(&after))
                })
                .flatten();
            if dry {
                let out = json!({
                    "ok": true, "endsReview": warning.is_some(), "warning": warning,
                });
                return Ok(Reply::ok(&out));
            }
            if let Some(warning) = warning.filter(|_| !confirmed) {
                return Ok(asks(warning));
            }
            return match rules.change(&project, id, &change).map_err(failed)? {
                Ok(()) => done(),
                Err(why) => stop(Reply::error(409, &why)),
            };
        }

        let Some(set) = Set::parse(text(&body, "set")) else {
            return stop(Reply::error(400, "set must be blank | template | own"));
        };
        let from = Start::parse(text(&body, "from"));
        let to = rules.target(Some(&project), set, from);
        let for_new = (body["default"] == true).then(|| rules.target(None, set, from));
        let under =
            |choice: Choice, project: &str| hold(&rules.gate_under(choice, project, REVIEW));
        let warning =
            weaker(hold(&rules.gate(&project, REVIEW)), under(to, &project)).or_else(|| {
                let before = rules
                    .default_choice()
                    .map_or(Hold::Always, |had| under(had, ""));
                weaker(before, under(for_new?, ""))
            });
        if dry {
            let mut preview = rules.preview(&project, to);
            preview["endsReview"] = warning.is_some().into();
            if let Some(warning) = warning {
                preview["warning"] = warning.into();
            }
            return Ok(Reply::ok(&json!({ "ok": true, "preview": preview })));
        }
        if let Some(warning) = warning.filter(|_| !confirmed) {
            return Ok(asks(warning));
        }
        rules.choose(&project, to).map_err(failed)?;
        if let Some(new) = for_new {
            rules
                .choose_default(new, &known_projects(store))
                .map_err(failed)?;
        }
        done()
    })())
}
