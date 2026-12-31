//! Which working rules are on in a project (ADR-0158). What protects the user
//! is not here and cannot be switched off here.

use std::io;

use marvin_base::{file_lock, fsx, js, json};
use serde_json::{Map, Value, json};

use crate::{BuiltinGate, Note, Rules, native_gate, store, text};

/// One of MARVIN's own working rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Working {
    pub id: &'static str,
    /// `deny`, `nudge`, or `prompt` for what is only advice.
    pub tier: &'static str,
    /// When it lets a call pass without being met, for a rule that does: after
    /// `twice` or `once` a turn, or `session` (twice a session).
    pub passes: &'static str,
    /// The engine sees that what the rule asks for was done, or that it cannot
    /// be done. So it stops every time, unless the user chose otherwise.
    pub can_always: bool,
}

const fn rule(
    id: &'static str,
    tier: &'static str,
    passes: &'static str,
    can_always: bool,
) -> Working {
    Working {
        id,
        tier,
        passes,
        can_always,
    }
}

/// MARVIN's template, in the order the pane shows it.
pub const WORKING_RULES: [Working; 22] = [
    rule("builtin:graphify-first", "deny", "twice", true),
    rule("builtin:graph-drift-deny", "deny", "once", true),
    rule("builtin:graph-pointer", "nudge", "", false),
    rule("builtin:ship-impact", "deny", "twice", true),
    rule("builtin:ship-review", "deny", "twice", true),
    rule("builtin:advisor-on-adr", "deny", "twice", true),
    rule("builtin:advisor-verdict", "deny", "once", false),
    rule("builtin:plan-spine", "deny", "twice", true),
    rule("builtin:plan-upkeep", "deny", "once", false),
    rule("builtin:scope-met", "deny", "once", false),
    rule("builtin:skills-named", "deny", "session", true),
    rule("builtin:skills-first", "deny", "session", true),
    rule("builtin:backlog-care", "deny", "twice", false),
    rule("builtin:go-ahead", "deny", "once", false),
    rule("builtin:prose-question", "nudge", "", false),
    rule("builtin:command-retry", "nudge", "", false),
    rule("builtin:plan-first", "prompt", "", false),
    rule("builtin:decisions", "prompt", "", false),
    rule("builtin:skill-moments", "prompt", "", false),
    rule("builtin:simple-code", "prompt", "", false),
    rule("builtin:wording", "prompt", "", false),
    rule("builtin:project-upkeep", "prompt", "", false),
];

/// Whether a rule at this tier leaves a count behind.
pub fn is_counted(id: &str, tier: &str) -> bool {
    match id {
        "builtin:command-retry" | "builtin:prose-question" => false,
        _ => tier != "prompt",
    }
}

/// The levels at which a rule does something, the firmest first. A rule that
/// speaks when the turn is over has nobody to remind, and advice needs words in
/// the text a session starts with (`rules_off.rs` in the context crate).
pub fn levels(id: &str) -> &'static [&'static str] {
    match id {
        "builtin:command-retry" | "builtin:prose-question" => &["nudge"],
        "builtin:skills-named" => &["deny"],
        "builtin:go-ahead"
        | "builtin:scope-met"
        | "builtin:plan-upkeep"
        | "builtin:backlog-care" => &["deny", "prompt"],
        "builtin:graph-drift-deny"
        | "builtin:graph-pointer"
        | "builtin:plan-spine"
        | "builtin:skills-first" => &["deny", "nudge"],
        _ if working(id).is_some_and(|w| w.tier == "prompt") => &["prompt"],
        _ => &["deny", "nudge", "prompt"],
    }
}

pub(crate) fn has_level(id: &str, tier: &str) -> bool {
    levels(id).contains(&tier)
}

/// The level a stored one works at: as built, when the rule does not have it.
pub(crate) fn level(id: &str, stored: &str) -> String {
    if TIERS.contains(&stored) && has_level(id, stored) {
        stored.into()
    } else {
        native_gate(id).tier
    }
}

/// Why a rule cannot work at this level.
pub fn refuses_level(id: &str, tier: &str) -> Option<&'static str> {
    if !TIERS.contains(&tier) {
        return Some("a rule can stop, remind or advise");
    }
    (!has_level(id, tier)).then(|| match levels(id) {
        ["prompt"] => "nothing can check this rule, so it can only be advice",
        ["nudge"] => "this rule can only remind",
        _ if tier == "prompt" => "the text a session starts with says nothing about this rule, so advice would do nothing",
        _ => "the turn is over when this rule speaks, so a reminder would reach nobody; it stops, or you switch it off",
    })
}

pub fn working(id: &str) -> Option<&'static Working> {
    WORKING_RULES.iter().find(|w| w.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Set {
    Blank,
    Template,
    Own,
}

impl Set {
    pub fn parse(raw: &str) -> Option<Set> {
        match raw {
            "blank" => Some(Set::Blank),
            "template" => Some(Set::Template),
            "own" => Some(Set::Own),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Set::Blank => "blank",
            Set::Template => "template",
            Set::Own => "own",
        }
    }
}

/// What the user's own list starts from. `Table` is the rule table with the
/// edits in it, which is how a project works when nobody chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Blank,
    Template,
    Table,
}

impl Start {
    pub fn parse(raw: &str) -> Option<Start> {
        match raw {
            "blank" => Some(Start::Blank),
            "template" => Some(Start::Template),
            "table" => Some(Start::Table),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Start::Blank => "blank",
            Start::Template => "template",
            Start::Table => "table",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub set: Set,
    pub from: Start,
    /// Somebody chose, for this project or for new ones.
    pub chosen: bool,
}

const NOBODY: Choice = Choice {
    set: Set::Own,
    from: Start::Table,
    chosen: false,
};

/// In place of a choice that is stored and means nothing: MARVIN's rules, as
/// they are built.
const DAMAGED: Choice = Choice {
    set: Set::Template,
    from: Start::Template,
    chosen: true,
};

/// The choice an entry stands for, `Err` for one that means nothing.
fn stored(entry: &Value) -> Result<Option<Choice>, ()> {
    if entry.is_null() {
        return Ok(None);
    }
    let from = match &entry["from"] {
        Value::Null => Start::Table,
        from => from.as_str().and_then(Start::parse).ok_or(())?,
    };
    Ok(Some(Choice {
        set: Set::parse(text(entry, "set")).ok_or(())?,
        from,
        chosen: true,
    }))
}

fn choice_of(entry: &Value) -> Option<Choice> {
    stored(entry).unwrap_or(Some(DAMAGED))
}

/// Whether the file of the choices can be used.
fn usable(sets: &Value) -> bool {
    sets.is_object() && (sets["projects"].is_null() || sets["projects"].is_object())
}

pub(crate) const TIERS: [&str; 3] = ["prompt", "nudge", "deny"];
const BRAKES: [&str; 2] = ["always", "twice"];

/// Is each value of a change one that means something?
fn known(change: &Value) -> bool {
    let one_of = |value: &Value, all: &[&str]| {
        value.is_null() || value.as_str().is_some_and(|v| all.contains(&v))
    };
    (change["on"].is_null() || change["on"].is_boolean())
        && one_of(&change["tier"], &TIERS)
        && one_of(&change["brake"], &BRAKES)
}

/// A change of one of MARVIN's rules in one project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change<'a> {
    pub on: Option<bool>,
    pub tier: Option<&'a str>,
    /// `always`, `twice` (it gives way), or empty for how the rule is built.
    pub brake: Option<&'a str>,
    /// Empty for MARVIN's text.
    pub message: Option<&'a str>,
}

/// Why a rule cannot be added or changed in a project on a fixed list.
pub const NOT_OWN: &str =
    "this project does not work with your own rules; switch it to \"Your own\" first";

/// A rule as its start gives it, before the user's changes.
fn base(rules: &Rules, choice: Choice, id: &str) -> BuiltinGate {
    let off = |gate: BuiltinGate| BuiltinGate { off: true, ..gate };
    match (choice.set, choice.from) {
        (Set::Blank, _) | (Set::Own, Start::Blank) => off(native_gate(id)),
        (Set::Template, _) | (Set::Own, Start::Template) => native_gate(id),
        // The blast radius belongs to the review's row of the table.
        (Set::Own, Start::Table) if id == "builtin:ship-impact" => {
            rules.builtin("builtin:ship-review")
        }
        (Set::Own, Start::Table) => rules.builtin(id),
    }
}

/// A value that means nothing leaves the rule on and as it is built.
fn with(mut gate: BuiltinGate, id: &str, change: &Value) -> BuiltinGate {
    let built = native_gate(id);
    if !change["on"].is_null() {
        gate.off = change["on"] == false;
    }
    match &change["tier"] {
        Value::Null => {}
        tier => gate.tier = level(id, tier.as_str().unwrap_or_default()),
    }
    match &change["brake"] {
        Value::Null => {}
        brake => {
            let known = brake.as_str().filter(|b| BRAKES.contains(b));
            gate.brake = known.map_or(built.brake, |b| Some(b.into()));
        }
    }
    if let Some(message) = change["message"].as_str() {
        gate.message = Some(message.into());
    }
    gate
}

/// Puts a change into what is stored; an empty text takes the stored one out.
fn merge(row: &mut Map<String, Value>, change: &Change) {
    if let Some(on) = change.on {
        row.insert("on".into(), on.into());
    }
    for (key, given) in [
        ("tier", change.tier),
        ("brake", change.brake),
        ("message", change.message.map(js::trim)),
    ] {
        match given {
            Some("") => {
                row.shift_remove(key);
            }
            Some(value) => {
                row.insert(key.into(), js::slice_to(value, 1200).into());
            }
            None => {}
        }
    }
}

impl Rules {
    fn sets(&self) -> Value {
        let mut cache = crate::locked(&self.sets);
        let mtime = std::fs::metadata(&self.sets_path)
            .map(|m| fsx::mtime_ms(&m).to_bits())
            .unwrap_or_default();
        if let Some((at, sets)) = &*cache
            && *at == mtime
        {
            return sets.clone();
        }
        let sets = match fsx::read_text(&self.sets_path) {
            Ok(t) => json::parse(&t).filter(usable).unwrap_or(Value::Null),
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
            Err(_) => Value::Null,
        };
        *cache = Some((mtime, sets.clone()));
        sets
    }

    /// Whether something that is stored for this project means nothing: the
    /// file, the choice, or a value of one of MARVIN's rules. What means
    /// nothing never switches a rule off; the rule is as it is built.
    pub fn sets_damaged(&self, project: &str) -> bool {
        let sets = self.sets();
        let entry = match &sets["projects"][project] {
            Value::Null => &sets["default"],
            entry => entry,
        };
        let Ok(choice) = stored(entry) else {
            return true;
        };
        let choice = choice.unwrap_or(NOBODY);
        if sets.is_null() {
            return true;
        }
        if choice.set != Set::Own {
            return false;
        }
        let changes = &sets["projects"][project]["changes"][choice.from.as_str()];
        let table = choice.from == Start::Table;
        WORKING_RULES.iter().any(|w| !known(&changes[w.id]))
            || table && self.read().iter().any(crate::means_nothing)
    }

    pub fn choice(&self, project: &str) -> Choice {
        let sets = self.sets();
        if sets.is_null() {
            return DAMAGED;
        }
        choice_of(&sets["projects"][project])
            .or_else(|| choice_of(&sets["default"]))
            .unwrap_or(NOBODY)
    }

    /// The choice for projects that have none of their own.
    pub fn default_choice(&self) -> Option<Choice> {
        choice_of(&self.sets()["default"])
    }

    /// How one of MARVIN's rules works in a project.
    pub fn gate(&self, project: &str, id: &str) -> BuiltinGate {
        self.gate_under(self.choice(project), project, id)
    }

    /// The level the user chose for a rule that does not have it, so that the
    /// rule works as it is built. Nothing for a level MARVIN wrote itself: a
    /// row's `acceptedAt` moves only when its level is changed.
    pub fn missing_level(&self, project: &str, id: &str) -> Option<String> {
        let choice = self.choice(project);
        if choice.set != Set::Own {
            return None;
        }
        let sets = self.sets();
        let change = &sets["projects"][project]["changes"][choice.from.as_str()][id]["tier"];
        let chosen = if !change.is_null() {
            change.as_str()?.to_string()
        } else if choice.from == Start::Table {
            let rows = self.read();
            let row = rows
                .iter()
                .find(|r| crate::is_builtin(r) && text(r, "id") == id)?;
            if row["acceptedAt"] == row["createdAt"] {
                return None;
            }
            text(row, "tier").to_string()
        } else {
            return None;
        };
        (TIERS.contains(&chosen.as_str()) && !has_level(id, &chosen)).then_some(chosen)
    }

    /// The same under a choice that is not made yet.
    pub fn gate_under(&self, choice: Choice, project: &str, id: &str) -> BuiltinGate {
        let gate = base(self, choice, id);
        if choice.set != Set::Own {
            return gate;
        }
        let sets = self.sets();
        with(
            gate,
            id,
            &sets["projects"][project]["changes"][choice.from.as_str()][id],
        )
    }

    /// A rule of the user's own list as it would be after a change.
    pub fn gate_after(&self, project: &str, id: &str, change: &Change) -> BuiltinGate {
        let choice = self.choice(project);
        let sets = self.sets();
        let mut row = sets["projects"][project]["changes"][choice.from.as_str()][id]
            .as_object()
            .cloned()
            .unwrap_or_default();
        merge(&mut row, change);
        with(base(self, choice, id), id, &Value::Object(row))
    }

    /// The user's own rules work only in their own list.
    pub fn own_rules_work(&self, project: &str) -> bool {
        self.choice(project).set == Set::Own
    }

    /// MARVIN's rules that are off in a project, for the prompt.
    pub fn off(&self, project: &str) -> Vec<&'static str> {
        let choice = self.choice(project);
        WORKING_RULES
            .iter()
            .map(|w| w.id)
            .filter(|id| self.gate_under(choice, project, id).off)
            .collect()
    }

    /// Where a switch leads. With no start given it is the last one.
    pub fn target(&self, project: Option<&str>, set: Set, from: Option<Start>) -> Choice {
        let sets = self.sets();
        let entry = project.map_or(&sets["default"], |p| &sets["projects"][p]);
        let last = choice_of(entry).map(|c| c.from);
        Choice {
            set,
            from: from.or(last).unwrap_or(Start::Table),
            chosen: true,
        }
    }

    /// What a switch changes: MARVIN's rules that go on, that go off, and that
    /// stay on and work differently.
    pub fn preview(&self, project: &str, to: Choice) -> Value {
        let now = self.choice(project);
        let (mut on, mut off, mut changed) = (Vec::new(), Vec::new(), Vec::new());
        for w in &WORKING_RULES {
            let a = self.gate_under(now, project, w.id);
            let b = self.gate_under(to, project, w.id);
            match (a.off, b.off) {
                (true, false) => on.push(w.id),
                (false, true) => off.push(w.id),
                (false, false) if a != b => changed.push(w.id),
                _ => {}
            }
        }
        json!({ "on": on, "off": off, "changed": changed, "ownRules": to.set == Set::Own })
    }

    fn change_sets(&self, change: impl FnOnce(&mut Map<String, Value>)) -> io::Result<()> {
        let _held = file_lock::hold(&self.sets_path)?;
        let mut sets = match store::read(&self.sets_path)? {
            Some(sets) if usable(&sets) => sets.as_object().cloned().unwrap_or_default(),
            _ => {
                fsx::keep_unreadable(&self.sets_path, usable).map_err(io::Error::other)?;
                Map::new()
            }
        };
        sets.insert("version".into(), 1.into());
        change(&mut sets);
        store::write(&self.sets_path, &Value::Object(sets))?;
        *crate::locked(&self.sets) = None;
        Ok(())
    }

    /// The user's choice for a project. Changes made under another choice stay
    /// in the file and count again with it.
    pub fn choose(&self, project: &str, to: Choice) -> io::Result<()> {
        self.change_sets(|sets| put(entry(sets, project), to))
    }

    /// The choice for new projects. The ones `known` keep what they have.
    pub fn choose_default(&self, to: Choice, known: &[String]) -> io::Result<()> {
        let had = self.default_choice().unwrap_or(NOBODY);
        self.change_sets(|sets| {
            for project in known {
                let entry = entry(sets, project);
                if !entry.contains_key("set") {
                    put(entry, had);
                }
            }
            put(object(sets, "default"), to);
        })
    }

    /// Change one of MARVIN's rules in the user's own list.
    pub fn change(
        &self,
        project: &str,
        id: &str,
        change: &Change,
    ) -> io::Result<Result<(), String>> {
        if let Err(why) = self.may_change(project, id, change) {
            return Ok(Err(why));
        }
        let choice = self.choice(project);
        self.change_sets(|sets| {
            let entry = entry(sets, project);
            put(entry, choice);
            let row = object(object(object(entry, "changes"), choice.from.as_str()), id);
            merge(row, change);
        })?;
        Ok(Ok(()))
    }

    fn may_change(&self, project: &str, id: &str, change: &Change) -> Result<(), String> {
        let w = working(id).ok_or("no such rule")?;
        if self.choice(project).set != Set::Own {
            return Err(NOT_OWN.into());
        }
        if let Some(tier) = change.tier.filter(|t| !t.is_empty())
            && let Some(why) = refuses_level(id, tier)
        {
            return Err(why.into());
        }
        match change.brake {
            None | Some("") => Ok(()),
            Some("always" | "twice") if w.can_always => Ok(()),
            Some("always") => Err(
                "MARVIN cannot see that this rule was met, so a stop without an end could hold a turn for ever"
                    .into(),
            ),
            Some(_) => Err("this rule has no such brake".into()),
        }
    }

    /// Counts one of MARVIN's rules for a project. Best effort.
    pub(crate) fn note_working(&self, project: &str, id: &str, kind: Note) {
        if working(id).is_none() {
            return;
        }
        let Ok(_held) = file_lock::hold(&self.counts_path) else {
            return;
        };
        let mut counts = self.all_counts();
        let row = object(object(object(&mut counts, "projects"), project), id);
        let key = match kind {
            Note::Fired => "fired",
            Note::Bypass => "bypasses",
        };
        // A count that began without its day never gets a later one.
        if row.is_empty() {
            row.insert("since".into(), js::now_iso().into());
        }
        let n = row.get(key).and_then(Value::as_f64).unwrap_or(0.0) + 1.0;
        row.insert(key.into(), n.into());
        let _ = store::write(&self.counts_path, &Value::Object(counts));
    }

    /// Rule id to `fired`, `bypasses` and `since` in this project.
    pub fn counts(&self, project: &str) -> Map<String, Value> {
        let mut all = self.all_counts();
        let mine = all.get_mut("projects").and_then(|p| p.get_mut(project));
        match mine.map(Value::take) {
            Some(Value::Object(counts)) => counts,
            _ => Map::new(),
        }
    }

    fn all_counts(&self) -> Map<String, Value> {
        let read = fsx::read_text(&self.counts_path);
        match read.ok().and_then(|t| json::parse(&t)) {
            Some(Value::Object(counts)) => counts,
            _ => Map::new(),
        }
    }
}

fn put(entry: &mut Map<String, Value>, to: Choice) {
    entry.insert("set".into(), to.set.as_str().into());
    entry.insert("from".into(), to.from.as_str().into());
}

fn object<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = map.entry(key).or_insert(Value::Null);
    if !slot.is_object() {
        *slot = json!({});
    }
    // INFALLIBLE: made an object above.
    #[allow(clippy::unwrap_used)]
    slot.as_object_mut().unwrap()
}

fn entry<'a>(sets: &'a mut Map<String, Value>, project: &str) -> &'a mut Map<String, Value> {
    object(object(sets, "projects"), project)
}
