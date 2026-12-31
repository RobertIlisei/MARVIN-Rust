//! `supervisor-policy.ts`: what a verb may do, decided from the facts alone.
//! Nothing here reads the model's claims as authority.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use marvin_followups::supervisor::acts::HumanOnlyAct;
use marvin_followups::supervisor::state::DELEGATION_LEVELS;
use marvin_sessions::posture::{self, Direction, ModelLookup, Patch};
use marvin_turns::confirms::Rule;
use marvin_turns::supervisor::human_only;
use regex::Regex;
use serde_json::{Value, json};

use crate::evidence::{not_committed, not_evidence};
use crate::util::inside;

/// The rank of a delegation level; none is `off`.
pub fn rank(level: Option<&str>) -> usize {
    level
        .and_then(|l| DELEGATION_LEVELS.iter().position(|x| *x == l))
        .unwrap_or(0)
}

const OBSERVE: usize = 1;
const ANSWER_QUESTIONS: usize = 2;
const ANSWER_CONFIRMS: usize = 3;

#[derive(Debug, Clone, Default)]
pub struct GroundRef {
    pub kind: String,
    pub reference: String,
}

impl GroundRef {
    /// The `grounds` argument of a verb.
    pub fn list(value: Option<&Value>) -> Vec<Self> {
        value
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|g| Self {
                kind: g["kind"].as_str().unwrap_or_default().to_string(),
                reference: g["ref"].as_str().unwrap_or_default().to_string(),
            })
            .collect()
    }
}

/// What somebody who is not the tab or the supervisor said: the user, or, once
/// the engine can tell, another program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub at: String,
    pub text: String,
    pub external: bool,
}

/// The messages a `message:` ground may quote.
pub struct Messages<'a> {
    pub lookup: &'a dyn Fn(&str) -> Option<Said>,
    pub wake_ids: &'a [String],
}

/// The tab a ground is given for.
pub struct Tab<'a> {
    /// Its own worktree; nothing for a tab in the shared checkout.
    pub root: Option<&'a str>,
    /// The commit that worktree was cut from.
    pub base: Option<&'a str>,
    pub started_at: Option<i64>,
}

pub struct GroundContext<'a> {
    pub main_root: &'a str,
    /// Nothing for a ground about the project as a whole.
    pub tab: Option<Tab<'a>>,
    pub charter: &'a str,
    pub brief: Option<&'a Said>,
    pub plan_step_count: u64,
    pub plan_seeded: bool,
    pub messages: Messages<'a>,
}

pub struct Resolved {
    pub kind: String,
    pub reference: String,
    pub provenance: &'static str,
    pub why: Option<String>,
}

impl Resolved {
    /// As the ledger keeps it.
    pub fn plain(&self) -> Value {
        json!({"kind": self.kind, "ref": self.reference, "provenance": self.provenance})
    }
}

const ADR_DIRS: [&str; 3] = ["docs/decisions", "docs/adr", "docs/adrs"];
pub const MIN_QUOTE_CHARS: usize = 12;

fn re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

fn matches(re: &Option<Regex>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

/// JavaScript's `\s`.
pub(crate) const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

static SLUG: LazyLock<Option<Regex>> = LazyLock::new(|| re(r"^(?i-u:[a-z0-9][a-z0-9._-]{0,120})$"));
static ADR: LazyLock<Option<Regex>> = LazyLock::new(|| re(r"^(?i-u:ADR-)?([0-9]{1,4})$"));
static PLAN: LazyLock<Option<Regex>> = LazyLock::new(|| re(r"^([0-9]+)(?:\.[0-9]+)?$"));
static TWO_WORDS: LazyLock<Option<Regex>> = LazyLock::new(|| re(&format!("[^{WS}][{WS}]+[^{WS}]")));
static FILE: LazyLock<Option<Regex>> =
    LazyLock::new(|| re(r"^(main|tab):([^\n\r\u{2028}\u{2029}]+?)(?::([0-9]+))?$"));

const OUTSIDE: &str = "written by another program, not by the user";

pub(crate) fn is_slug(text: &str) -> bool {
    matches(&SLUG, text) && !text.contains("..")
}

/// The four-digit number of an ADR reference.
pub(crate) fn adr_number(text: &str) -> Option<String> {
    let found = ADR.as_ref()?.captures(text)?;
    Some(format!("{:0>4}", &found[1]))
}

fn adr_files(root: &str, num: &str) -> Vec<PathBuf> {
    let prefix = format!("{num}-");
    ADR_DIRS
        .iter()
        .map(|d| Path::new(root).join(d))
        .flat_map(|dir| {
            let mut names = fsx::read_dir_names(&dir).unwrap_or_default();
            names.retain(|f| f.starts_with(&prefix) && f.ends_with(".md"));
            names.into_iter().map(move |f| dir.join(f))
        })
        .collect()
}

fn is_quote(text: &str) -> bool {
    js::len(text) >= MIN_QUOTE_CHARS && matches(&TWO_WORDS, text)
}

/// `main:<path>[:line]` and `tab:<path>[:line]`: the tree, the path, the line.
pub(crate) fn file_ref(text: &str) -> Option<(bool, String, Option<String>)> {
    let found = FILE.as_ref()?.captures(text)?;
    Some((
        &found[1] == "main",
        found[2].to_string(),
        found.get(3).map(|m| m.as_str().to_string()),
    ))
}

pub fn resolve_ground(g: &GroundRef, ctx: &GroundContext) -> Resolved {
    let out = |provenance: &'static str, why: Option<String>| Resolved {
        kind: g.kind.clone(),
        reference: g.reference.clone(),
        provenance,
        why,
    };
    let strong = || out("strong", None);
    let weak = |why: &str| out("weak", Some(why.into()));
    let unresolved = |why: String| out("unresolved", Some(why));
    let tab = ctx.tab.as_ref();
    let tab_root = tab.and_then(|t| t.root);
    let text = js::trim(&g.reference);
    if text.is_empty() {
        return unresolved("empty reference".into());
    }
    match g.kind.as_str() {
        "adr" => {
            let Some(num) = adr_number(text) else {
                return unresolved("not an ADR number".into());
            };
            let files = adr_files(ctx.main_root, &num);
            if !files.is_empty() {
                // Each file of the number: nothing says which one is meant.
                files
                    .iter()
                    .find_map(|f| not_committed(ctx.main_root, f, tab))
                    .map_or_else(strong, weak)
            } else if tab_root.is_some_and(|t| !adr_files(t, &num).is_empty()) {
                weak("exists only in the tab's tree")
            } else {
                unresolved(format!("ADR-{num} does not exist"))
            }
        }
        "charter" => {
            if !is_quote(text) {
                return unresolved(format!(
                    "a charter ground quotes at least {MIN_QUOTE_CHARS} characters and two words"
                ));
            }
            if ctx.charter.contains(text) {
                strong()
            } else {
                unresolved("not a quote from the charter".into())
            }
        }
        "dod" => {
            if !is_quote(text) {
                return unresolved(format!(
                    "a DoD ground quotes at least {MIN_QUOTE_CHARS} characters and two words"
                ));
            }
            match ctx.brief.filter(|b| b.text.contains(text)) {
                Some(brief) if brief.external => weak(OUTSIDE),
                Some(_) => strong(),
                None => unresolved("not in the user's brief".into()),
            }
        }
        "plan" => {
            let n = PLAN
                .as_ref()
                .and_then(|r| r.captures(text))
                .map_or(0.0, |m| js::number(&m[1]));
            #[allow(clippy::cast_precision_loss)]
            if n == 0.0 || n > ctx.plan_step_count as f64 {
                unresolved(format!("no step {text} in the active plan"))
            } else if ctx.plan_seeded {
                strong()
            } else {
                weak("the plan is the tab's or the supervisor's, not seeded from the user's brief")
            }
        }
        "memory" => {
            if !is_slug(text) {
                return unresolved("not a memory slug".into());
            }
            let file = Path::new(ctx.main_root)
                .join(".marvin/memory")
                .join(format!("{text}.md"));
            let Ok(meta) = std::fs::metadata(&file) else {
                return unresolved(format!("no memory fact {text}"));
            };
            #[allow(clippy::cast_precision_loss)]
            if tab
                .and_then(|t| t.started_at)
                .is_some_and(|at| fsx::mtime_ms(&meta) >= at as f64)
            {
                weak("written after the tab started")
            } else {
                // `remember` records neither the tab nor a word of the user's.
                not_committed(ctx.main_root, &file, tab)
                    .map_or_else(strong, |why| weak(&format!("written by a tab, and {why}")))
            }
        }
        // Even what it quotes: only the user's own message is their word.
        "note" => weak("the supervisor's own note, not the user's words"),
        "message" => {
            let (id, quote) = match text.find('#').filter(|h| *h > 0) {
                Some(h) => (js::trim(&text[..h]), js::trim(&text[h + 1..])),
                None => ("", ""),
            };
            if id.is_empty() || quote.is_empty() {
                return unresolved("expected <message id>#<quote>".into());
            }
            if !is_quote(quote) {
                return unresolved(format!(
                    "a message ground quotes at least {MIN_QUOTE_CHARS} characters and two words"
                ));
            }
            let Some(said) = (ctx.messages.lookup)(id) else {
                return unresolved(format!("no message {id} from the user"));
            };
            if !said.text.contains(quote) {
                unresolved("not a quote from that message".into())
            } else if said.external {
                weak(OUTSIDE)
            } else if ctx.messages.wake_ids.iter().any(|w| w == id) {
                strong()
            } else {
                weak("the message belongs to an earlier wake")
            }
        }
        "file" => {
            let Some((main, rel, line)) = file_ref(text) else {
                return unresolved("expected main:<path>[:line] or tab:<path>[:line]".into());
            };
            let Some(root) = (if main { Some(ctx.main_root) } else { tab_root }) else {
                return unresolved("this tab has no tree of its own".into());
            };
            let Some(abs) = inside(root, &rel).filter(|p| p.is_file()) else {
                return unresolved(format!("no file {rel}"));
            };
            if let Some(line) = line {
                #[allow(clippy::cast_precision_loss)]
                let lines = fsx::read_text(&abs).map_or(0, |t| t.split('\n').count()) as f64;
                let n = js::number(&line);
                if n < 1.0 || n > lines {
                    return unresolved(format!("line {line} is past the end of {rel}"));
                }
            }
            if main {
                not_evidence(root, &abs, tab).map_or_else(strong, weak)
            } else {
                weak("the tab's own tree")
            }
        }
        _ => unresolved("unknown ground kind".into()),
    }
}

/// Best effort over the question's words: defence in depth, not the
/// enforcement, which is the stricter gate of a supervisor-touched turn.
static HEURISTIC: LazyLock<Vec<(&str, Option<Regex>)>> = LazyLock::new(|| {
    let b = r"(?-u:\b)";
    let word = |body: &str| re(&format!("{b}(?i-u:{body}){b}"));
    vec![
        ("approve the plan", word("approve (the |this )?plan")),
        (
            "merge request",
            re(&format!("{b}(?:merge requests?){b}|{b}MR{b}")),
        ),
        (
            "pull request",
            re(&format!("{b}(?:pull requests?){b}|{b}PR{b}")),
        ),
        (
            "force",
            re(&format!("{b}(?i-u:force[- ]push){b}|(?i-u:--force){b}")),
        ),
        ("push", word("push(es|ed|ing)?")),
        ("merge", word("merg(e|es|ed|ing)")),
        ("rebase", word("rebas(e|ed|ing)")),
        ("deploy", word("deploy(s|ed|ing|ment)?")),
        ("release", word("release")),
        ("publish", word("publish(es|ed|ing)?")),
        ("migration", word("migrat(e|es|ed|ing|ion|ions)")),
        (".env", re(&format!("(^|[{WS}/`'\"])(?i-u:\\.env){b}"))),
        (
            "credentials",
            re(&format!(
                "{b}(?i-u:credentials?){b}|{b}(?i-u:secrets?){b}|{b}(?i-u:passwords?){b}|{b}(?i-u:api[ -]?keys?){b}|{b}(?i-u:tokens?){b}"
            )),
        ),
        (
            "delete",
            re(&format!(
                "{b}(?i-u:delet(e|es|ed|ing)){b}|{b}(?i-u:discard){b}|{b}(?i-u:drop (the )?(table|branch|database|worktree)){b}|{b}(?i-u:reset --hard){b}"
            )),
        ),
        ("production", word("production|prod")),
        ("ci", re(&format!("{b}(?i-u:pipeline){b}|{b}CI{b}"))),
    ]
});

/// The first human-only term any of the texts names.
pub fn question_heuristic(texts: &[&str]) -> Option<&'static str> {
    HEURISTIC
        .iter()
        .find(|(_, re)| texts.iter().any(|t| matches(re, t)))
        .map(|(term, _)| *term)
}

#[derive(Debug, Clone)]
pub struct Outcome {
    /// `propose`, `act`, `escalate`, `refuse` or `drop`.
    pub decision: &'static str,
    pub reason: String,
    pub grounds: Vec<Value>,
    pub heuristic: Option<&'static str>,
    pub reason_code: Option<String>,
}

impl Outcome {
    pub fn new(decision: &'static str, reason: impl Into<String>, grounds: Vec<Value>) -> Self {
        Self {
            decision,
            reason: reason.into(),
            grounds,
            heuristic: None,
            reason_code: None,
        }
    }

    pub fn code(mut self, code: impl Into<String>) -> Self {
        self.reason_code = Some(code.into());
        self
    }

    fn heuristic(mut self, term: &'static str) -> Self {
        self.heuristic = Some(term);
        self
    }
}

const NOT_A_TARGET: &str = "a supervisor session is never a target (no recursion)";
const OFF: &str = "the supervisor is off";
const SHADOW_REASON: &str = "you asked for it, and this category is in shadow — the supervisor only proposes; you perform it";

fn observe_reason(delegation: Option<&str>) -> String {
    format!(
        "the tab is delegated at \"{}\", below this act — the supervisor recommends, the user decides",
        delegation.unwrap_or("off")
    )
}

/// A reason of this file as a card says it: to the user, with no code of a rule
/// and no number of a decision. Nothing for a text that is not one of them.
pub(crate) fn card_words(reason: &str) -> Option<String> {
    if let Some(label) = observe_label(reason) {
        return Some(label.into());
    }
    let rule = reason
        .strip_prefix("a confirm raised by the ")
        .and_then(|r| r.split_once(" rule is not an ordinary permission confirm"))
        .or_else(|| {
            reason
                .strip_prefix("a ")?
                .split_once(" confirm is a human-only act")
        });
    if let Some((code, _)) = rule {
        return Some(format!("This one is yours to answer: {}", rule_words(code)));
    }
    if let Some((act, _)) = reason.split_once(" is a human-only act (ADR-0127") {
        return Some(format!("This one is yours to decide: {act}"));
    }
    if let Some((what, rest)) = reason.split_once(" names a human-only act (\"") {
        let what = what.strip_prefix("the ")?;
        let (term, rest) = rest.split_once("\", heuristic)")?;
        let rest = rest.replace("the user posts it", "you post it");
        return Some(format!(
            "The {what} names something that only you decide (\"{term}\"){rest}"
        ));
    }
    if reason.starts_with(CHAIN_CAP_NEEDS) {
        return Some(
            "The tab hit the chain cap, and you did not let the supervisor restart it — you decide"
                .into(),
        );
    }
    let cited = reason.strip_prefix(WEAK)?;
    Some(format!(
        "What the supervisor cites does not settle this — {cited}"
    ))
}

const WEAK: &str = "only weak grounds — ";
const CHAIN_CAP_NEEDS: &str = "the tab hit the chain cap; restarting it needs delegation";

/// Why the card of a rule is the user's.
fn rule_words(code: &str) -> &'static str {
    const WORDS: [(Rule, &str); 8] = [
        (
            Rule::SupervisorTouched,
            "the supervisor started this turn or wrote into it",
        ),
        (
            Rule::SharedTree,
            "it changes files that another tab works with",
        ),
        (Rule::MeteredCi, "it spends CI minutes"),
        (Rule::Lane, "it writes outside the folders of this tab"),
        (
            Rule::SessionWorktree,
            "it reaches outside this tab's own copy",
        ),
        (Rule::Discard, "it throws work away"),
        (
            Rule::WorktreeMerge,
            "it merges work that this tab did not write",
        ),
        (Rule::UnknownTool, "MARVIN does not know this tool"),
    ];
    let found = WORDS.iter().find(|(rule, _)| rule.as_str() == code);
    found.map_or("it is not an ordinary permission", |(_, words)| words)
}

/// The same for a card, which is short and speaks to the user.
fn observe_label(reason: &str) -> Option<&'static str> {
    const LABELS: [(&str, &str); 3] = [
        ("off", "You let the supervisor do nothing in this tab"),
        ("observe", "You set this tab to watch only"),
        (
            "answer-questions",
            "You let the supervisor answer only questions in this tab",
        ),
    ];
    let said = |(level, _): &(&str, &str)| observe_reason(Some(level)) == reason;
    LABELS.into_iter().find(said).map(|(_, label)| label)
}

fn unresolved_text(resolved: &[Resolved]) -> Option<String> {
    let bad: Vec<String> = resolved
        .iter()
        .filter(|g| g.provenance == "unresolved")
        .map(|g| {
            format!(
                "{}:{} ({})",
                g.kind,
                g.reference,
                g.why.as_deref().unwrap_or("unresolved")
            )
        })
        .collect();
    (!bad.is_empty()).then(|| format!("citation does not resolve: {}", bad.join("; ")))
}

fn strong(resolved: &[Resolved]) -> bool {
    resolved.iter().any(|g| g.provenance == "strong")
}

/// Why no ground carries the act.
fn weak_text(resolved: &[Resolved]) -> String {
    let each: Vec<String> = resolved
        .iter()
        .map(|g| {
            format!(
                "{}:{} ({})",
                g.kind,
                g.reference,
                g.why.as_deref().unwrap_or(g.provenance)
            )
        })
        .collect();
    format!("{WEAK}{}", each.join("; "))
}

fn resolve_all(grounds: &[GroundRef], ctx: &GroundContext) -> (Vec<Resolved>, Vec<Value>) {
    let resolved: Vec<Resolved> = grounds.iter().map(|g| resolve_ground(g, ctx)).collect();
    let plain = resolved.iter().map(Resolved::plain).collect();
    (resolved, plain)
}

pub struct Answer<'a> {
    pub mode: &'a str,
    pub delegation: Option<&'a str>,
    pub target_is_supervisor: bool,
    pub question_texts: &'a [&'a str],
    pub grounds: &'a [GroundRef],
    pub ctx: &'a GroundContext<'a>,
    /// The reason the model gave for escalating.
    pub escalate: Option<&'a str>,
    pub message_wake: bool,
}

pub fn evaluate_answer(input: &Answer) -> Outcome {
    let (resolved, plain) = resolve_all(input.grounds, input.ctx);
    let done = |decision, reason: String| Outcome::new(decision, reason, plain.clone());
    if input.target_is_supervisor {
        return done("refuse", NOT_A_TARGET.into());
    }
    if input.mode == "off" {
        return done("refuse", OFF.into());
    }
    let level = rank(input.delegation);
    if let Some(reason) = input.escalate {
        return if level >= OBSERVE {
            done("escalate", format!("supervisor escalated: {reason}"))
        } else {
            done(
                "refuse",
                "this tab is not delegated to the supervisor".into(),
            )
        };
    }
    let observe_only = input.message_wake && (OBSERVE..ANSWER_QUESTIONS).contains(&level);
    if level < ANSWER_QUESTIONS && !observe_only {
        return done(
            "refuse",
            format!(
                "delegation \"{}\" does not allow answering questions",
                input.delegation.unwrap_or("off")
            ),
        );
    }
    if let Some(term) = question_heuristic(input.question_texts) {
        return done(
            "escalate",
            format!("the question names a human-only act (\"{term}\", heuristic)"),
        )
        .heuristic(term);
    }
    if resolved.is_empty() {
        return done(
            "refuse",
            "no grounds cited — every answer cites what it rests on".into(),
        );
    }
    if let Some(bad) = unresolved_text(&resolved) {
        return done("refuse", bad);
    }
    if !strong(&resolved) {
        return done("escalate", weak_text(&resolved));
    }
    if observe_only {
        return done("escalate", observe_reason(input.delegation)).code("delegation-observe");
    }
    if input.mode != "autonomous" && input.message_wake {
        return done("escalate", SHADOW_REASON.into()).code("shadow");
    }
    if input.mode == "autonomous" {
        done(
            "act",
            "grounded; the questions category is autonomous".into(),
        )
    } else {
        done(
            "propose",
            "grounded; shadow mode records the proposal and performs nothing".into(),
        )
    }
}

pub struct SetPosture<'a> {
    pub mode: &'a str,
    pub delegation: Option<&'a str>,
    pub target_is_supervisor: bool,
    pub from: &'a Value,
    pub patch: &'a Patch,
    pub lookup: &'a ModelLookup<'a>,
    pub grounds: &'a [GroundRef],
    pub ctx: &'a GroundContext<'a>,
    pub message_wake: bool,
}

pub fn evaluate_set_posture(input: &SetPosture) -> Outcome {
    let (resolved, plain) = resolve_all(input.grounds, input.ctx);
    let done = |decision, reason: String| Outcome::new(decision, reason, plain.clone());
    if input.target_is_supervisor {
        return done("refuse", NOT_A_TARGET.into());
    }
    if input.mode == "off" {
        return done("refuse", OFF.into());
    }
    if rank(input.delegation) < ANSWER_QUESTIONS {
        return done(
            "refuse",
            format!(
                "delegation \"{}\" does not allow changing posture",
                input.delegation.unwrap_or("off")
            ),
        );
    }
    let changes = posture::classify_posture_change(input.from, input.patch, input.lookup);
    let widening: Vec<String> = changes
        .iter()
        .filter(|c| c.direction == Direction::Widen)
        .map(posture::FieldChange::text)
        .collect();
    if !widening.is_empty() {
        return done(
            "escalate",
            format!("widening is the user's act: {}", widening.join("; ")),
        )
        .code("widening");
    }
    if resolved.is_empty() {
        return done(
            "refuse",
            "no grounds cited — every posture change cites what it rests on".into(),
        );
    }
    if let Some(bad) = unresolved_text(&resolved) {
        return done("refuse", bad);
    }
    if !strong(&resolved) {
        return done("escalate", weak_text(&resolved));
    }
    let what = changes
        .iter()
        .map(posture::FieldChange::text)
        .collect::<Vec<_>>()
        .join("; ");
    let what = if what.is_empty() {
        "no change".into()
    } else {
        what
    };
    if input.mode != "autonomous" && input.message_wake {
        return done("escalate", SHADOW_REASON.into()).code("shadow");
    }
    if input.mode == "autonomous" {
        done(
            "act",
            format!("narrowing ({what}); the posture category is autonomous"),
        )
    } else {
        done(
            "propose",
            format!("narrowing ({what}); shadow mode records the proposal and performs nothing"),
        )
    }
}

/// What send, cancel and confirm share.
struct Judge<'a> {
    resolved: Vec<Resolved>,
    plain: Vec<Value>,
    mode: &'a str,
    delegation: Option<&'a str>,
    message_wake: bool,
}

impl<'a> Judge<'a> {
    fn new(
        grounds: &[GroundRef],
        ctx: &GroundContext,
        mode: &'a str,
        delegation: Option<&'a str>,
        message_wake: bool,
    ) -> Self {
        let (resolved, plain) = resolve_all(grounds, ctx);
        Self {
            resolved,
            plain,
            mode,
            delegation,
            message_wake,
        }
    }

    fn done(&self, decision: &'static str, code: &str, reason: impl Into<String>) -> Outcome {
        Outcome::new(decision, reason, self.plain.clone()).code(code)
    }

    fn common(&self, target_is_supervisor: bool) -> Option<Outcome> {
        if target_is_supervisor {
            return Some(self.done("refuse", "supervisor-session", NOT_A_TARGET));
        }
        (self.mode == "off").then(|| self.done("refuse", "off", OFF))
    }

    fn observe_card(&self, needs: usize) -> bool {
        let level = rank(self.delegation);
        self.message_wake && level >= OBSERVE && level < needs
    }

    fn grounds_verdict(&self, what: &str) -> Option<Outcome> {
        if self.resolved.is_empty() {
            return Some(self.done(
                "refuse",
                "ungrounded",
                format!("no grounds cited — every {what} cites what it rests on"),
            ));
        }
        if let Some(bad) = unresolved_text(&self.resolved) {
            return Some(self.done("refuse", "unresolvable-citation", bad));
        }
        (!strong(&self.resolved))
            .then(|| self.done("escalate", "weak-grounds-only", weak_text(&self.resolved)))
    }

    /// The last step of each: a card for the user's own request, else the act
    /// in autonomy and the proposal in shadow.
    fn last(&self, observe_only: bool, category: &str, shadow_does: &str) -> Outcome {
        if observe_only {
            return self.done(
                "escalate",
                "delegation-observe",
                observe_reason(self.delegation),
            );
        }
        if self.message_wake && self.mode != "autonomous" {
            return self.done("escalate", "shadow", SHADOW_REASON);
        }
        if self.mode == "autonomous" {
            self.done(
                "act",
                "grounded",
                format!("grounded; the {category} category is autonomous"),
            )
        } else {
            self.done(
                "propose",
                "grounded",
                format!("grounded; shadow mode records the proposal and {shadow_does}"),
            )
        }
    }
}

pub const NUDGES_PER_PLAN_STEP: usize = 2;
pub const FAILED_TURNS_BEFORE_ESCALATION: u64 = 2;

pub struct SendInput<'a> {
    pub mode: &'a str,
    pub delegation: Option<&'a str>,
    pub target_is_supervisor: bool,
    pub kind: &'a str,
    pub tab_refusal: Option<(String, String)>,
    pub scope_met: bool,
    pub secret: bool,
    pub heuristic: Option<&'static str>,
    pub prior_nudges_at_step: usize,
    pub failed_turns_in_a_row: u64,
    pub duplicate_queued: bool,
    pub attention_kind: Option<&'a str>,
    pub chain_cap_restarts: usize,
    pub grounds: &'a [GroundRef],
    pub ctx: &'a GroundContext<'a>,
    pub message_wake: bool,
}

pub fn evaluate_send(input: &SendInput) -> Outcome {
    let j = Judge::new(
        input.grounds,
        input.ctx,
        input.mode,
        input.delegation,
        input.message_wake,
    );
    if let Some(first) = j.common(input.target_is_supervisor) {
        return first;
    }
    let observe_only = j.observe_card(ANSWER_QUESTIONS);
    let level = rank(input.delegation);
    let shown = input.delegation.unwrap_or("off");
    if level < ANSWER_QUESTIONS && !observe_only {
        return j.done(
            "refuse",
            "delegation",
            format!("delegation \"{shown}\" does not allow messages"),
        );
    }
    if input.secret {
        return j.done(
            "refuse",
            "secret",
            "the message carries a secret-shaped string (ADR-0127 §6)",
        );
    }
    if let Some((code, reason)) = &input.tab_refusal {
        return j.done("refuse", code, reason.clone());
    }
    if input.duplicate_queued {
        return j.done("refuse", "duplicate-queued", "the same message is already queued for this tab and has not been delivered — look at the tab's state, do not send it again");
    }
    if input.scope_met {
        return j.done("refuse", "scope-met", "the tab closed its scope (scope met) and has been idle since; a finished tab is the user's to reopen or close");
    }
    if let Some(term) = input.heuristic {
        return j
            .done(
                "escalate",
                "heuristic",
                format!("the message names a human-only act (\"{term}\", heuristic)"),
            )
            .heuristic(term);
    }
    if input.attention_kind == Some("chain-cap") && !observe_only {
        if level < ANSWER_CONFIRMS {
            return j.done("escalate", "chain-cap-delegation", format!("{CHAIN_CAP_NEEDS} \"answer-confirms\", this tab is at \"{shown}\" — the user decides"));
        }
        if input.chain_cap_restarts >= 1 {
            return j.done("escalate", "chain-cap-repeat", "the tab hit the chain cap again after a supervisor restart and no user turn has run since — the user decides");
        }
    }
    let failed = input.failed_turns_in_a_row;
    if failed >= FAILED_TURNS_BEFORE_ESCALATION {
        return j.done("escalate", "repeated-failures", format!("the tab's last {failed} turns ended in an error — another message would retry the failure; the user decides what happens next"));
    }
    if input.kind == "nudge" && input.prior_nudges_at_step >= NUDGES_PER_PLAN_STEP {
        return j.done("escalate", "nudge-cap", format!("{} nudges at this plan step without spine progress — the user decides what happens next", input.prior_nudges_at_step));
    }
    j.grounds_verdict("message")
        .unwrap_or_else(|| j.last(observe_only, "nudges", "sends nothing"))
}

pub fn evaluate_notice(
    mode: &str,
    any_delegated: bool,
    secret: bool,
    heuristic: Option<&'static str>,
    message_wake: bool,
) -> Outcome {
    let done = |decision, code: &str, reason: String| {
        Outcome::new(decision, reason, Vec::new()).code(code)
    };
    if mode == "off" {
        return done("refuse", "off", OFF.into());
    }
    if !any_delegated {
        return done("refuse", "delegation", "no open tab is delegated at \"answer-questions\" or above, so the supervisor has no authority to speak to the project".into());
    }
    if secret {
        return done(
            "refuse",
            "secret",
            "the notice carries a secret-shaped string (ADR-0127 §6)".into(),
        );
    }
    if let Some(term) = heuristic {
        return done("escalate", "heuristic", format!("the notice names a human-only act (\"{term}\", heuristic) and would reach every tab — the user posts it")).heuristic(term);
    }
    if message_wake && mode != "autonomous" {
        return done("escalate", "shadow", SHADOW_REASON.into());
    }
    if mode == "autonomous" {
        done("act", "allowed", "the nudges category is autonomous".into())
    } else {
        done(
            "propose",
            "allowed",
            "shadow mode records the proposal and posts nothing".into(),
        )
    }
}

/// The turn a cancel would stop.
pub struct Running {
    pub machine: bool,
    pub by_supervisor: bool,
    pub mutated: bool,
}

pub struct Cancel<'a> {
    pub mode: &'a str,
    pub delegation: Option<&'a str>,
    pub target_is_supervisor: bool,
    pub turn: Option<Running>,
    pub grounds: &'a [GroundRef],
    pub ctx: &'a GroundContext<'a>,
    pub message_wake: bool,
}

pub fn evaluate_cancel(input: &Cancel) -> Outcome {
    let j = Judge::new(
        input.grounds,
        input.ctx,
        input.mode,
        input.delegation,
        input.message_wake,
    );
    if let Some(first) = j.common(input.target_is_supervisor) {
        return first;
    }
    if rank(input.delegation) < ANSWER_QUESTIONS {
        return j.done(
            "refuse",
            "delegation",
            format!(
                "delegation \"{}\" does not allow cancelling a turn",
                input.delegation.unwrap_or("off")
            ),
        );
    }
    let Some(turn) = &input.turn else {
        return j.done("refuse", "no-live-turn", "the tab has no turn running");
    };
    if !turn.machine && !turn.by_supervisor {
        return j.done(
            "escalate",
            "human-turn",
            "the running turn is one the user started — only the user stops it",
        );
    }
    if turn.mutated {
        return j.done("escalate", "mid-write", "the running turn has started writing; cancelling it could leave a half-applied edit (ADR-0069)");
    }
    j.grounds_verdict("cancel")
        .unwrap_or_else(|| j.last(false, "nudges", "cancels nothing"))
}

pub struct Confirm<'a> {
    pub mode: &'a str,
    pub delegation: Option<&'a str>,
    pub target_is_supervisor: bool,
    pub raised_by: Option<Rule>,
    pub user_only: bool,
    pub act: Option<&'a HumanOnlyAct>,
    pub grounds: &'a [GroundRef],
    pub ctx: &'a GroundContext<'a>,
    pub message_wake: bool,
}

pub fn evaluate_confirm(input: &Confirm) -> Outcome {
    let j = Judge::new(
        input.grounds,
        input.ctx,
        input.mode,
        input.delegation,
        input.message_wake,
    );
    if let Some(first) = j.common(input.target_is_supervisor) {
        return first;
    }
    let level = rank(input.delegation);
    if level < OBSERVE {
        return j.done(
            "refuse",
            "delegation",
            "this tab is not delegated to the supervisor",
        );
    }
    if input.raised_by == Some(Rule::AskUserQuestion) {
        return j.done("refuse", "is-question", "that is a question — use `answer`");
    }
    if input.user_only {
        return j.done(
            "refuse",
            "user-only",
            "only the user can answer this confirm: the supervisor touched this turn (ADR-0127 §5)",
        );
    }
    if let Some(rule) = input.raised_by.filter(|r| human_only(*r)) {
        return j.done(
            "escalate",
            "human-only",
            format!(
                "a {} confirm is a human-only act (ADR-0127 §4)",
                rule.as_str()
            ),
        );
    }
    if let Some(act) = input.act {
        return j.done(
            "escalate",
            "human-only",
            format!(
                "{} is a human-only act (ADR-0127 §4, {})",
                act.label, act.item
            ),
        );
    }
    let observe_only = j.observe_card(ANSWER_CONFIRMS);
    if level < ANSWER_CONFIRMS && !observe_only {
        return j.done(
            "refuse",
            "delegation",
            format!(
                "delegation \"{}\" does not allow answering confirms",
                input.delegation.unwrap_or("off")
            ),
        );
    }
    if input.raised_by != Some(Rule::Gated) {
        return j.done(
            "escalate",
            "human-only",
            format!(
                "a confirm raised by the {} rule is not an ordinary permission confirm",
                input.raised_by.map_or("unknown", Rule::as_str)
            ),
        );
    }
    j.grounds_verdict("confirm")
        .unwrap_or_else(|| j.last(observe_only, "confirms", "answers nothing"))
}

const WINDOW_MS: i64 = 10 * 60_000;
/// Tries that did nothing: how many end a wake's acts, and how many hold the
/// project for ten minutes. They are a brake, not a limit on work.
const REFUSED_PER_WAKE: usize = 8;
const REFUSED_PER_WINDOW: usize = 24;

/// The breaker of one wake and the rates of ten minutes (ADR-0127 §6).
#[derive(Default)]
pub struct Limiter {
    acts: std::collections::HashMap<String, Vec<Act>>,
    /// When a try did nothing.
    refused: std::collections::HashMap<String, Vec<i64>>,
    /// Until when nothing may be done, because what was done is not known.
    unknown: std::collections::HashMap<String, i64>,
}

/// When, in which tab, and what: a kind and a digest or an id.
pub(crate) type Act = (i64, String, String);

/// Why an act is one too many.
#[derive(Debug, PartialEq, Eq)]
pub struct Over {
    pub why: String,
    /// When waiting is enough.
    pub until: Option<i64>,
}

/// What the wake that asks did so far.
#[derive(Debug, Default, Clone, Copy)]
pub struct Asking<'a> {
    pub acts: u64,
    pub refused: usize,
    /// The tab and the key of each act of this wake.
    pub own: &'a [(String, String)],
    /// The user's own message started it. The rates of ten minutes do not hold
    /// back what they ask for now; the limits of one wake do.
    pub by_user: bool,
}

fn kind_of(key: &str) -> &str {
    key.split_once(':').map_or(key, |(kind, _)| kind)
}

impl Limiter {
    pub(crate) fn knows(&self, project: &str) -> bool {
        self.acts.contains_key(project)
    }

    /// What the last engine wrote down; nothing when that cannot be read.
    pub(crate) fn load(&mut self, project: &str, kept: Option<(Vec<Act>, Vec<i64>)>, now: i64) {
        if kept.is_none() {
            self.unknown.insert(project.into(), now + WINDOW_MS);
        }
        let (acts, refused) = kept.unwrap_or_default();
        self.acts.insert(project.into(), acts);
        self.refused.insert(project.into(), refused);
    }

    pub(crate) fn acts(&self, project: &str) -> &[Act] {
        self.acts.get(project).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn refused(&self, project: &str) -> &[i64] {
        self.refused.get(project).map_or(&[], Vec::as_slice)
    }

    fn recent(&mut self, project: &str, now: i64) -> &mut Vec<Act> {
        let list = self.acts.entry(project.to_string()).or_default();
        list.retain(|a| a.0 > now - WINDOW_MS);
        list
    }

    /// Whether this act is over a limit. `caps` is the state's `caps`.
    pub fn check(
        &mut self,
        project: &str,
        tab: &str,
        key: &str,
        asking: Asking,
        caps: &Value,
        now: i64,
    ) -> Result<(), Over> {
        let cap = |name: &str| caps[name].as_u64().unwrap_or(0);
        let over = |why: String| Err(Over { why, until: None });
        let per_wake = cap("maxActionsPerWake");
        if asking.acts >= per_wake {
            return over(format!(
                "per-wake breaker: {per_wake} acts already this wake"
            ));
        }
        if asking.refused >= REFUSED_PER_WAKE {
            return over(format!(
                "{REFUSED_PER_WAKE} tries of this wake were refused, so it tries nothing more"
            ));
        }
        if let Some(until) = self.unknown.get(project).filter(|until| now < **until) {
            return Err(Over {
                why: "rate limit: what was done in the last ten minutes cannot be read, so nothing is done until they have passed".into(),
                until: Some(*until),
            });
        }
        let same = |t: &str, k: &str| t == tab && k == key;
        let list = self.recent(project, now);
        let again = if asking.by_user {
            asking.own.iter().any(|(t, k)| same(t, k))
        } else {
            list.iter().any(|a| same(&a.1, &a.2))
        };
        if again {
            return over("duplicate: the same act on the same tab inside ten minutes".into());
        }
        if asking.by_user {
            return Ok(());
        }
        // Full: when enough of them are ten minutes old.
        let full = |times: Vec<i64>, cap: u64| {
            let left = times.len().checked_sub(usize::try_from(cap).ok()?)?;
            times.get(left).map(|at| at + WINDOW_MS)
        };
        let kind = kind_of(key);
        let mut all: Vec<(i64, bool)> = list
            .iter()
            .map(|a| (a.0, a.1 == tab && kind_of(&a.2) == kind))
            .collect();
        all.sort_unstable();
        let per_kind = cap("perTabActsPer10Min");
        let alike = all.iter().filter(|(_, same)| *same).map(|(at, _)| *at);
        if let Some(until) = full(alike.collect(), per_kind) {
            let place = if tab.is_empty() {
                "in the project"
            } else {
                "on this tab"
            };
            return Err(Over {
                why: format!("rate limit: {per_kind} of `{kind}` {place} in ten minutes"),
                until: Some(until),
            });
        }
        let global = cap("globalActsPer10Min");
        if let Some(until) = full(all.iter().map(|(at, _)| *at).collect(), global) {
            return Err(Over {
                why: format!("rate limit: {global} acts across the project in ten minutes"),
                until: Some(until),
            });
        }
        let refused = self.refused.entry(project.into()).or_default();
        refused.retain(|at| *at > now - WINDOW_MS);
        if refused.len() >= REFUSED_PER_WINDOW {
            return over(format!(
                "{REFUSED_PER_WINDOW} tries were refused in ten minutes, so nothing more is tried until they have passed"
            ));
        }
        Ok(())
    }

    pub fn record(&mut self, project: &str, tab: &str, key: &str, now: i64) {
        self.recent(project, now)
            .push((now, tab.to_string(), key.to_string()));
    }

    pub(crate) fn forget(&mut self, project: &str, tab: &str, key: &str) {
        if let Some(list) = self.acts.get_mut(project) {
            list.retain(|a| a.1 != tab || a.2 != key);
        }
    }

    /// The try did nothing: it is no act, and the same may be tried again.
    pub fn take_back(&mut self, project: &str, tab: &str, key: &str, now: i64) {
        let list = self.recent(project, now);
        if let Some(at) = list.iter().rposition(|a| a.1 == tab && a.2 == key) {
            list.remove(at);
        }
        self.refused.entry(project.into()).or_default().push(now);
    }
}
