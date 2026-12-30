//! `plan-seed.ts`: a brief's checklist becomes the plan before the model's
//! first tool call; finished jobs and merges tick the one step they prove.

use std::sync::LazyLock;

use marvin_base::paths::DataDir;
use marvin_base::{js, json, sha1};
use regex::Regex;
use serde_json::{Value, json};

use super::state::{read_plan_state, write_plan_state};

const MAX_STEPS: usize = 30;
const MIN_STEPS: usize = 2;

fn re(pattern: &str) -> Option<Regex> {
    Regex::new(
        &pattern
            .replace("{ws}", js::WS)
            .replace("{dot}", js::DOT)
            .replace("{b}", r"(?-u:\b)"),
    )
    .ok()
}

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| re($pattern));
    };
}

// Matched against ASCII-lowercased text: JavaScript's `i` without `u`.
regex!(
    STEPS_HEADING,
    r"^(steps|implementation|plan|tasks|to ?do){b}"
);
regex!(
    CRITERIA_HEADING,
    r"^(definition of done|done when|scope of done|acceptance criteria|dod){b}"
);
regex!(
    LIST_ITEM,
    "^({ws}*)(?:[-*\u{2022}+]|([0-9]+)[.)]){ws}+({dot}*)$"
);
regex!(BOLD_ORDINAL, r"^({ws}*)\*\*([0-9]+[.)])");
regex!(CHECKBOX, r"^\[[ xX-]\]{ws}*");
regex!(LEADING_BOLD, r"^\*\*({dot}+?)\*\*:?{ws}*");
regex!(MD_HEADING, r"^#{1,6}{ws}+({dot}+?){ws}*#*$");
regex!(BOLD_HEADING, r"^\*\*({dot}+?)\*\*:?$");
regex!(COLON_HEADING, r"^([A-Za-z][A-Za-z ()/-]{1,40}):$");
regex!(
    WRAPPED,
    r"^{ws}{2,}[^\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]"
);

fn matches(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|re| re.is_match(text))
}

fn capture<'a>(re: &LazyLock<Option<Regex>>, text: &'a str, group: usize) -> Option<&'a str> {
    Some(re.as_ref()?.captures(text)?.get(group)?.as_str())
}

struct Item {
    indent: usize,
    numbered: bool,
    text: String,
}

fn parse_item(line: &str) -> Option<Item> {
    let line = BOLD_ORDINAL.as_ref()?.replace(line, "${1}${2}");
    let m = LIST_ITEM.as_ref()?.captures(&line)?;
    let indent = js::len(&m.get(1)?.as_str().replace('\t', "  "));
    let text = js::trim(m.get(3)?.as_str());
    let text = CHECKBOX.as_ref()?.replace(text, "");
    let text = LEADING_BOLD.as_ref()?.replace(&text, "${1} ");
    let text = js::trim(&text).replace("**", "");
    let text = js::trim(&text);
    if text.is_empty() {
        return None;
    }
    Some(Item {
        indent,
        numbered: m.get(2).is_some(),
        text: if js::len(text) > 200 {
            format!("{}\u{2026}", js::slice_to(text, 199))
        } else {
            text.to_string()
        },
    })
}

/// A heading's text: `## Steps`, `**Definition of Done**`, `Done when:`.
fn heading_text(line: &str) -> Option<String> {
    let t = js::trim(line);
    let text = if let Some(md) = capture(&MD_HEADING, t, 1) {
        let md = md.replace(['*', '_', '`'], "");
        js::trim(md.strip_suffix(':').unwrap_or(&md)).to_string()
    } else if let Some(bold) = capture(&BOLD_HEADING, t, 1) {
        js::trim(bold.strip_suffix(':').unwrap_or(bold)).to_string()
    } else {
        js::trim(capture(&COLON_HEADING, t, 1)?).to_string()
    };
    (!text.is_empty()).then_some(text)
}

/// The top-level items of the list that starts after line `start`.
fn list_after(lines: &[&str], start: usize) -> Vec<String> {
    let mut items = Vec::new();
    let mut base = None;
    let mut blank = 0;
    for line in lines.iter().skip(start) {
        if js::trim(line).is_empty() {
            blank += 1;
            if !items.is_empty() && blank > 1 {
                break;
            }
            continue;
        }
        let item = parse_item(line);
        if item.is_none() && heading_text(line).is_some() {
            break;
        }
        let Some(item) = item else {
            // Prose before the list, or a wrapped line inside it.
            if items.is_empty() || matches(&WRAPPED, line) {
                continue;
            }
            break;
        };
        blank = 0;
        let base = *base.get_or_insert(item.indent);
        if item.indent > base {
            continue;
        }
        if item.indent < base {
            break;
        }
        items.push(item.text);
        if items.len() >= MAX_STEPS {
            break;
        }
    }
    items
}

/// The checklist a message carries: a steps section, else a criteria section,
/// else the first numbered list. Nothing for a chore.
pub fn parse_checklist(message: &str) -> Option<Vec<String>> {
    let message = message.replace("\r\n", "\n");
    let lines: Vec<&str> = message.split('\n').collect();
    let mut steps = None;
    let mut criteria = None;
    for (i, line) in lines.iter().enumerate() {
        let Some(heading) = heading_text(line) else {
            continue;
        };
        let heading = heading.to_ascii_lowercase();
        let slot = if steps.is_none() && matches(&STEPS_HEADING, &heading) {
            &mut steps
        } else if criteria.is_none() && matches(&CRITERIA_HEADING, &heading) {
            &mut criteria
        } else {
            continue;
        };
        let items = list_after(&lines, i + 1);
        if items.len() >= MIN_STEPS {
            *slot = Some(items);
        }
    }
    if steps.is_some() {
        return steps;
    }
    if criteria.is_some() {
        return criteria;
    }
    let (i, _) = lines
        .iter()
        .enumerate()
        .find(|(_, l)| parse_item(l).is_some_and(|item| item.numbered && item.indent <= 3))?;
    let run = list_after(&lines, i);
    let numbered = lines
        .iter()
        .skip(i)
        .filter(|l| parse_item(l).is_some_and(|item| item.numbered))
        .take(MIN_STEPS)
        .count();
    (run.len() >= MIN_STEPS && numbered >= MIN_STEPS).then_some(run)
}

/// How many steps a message lists as `[1] …` when no plan is read from it.
pub fn unread_steps(message: &str) -> usize {
    static TAGGED: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*(?:[-*+]\s+)?\[[0-9]+\]\s+\S").ok());
    let steps = TAGGED
        .as_ref()
        .map_or(0, |re| re.find_iter(message).count());
    if steps < MIN_STEPS || parse_checklist(message).is_some() {
        return 0;
    }
    steps
}

static NOT_WORD: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").ok());

/// Lowercase letters and digits, single spaces.
pub fn normalize_step_text(text: &str) -> String {
    let lower = text.to_lowercase();
    match NOT_WORD.as_ref() {
        Some(re) => js::trim(&re.replace_all(&lower, " ")).to_string(),
        None => lower,
    }
}

/// The active plan of a state, and where it is.
fn active_plan(state: &Value) -> Option<(&Vec<Value>, &Value, usize)> {
    let plans = state.get("plans")?.as_array()?;
    let active = state.get("activePlanId");
    let index = plans
        .iter()
        .position(|p| (p.is_object() || p.is_array()) && json::strict_eq(p.get("id"), active))?;
    Some((plans, plans.get(index)?, index))
}

fn seeded_plan(state: &Value) -> Option<(&Vec<Value>, &Value, usize, &Vec<Value>)> {
    let (plans, plan, index) = active_plan(state)?;
    if plan.get("seeded") != Some(&Value::Bool(true)) {
        return None;
    }
    Some((plans, plan, index, plan.get("steps")?.as_array()?))
}

fn is_open(step: &Value) -> bool {
    !matches!(
        step.get("status").and_then(Value::as_str),
        Some("completed" | "superseded")
    )
}

fn content(step: &Value) -> Option<&str> {
    step.get("content")?.as_str()
}

/// Open steps of the active seeded plan, as `[N] text`.
pub fn seeded_open_steps(state: &Value) -> Vec<String> {
    let Some((_, _, _, steps)) = seeded_plan(state) else {
        return Vec::new();
    };
    steps
        .iter()
        .enumerate()
        .filter(|(_, s)| (s.is_object() || s.is_array()) && is_open(s))
        .map(|(i, s)| format!("[{}] {}", i + 1, content(s).unwrap_or("(step)")))
        .collect()
}

pub fn seeded_step_count(state: &Value) -> usize {
    seeded_plan(state).map_or(0, |(_, _, _, steps)| steps.len())
}

pub fn has_seeded_plan(state: &Value) -> bool {
    active_plan(state).is_some_and(|(_, p, _)| p.get("seeded") == Some(&Value::Bool(true)))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedResult {
    pub seeded: bool,
    pub reason: String,
    pub steps: Option<Vec<String>>,
    pub plan_id: Option<String>,
}

fn not_seeded(reason: impl Into<String>) -> SeedResult {
    SeedResult {
        reason: reason.into(),
        ..SeedResult::default()
    }
}

/// Write a plan from `message` when it carries a checklist and no plan with
/// open steps is active.
pub fn seed_spine_from_message(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    message: &str,
    at: &str,
) -> SeedResult {
    seed_spine(data, project_id, session_id, message, at, None)
}

fn seed_spine(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    message: &str,
    at: &str,
    seeded_by: Option<&str>,
) -> SeedResult {
    let Some(steps) = parse_checklist(message) else {
        return not_seeded("no checklist");
    };
    let before = match read_plan_state(data, project_id, session_id) {
        Ok(state) => state,
        Err(e) => return not_seeded(e),
    };
    let state = if before.is_object() || before.is_array() {
        before
    } else {
        json!({})
    };
    let open = active_plan(&state)
        .and_then(|(_, plan, _)| plan.get("steps")?.as_array())
        .is_some_and(|steps| steps.iter().any(|s| json::truthy(Some(s)) && is_open(s)));
    if open {
        return not_seeded("a plan with open steps is already active");
    }
    let id = format!("brief-{}", &sha1::hex(steps.join("\n").as_bytes())[..8]);
    let mut plans = state
        .get("plans")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if plans
        .iter()
        .any(|p| p.get("id").and_then(Value::as_str) == Some(id.as_str()))
    {
        return SeedResult {
            plan_id: Some(id),
            ..not_seeded("this checklist was already seeded")
        };
    }
    let title = format!("Brief \u{2014} {} steps", steps.len());
    let list: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}. {s}", i + 1))
        .collect();
    let rows: Vec<Value> = steps
        .iter()
        .map(|s| {
            json!({ "id": normalize_step_text(s), "content": s, "status": "pending", "subtasks": [] })
        })
        .collect();
    let mut plan = json!({
        "id": id,
        "title": title,
        "text": format!("# {title}\n\n## Steps\n\n{}\n", list.join("\n")),
        "path": null,
        "steps": rows,
        "seeded": true,
        "seededAt": at,
    });
    if let Some(by) = seeded_by {
        plan["seededBy"] = by.into();
    }
    plans.push(plan);
    let mut next = json::spread(&state);
    next.insert("plans".into(), Value::Array(plans));
    next.insert("activePlanId".into(), id.clone().into());
    next.insert("lastTodoAt".into(), at.into());
    match write_plan_state(data, project_id, session_id, &Value::Object(next)) {
        Ok(()) => SeedResult {
            seeded: true,
            reason: "seeded".into(),
            steps: Some(steps),
            plan_id: Some(id),
        },
        Err(e) => not_seeded(e),
    }
}

/// What the session's meta records about a seeded checklist.
#[derive(Debug, Clone)]
pub struct Checklist {
    pub plan_id: String,
    pub steps: usize,
    pub seeded_at: String,
}

/// The turn runner's entry: a wakeup is never a brief. The session meta belongs
/// to the turn machinery, so recording the checklist is handed in. `seeded_by`
/// names whose message it is when it is not the user's.
pub fn seed_turn_spine(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    message: &str,
    seeded_by: Option<&str>,
    turn_id: &str,
    record: impl FnOnce(Checklist),
) -> SeedResult {
    if message.starts_with("[scheduled wakeup") {
        return not_seeded("wakeup");
    }
    let at = js::now_iso();
    let result = seed_spine(data, project_id, session_id, message, &at, seeded_by);
    if result.seeded
        && let (Some(plan_id), Some(steps)) = (&result.plan_id, &result.steps)
    {
        record(Checklist {
            plan_id: plan_id.clone(),
            steps: steps.len(),
            seeded_at: js::now_iso(),
        });
    }
    let line = json!({
        "kind": "plan.spine.seed",
        "turnId": turn_id,
        "seeded": result.seeded,
        "reason": result.reason,
        "steps": result.steps.as_ref().map_or(0, Vec::len),
        "at": js::now_iso(),
    });
    println!("[marvin.telemetry] {}", json::stringify(&line));
    result
}

/// The reminder a turn carries while a seeded plan has open steps.
pub fn seeded_spine_reminder(state: &Value, just_seeded: bool) -> Option<String> {
    let (_, plan, _, steps) = seeded_plan(state)?;
    let open = steps
        .iter()
        .filter(|s| json::truthy(Some(s)) && is_open(s))
        .count();
    if open == 0 {
        return None;
    }
    let list: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mark = match s.get("status").and_then(Value::as_str) {
                Some("completed") => "\u{2713} ",
                Some("superseded") => "\u{2013} ",
                _ => "",
            };
            format!("  [{}] {mark}{}", i + 1, content(s).unwrap_or_default())
        })
        .collect();
    let lead = match plan.get("seededBy").and_then(Value::as_str) {
        _ if !just_seeded => "This tab's plan was seeded from its brief",
        None => "MARVIN seeded this tab's plan from your checklist",
        Some("supervisor") => {
            "MARVIN seeded this tab's plan from the supervisor's checklist, not the user's"
        }
        Some(_) => "MARVIN seeded this tab's plan from another program's checklist, not the user's",
    };
    Some(format!(
        "## Plan spine (ADR-0124)\n{lead} \u{2014} {} steps, {open} open:\n{}\n\
         Keep it current with TodoWrite, one row per step prefixed with its `[N]` tag (sub-steps `[N.M]`). \
         A second `git commit` with no TodoWrite since the previous one is refused, and so is a scope-met close \
         while a step is still pending \u{2014} mark it done, or superseded with the reason.",
        steps.len(),
        list.join("\n")
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickKind {
    Playwright,
    FastBand,
    Tests,
    Merge,
}

impl TickKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TickKind::Playwright => "playwright",
            TickKind::FastBand => "fast-band",
            TickKind::Tests => "tests",
            TickKind::Merge => "merge",
        }
    }
}

regex!(PLAYWRIGHT_COMMAND, r"{b}playwright{b}|{b}e2e{b}");
regex!(FAST_BAND_COMMAND, r"fast[-_ ]?band|test:fast{b}");
regex!(
    TEST_COMMAND,
    r"{b}(vitest|jest|pytest|go test|cargo test|swift test|mvnw?{b}[^|;&]*{b}(test|verify)|gradlew?{b}[^|;&]*{b}test|(npm|pnpm|yarn|bun){b}[^|;&]*?{b}(run )?test|make (test|check)){b}"
);
regex!(PLAYWRIGHT_STEP, r"{b}playwright{b}|{b}e2e{b}|end-to-end");
regex!(FAST_BAND_STEP, r"fast[-_ ]?band");
regex!(
    TESTS_STEP,
    r"{b}tests?{b}|{b}test suite{b}|{b}green{b}|{b}vitest{b}|{b}jest{b}|{b}pytest{b}"
);
regex!(MERGE_STEP, r"{b}merge[ds]?{b}");

/// What a finished command proves, most specific first.
pub fn command_tick_kind(command: &str) -> Option<TickKind> {
    let command = command.to_ascii_lowercase();
    [
        (TickKind::Playwright, &PLAYWRIGHT_COMMAND),
        (TickKind::FastBand, &FAST_BAND_COMMAND),
        (TickKind::Tests, &TEST_COMMAND),
    ]
    .into_iter()
    .find(|(_, re)| matches(re, &command))
    .map(|(kind, _)| kind)
}

fn step_names(kind: TickKind, text: &str) -> bool {
    let re = match kind {
        TickKind::Playwright => &PLAYWRIGHT_STEP,
        TickKind::FastBand => &FAST_BAND_STEP,
        TickKind::Tests => &TESTS_STEP,
        TickKind::Merge => &MERGE_STEP,
    };
    matches(re, &text.to_ascii_lowercase())
}

#[derive(Debug, Clone, Copy)]
pub enum TickEvent<'a> {
    /// A background job that exited green.
    Job {
        command: &'a str,
    },
    Merge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoTick {
    pub ticked: Option<usize>,
    pub reason: String,
}

/// Close the one open seeded step the event names. None or several: refuse.
pub fn auto_tick_spine(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    event: TickEvent,
    at: &str,
) -> AutoTick {
    let no = |reason: String| AutoTick {
        ticked: None,
        reason,
    };
    let kind = match event {
        TickEvent::Merge => Some(TickKind::Merge),
        TickEvent::Job { command } => command_tick_kind(command),
    };
    let Some(kind) = kind else {
        return no("command proves no step kind".into());
    };
    let state = match read_plan_state(data, project_id, session_id) {
        Ok(state) if json::truthy(Some(&state)) => state,
        _ => return no("no spine".into()),
    };
    let Some((plans, plan, index, steps)) = seeded_plan(&state) else {
        return no("no seeded plan".into());
    };
    let candidates: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let text = content(s).unwrap_or_default();
            // A step naming a more specific kind is not proved by plain tests.
            let narrower = kind == TickKind::Tests
                && (step_names(TickKind::Playwright, text) || step_names(TickKind::FastBand, text));
            json::truthy(Some(s)) && is_open(s) && step_names(kind, text) && !narrower
        })
        .map(|(i, _)| i)
        .collect();
    let [only] = candidates.as_slice() else {
        return no(if candidates.is_empty() {
            format!("no open {} step", kind.as_str())
        } else {
            format!(
                "{} open {} steps \u{2014} ambiguous",
                candidates.len(),
                kind.as_str()
            )
        });
    };
    let mut next = steps.clone();
    if let Some(step) = next.get_mut(*only) {
        let mut ticked = json::spread(step);
        ticked.insert("status".into(), "completed".into());
        ticked.insert(
            "autoTicked".into(),
            json!({ "by": kind.as_str(), "at": at }),
        );
        *step = Value::Object(ticked);
    }
    let mut new_plan = json::spread(plan);
    new_plan.insert("steps".into(), Value::Array(next));
    let mut new_plans = plans.clone();
    if let Some(slot) = new_plans.get_mut(index) {
        *slot = Value::Object(new_plan);
    }
    // `lastTodoAt` stays: an automatic tick is not the model's update.
    let mut out = json::spread(&state);
    out.insert("plans".into(), Value::Array(new_plans));
    match write_plan_state(data, project_id, session_id, &Value::Object(out)) {
        Ok(()) => AutoTick {
            ticked: Some(only + 1),
            reason: kind.as_str().into(),
        },
        Err(e) => no(e),
    }
}

/// A client's save of the spine, with what only the server knows carried over.
/// That a plan is the user's brief, and what its steps say, is the server's
/// alone: a step of it can be cited as the user's words.
pub fn merge_client_plan_state(existing: &Value, incoming: &Value) -> Value {
    let object = |v: &Value| v.is_object() || v.is_array();
    let mut incoming = incoming.clone();
    if let Some(Value::Array(plans)) = incoming.get_mut("plans") {
        for plan in plans.iter_mut().filter_map(Value::as_object_mut) {
            for key in ["seeded", "seededAt", "seededBy"] {
                plan.shift_remove(key);
            }
        }
    }
    let incoming = &incoming;
    if !object(incoming) || !object(existing) {
        return incoming.clone();
    }
    let seeded: Vec<&Value> = existing
        .get("plans")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|p| p.get("seeded") == Some(&Value::Bool(true)))
        .collect();
    if seeded.is_empty() {
        return incoming.clone();
    }
    let mut inc = json::spread(incoming);
    let mut plans = inc
        .get("plans")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let when = |v: Option<&Value>| v.and_then(Value::as_str).and_then(js::date_parse);
    for server in seeded {
        let found = plans
            .iter()
            .position(|p| json::truthy(Some(p)) && json::strict_eq(p.get("id"), server.get("id")));
        let Some(client) = found.and_then(|i| plans.get_mut(i)) else {
            // Kept unless the client loaded after the seed and dropped it.
            let seen = when(inc.get("lastTodoAt"));
            let at = when(server.get("seededAt"));
            if !matches!((seen, at), (Some(seen), Some(at)) if seen >= at) {
                plans.push(server.clone());
            }
            continue;
        };
        let mut merged = json::spread(client);
        if let Some(own) = server.get("steps").and_then(Value::as_array) {
            let mut sent = match merged.get("steps") {
                Some(Value::Array(steps)) => steps.clone(),
                _ => Vec::new(),
            };
            let steps = own.iter().map(|step| {
                let same = |s: &Value| object(s) && json::strict_eq(s.get("id"), step.get("id"));
                let Some(at) = sent.iter().position(same) else {
                    return step.clone();
                };
                let mut with = json::spread(&sent.remove(at));
                for key in ["content", "autoTicked"] {
                    if let Some(known) = step.get(key) {
                        with.insert(key.into(), known.clone());
                    }
                }
                Value::Object(with)
            });
            merged.insert("steps".into(), steps.collect());
        }
        merged.insert("seeded".into(), true.into());
        if json::truthy(server.get("seededAt"))
            && let Some(at) = server.get("seededAt")
        {
            merged.insert("seededAt".into(), at.clone());
        }
        match server.get("seededBy") {
            Some(by) => merged.insert("seededBy".into(), by.clone()),
            None => merged.shift_remove("seededBy"),
        };
        *client = Value::Object(merged);
    }
    inc.insert("plans".into(), Value::Array(plans));
    for key in ["activePlanId", "lastTodoAt"] {
        if !inc.get(key).is_some_and(Value::is_string)
            && let Some(known) = existing.get(key).filter(|v| v.is_string())
        {
            inc.insert(key.into(), known.clone());
        }
    }
    Value::Object(inc)
}
