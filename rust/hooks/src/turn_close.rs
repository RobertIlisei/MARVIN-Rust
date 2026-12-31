//! The check at the end of a turn (`turn-close-hook.ts`).

use std::collections::HashSet;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_notes::backlog::{BacklogItem, Status, extract_path_refs};
use marvin_notes::plans::spine::parse_plan_tag;
use marvin_practice::BuiltinGate;
use marvin_sessions::ending::{Ending, classify_turn_ending, has_scope_met};
use marvin_settings::brief::{self, normalise_skill_name};
use serde_json::{Value, json};

use crate::brake::{
    CLOSE_LIFTS, NO_SKILLS, NO_TASK_LIST, every_time, let_go, lifts, not_installed,
};
use crate::design::{BUILTIN_GATE_MAX_DENIES, telemetry};
use crate::guard::open_todos;
use crate::state::{DesignCtx, Effect, Mode};
use crate::texts;
use crate::util::{BOL, clock, fancy, fill, plural, re};

const RELATED_AT_CLOSE_MAX: usize = 3;

/// What the turn did, as the runner counted it.
#[derive(Debug, Clone, Default)]
pub struct TurnFacts {
    pub mutations: u32,
    /// The turn's last `TodoWrite` payload.
    pub last_todos: Option<Value>,
    /// A wakeup, a queued message or the supervisor's: nobody typed it.
    pub machine_turn: bool,
    /// Open steps of the stored plan, read when the turn wrote no `TodoWrite`.
    pub plan_open_steps: Vec<String>,
    /// Open seeded steps, with this turn's `TodoWrite` applied.
    pub seeded_open: Vec<String>,
    /// `agent`, `plan` or `ask`.
    pub mode: String,
    pub asked_user_question: bool,
    pub seeded_step_count: f64,
}

/// The `Stop` event and what may be asked about the session. The two reads are
/// asked only when the closing text calls for them; `None` is a read that failed.
pub struct CloseFacts<'a> {
    pub last_message: &'a str,
    pub stop_hook_active: bool,
    pub turn: TurnFacts,
    pub backlog: Option<&'a (dyn Fn() -> Option<BacklogFacts> + Sync)>,
    pub skills: Option<&'a (dyn Fn() -> Option<brief::CloseFacts> + Sync)>,
}

/// What this stop hook has already done in the turn.
#[derive(Debug, Default)]
pub(crate) struct CloseState {
    fired: bool,
    skill_blocks: u32,
    seeded_blocks: u32,
    go_ahead_blocked: bool,
    backlog_blocks: u32,
    backlog_suggested: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BacklogFacts {
    pub claimed: Vec<Brief>,
    pub related: Vec<Brief>,
}

/// The items this session holds, and the open ones naming a file it edited.
pub fn backlog_close_candidates(
    items: &[BacklogItem],
    session_id: &str,
    edited: &[String],
) -> BacklogFacts {
    let brief = |i: &BacklogItem| Brief {
        id: i.id.clone(),
        title: i.title.clone(),
    };
    let edited: Vec<String> = edited.iter().map(|f| f.replace('\\', "/")).collect();
    let names = |item: &BacklogItem| {
        extract_path_refs(&format!("{}\n{}", item.title, item.body))
            .iter()
            .any(|r| {
                r.contains('/')
                    && edited
                        .iter()
                        .any(|f| f == r || f.ends_with(&format!("/{r}")))
            })
    };
    BacklogFacts {
        claimed: items
            .iter()
            .filter(|i| {
                matches!(i.status, Status::Doing)
                    && !session_id.is_empty()
                    && i.claimed_by == session_id
                    // A pulled tab can only propose; that was its answer.
                    && i.proposed.is_empty()
            })
            .map(brief)
            .collect(),
        related: items
            .iter()
            .filter(|i| matches!(i.status, Status::Open) && i.claimed_by.is_empty() && names(i))
            .take(RELATED_AT_CLOSE_MAX)
            .map(brief)
            .collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseKind {
    ScopeMetMissing,
    PlanStepsOpen,
    PlanStale,
    SeededStepsOpen,
    GoAhead,
    BacklogClaimedOpen,
    BacklogRelated,
    SkillsUnused,
}

impl CloseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CloseKind::ScopeMetMissing => "scope-met-missing",
            CloseKind::PlanStepsOpen => "plan-steps-open",
            CloseKind::PlanStale => "plan-stale",
            CloseKind::SeededStepsOpen => "seeded-steps-open",
            CloseKind::GoAhead => "go-ahead",
            CloseKind::BacklogClaimedOpen => "backlog-claimed-open",
            CloseKind::BacklogRelated => "backlog-related",
            CloseKind::SkillsUnused => "skills-unused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub kind: CloseKind,
    pub reason: String,
}

fn verb(n: usize) -> &'static str {
    if n == 1 { "s" } else { "" }
}

pub fn decide_backlog_close(text: &str, facts: &BacklogFacts) -> Option<Decision> {
    if !has_scope_met(text) {
        return None;
    }
    let list = |xs: &[Brief]| {
        xs.iter()
            .map(|x| format!("`{}` ({})", x.id, js::slice_to(&x.title, 70)))
            .collect::<Vec<_>>()
            .join("; ")
    };
    if !facts.claimed.is_empty() {
        let n = facts.claimed.len();
        return Some(Decision {
            kind: CloseKind::BacklogClaimedOpen,
            reason: fill(
                texts::BACKLOG_CLAIMED,
                &[&n.to_string(), plural(n), &list(&facts.claimed)],
            ),
        });
    }
    let n = facts.related.len();
    (n > 0).then(|| Decision {
        kind: CloseKind::BacklogRelated,
        reason: fill(
            texts::BACKLOG_RELATED,
            &[&n.to_string(), plural(n), verb(n), &list(&facts.related)],
        ),
    })
}

pub fn decide_seeded_close(text: &str, open: &[String]) -> Option<Decision> {
    if open.is_empty() || !has_scope_met(text) {
        return None;
    }
    let n = open.len();
    let shown = open.iter().take(4).cloned().collect::<Vec<_>>().join("; ");
    Some(Decision {
        kind: CloseKind::SeededStepsOpen,
        reason: fill(
            texts::SEEDED_CLOSE,
            &[
                &n.to_string(),
                plural(n),
                if n == 1 { "is" } else { "are" },
                &shown,
                if n > 4 { "; …" } else { "" },
            ],
        ),
    })
}

/// `Skill not used: <name> — <reason>` lines, in order, the first per name.
pub fn parse_skill_waivers(text: &str) -> Vec<(String, String)> {
    static LINE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        let ws = js::WS;
        let nws = format!("[^{}", ws.trim_start_matches('['));
        let dot = js::DOT;
        let end = r"(?=[\n\r\x{2028}\x{2029}]|\z)";
        fancy(&format!(
            r"{BOL}{ws}*(?:[-*>]{ws}+)?(?:\*\*)?(?:[sS][kK][iI][lL][lL] [nN][oO][tT] [uU][sS][eE][dD])(?:\*\*)?{ws}*:(?:\*\*)?{ws}*`?([A-Za-z0-9][A-Za-z0-9._:-]*)`?{ws}*(?:—|–|--?|:){ws}*({nws}{dot}{{2,}}){end}"
        ))
    });
    let mut out: Vec<(String, String)> = Vec::new();
    for m in LINE.captures_iter(text).map_while(Result::ok) {
        let group = |i| m.get(i).map_or("", |g| g.as_str());
        let name = normalise_skill_name(group(1));
        if !name.is_empty() && !out.iter().any(|(n, _)| *n == name) {
            out.push((name, js::trim(group(2)).to_string()));
        }
    }
    out
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SkillClose {
    pub block: Option<Decision>,
    pub waived: Vec<String>,
    pub unavailable: Vec<String>,
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n == name)
}

pub fn decide_skill_close(text: &str, facts: &brief::CloseFacts) -> SkillClose {
    let mut out = SkillClose::default();
    if !has_scope_met(text) {
        return out;
    }
    let used: HashSet<&String> = facts.used.iter().collect();
    let missing: Vec<String> = facts
        .required
        .iter()
        .filter(|n| !used.contains(n))
        .cloned()
        .collect();
    if missing.is_empty() {
        return out;
    }
    let locked = facts.locked.as_deref().unwrap_or_default();
    let waivers = parse_skill_waivers(text);
    let waivable = |n: &str| {
        waivers.iter().any(|(w, _)| w == n)
            && (!facts.strict || (has(&facts.optional, n) && !has(locked, n)))
    };
    let gone = |n: &str| has(&facts.unavailable, n);
    out.unavailable = missing.iter().filter(|n| gone(n)).cloned().collect();
    out.waived = missing
        .iter()
        .filter(|n| !gone(n) && waivable(n))
        .cloned()
        .collect();
    let needed: Vec<String> = missing
        .into_iter()
        .filter(|n| !gone(n) && !waivable(n))
        .collect();
    if needed.is_empty() {
        return out;
    }
    let quote = |names: &[String]| {
        let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        quoted.join(", ")
    };
    let is_stale = |n: &str| facts.stale.iter().any(|s| s.name == n);
    let never: Vec<String> = needed.iter().filter(|n| !is_stale(n)).cloned().collect();
    let stale: Vec<String> = needed.iter().filter(|n| is_stale(n)).cloned().collect();
    let edit_at = facts
        .stale
        .iter()
        .find(|s| stale.contains(&s.name))
        .map(|s| s.edit_at.as_str());
    let at = edit_at.map_or_else(|| "?".into(), clock);
    let via = |names: &[String]| {
        let lines: Vec<String> = names
            .iter()
            .filter_map(|n| {
                let (_, by) = facts
                    .via
                    .iter()
                    .flatten()
                    .find(|(k, by)| k == n && !by.is_empty())?;
                Some(fill(texts::SKILLS_VIA, &[n, by]))
            })
            .collect();
        if lines.is_empty() {
            String::new()
        } else {
            format!(" ({})", lines.join("; "))
        }
    };
    let mut problems = Vec::new();
    if !never.is_empty() {
        let noun = if never.len() == 1 {
            "a skill"
        } else {
            "skills"
        };
        problems.push(fill(
            texts::SKILLS_NEVER,
            &[noun, &quote(&never), &via(&never)],
        ));
    }
    if !stale.is_empty() {
        problems.push(fill(
            texts::SKILLS_STALE,
            &[&quote(&stale), &at, &via(&stale)],
        ));
    }
    let calls: Vec<String> = needed
        .iter()
        .map(|n| fill(texts::SKILL_CALL, &[n]))
        .collect();
    let mut reason = fill(
        texts::SKILLS_CLOSE,
        &[
            &problems.join("; and "),
            &calls.join(" and "),
            if needed.len() == 1 {
                "it says"
            } else {
                "they say"
            },
        ],
    );
    if facts.strict {
        let optional = if facts.optional.is_empty() {
            texts::SKILLS_NONE.to_string()
        } else {
            format!(" ({})", quote(&facts.optional))
        };
        let locked_note = if needed.iter().any(|n| has(locked, n)) {
            texts::SKILLS_LOCKED
        } else {
            ""
        };
        reason.push_str(&fill(texts::SKILLS_STRICT, &[&optional, locked_note]));
        reason.push_str(texts::SKILLS_NOT_MET);
    } else {
        reason.push_str(texts::SKILLS_WAIVE);
        reason.push_str(texts::SKILLS_NOT_MET);
    }
    out.block = Some(Decision {
        kind: CloseKind::SkillsUnused,
        reason,
    });
    out
}

/// Waiver lines for skills only the user may waive.
pub fn locked_waiver_requests(text: &str, facts: &brief::CloseFacts) -> Vec<(String, String)> {
    let locked = facts.locked.as_deref().unwrap_or_default();
    if !facts.strict || locked.is_empty() {
        return Vec::new();
    }
    parse_skill_waivers(text)
        .into_iter()
        .filter(|(skill, _)| {
            has(locked, skill) && !has(&facts.used, skill) && !has(&facts.unavailable, skill)
        })
        .collect()
}

fn ends_on_go_ahead_question(text: &str) -> bool {
    static PARAGRAPH: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"\n{ws}*\n", ws = js::WS)));
    static CLAUSE: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"[.!:]{}+|\n", js::WS)));
    static QUESTION: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(
            r"(?i-u)\b(?:shall|should) i (?:go ahead|proceed|start|begin|continue|get started)\b|\bwant me to (?:go ahead|proceed|start|begin|continue|get started)\b|\bready to (?:go ahead|proceed|start|begin)\b",
        )
    });
    static OR: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(?i-u)\bor\b"));
    let last = PARAGRAPH.split(js::trim(text)).last().unwrap_or_default();
    let last = js::trim(last).trim_end_matches(|c| "*_`\"')".contains(c) || js::is_ws(c));
    if !last.ends_with('?') || last.matches('?').count() != 1 {
        return false;
    }
    let clause = CLAUSE.split(last).last().unwrap_or(last);
    QUESTION.is_match(clause) && !OR.is_match(clause)
}

/// A batch the spine could not take: a row without a tag of one of its steps.
fn todos_fail_join(todos: &Value, step_count: f64) -> bool {
    todos.as_array().into_iter().flatten().any(|t| {
        t.get("content")
            .and_then(Value::as_str)
            .and_then(parse_plan_tag)
            .is_none_or(|tag| tag.hi > step_count)
    })
}

pub fn decide_go_ahead_close(text: &str, facts: &TurnFacts) -> Option<Decision> {
    if facts.mode != "agent" || facts.asked_user_question {
        return None;
    }
    let open = &facts.seeded_open;
    let first = open.first()?;
    if !ends_on_go_ahead_question(text) {
        return None;
    }
    if facts
        .last_todos
        .as_ref()
        .is_some_and(|t| todos_fail_join(t, facts.seeded_step_count))
    {
        return None;
    }
    Some(Decision {
        kind: CloseKind::GoAhead,
        reason: fill(
            texts::GO_AHEAD,
            &[&open.len().to_string(), plural(open.len()), first],
        ),
    })
}

pub fn decide_turn_close(text: &str, facts: &TurnFacts, already_fired: bool) -> Option<Decision> {
    decide_with(text, facts, already_fired, &|_| true)
}

/// As above, for the rules that are on.
fn decide_with(
    text: &str,
    facts: &TurnFacts,
    already_fired: bool,
    on: &dyn Fn(CloseKind) -> bool,
) -> Option<Decision> {
    if already_fired || facts.machine_turn {
        return None;
    }
    let ending = classify_turn_ending(text);
    if matches!(
        ending,
        Ending::Asked | Ending::BlockedOnHuman | Ending::Background | Ending::ScopeNotMet
    ) {
        return None;
    }
    let edits = facts.mutations;
    if edits > 0 && !has_scope_met(text) && on(CloseKind::ScopeMetMissing) {
        return Some(Decision {
            kind: CloseKind::ScopeMetMissing,
            reason: fill(
                texts::SCOPE_MISSING,
                &[&edits.to_string(), plural(edits as usize)],
            ),
        });
    }
    let quoted = |open: &[String], n: usize, units: usize| {
        let shown: Vec<String> = open
            .iter()
            .take(n)
            .map(|s| format!("\"{}\"", js::slice_to(s, units)))
            .collect();
        (shown.join(", "), if open.len() > n { ", …" } else { "" })
    };
    let open = &facts.plan_open_steps;
    if edits >= 3 && facts.last_todos.is_none() && !open.is_empty() && on(CloseKind::PlanStale) {
        let (shown, more) = quoted(open, 2, 60);
        return Some(Decision {
            kind: CloseKind::PlanStale,
            reason: fill(
                texts::PLAN_STALE,
                &[
                    &edits.to_string(),
                    &open.len().to_string(),
                    plural(open.len()),
                    &shown,
                    more,
                ],
            ),
        });
    }
    if ending != Ending::Stopped || !on(CloseKind::PlanStepsOpen) {
        return None;
    }
    let open = open_todos(facts.last_todos.as_ref().unwrap_or(&Value::Null));
    if open.is_empty() {
        return None;
    }
    let (shown, more) = quoted(&open, 3, 70);
    Some(Decision {
        kind: CloseKind::PlanStepsOpen,
        reason: fill(
            texts::PLAN_OPEN,
            &[&open.len().to_string(), plural(open.len()), &shown, more],
        ),
    })
}

fn block(reason: &str) -> Value {
    json!({"decision": "block", "reason": reason})
}

/// The refusal of a rule, in the user's words when they gave any.
fn refuse(gate: &BuiltinGate, reason: &str, lifts: &str) -> Value {
    let own = gate.message.as_deref();
    if gate.always() {
        block(&format!("{}{}", own.unwrap_or(reason), every_time(lifts)))
    } else {
        block(own.unwrap_or(reason))
    }
}

fn note(effects: &mut Vec<Effect>, id: &str, bypass: bool) {
    effects.push(Effect::RuleFired {
        id: id.into(),
        bypass,
    });
}

/// The `Stop` hook. At most one block per call; its counters last the turn.
pub(crate) fn stop(ctx: &mut DesignCtx, facts: &CloseFacts, effects: &mut Vec<Effect>) -> Value {
    let nothing = json!({});
    if ctx.mode == Mode::Off {
        return nothing;
    }
    let measure = ctx.mode == Mode::Measure;
    let turn_id = ctx.turn_id.clone();
    let text = facts.last_message;

    let gate = ctx.gate("builtin:plan-spine");
    if !gate.off
        && let Some(seeded) = decide_seeded_close(text, &facts.turn.seeded_open)
    {
        let tel = |effects: &mut Vec<Effect>, kind: &str| {
            telemetry(
                effects,
                json!({"kind": kind, "turnId": turn_id, "open": facts.turn.seeded_open.len()}),
            );
        };
        if measure {
            tel(effects, "plan.spine.close.measured");
        } else if gate.tier != "deny" {
            tel(effects, "plan.spine.close.nudge");
        } else if gate.always() && !ctx.loaded.task_list {
            tel(effects, "plan.spine.close.bypass");
            let_go(ctx, "builtin:plan-spine", NO_TASK_LIST, effects);
        } else if ctx.close.seeded_blocks >= BUILTIN_GATE_MAX_DENIES && !gate.always() {
            tel(effects, "plan.spine.close.bypass");
            note(effects, "builtin:plan-spine", true);
        } else {
            ctx.close.seeded_blocks += 1;
            tel(effects, "plan.spine.close.block");
            note(effects, "builtin:plan-spine", false);
            return refuse(&gate, &seeded.reason, CLOSE_LIFTS);
        }
    }

    let backlog_gate = ctx.gate("builtin:backlog-care");
    if let Some(read) = facts.backlog
        && backlog_gate.stops()
        && has_scope_met(text)
    {
        let backlog = read().unwrap_or_default();
        let decision = decide_backlog_close(text, &backlog);
        let tel = |effects: &mut Vec<Effect>, kind: &str| {
            telemetry(
                effects,
                json!({"kind": kind, "turnId": turn_id, "claimed": backlog.claimed.len(),
                    "related": backlog.related.len()}),
            );
        };
        match decision {
            Some(_) if measure => tel(effects, "backlog.close.measured"),
            Some(d) if d.kind == CloseKind::BacklogClaimedOpen => {
                if ctx.close.backlog_blocks >= BUILTIN_GATE_MAX_DENIES {
                    tel(effects, "backlog.close.bypass");
                    note(effects, "builtin:backlog-care", true);
                } else {
                    ctx.close.backlog_blocks += 1;
                    tel(effects, "backlog.close.block");
                    note(effects, "builtin:backlog-care", false);
                    return refuse(&backlog_gate, &d.reason, "");
                }
            }
            Some(d) if !ctx.close.backlog_suggested && !facts.stop_hook_active => {
                ctx.close.backlog_suggested = true;
                tel(effects, "backlog.close.suggest");
                note(effects, "builtin:backlog-care", false);
                return refuse(&backlog_gate, &d.reason, "");
            }
            _ => {}
        }
    }

    let skill_gate = ctx.gate("builtin:skills-named");
    static WAIVES: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(?i-u)Skill not used"));
    if let Some(read) = facts.skills
        && !skill_gate.off
        && WAIVES.is_match(text)
        && let Some(skills) = read()
    {
        let requests = locked_waiver_requests(text, &skills);
        if !requests.is_empty() {
            let names: Vec<&str> = requests.iter().map(|(s, _)| s.as_str()).collect();
            let names = names.join(",");
            effects.push(Effect::WaiverRequests(requests));
            telemetry(
                effects,
                json!({"kind": "skills.close.waiver-requested", "turnId": turn_id,
                    "skills": names}),
            );
        }
    }
    if let Some(read) = facts.skills
        && !skill_gate.off
        && has_scope_met(text)
        && let Some(skills) = read()
    {
        let result = decide_skill_close(text, &skills);
        let tel = |effects: &mut Vec<Effect>, kind: &str| {
            telemetry(
                effects,
                json!({"kind": kind, "turnId": turn_id, "required": skills.required.len(),
                    "missing": u8::from(result.block.is_some()), "waived": result.waived.len(),
                    "unavailable": result.unavailable.len()}),
            );
        };
        if !result.waived.is_empty() && result.block.is_none() {
            tel(effects, "skills.close.waived");
        }
        if !result.unavailable.is_empty() && result.block.is_none() && skill_gate.stops() {
            let why = not_installed(&result.unavailable);
            let_go(ctx, "builtin:skills-named", &why, effects);
        }
        if let Some(decision) = &result.block {
            if measure {
                tel(effects, "skills.close.measured");
            } else if skill_gate.tier != "deny" {
                tel(effects, "skills.close.nudge");
            } else if !ctx.loaded.skills {
                tel(effects, "skills.close.bypass");
                let_go(ctx, "builtin:skills-named", NO_SKILLS, effects);
            } else if !skills.strict
                && !skill_gate.always()
                && f64::max(f64::from(ctx.close.skill_blocks), skills.blocks)
                    >= f64::from(BUILTIN_GATE_MAX_DENIES)
            {
                tel(effects, "skills.close.bypass");
                note(effects, "builtin:skills-named", true);
            } else {
                ctx.close.skill_blocks += 1;
                effects.push(Effect::SkillBlock);
                effects.push(Effect::ProfileCloseBlock);
                tel(effects, "skills.close.block");
                note(effects, "builtin:skills-named", false);
                return refuse(&skill_gate, &decision.reason, lifts("builtin:skills-named"));
            }
        }
    }

    if facts.stop_hook_active {
        return nothing;
    }
    let go_gate = ctx.gate("builtin:go-ahead");
    if !go_gate.off
        && !ctx.close.go_ahead_blocked
        && let Some(go) = decide_go_ahead_close(text, &facts.turn)
    {
        let tel = |effects: &mut Vec<Effect>, kind: &str| {
            telemetry(
                effects,
                json!({"kind": kind, "turnId": turn_id, "open": facts.turn.seeded_open.len()}),
            );
        };
        if measure {
            tel(effects, "plan.goahead.measured");
        } else if go_gate.tier != "deny" {
            tel(effects, "plan.goahead.nudge");
        } else {
            ctx.close.go_ahead_blocked = true;
            tel(effects, "plan.goahead.block");
            note(effects, "builtin:go-ahead", false);
            return block(go_gate.message.as_deref().unwrap_or(&go.reason));
        }
    }

    let scope_gate = ctx.gate("builtin:scope-met");
    let upkeep_gate = ctx.gate("builtin:plan-upkeep");
    let of = |kind| match kind {
        CloseKind::ScopeMetMissing => ("builtin:scope-met", &scope_gate),
        _ => ("builtin:plan-upkeep", &upkeep_gate),
    };
    let on = |kind| of(kind).1.stops();
    let Some(decision) = decide_with(text, &facts.turn, ctx.close.fired, &on) else {
        return nothing;
    };
    let (id, gate) = of(decision.kind);
    ctx.close.fired = true;
    let kind = if measure {
        "turn.close.measured"
    } else {
        "turn.close.block"
    };
    telemetry(
        effects,
        json!({"kind": kind, "turnId": turn_id, "decision": decision.kind.as_str()}),
    );
    if measure {
        nothing
    } else {
        note(effects, id, false);
        refuse(gate, &decision.reason, "")
    }
}
