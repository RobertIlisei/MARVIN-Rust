//! The mandates of a project (ADR-0151): a category of acts the user lets the
//! supervisor approve by itself, under conditions, until a time.
//!
//! `mandates.json` holds what is in force. `mandates.jsonl` only grows: each
//! approval, narrowing and withdrawal. What the first says counts as far as
//! the second, and the card the user clicked, say the same or more; a wider or
//! an unknown one is refused and allows nothing.

use marvin_base::js;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::posture::{Direction, FieldChange};
use marvin_turns::answer::Hand;
use marvin_turns::confirms::Rule;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::{Draft, build_raw_act};
use crate::ordinary::{self, Tree, Why, why};
use crate::policy::rank;
use crate::program::PROGRAM;
use crate::status::{MANDATE_MISS, MANDATE_SHADOW};
use crate::util::{append_line, lock, read_lines, since_today, str_of, warn, write_private};

pub const MAX_DAYS: i64 = 90;
pub const MAX_PER_DAY: u64 = 200;
const MAX_KEPT: usize = 100;
/// So much of a plan the supervisor is given to read. What it did not read it
/// does not approve.
pub const MAX_PLAN_CHARS: usize = 64_000;
const DAY_MS: i64 = 24 * 60 * 60_000;
/// The rules whose cards the `confirms` category can cover.
pub const RULES: [&str; 1] = ["gated"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Questions,
    Plans,
    Confirms,
    Accept,
    Close,
    Open,
    Migrations,
    Model,
}

impl Category {
    pub const ALL: [Self; 8] = [
        Self::Questions,
        Self::Plans,
        Self::Confirms,
        Self::Accept,
        Self::Close,
        Self::Open,
        Self::Migrations,
        Self::Model,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Questions => "questions",
            Self::Plans => "plans",
            Self::Confirms => "confirms",
            Self::Accept => "accept",
            Self::Close => "close",
            Self::Open => "open",
            Self::Migrations => "migrations",
            Self::Model => "model",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Questions => "Tab questions",
            Self::Plans => "Plans",
            Self::Confirms => "Ordinary permission cards",
            Self::Accept => "Finished work",
            Self::Close => "Merged tabs",
            Self::Open => "New tabs and queue entries",
            Self::Migrations => "Additive database changes",
            Self::Model => "Model and effort",
        }
    }

    /// What it lets the supervisor do, for the card.
    fn what(self) -> &'static str {
        match self {
            Self::Questions => {
                "It may answer a question a tab asks, when the question names nothing that stays yours."
            }
            Self::Plans => {
                "It may approve the plan a tab presents and let the tab start on it. What the plan's steps do still asks you where it did before."
            }
            Self::Confirms => {
                "It may allow or deny a card for a plain file change in the tab's own folder, a git add or commit, or a new folder or file. A command it cannot read to the end stays yours."
            }
            Self::Accept => {
                "It may accept a tab's finished work and close the tab. The branch is kept and not merged."
            }
            Self::Close => {
                "It may close a tab whose branch is merged and whose folder is clean. The branch is kept."
            }
            Self::Open => {
                "It may open tabs and approve queue entries, each in its own worktree, with no wider settings than your latest tab has, and set to \"answer-questions\" so that it can go on with them."
            }
            Self::Migrations => {
                "It may allow a tab to write a new migration script that only adds a table, a column, an index or a list of values. Running it, and any other script, stays yours."
            }
            Self::Model => {
                "It may change a tab's model and effort, also to a stronger one that costs more. Every other setting stays yours to widen."
            }
        }
    }

    /// The delegation a tab needs. A mandate never lifts it.
    fn needs(self) -> &'static str {
        match self {
            Self::Confirms | Self::Migrations => "answer-confirms",
            _ => "answer-questions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mandate {
    pub id: String,
    pub category: Category,
    /// False: shadow. It records what it would have done, and does nothing.
    pub on: bool,
    /// Only the tabs the supervisor opened, not every tab it watches.
    pub opened_only: bool,
    pub per_day: u64,
    /// For `confirms`: whose cards.
    pub rules: Vec<String>,
    pub created_ms: i64,
    pub expires_ms: i64,
    /// The card it was approved on.
    pub card: String,
    pub withdrawn: bool,
    /// The user's name for another program: a switch for that one, and nothing
    /// for the supervisor.
    pub program: Option<String>,
}

/// The typed part of a request or a record, or what is wrong with it.
struct Terms {
    category: Category,
    on: bool,
    opened_only: bool,
    per_day: u64,
    rules: Vec<String>,
    expires_ms: i64,
    program: Option<String>,
}

/// The categories a switch for another program can have: the cards of a tab's
/// tool calls. Questions it can answer without one, and the rest has no card
/// there.
const FOR_PROGRAMS: [Category; 2] = [Category::Confirms, Category::Migrations];

fn program_of(v: &Value) -> Result<Option<String>, String> {
    let Some(name) = v.get("program").filter(|p| !p.is_null()) else {
        return Ok(None);
    };
    name.as_str()
        .map(js::trim)
        .filter(|n| (1..=60).contains(&js::len(n)) && !n.chars().any(char::is_control))
        .map(|n| Some(n.to_string()))
        .ok_or_else(|| "program is the name you give it, 1 to 60 characters".into())
}

fn terms(v: &Value) -> Result<Terms, String> {
    let category = Category::parse(str_of(v, "category")).ok_or_else(|| {
        let all: Vec<&str> = Category::ALL.iter().map(|c| c.as_str()).collect();
        format!("category must be one of {}", all.join(", "))
    })?;
    let program = program_of(v)?;
    if program.is_some() && !FOR_PROGRAMS.contains(&category) {
        let all: Vec<&str> = FOR_PROGRAMS.iter().map(|c| c.as_str()).collect();
        return Err(format!("another program can have {}", all.join(", ")));
    }
    let on = match str_of(v, "mode") {
        "on" => true,
        // It would have nothing to compare: the program says what it wants.
        "shadow" if program.is_none() => false,
        "shadow" => return Err("another program has no shadow; mode must be on".into()),
        _ => return Err("mode must be shadow or on".into()),
    };
    let opened_only = match str_of(v, "tabs") {
        "" | "all" if program.is_some() => false,
        _ if program.is_some() => return Err("another program has every tab: all".into()),
        "opened" => true,
        "watched" => false,
        // A new tab is not one of either yet.
        "" if category == Category::Open => false,
        _ => return Err("tabs must be opened or watched".into()),
    };
    let per_day = v["perDay"]
        .as_u64()
        .filter(|n| (1..=MAX_PER_DAY).contains(n))
        .ok_or_else(|| format!("perDay must be a whole number from 1 to {MAX_PER_DAY}"))?;
    let rules: Option<Vec<String>> = match v.get("rules") {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(all) => all
            .as_array()
            .and_then(|all| all.iter().map(|r| r.as_str().map(str::to_string)).collect()),
    };
    let rules = rules
        .filter(|all| {
            all.iter().all(|r| RULES.contains(&r.as_str()))
                && all.is_empty() == (category != Category::Confirms)
        })
        .ok_or_else(|| {
            format!(
                "rules names the cards the confirms category covers ({}), and stands for no other category",
                RULES.join(", ")
            )
        })?;
    let expires_ms = v["expiresAt"]
        .as_str()
        .and_then(js::date_parse)
        .ok_or("expiresAt is required: until when it counts")?;
    Ok(Terms {
        category,
        on,
        opened_only,
        per_day,
        rules,
        expires_ms,
        program,
    })
}

fn tabs_of(opened_only: bool, program: Option<&String>) -> &'static str {
    match program {
        Some(_) => "all",
        None if opened_only => "opened",
        None => "watched",
    }
}

impl Mandate {
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "id": self.id,
            "category": self.category.as_str(),
            "mode": if self.on { "on" } else { "shadow" },
            "tabs": tabs_of(self.opened_only, self.program.as_ref()),
            "perDay": self.per_day,
            "rules": self.rules,
            "createdAt": js::iso(self.created_ms),
            "expiresAt": js::iso(self.expires_ms),
            "cardId": self.card,
            "withdrawn": self.withdrawn,
        });
        if let Some(name) = &self.program {
            out["program"] = name.as_str().into();
        }
        out
    }

    /// Each approval takes the place of the one before for the same category
    /// and the same kind of actor.
    fn replaces(&self, other: &Self) -> bool {
        self.category == other.category && self.program.is_some() == other.program.is_some()
    }

    fn read(v: &Value) -> Option<Self> {
        let t = terms(v).ok()?;
        let id = |key: &str| Some(str_of(v, key).to_string()).filter(|s| !s.is_empty());
        let created_ms = js::date_parse(str_of(v, "createdAt"))?;
        (created_ms < t.expires_ms && t.expires_ms - created_ms <= MAX_DAYS * DAY_MS)
            .then_some(())?;
        Some(Self {
            id: id("id")?,
            category: t.category,
            on: t.on,
            opened_only: t.opened_only,
            per_day: t.per_day,
            rules: t.rules,
            created_ms,
            expires_ms: t.expires_ms,
            card: id("cardId")?,
            withdrawn: v["withdrawn"].as_bool()?,
            program: t.program,
        })
    }

    /// It allows nothing that `other` does not.
    fn within(&self, other: &Self) -> bool {
        self.id == other.id
            && self.category == other.category
            && self.card == other.card
            && self.program == other.program
            && self.created_ms == other.created_ms
            && self.on <= other.on
            && self.opened_only >= other.opened_only
            && self.per_day <= other.per_day
            && self.rules.iter().all(|r| other.rules.contains(r))
            && self.expires_ms <= other.expires_ms
            && self.withdrawn >= other.withdrawn
    }
}

pub fn plan_digest(text: &str) -> String {
    digest_args(&json!({"approve": text}))
}

/// What a mandate allows, in the engine's words, from its typed fields alone.
pub fn describe(proposal: &Value) -> Vec<String> {
    let Ok(t) = terms(proposal) else {
        return vec!["This is not a mandate the engine can read; it allows nothing.".into()];
    };
    let mut out = vec![t.category.what().to_string()];
    if let Some(name) = &t.program {
        out.insert(0, format!("\"It\" is another program, which you call \"{name}\". The supervisor gets nothing by this."));
        out.push("MARVIN cannot tell programs apart: any program of yours can use this, also a command that runs in a tab.".into());
        out.push("In every tab of this project. Its answers are marked as another program's, never as yours.".into());
        if t.category == Category::Confirms {
            out.push("Another program can answer such cards without this too. With it, its answers are written down beforehand and listed for you, up to the number below.".into());
        }
    }
    out.push(if !t.on {
        "Shadow: it only records what it would have done, so that you can compare. It does nothing."
            .into()
    } else {
        "On: it does this without asking you.".into()
    });
    if t.category != Category::Open && t.program.is_none() {
        let whose = if t.opened_only {
            "Only in tabs the supervisor opened"
        } else {
            "In every tab it watches"
        };
        out.push(format!(
            "{whose}, where you set the tab to \"{}\" or higher.",
            t.category.needs()
        ));
    }
    out.push(format!("At most {} times a day.", t.per_day));
    out.push(format!(
        "Until {}. You can take it back at any time; the emergency stop ends it at once.",
        js::iso(t.expires_ms)
    ));
    out.push("Never: production, deploys, the main line, release tags, deleting data, throwing work away, money, contracts, credentials, switching a check off, or its own rights and limits.".into());
    out
}

/// An act as each of the two locks reads it, from the act itself.
pub enum Raw<'a> {
    /// The question, its options and the answers.
    Question(&'a [&'a str]),
    Card {
        rule: Option<Rule>,
        tool: &'a str,
        input: &'a Value,
        tree: Tree<'a>,
    },
    /// The tab's mode, its plans as they are shown, and all that the tab said
    /// in its last turn.
    Plan {
        mode: &'a str,
        text: &'a str,
        said: &'a str,
    },
    /// The tab's watch row, what becomes of its worktree, whether its scope is
    /// met.
    Close {
        row: &'a Value,
        worktree: &'a str,
        scope_met: bool,
    },
    /// Titles and briefs, and what their posture has wider than the base.
    Open {
        texts: &'a [&'a str],
        wider: &'a [String],
    },
    Posture(&'a [FieldChange]),
}

impl Raw<'_> {
    /// The category the act is about, whether that one can cover it or not.
    fn about(&self) -> Category {
        match self {
            Self::Question(_) => Category::Questions,
            Self::Card { tool, input, .. } => {
                let path = str_of(input, "file_path");
                let sql = path.contains("migration") && path.ends_with(".sql");
                if *tool == "Write" && sql {
                    Category::Migrations
                } else {
                    Category::Confirms
                }
            }
            Self::Plan { .. } => Category::Plans,
            Self::Close { row, .. } => {
                if str_of(&row["worktree"], "mergedInto").is_empty() {
                    Category::Accept
                } else {
                    Category::Close
                }
            }
            Self::Open { .. } => Category::Open,
            Self::Posture(_) => Category::Model,
        }
    }

    /// The category that can cover the act, or why it is the user's.
    pub fn classify(&self) -> Result<Category, Why> {
        let words = |texts: &[&str]| ordinary::kept_word(texts).map_or(Ok(()), Err);
        let state = |what: &str, text: &str| why("state", what, text);
        match self {
            Self::Question(texts) => {
                words(texts)?;
                Ok(Category::Questions)
            }
            Self::Card {
                rule,
                tool,
                input,
                tree,
            } => ordinary::card(*rule, tool, input, tree),
            Self::Plan { mode, text, said } => {
                if *mode != "plan" {
                    return Err(state("no plan", "the tab has no plan waiting for a yes"));
                }
                if js::len(text) > MAX_PLAN_CHARS {
                    let text = "the plan is longer than the supervisor reads";
                    return Err(why("length", "a longer plan", text));
                }
                let plans = marvin_base::json::parse(text)
                    .ok_or_else(|| state("no plan", "the plan is not readable"))?;
                let plan = plans["plans"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|p| p["id"] == plans["activePlanId"])
                    .map(|p| str_of(p, "text").trim().to_string())
                    .filter(|t| !t.is_empty())
                    .ok_or_else(|| state("no plan", "the tab has no plan waiting for a yes"))?;
                // What is approved is what the tab presented, not a checklist
                // that was there before.
                if !said.contains(&plan) {
                    let text = "the tab's last message does not present this plan";
                    return Err(state("another plan", text));
                }
                let mut all = vec![*said];
                strings(&plans, &mut all);
                words(&all)?;
                Ok(Category::Plans)
            }
            Self::Close {
                row,
                worktree,
                scope_met,
            } => ordinary::closing(row, worktree, *scope_met),
            Self::Open { texts, wider } => {
                if !wider.is_empty() {
                    let wider = wider.join(", ");
                    let text = format!("it would open wider than your latest tab: {wider}");
                    return Err(why("wider", wider, text));
                }
                words(texts)?;
                Ok(Category::Open)
            }
            Self::Posture(changes) => {
                let other = changes
                    .iter()
                    .find(|c| c.field != "model" && c.field != "thinkingMode");
                match other {
                    Some(c) => {
                        let text = format!("{} is not a model or an effort", c.field);
                        Err(why("field", c.field, text))
                    }
                    None if changes.iter().all(|c| c.direction == Direction::Same) => {
                        Err(state("no change", "it changes nothing"))
                    }
                    None => Ok(Category::Model),
                }
            }
        }
    }
}

/// Every text in a value, as it reads without JSON's escapes.
fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(all) => all.iter().for_each(|v| strings(v, out)),
        Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// How many acts a line stands for: a list of tabs is as many as it opens.
fn acts(line: &Value) -> u64 {
    line["count"].as_u64().unwrap_or(1).max(1)
}

/// What the user's approvals left behind, read once for one look.
struct Proof {
    record: Vec<Value>,
    cards: Vec<Value>,
}

/// The user's own click gave a mandate on this card.
fn clicked(card: &Value) -> bool {
    card["state"] == "resolved"
        && card["resolvedBy"] == "user"
        && card["queue"]["kind"] == "mandate"
}

impl Proof {
    /// What the append-only record leaves of a mandate: the approval, narrowed
    /// by each later line. A line that widens is not one this engine wrote.
    fn approved(&self, id: &str) -> Option<Mandate> {
        let mut now: Option<Mandate> = None;
        for line in &self.record {
            if line["mandate"]["id"] != id {
                continue;
            }
            let next = Mandate::read(&line["mandate"])?;
            let first = line["what"] == "approved";
            if first != now.is_none() || now.as_ref().is_some_and(|n| !next.within(n)) {
                return None;
            }
            now = Some(next);
        }
        now
    }

    /// What the user gave and nobody took back, and the list no longer has:
    /// from the record, and from the cards when the record is gone as well.
    fn lost(&self, held: &[Mandate], now: i64) -> Vec<Mandate> {
        let mut last: Vec<Mandate> = Vec::new();
        for line in &self.record {
            if let Some(m) = Mandate::read(&line["mandate"]) {
                last.retain(|x| x.id != m.id);
                last.push(m);
            }
        }
        for item in self.cards.iter().filter(|c| clicked(c)) {
            let card = str_of(item, "id");
            let mut told = item["queue"]["proposal"].clone();
            if !told.is_object() {
                continue;
            }
            told["id"] = format!("card-{card}").into();
            told["cardId"] = card.into();
            told["createdAt"] = item["resolvedAt"].clone();
            told["withdrawn"] = false.into();
            let Some(m) = Mandate::read(&told) else {
                continue;
            };
            // Each approval takes the place of the one before in its category.
            let known = last
                .iter()
                .chain(held)
                .any(|x| x.card == card || (x.replaces(&m) && x.created_ms > m.created_ms));
            if !known {
                last.retain(|x| !x.replaces(&m) || x.created_ms > m.created_ms);
                last.push(m);
            }
        }
        last.retain(|m| !m.withdrawn && now < m.expires_ms && !held.iter().any(|h| h.id == m.id));
        last
    }
}

fn mandates_in(held: &Value) -> Vec<Mandate> {
    let all = held["mandates"].as_array().into_iter().flatten();
    all.filter_map(Mandate::read).collect()
}

const FILE: &str = "mandates.json";
const RECORD: &str = "mandates.jsonl";

impl Supervisor {
    fn proof(&self, project: &str) -> Proof {
        Proof {
            record: self
                .dir(project)
                .map(|d| read_lines(&d.join(RECORD)))
                .unwrap_or_default(),
            cards: self.list_inbox(project),
        }
    }

    /// Why a mandate on disk counts for nothing, if it does.
    fn refused_mandate(&self, proof: &Proof, held: &Mandate) -> Option<&'static str> {
        let Some(approved) = proof.approved(&held.id) else {
            return Some("nothing records that you approved it");
        };
        if self.now_ms() < held.created_ms {
            return Some("the clock stands before the time it was given");
        }
        if !held.within(&approved) {
            return Some("it is wider than what you last approved");
        }
        let card = proof.cards.iter().find(|c| c["id"] == held.card.as_str());
        let shown = card.and_then(|c| terms(&c["queue"]["proposal"]).ok());
        let same = card.is_some_and(clicked)
            && shown.is_some_and(|t| {
                t.category == held.category
                    && t.program == held.program
                    && held.on <= t.on
                    && held.opened_only >= t.opened_only
                    && held.per_day <= t.per_day
                    && held.expires_ms <= t.expires_ms
                    && held.rules.iter().all(|r| t.rules.contains(r))
            });
        (!same).then_some("the card you approved it on does not say this")
    }

    /// Every mandate, the newest last, with why it counts for nothing.
    pub fn mandates(&self, project: &str) -> Vec<(Mandate, Option<&'static str>)> {
        const LOST: &str = "it is no longer on the list of your mandates";
        let proof = self.proof(project);
        let held = self.held_mandates(project);
        let now = self.now_ms();
        let lost = proof.lost(&held, now);
        let mut all: Vec<_> = held
            .into_iter()
            .map(|m| {
                // One that is over takes nothing from the user any more.
                let over = m.withdrawn || now >= m.expires_ms;
                let why = (!over).then(|| self.refused_mandate(&proof, &m)).flatten();
                (m, why)
            })
            .collect();
        all.extend(lost.into_iter().map(|m| (m, Some(LOST))));
        for (m, why) in &all {
            // The click that gives it has not settled its card yet.
            let open = |c: &Value| c["id"] == m.card.as_str() && c["state"] == "open";
            if let Some(why) = why
                && !proof.cards.iter().any(open)
            {
                self.say_refused(project, m, why);
            }
        }
        all
    }

    /// The readable ones on the list.
    fn held_mandates(&self, project: &str) -> Vec<Mandate> {
        let file = self.dir(project).map(|d| d.join(FILE));
        let held = file
            .and_then(|f| marvin_base::fsx::read_text(&f).ok())
            .and_then(|t| marvin_base::json::parse(&t))
            .unwrap_or_default();
        mandates_in(&held)
    }

    /// Once per run of the engine in the ledger, and once as a card.
    fn say_refused(&self, project: &str, m: &Mandate, why: &str) {
        if !lock(&self.refused_mandates).insert(format!("{project}\0{}", m.id)) {
            return;
        }
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "mandate.refused", "by": "marvin", "tab": null, "wakeId": null,
                "decision": "refuse", "mandateId": m.id, "category": m.category.as_str(),
                "reason": format!("a mandate on disk counts for nothing: {why}"),
                "reasonCode": "mandate-refused"}),
        );
        let label = m.category.label();
        let because = json!({"code": "human-only", "label": "What the supervisor may do without you is yours to give", "rule": "ADR-0151"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = build_raw_act("mandate", &m.to_json());
        draft.queue = json!({"kind": "mandate-refused", "mandateId": m.id, "label": label,
        "text": [
            format!("Your mandate for \"{label}\" no longer counts: {why}."),
            "These acts are yours again. Give a new one if you still want it.",
        ]});
        draft.dedupe_key = Some(format!("mandate-refused:{}:{why}", m.id));
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] card not saved: {why}"));
        }
    }

    /// For the status: how many count now, and how many should and do not.
    pub(crate) fn mandate_counts(&self, project: &str) -> Option<Value> {
        let all = self.mandates(project);
        let now = self.now_ms();
        let of = |state: &str, program: bool| {
            let is = |(m, why): &&(Mandate, Option<&str>)| {
                now < m.expires_ms
                    && !m.withdrawn
                    && (m.program.is_some() == program || state == "refused")
                    && self.state_of(m, *why) == state
            };
            all.iter().filter(is).count()
        };
        (!all.is_empty()).then(|| {
            json!({"standing": of("active", false), "programs": of("active", true),
                "refused": of("refused", false)})
        })
    }

    fn state_of(&self, m: &Mandate, refused: Option<&str>) -> &'static str {
        let now = self.now_ms();
        if refused.is_some() {
            "refused"
        } else if m.withdrawn {
            "withdrawn"
        } else if now >= m.expires_ms {
            "expired"
        } else {
            "active"
        }
    }

    /// The caller holds `mandate_file`. The record first: a crash between the
    /// two leaves less allowed, never more.
    fn write_mandates(&self, project: &str, what: &str, changed: &[Mandate]) -> Result<(), String> {
        let dir = self.ensure_dir(project)?;
        let withdrawal = changed.iter().all(|m| m.withdrawn);
        let record = || {
            changed.iter().try_for_each(|m| {
                let what = if m.withdrawn { "withdrawn" } else { what };
                append_line(
                    &dir.join(RECORD),
                    &json!({"at": self.now_iso(), "what": what, "mandate": m.to_json()}),
                )
            })
        };
        let mut all = match marvin_base::fsx::read_to_change(&dir.join(FILE), Value::is_object) {
            Ok(held) => mandates_in(&held.unwrap_or_default()),
            // The record alone is enough to take one back.
            Err(_) if withdrawal => return record(),
            Err(why) => return Err(why),
        };
        for m in changed {
            match all.iter_mut().find(|x| x.id == m.id) {
                Some(held) => *held = m.clone(),
                None => all.push(m.clone()),
            }
        }
        // The oldest of those that are over.
        let mut over = all.len().saturating_sub(MAX_KEPT);
        all.retain(|m| {
            let drop = over > 0 && (m.withdrawn || self.now_ms() >= m.expires_ms);
            over -= usize::from(drop);
            !drop
        });
        let recorded = record();
        if !withdrawal {
            recorded.clone()?;
        }
        let kept: Vec<Value> = all.iter().map(Mandate::to_json).collect();
        let written = write_private(
            &dir.join(FILE),
            &json!({"version": 1, "mandates": kept}),
            Value::is_object,
        );
        // Either file alone is enough to take one back.
        if withdrawal && recorded.is_ok() {
            return Ok(());
        }
        written
    }

    fn mandate_line(&self, project: &str, verb: &str, by: &str, m: &Mandate, reason: String) {
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": verb, "by": by, "tab": null, "wakeId": null,
                "mandateId": m.id, "category": m.category.as_str(), "inboxItemId": m.card,
                "reason": reason, "reasonCode": "mandate"}),
        );
        self.announce(
            "supervisor.mandates",
            json!({"projectId": project, "id": m.id, "category": m.category.as_str()}),
        );
    }

    /// Checked against now, and against what came before: a category starts in
    /// shadow.
    fn check_proposal(&self, project: &str, proposal: &Value) -> Result<Terms, String> {
        let t = terms(proposal)?;
        let now = self.now_ms();
        if t.expires_ms <= now || t.expires_ms > now + MAX_DAYS * DAY_MS {
            return Err(format!(
                "expiresAt must be in the future and at most {MAX_DAYS} days away"
            ));
        }
        let record = self.dir(project).map(|d| read_lines(&d.join(RECORD)));
        let tried = record.unwrap_or_default().iter().any(|l| {
            l["what"] == "approved"
                && l["mandate"]["category"] == t.category.as_str()
                && l["mandate"]["program"].is_null()
        });
        if t.on && !tried && t.program.is_none() {
            return Err(format!(
                "\"{}\" has never run in shadow here; start with that and compare",
                t.category.label()
            ));
        }
        Ok(t)
    }

    /// The click on the card. It takes the place of what the category had.
    pub(crate) fn give_mandate(
        &self,
        project: &str,
        proposal: &Value,
        card: &str,
    ) -> Result<Mandate, String> {
        let _held = lock(&self.mandate_file);
        let t = self.check_proposal(project, proposal)?;
        let given = Mandate {
            id: uuid::Uuid::new_v4().to_string(),
            category: t.category,
            on: t.on,
            opened_only: t.opened_only,
            per_day: t.per_day,
            rules: t.rules,
            created_ms: self.now_ms(),
            expires_ms: t.expires_ms,
            card: card.into(),
            withdrawn: false,
            program: t.program,
        };
        let mut before: Vec<Mandate> = self
            .mandates(project)
            .into_iter()
            .map(|(m, _)| m)
            .filter(|m| m.replaces(&given) && !m.withdrawn)
            .collect();
        if !before.is_empty() {
            before.iter_mut().for_each(|m| m.withdrawn = true);
            self.write_mandates(project, "withdrawn", &before)?;
        }
        self.write_mandates(project, "approved", std::slice::from_ref(&given))?;
        let mode = if given.on { "on" } else { "in shadow" };
        self.mandate_line(
            project,
            "mandate.given",
            "user",
            &given,
            format!(
                "user: \"{}\"{} is {mode} until {}",
                given.category.label(),
                if given.program.is_some() {
                    " for another program"
                } else {
                    ""
                },
                js::iso(given.expires_ms)
            ),
        );
        Ok(given)
    }

    /// Withdraws one, or lowers what `patch` names. Whoever holds the token may.
    fn lower_mandate(
        &self,
        project: &str,
        id: &str,
        patch: Option<&Value>,
        by: &str,
    ) -> Result<Mandate, (u16, String)> {
        let _held = lock(&self.mandate_file);
        let found = self.mandates(project).into_iter().find(|(m, _)| m.id == id);
        let Some((held, refused)) = found else {
            return Err((404, "no mandate with that id".into()));
        };
        if held.withdrawn {
            return Err((409, "it is already withdrawn".into()));
        }
        let mut next = held.clone();
        match patch {
            None => next.withdrawn = true,
            Some(_) if refused.is_some() => {
                return Err((409, "it counts for nothing; withdraw it".into()));
            }
            Some(patch) => {
                let mut wanted = held.to_json();
                for key in ["mode", "tabs", "perDay", "rules", "expiresAt"] {
                    if let Some(value) = patch.get(key) {
                        wanted[key] = value.clone();
                    }
                }
                let t = terms(&wanted).map_err(|why| (400, why))?;
                next.on = t.on;
                next.opened_only = t.opened_only;
                next.per_day = t.per_day;
                next.rules = t.rules;
                next.expires_ms = t.expires_ms;
                if !next.within(&held) {
                    return Err((
                        409,
                        "this would widen it; a wider one is a new card for the user".into(),
                    ));
                }
                if Mandate::read(&next.to_json()).is_none() {
                    return Err((
                        400,
                        "expiresAt lies before it was given; withdraw it".into(),
                    ));
                }
            }
        }
        self.write_mandates(project, "narrowed", std::slice::from_ref(&next))
            .map_err(|why| (500, why))?;
        let did = if next.withdrawn {
            "withdrew"
        } else {
            "narrowed"
        };
        self.mandate_line(
            project,
            if next.withdrawn {
                "mandate.withdrawn"
            } else {
                "mandate.narrowed"
            },
            by,
            &next,
            format!("{by}: {did} \"{}\"", next.category.label()),
        );
        Ok(next)
    }

    /// The mandate that covers this act at this moment, in shadow or on, or
    /// why there is none. `id`: only this one will do.
    pub fn covering(
        &self,
        project: &str,
        session: Option<&str>,
        raw: &Raw,
        id: Option<&str>,
    ) -> Result<Mandate, Why> {
        let category = raw.classify()?;
        if let Raw::Open { texts, .. } = raw
            && let Some(text) = self.excluded_by_policy(project, texts)
        {
            return Err(why("excluded", "your pull policy", text));
        }
        let m = self
            .standing(project, category, id)
            .map_err(|text| why("none", "no mandate", text))?;
        if let Some(session) = session {
            let level = self.state(project)["delegation"][session]
                .as_str()
                .map(str::to_string);
            if self.is_supervisor_session(session)
                || rank(level.as_deref()) < rank(Some(category.needs()))
            {
                let needs = category.needs();
                let text =
                    format!("the tab is not set to \"{needs}\", which a mandate does not lift");
                return Err(why("tab", format!("not set to {needs}"), text));
            }
            if m.opened_only && !self.opened_by_supervisor(project, session) {
                let text = "the mandate is for tabs the supervisor opened";
                return Err(why("tab", "opened by you", text));
            }
        } else if category != Category::Open {
            return Err(why("tab", "no tab", "no tab is named"));
        }
        Ok(m)
    }

    /// The category's mandate, if it counts now and nothing stops the
    /// supervisor.
    pub(crate) fn standing(
        &self,
        project: &str,
        category: Category,
        id: Option<&str>,
    ) -> Result<Mandate, String> {
        if let Some(why) = self.stopped(project) {
            return Err(why.into());
        }
        let state = self.state(project);
        if state["mode"] == "off" || state["paused"] == true {
            return Err("the supervisor is off or paused".into());
        }
        self.mandates(project)
            .into_iter()
            .filter(|(m, _)| m.category == category && m.program.is_none())
            .filter(|(m, _)| id.is_none_or(|id| m.id == id))
            .find(|(m, refused)| self.state_of(m, *refused) == "active")
            .map(|(m, _)| m)
            .ok_or_else(|| {
                format!(
                    "no mandate for \"{}\" counts now",
                    category.label().to_lowercase()
                )
            })
    }

    /// The user's switch for another program. It stands whether the supervisor
    /// is on or not; a stop and a pause end what others do for the user too.
    pub(crate) fn standing_program(
        &self,
        project: &str,
        category: Category,
    ) -> Result<Mandate, String> {
        if let Some(why) = self.stopped(project) {
            return Err(why.into());
        }
        if self.state(project)["paused"] == true {
            return Err("the supervisor is paused".into());
        }
        self.standing_any(project, category, true)
            .ok_or_else(|| "no switch of yours lets another program do this".into())
    }

    /// Runs `act` while no mandate can change, if this one still covers it.
    pub(crate) fn under<T>(
        &self,
        project: &str,
        session: Option<&str>,
        raw: &Raw,
        id: &str,
        act: impl FnOnce() -> T,
    ) -> Result<T, String> {
        let _held = lock(&self.mandate_file);
        if !self.covering(project, session, raw, Some(id))?.on {
            return Err("the mandate is in shadow; it does nothing".into());
        }
        Ok(act())
    }

    /// The intent line of an act under a mandate, if the day has room for one
    /// more. Every intent counts, also of an act that then failed.
    pub(crate) fn begin(&self, project: &str, m: &Mandate, line: &Value) -> Result<(), Why> {
        let _held = lock(&self.mandate_file);
        self.begin_held(project, m, line)
    }

    /// The caller holds `mandate_file`.
    pub(crate) fn begin_held(&self, project: &str, m: &Mandate, line: &Value) -> Result<(), Why> {
        let now = if m.program.is_some() {
            self.standing_program(project, m.category)
        } else {
            self.standing(project, m.category, Some(&m.id))
        }
        .map_err(|text| why("none", "no mandate", text))?;
        let today = self.now_iso();
        let pulled = if m.category == Category::Open {
            // The pull and the mandate open tabs out of one day.
            self.pulled_since(project, |at| since_today(&js::iso(at), &today))
                .map_err(|text| why("limit", "the day's pulls", text))?
        } else {
            0
        };
        let used = self
            .followups
            .ledger
            .read(project, None, None)
            .iter()
            .filter(|l| {
                (l["kind"] == "intent" || l["kind"] == "verb" || l["kind"] == PROGRAM)
                    && l["mandateId"] == m.id.as_str()
                    && since_today(str_of(l, "at"), &today)
            })
            .map(acts)
            .sum::<u64>();
        if !now.on || pulled + used + acts(line) > now.per_day {
            let with = match pulled {
                0 => "",
                _ => ", and pulled tabs count as well",
            };
            let text = format!("the mandate allows {} acts a day{with}", now.per_day);
            return Err(why("limit", "the day's limit", text));
        }
        let mut line = line.clone();
        line["mandateId"] = m.id.as_str().into();
        line["category"] = m.category.as_str().into();
        let unwritten = |text| why("ledger", "not written", text);
        self.followups
            .ledger
            .intent(project, &line)
            .map_err(unwritten)
    }

    /// The tabs opened or approved under a mandate for opening them, at a time
    /// `counts` accepts.
    pub(crate) fn mandated_openings(&self, project: &str, counts: impl Fn(i64) -> bool) -> u64 {
        self.followups
            .ledger
            .read(project, None, None)
            .iter()
            .filter(|l| l["kind"] == "intent" || l["kind"] == "verb")
            .filter(|l| l["mandateId"].is_string() && l["category"] == Category::Open.as_str())
            .filter(|l| js::date_parse(str_of(l, "at")).is_some_and(&counts))
            .map(acts)
            .sum()
    }

    /// The user's own card for a mandate they ask for. It allows nothing yet.
    /// The supervisor's own words, when it is the one that asks.
    fn propose_mandate(
        &self,
        project: &str,
        body: &Value,
        asked: Option<&str>,
    ) -> Result<Value, String> {
        let t = self.check_proposal(project, body)?;
        let mut proposal = json!({
            "category": t.category.as_str(),
            "mode": if t.on { "on" } else { "shadow" },
            "tabs": tabs_of(t.opened_only, t.program.as_ref()),
            "perDay": t.per_day,
            "expiresAt": js::iso(t.expires_ms),
        });
        if !t.rules.is_empty() {
            proposal["rules"] = t.rules.into();
        }
        let for_program = t.program.is_some();
        if let Some(name) = t.program {
            proposal["program"] = name.into();
        }
        let replaces = self
            .standing_any(project, t.category, for_program)
            .map_or(Value::Null, |m| m.to_json());
        let because = json!({"code": "human-only", "label": "What the supervisor may do without you is yours to give", "rule": "ADR-0151"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = build_raw_act("mandate", &proposal);
        draft.queue = json!({"kind": "mandate", "proposal": proposal,
            "label": t.category.label(), "text": describe(&proposal), "replaces": replaces});
        let text = match asked {
            None => "You asked for this; approve it here to give it.",
            Some("") => "The supervisor asks for this.",
            Some(why) => why,
        };
        draft.recommendation = json!({"actionId": "approve", "text": text});
        if asked.is_some() {
            draft.queue["askedBy"] = "supervisor".into();
        }
        draft.act = json!({"type": "queue", "what": "mandate"});
        draft.dedupe_key = Some(format!(
            "mandate:{}",
            digest_args(&json!({"proposal": proposal, "at": self.now_ms()}))
        ));
        self.add_inbox_item(project, draft)
    }

    /// A card and nothing more.
    pub(crate) fn ask_for_mandate(
        &self,
        project: &str,
        wanted: &Value,
        why: &str,
    ) -> Result<Value, String> {
        if !self.keyed() {
            return Err("this engine cannot tell the user's click from another program's, so nobody can give one".into());
        }
        if wanted.get("program").is_some() {
            return Err("a switch for another program is only the user's to ask for".into());
        }
        let quiet = js::iso(self.now_ms() - 7 * DAY_MS);
        let about = |i: &&Value| {
            i["queue"]["kind"] == "mandate"
                && i["queue"]["proposal"]["category"] == wanted["category"]
        };
        for item in self.list_inbox(project).iter().filter(about) {
            if item["state"] == "open" {
                return Err("a card for this category is already waiting for the user".into());
            }
            let asked = item["queue"]["askedBy"] == "supervisor";
            if asked && item["state"] == "dismissed" && str_of(item, "resolvedAt") > quiet.as_str()
            {
                return Err("the user said no to this category in the last week".into());
            }
        }
        self.propose_mandate(project, wanted, Some(why))
    }

    /// Its category, once it is the user's again.
    pub(crate) fn give_back(&self, project: &str, id: &str) -> Result<&'static str, String> {
        self.lower_mandate(project, id, None, "supervisor")
            .map(|m| m.category.label())
            .map_err(|(_, why)| why)
    }

    /// Those that stand, as a wake is told them.
    pub fn mandate_packet(&self, project: &str) -> Option<Value> {
        let lines: Vec<Value> = self
            .mandates(project)
            .iter()
            .filter(|(m, refused)| m.program.is_none() && self.state_of(m, *refused) == "active")
            .map(|(m, _)| {
                let mode = if m.on {
                    "ON"
                } else {
                    "SHADOW (your call is recorded and stays the user's)"
                };
                let tabs = match (m.category, m.opened_only) {
                    (Category::Open, _) => "",
                    (_, true) => "; only tabs you opened",
                    (_, false) => "; every tab you watch",
                };
                format!(
                    "{} (id {}): {mode}{tabs}; at most {} a day; until {}. {}",
                    m.category.label(),
                    m.id,
                    m.per_day,
                    js::iso(m.expires_ms),
                    m.category.what()
                )
                .into()
            })
            .collect();
        (!lines.is_empty()).then(|| lines.into())
    }

    fn standing_any(&self, project: &str, category: Category, program: bool) -> Option<Mandate> {
        self.mandates(project)
            .into_iter()
            .filter(|(m, _)| m.category == category && m.program.is_some() == program)
            .find(|(m, refused)| self.state_of(m, *refused) == "active")
            .map(|(m, _)| m)
    }

    /// `propose`, `narrow` or `withdraw`.
    pub(crate) fn mandate_action(
        &self,
        project: &str,
        action: &str,
        body: &Value,
        hand: Hand,
    ) -> Result<Value, (u16, String)> {
        let id = str_of(body, "id");
        match action {
            "propose" => self
                .propose_mandate(project, body, None)
                .map(|item| json!({"ok": true, "itemId": item["id"]}))
                .map_err(|why| (400, why)),
            "narrow" | "withdraw" => {
                let patch = (action == "narrow").then_some(body);
                self.lower_mandate(project, id, patch, hand.name())?;
                Ok(json!({"ok": true, "mandates": self.mandates_view(project)}))
            }
            _ => Err((400, "action must be propose, narrow or withdraw".into())),
        }
    }

    /// What the window shows.
    pub fn mandates_view(&self, project: &str) -> Value {
        let given: Vec<Value> = self
            .mandates(project)
            .iter()
            .map(|(m, refused)| {
                let mut out = m.to_json();
                out["label"] = m.category.label().into();
                out["state"] = self.state_of(m, *refused).into();
                out["why"] = (*refused).into();
                out["text"] = describe(&out).into();
                out
            })
            .collect();
        let entries = self.followups.ledger.read(project, None, None);
        let stats = crate::status::mandate_stats(&entries);
        let categories: Vec<Value> = Category::ALL
            .iter()
            .map(|c| {
                json!({"id": c.as_str(), "label": c.label(), "what": c.what(),
                    "needs": c.needs(), "stats": stats[c.as_str()]})
            })
            .collect();
        json!({"mandates": given, "categories": categories, "rules": RULES,
            "forPrograms": FOR_PROGRAMS.map(Category::as_str), "maxDays": MAX_DAYS, "maxPerDay": MAX_PER_DAY})
    }

    /// Under the shadow of a mandate: what it would have done, beside what the
    /// user is asked anyway.
    pub(crate) fn note_shadow(&self, project: &str, m: &Mandate, line: Value) {
        self.note_once(project, MANDATE_SHADOW, m, line);
    }

    /// The mandate that stands for the category of an act it did not cover.
    pub(crate) fn beside(&self, project: &str, raw: &Raw) -> Option<Mandate> {
        self.standing(project, raw.about(), None).ok()
    }

    /// An act a standing mandate, in shadow or on, left to the user.
    pub(crate) fn note_miss(&self, project: &str, m: &Mandate, why: &Why, line: Value) {
        let mut line = line;
        line["why"] = json!({"code": why.code, "what": js::slice_to(&why.what, 80)});
        line["reason"] = format!(
            "the mandate for \"{}\" does not cover this: {}",
            m.category.label(),
            why.text
        )
        .into();
        self.note_once(project, MANDATE_MISS, m, line);
    }

    fn note_once(&self, project: &str, kind: &str, m: &Mandate, line: Value) {
        let mut line = line;
        // Every wake that sees the same card would say it again.
        let known = self.followups.ledger.read(project, None, None);
        if known.iter().any(|l| {
            l["kind"] == kind
                && l["mandateId"] == m.id.as_str()
                && l["toolUseId"] == line["toolUseId"]
                && l["rawAct"]["digest"] == line["rawAct"]["digest"]
        }) {
            return;
        }
        line["kind"] = kind.into();
        line["mandateId"] = m.id.as_str().into();
        line["category"] = m.category.as_str().into();
        if self.followups.ledger.append(project, &line).is_none() {
            warn("[supervisor] what a mandate did or did not cover was not recorded");
        }
    }
}
