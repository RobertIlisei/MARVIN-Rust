//! `supervisor-facts.ts`: what the runtime itself read about a tab, so that a
//! wake and a scope review do not take the tab's word.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;
use serde_json::Value;

use crate::util::{show, str_of};

pub const COLD_TAB_IDLE_MS: i64 = 60 * 60_000;
pub const COLD_TAB_TRANSCRIPT_BYTES: u64 = 500 * 1024;

static WAIT_CLAIM: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let b = r"(?-u:\b)";
    Regex::new(&format!(
        r"{b}(?i-u:(waiting (for|on)|i(?:'ll| will) (?:wait|check back)|until (?:the |it )?[A-Za-z0-9_ -]{{0,40}}(?:finish|complete|done|ends?)|when (?:it|the [A-Za-z0-9_]+) (?:finishes|completes))){b}"
    ))
    .ok()
});

static HANDOFF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i-u:([A-Za-z0-9_./-]*hand-?off[A-Za-z0-9_./-]*\.md))(?-u:\b)").ok()
});

pub(crate) fn age_text(ms: i64) -> String {
    let min = ms.div_euclid(60_000).max(0);
    if min < 60 {
        format!("{min} min")
    } else {
        format!("{} h", min / 60)
    }
}

fn since(iso: &Value, now: i64) -> String {
    iso.as_str()
        .and_then(js::date_parse)
        .map_or_else(String::new, |t| format!(" for {}", age_text(now - t)))
}

/// What kind of wait a tab is in, and the line that says so.
pub fn classify_wait(row: &Value, last_text: &str, now: i64) -> (&'static str, String) {
    let state = str_of(row, "state");
    let line = |kind, text: &str| (kind, text.to_string());
    match state {
        "working" => return line("working", "state: working now"),
        "awaiting-you" => {
            return line(
                "needs-person",
                "state: waits for a person (a question, a confirm or a closing question) — answer it now, or escalate it",
            );
        }
        _ => {}
    }
    let waiting = &row["waitingOn"];
    if state == "waiting" && waiting.is_object() {
        let kind = if waiting["kind"] == "job" {
            "own-job"
        } else {
            "own-wakeup"
        };
        let at = if waiting["waitingSince"].is_null() {
            &waiting["since"]
        } else {
            &waiting["waitingSince"]
        };
        return (
            kind,
            format!(
                "state: waits for its own {} \"{}\"{} — it is registered and running; leave it",
                str_of(waiting, "kind"),
                str_of(waiting, "label"),
                since(at, now)
            ),
        );
    }
    if state == "done" {
        return line("done", "state: finished (scope met)");
    }
    if row["supervisor"]["stoppedByUser"] == true {
        return line(
            "stopped",
            "state: the user stopped its last turn — the user decides what happens next",
        );
    }
    let units: Vec<u16> = last_text.encode_utf16().collect();
    let tail = String::from_utf16_lossy(&units[units.len().saturating_sub(1500)..]);
    if WAIT_CLAIM.as_ref().is_some_and(|r| r.is_match(&tail)) {
        return line(
            "claims-wait-nothing-runs",
            "state: its last words say it is waiting, but no job or wakeup is registered and nothing is running — wake it once, naming what is missing",
        );
    }
    (
        "idle",
        format!("state: {state} (not working, nothing registered)"),
    )
}

/// A hand-off file the brief names, relative and staying in the tree.
fn handoff_path(brief: Option<&str>) -> Option<&str> {
    let found = HANDOFF.as_ref()?.captures(brief?)?.get(1)?.as_str();
    (!found.starts_with('/') && !found.split('/').any(|p| p == "..")).then_some(found)
}

pub(crate) fn names(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

pub struct FactContext<'a> {
    pub brief: Option<&'a str>,
    pub last_text: &'a str,
    pub now: i64,
    pub file_exists: &'a dyn Fn(&str) -> bool,
}

pub fn fact_lines(row: &Value, ctx: &FactContext) -> Vec<String> {
    let mut out = vec![classify_wait(row, ctx.last_text, ctx.now).1];
    let wt = &row["worktree"];
    if wt.is_object() {
        out.push(format!(
            "tree: its own worktree on {}, {} commit(s) ahead of {}, {}",
            str_of(wt, "branch"),
            show(&wt["commits"]),
            str_of(wt, "base"),
            if wt["dirty"] == true {
                "uncommitted changes present"
            } else {
                "working tree clean"
            }
        ));
    } else {
        let branch = str_of(&row["tree"], "currentBranch");
        let on = if branch.is_empty() {
            String::new()
        } else {
            format!(" on {branch}")
        };
        out.push(format!(
            "tree: the shared checkout{on} — commits and cleanliness are not read here"
        ));
    }
    let plan = &row["plan"];
    out.push(if plan.is_object() {
        format!(
            "plan: {} of {} steps done, {} open{}",
            show(&plan["done"]),
            show(&plan["total"]),
            show(&plan["open"]),
            if plan["seeded"] == true {
                " (seeded from the brief)"
            } else {
                ""
            }
        )
    } else {
        "plan: no plan recorded".into()
    });
    let skills = &row["skills"];
    if skills.is_object() {
        let missing = names(&skills["missing"]);
        out.push(format!(
            "skills the brief named: {}, run: {}, missing: {}",
            names(&skills["required"]).len(),
            names(&skills["used"]).len(),
            if missing.is_empty() {
                "none".into()
            } else {
                missing.join(", ")
            }
        ));
    }
    if let Some(handoff) = handoff_path(ctx.brief) {
        let cwd = str_of(&row["tree"], "cwd");
        let cwd = cwd.strip_suffix('/').unwrap_or(cwd);
        let found = (ctx.file_exists)(&format!("{cwd}/{handoff}"));
        out.push(format!(
            "hand-off file {handoff}: {} in the tab's tree",
            if found { "present" } else { "MISSING" }
        ));
    }
    let last = &row["lastTurn"];
    if last.is_object() {
        let outcome = last["outcome"].as_str().unwrap_or("running");
        let ended = str_of(last, "endedAt");
        let at = if ended.is_empty() {
            String::new()
        } else {
            format!(" at {ended}")
        };
        out.push(format!("last turn: {outcome}{at}"));
    }
    out
}

/// Why a "ready" verdict cannot stand.
pub fn scope_contradictions(row: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let missing = names(&row["skills"]["missing"]);
    if !missing.is_empty() {
        out.push(format!(
            "the brief's skill(s) never ran: {}",
            missing.join(", ")
        ));
    }
    let wt = &row["worktree"];
    if wt["dirty"] == true {
        out.push("the tab's tree has uncommitted changes".into());
    }
    if wt.is_object() && wt["commits"] == 0 {
        out.push(format!(
            "no commit on {} ahead of {}",
            str_of(wt, "branch"),
            str_of(wt, "base")
        ));
    }
    out
}

/// Why the work is no reviewed work: a commit went by without the reviews it
/// needed, whatever let it through. Of a watch row or a session's record.
pub fn unreviewed(of: Option<&Value>) -> Option<String> {
    let missing = of.map(names)?;
    (!missing.is_empty()).then(|| {
        format!(
            "nothing reviewed its commits ({} did not run), so its state is for you to judge",
            missing.join(", ")
        )
    })
}

/// `text` on a card to close a tab, with that reason beside it once.
pub fn with_reviews(text: String, row: &Value) -> String {
    match unreviewed(row.get("unreviewed")) {
        Some(why) if !text.contains(&why) => {
            format!("{}. Note: {why}.", text.trim_end_matches('.'))
        }
        _ => text,
    }
}

pub fn facts_summary(row: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(unreviewed(row.get("unreviewed")));
    let wt = &row["worktree"];
    if wt.is_object() {
        parts.push(format!(
            "{} commit(s) ahead of {}",
            show(&wt["commits"]),
            str_of(wt, "base")
        ));
        parts.push(
            if wt["dirty"] == true {
                "uncommitted changes"
            } else {
                "tree clean"
            }
            .into(),
        );
    }
    let plan = &row["plan"];
    if plan.is_object() {
        parts.push(format!(
            "plan {}/{}",
            show(&plan["done"]),
            show(&plan["total"])
        ));
    }
    let skills = &row["skills"];
    if skills.is_object() {
        let missing = names(&skills["missing"]);
        let note = if missing.is_empty() {
            String::new()
        } else {
            format!(" (missing {})", missing.join(", "))
        };
        parts.push(format!(
            "skills run {}/{}{note}",
            names(&skills["used"]).len(),
            names(&skills["required"]).len()
        ));
    }
    if parts.is_empty() {
        "no facts read".into()
    } else {
        parts.join(", ")
    }
}

/// What a message to a long idle tab costs.
pub fn cold_tab_note(idle_ms: Option<i64>, transcript_bytes: Option<u64>) -> Option<String> {
    let (idle, bytes) = (idle_ms?, transcript_bytes?);
    if idle < COLD_TAB_IDLE_MS || bytes < COLD_TAB_TRANSCRIPT_BYTES {
        return None;
    }
    Some(format!(
        "Note: this tab has been idle {} and its conversation is about {} KB; any message re-reads all of it at full price. Fold small notes into one message, and send news only to tabs that have uncommitted work.",
        age_text(idle),
        (bytes + 512) / 1024
    ))
}

fn state_words(state: &str) -> &str {
    match state {
        "working" => "working now",
        "awaiting-you" => "waits for an answer",
        "waiting" => "waits for its own job",
        "done" => "finished",
        "idle" => "idle",
        "failed" => "last turn failed",
        "interrupted" => "was interrupted",
        other => other,
    }
}

pub fn status_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let title = js::trim(str_of(r, "title"));
            let name = if title.is_empty() {
                js::slice_to(str_of(r, "marvinSessionId"), 8)
            } else {
                title.to_string()
            };
            let plan = &r["plan"];
            let steps = if plan.is_object() {
                format!(
                    " ({} of {} plan steps done)",
                    show(&plan["done"]),
                    show(&plan["total"])
                )
            } else {
                String::new()
            };
            format!("- {name}: {}{steps}", state_words(str_of(r, "state")))
        })
        .collect()
}

pub fn waiting_for_user_lines(items: &[Value], now: i64) -> Vec<String> {
    if items.is_empty() {
        return vec!["(nothing waits for the user)".into()];
    }
    let mut all: Vec<&Value> = items.iter().collect();
    all.sort_by(|a, b| js::locale_compare(str_of(a, "createdAt"), str_of(b, "createdAt")));
    all.iter()
        .map(|i| {
            let age = js::date_parse(str_of(i, "createdAt")).map_or(0, |t| now - t);
            format!(
                "- {} ({}, {}, waiting {}): {}",
                str_of(i, "id"),
                i["tabTitle"].as_str().unwrap_or("project"),
                str_of(i, "kind"),
                age_text(age),
                str_of(&i["escalatedBecause"], "label")
            )
        })
        .collect()
}
