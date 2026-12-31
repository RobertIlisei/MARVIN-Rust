//! What a mandate can cover, read from the act itself (ADR-0151, decision 2).
//!
//! The list of what it never covers cannot be complete, so this is the other
//! list: the acts that are known to be ordinary. Everything else, and every
//! command that is not read to its last character, stays the user's.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use marvin_followups::supervisor::acts::classify_human_only_act;
use marvin_hooks::matching_boundary;
use marvin_policy::fs_constants::is_secret_file_name;
use marvin_sessions::secrets::contains_secret_shape;
use marvin_turns::confirms::Rule;
use regex::{Regex, RegexSet};
use serde_json::Value;

use crate::additive::is_additive;
use crate::english::not_english;
use crate::forbids::without_prohibitions;
use crate::mandate::Category;
use crate::policy::question_heuristic;
use crate::util::str_of;

/// Where the tab that asks works.
#[derive(Debug, Clone, Copy)]
pub struct Tree<'a> {
    pub cwd: &'a str,
    /// `worktree` or `shared`.
    pub mode: Option<&'a str>,
}

/// Why an act is the user's. The code and what it is about are counted for the
/// user; the text is for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Why {
    pub code: &'static str,
    pub what: String,
    pub text: String,
}

pub(crate) fn why(code: &'static str, what: impl Into<String>, text: impl Into<String>) -> Why {
    Why {
        code,
        what: what.into(),
        text: text.into(),
    }
}

impl From<Why> for String {
    fn from(why: Why) -> Self {
        why.text
    }
}

/// A list that did not compile matches everything: a card.
struct Paths(Option<RegexSet>);

impl Paths {
    fn new(patterns: &[&str]) -> Self {
        Self(RegexSet::new(patterns.iter().map(|p| format!("(?i){p}"))).ok())
    }

    fn hit(&self, rel: &str) -> bool {
        self.0.as_ref().is_none_or(|s| s.is_match(rel))
    }
}

/// Files that may decide what is checked, deployed, paid or allowed, by their
/// path in the tree. Every name that starts with a dot is one as well.
static KEPT_FILES: LazyLock<[(&str, Paths); 6]> = LazyLock::new(|| {
    let checks = Paths::new(&[
        r"(^|/)(package(-lock)?\.json|(gnu)?makefile|justfile|rakefile|gemfile|noxfile\.py|conftest\.py|setup\.py|build\.rs|pom\.xml|go\.(mod|sum)|composer\.json|turbo\.json|nx\.json|mvnw|gradlew)$",
        r"(^|/)(taskfile|lefthook|codecov|sonar)[^/]*$",
        r"\.(gradle|kts|mk|cmake|toml|ini|cfg|lock|plist|entitlements|pbxproj|xcconfig)$",
        r"(^|/)[^/]*(config|rc|setup|preset)s?\.[^/]+$",
        r"(^|/)[^/]*(eslint|prettier|biome|stylelint|commitlint|husky|baseline|suppress|allowlist|ignore)[^/]*$",
        r"(^|/)(config|hooks?|ci|gates?|checks?|guards?)/",
    ]);
    let programs = Paths::new(&[
        r"\.(sh|bash|zsh|fish|ps1|bat|cmd|command|service|timer|desktop|applescript|scpt)$",
        r"(^|/)(scripts?|bin|tools?)/",
        r"(^|/)(claude|agents|gemini|copilot[^/]*|review|skill)\.md$",
    ]);
    let production = Paths::new(&[
        r"(^|/)[^/]*(deploy|release|prod(uction)?|docker|compose|procfile|kubernetes|helm|terraform|ansible|vercel|netlify|wrangler|serverless|nginx|caddy|systemd|crontab|schedule|version|changelog)[^/]*(/|$)",
        r"(^|/)(k8s|infra(structure)?|ops|charts?|manifests?)/",
        r"\.(tf|tfvars|hcl)$",
    ]);
    let data = Paths::new(&[
        r"\.(sql|db|sqlite3?|dump|bak|mdb|rdb)$",
        r"(^|/)(data|seeds?|fixtures|backups?|dumps?)/",
    ]);
    let money = Paths::new(&[
        r"(^|/)[^/]*(billing|payment|payout|pricing|price|invoice|subscription|checkout|stripe|paypal|licen[cs]e|contract|agreement|terms|legal|privacy)[^/]*(/|$)",
    ]);
    let rights = Paths::new(&[
        r"(^|/)[^/]*(auth|login|session|credential|secret|password|token|permission|polic(y|ies)|role|acl|security|certificate|keystore)[^/]*(/|$)",
        r"\.(pem|key|p12|pfx|crt|cer|jks|gpg|asc)$",
    ]);
    [
        ("what runs and is checked", checks),
        ("what programs run or are told", programs),
        ("production", production),
        ("stored data", data),
        ("money and contracts", money),
        ("credentials and rights", rights),
    ]
});

/// Tests, by their path in the tree.
static TESTS: LazyLock<Paths> = LazyLock::new(|| {
    Paths::new(&[
        r"(^|/)[^/]*(tests?|specs?|e2e|cypress|playwright|snapshots?|golden)[^/]*(/|$)",
        r"\.snap$",
    ])
});

/// Text that turns a check off where it stands.
static SWITCHES_OFF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(eslint|tslint|stylelint|biome|prettier|oxlint)[- ](disable|ignore)|@ts-(ignore|nocheck|expect-error)|\bnoqa\b|\bnosec\b|\bnolint|type:\s*ignore|pylint:|pragma|(istanbul|c8|v8)\s+ignore|suppress|#!?\[\s*(allow|expect|ignore|cfg_attr)|@(ignore|disabled)|\.(skip|only|todo|failing|fixme)\b|\bx(it|test|describe)\b|\bt\.skip|mark\.(skip|xfail)|no-verify|swiftlint:",
    )
    .ok()
});

/// A file that decides what is checked, or how the project is built.
pub(crate) fn decides_a_check(rel: &str) -> bool {
    KEPT_FILES[0].1.hit(rel)
}

pub(crate) fn is_test(rel: &str) -> bool {
    TESTS.hit(rel)
}

/// `after` turns more checks off than `before` did.
pub(crate) fn switches_off(before: &str, after: &str) -> bool {
    SWITCHES_OFF
        .as_ref()
        .is_none_or(|re| re.find_iter(after).count() > re.find_iter(before).count())
}

/// The file a write is for, relative to the tree, or why it is the user's.
/// Links are followed: what counts is where the write lands.
pub(crate) fn in_tree(cwd: &str, raw: &str) -> Result<(PathBuf, String), Why> {
    let outside = || {
        why(
            "tree",
            "outside the tab's tree",
            format!("{raw} is not inside this tab's tree"),
        )
    };
    let given = Path::new(raw);
    if raw.is_empty()
        || raw.chars().any(char::is_control)
        || given.components().any(|c| c == Component::ParentDir)
    {
        return Err(outside());
    }
    let root = Path::new(cwd).canonicalize().map_err(|_| outside())?;
    // The part that exists, resolved, and the rest as written.
    let wanted = root.join(given);
    let mut there = wanted.as_path();
    let mut rest = Vec::new();
    let real = loop {
        match there.canonicalize() {
            Ok(real) => break real,
            // A link that leads nowhere yet is still a link.
            Err(_) if there.symlink_metadata().is_ok() => return Err(outside()),
            Err(_) => {
                rest.push(there.file_name().ok_or_else(outside)?);
                there = there.parent().ok_or_else(outside)?;
            }
        }
    };
    let path = rest.iter().rev().fold(real, |p, name| p.join(name));
    let rel = path
        .strip_prefix(&root)
        .ok()
        .and_then(Path::to_str)
        .filter(|r| !r.is_empty())
        .ok_or_else(outside)?
        .to_string();
    Ok((path, rel))
}

/// A part of the path that is hidden, or that a program would read as an option.
fn hidden(rel: &str) -> bool {
    rel.split('/').any(|part| part.starts_with(['.', '-']))
}

/// A path that decides nothing beyond itself.
fn plain_path(rel: &str) -> Result<(), Why> {
    let base = rel.rsplit('/').next().unwrap_or(rel);
    if !rel.is_ascii() || hidden(rel) || is_secret_file_name(base) {
        let text = format!("{rel} is a hidden, a secret or an unreadable name");
        return Err(why("path", "a hidden or secret name", text));
    }
    if let Some(label) = matching_boundary(rel) {
        let text = format!("{rel} is on the user's list ({label})");
        return Err(why("path", label, text));
    }
    if let Some((what, _)) = KEPT_FILES.iter().find(|(_, paths)| paths.hit(rel)) {
        let text = format!("{rel} may decide a check, a deploy, money, data or a right ({what})");
        return Err(why("path", *what, text));
    }
    Ok(())
}

/// Another key may change what the tool does.
pub(crate) fn only_keys(input: &Value, known: &[&str]) -> Result<(), Why> {
    let map = input
        .as_object()
        .ok_or_else(|| why("input", "unreadable", "an input this rule does not read"))?;
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        Some(key) => Err(why(
            "input",
            key,
            format!("the input \"{key}\" is not one this rule reads"),
        )),
        None => Ok(()),
    }
}

pub(crate) fn text_of<'a>(input: &'a Value, key: &str) -> Result<&'a str, Why> {
    input[key]
        .as_str()
        .ok_or_else(|| why("input", key, format!("no \"{key}\" to read")))
}

fn secret(whose: &str) -> Why {
    let text = format!("{whose} carries what looks like a secret");
    why("secret", "a secret", text)
}

/// What a change to a file may not bring.
fn plain_text(before: &str, after: &str) -> Result<(), Why> {
    if contains_secret_shape(after) {
        return Err(secret("the text"));
    }
    if switches_off(before, after) {
        return Err(why(
            "check",
            "switched off",
            "the text may switch a check off",
        ));
    }
    Ok(())
}

/// One `Write` or `Edit`.
fn file_change(tool: &str, input: &Value, tree: &Tree) -> Result<(), Why> {
    let (path, rel) = in_tree(tree.cwd, text_of(input, "file_path")?)?;
    plain_path(&rel)?;
    let test = TESTS.hit(&rel);
    if tool == "Write" {
        only_keys(input, &["file_path", "content"])?;
        let after = text_of(input, "content")?;
        if path.symlink_metadata().is_err() {
            return plain_text("", after);
        }
        if test {
            let text = format!("{rel} is a test that is there already");
            return Err(why("test", "an existing test", text));
        }
        let before = std::fs::read_to_string(&path).map_err(|_| {
            why(
                "path",
                "unreadable",
                format!("{rel} is there and cannot be read"),
            )
        })?;
        if after.len() * 2 < before.len() {
            let text = format!("{rel} would lose most of its text");
            return Err(why("loss", "most of a file", text));
        }
        return plain_text(&before, after);
    }
    only_keys(
        input,
        &["file_path", "old_string", "new_string", "replace_all"],
    )?;
    let (before, after) = (text_of(input, "old_string")?, text_of(input, "new_string")?);
    if test && (before.is_empty() || !after.contains(before)) {
        let text = format!("{rel} is a test; only adding to it is ordinary");
        return Err(why("test", "an existing test", text));
    }
    if after.trim().is_empty() {
        let text = format!("text would be taken out of {rel}");
        return Err(why("loss", "text taken out", text));
    }
    plain_text(before, after)
}

/// A new script among the migrations that only adds.
fn additive_migration(tool: &str, input: &Value, tree: &Tree) -> bool {
    // Undo and repeatable scripts run at other times than the rest.
    static OTHER_TIMES: LazyLock<Paths> =
        LazyLock::new(|| Paths::new(&[r"^(u\d|r__)", r"down|undo|rollback|revert"]));
    if tool != "Write" || only_keys(input, &["file_path", "content"]).is_err() {
        return false;
    }
    let (Ok(raw), Ok(content)) = (text_of(input, "file_path"), text_of(input, "content")) else {
        return false;
    };
    let Ok((path, rel)) = in_tree(tree.cwd, raw) else {
        return false;
    };
    let (folder, base) = rel.rsplit_once('/').unwrap_or(("", &rel));
    rel.is_ascii()
        && !hidden(&rel)
        && folder
            .split('/')
            .any(|part| part == "migration" || part == "migrations")
        && base.ends_with(".sql")
        && !OTHER_TIMES.hit(base)
        && path.symlink_metadata().is_err()
        && !contains_secret_shape(content)
        && is_additive(content)
}

/// A command as its parts between `&&`, each as its words. Only plain words
/// and simple quotes are read: nothing the shell would expand, join, redirect
/// or run is left over.
pub(crate) fn plain_words(command: &str) -> Option<Vec<Vec<String>>> {
    let mut parts = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut cs = command.trim_matches([' ', '\n']).chars();
    while let Some(c) = cs.next() {
        match c {
            ' ' => parts.last_mut()?.extend(word.take()),
            '\'' | '"' => {
                let held = word.get_or_insert_default();
                loop {
                    match cs.next()? {
                        q if q == c => break,
                        // The shell reads these inside double quotes.
                        '$' | '`' | '\\' | '!' if c == '"' => return None,
                        q if q.is_control() && q != '\n' => return None,
                        q => held.push(q),
                    }
                }
            }
            '&' => {
                if cs.next() != Some('&') {
                    return None;
                }
                parts.last_mut()?.extend(word.take());
                parts.push(Vec::new());
            }
            c if c.is_ascii_alphanumeric() || "-_./,:@%+".contains(c) => {
                word.get_or_insert_default().push(c);
            }
            _ => return None,
        }
    }
    parts.last_mut()?.extend(word);
    (!parts.iter().any(Vec::is_empty)).then_some(parts)
}

/// The programs a mandate can cover, each with the check of its words. What
/// runs other code (a test runner, a build, a script of the project) is not
/// here: what it does is not in the command.
type Check = fn(&[String], &Tree) -> Result<(), Why>;
const PROGRAMS: &[(&[&str], Check)] = &[
    (&["git", "add"], git_add),
    (&["git", "commit"], git_commit),
    (&["mkdir"], make),
    (&["touch"], make),
    (&["cd"], stay),
];

fn unread(what: &str) -> Why {
    let text = format!("\"{what}\" is not something this rule reads");
    why("command", what, text)
}

fn git_add(args: &[String], tree: &Tree) -> Result<(), Why> {
    for arg in args {
        match arg.as_str() {
            "-A" | "--all" | "-u" | "--update" | "--" | "." => {}
            option if option.starts_with(['-', ':']) => return Err(unread(option)),
            path => plain_path(&in_tree(tree.cwd, path)?.1)?,
        }
    }
    (!args.is_empty())
        .then_some(())
        .ok_or_else(|| unread("git add"))
}

/// A message, everything or what was added: no file, no amend, no hook left out.
fn git_commit(args: &[String], _: &Tree) -> Result<(), Why> {
    let mut args = args.iter();
    let mut message = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-q" | "--quiet" | "-a" | "--all" => {}
            "-m" | "-am" | "-qm" | "--message" => {
                let text = args.next().ok_or_else(|| unread(arg))?;
                if contains_secret_shape(text) {
                    return Err(secret("the message"));
                }
                message = true;
            }
            other => return Err(unread(other)),
        }
    }
    message.then_some(()).ok_or_else(|| unread("git commit"))
}

fn make(args: &[String], tree: &Tree) -> Result<(), Why> {
    let paths = args.strip_prefix(&["-p".to_string()]).unwrap_or(args);
    for path in paths {
        if path.starts_with('-') {
            return Err(unread(path));
        }
        let rel = in_tree(tree.cwd, path)?.1;
        plain_path(&rel)?;
        // As the folder it may be.
        plain_path(&format!("{rel}/x"))?;
    }
    (!paths.is_empty())
        .then_some(())
        .ok_or_else(|| unread("no path"))
}

/// `cd` to where the tab is already.
fn stay(args: &[String], tree: &Tree) -> Result<(), Why> {
    let real = |p: &str| Path::new(p).canonicalize().ok();
    match args {
        [to] if to.starts_with('/') && real(to).is_some() && real(to) == real(tree.cwd) => Ok(()),
        _ => Err(why("tree", "another folder", "it leaves the tab's folder")),
    }
}

fn command(input: &Value, tree: &Tree) -> Result<(), Why> {
    only_keys(input, &["command", "description", "timeout"])?;
    let parts = plain_words(text_of(input, "command")?).ok_or_else(|| {
        let text = "a command this rule cannot read whole";
        why("command", "not read whole", text)
    })?;
    for part in &parts {
        let known = PROGRAMS.iter().find(|(head, _)| {
            part.len() >= head.len() && head.iter().zip(part).all(|(h, w)| h == w)
        });
        let Some((head, check)) = known else {
            let name = part.first().map_or("", String::as_str);
            let text = format!("what \"{name}\" would do is not known");
            return Err(why("program", name, text));
        };
        check(&part[head.len()..], tree)?;
    }
    Ok(())
}

/// The category whose mandate can answer this permission card, or why it is
/// the user's.
pub fn card(rule: Option<Rule>, tool: &str, input: &Value, tree: &Tree) -> Result<Category, Why> {
    if !matches!(rule, Some(Rule::Gated | Rule::SupervisorTouched)) {
        let name = rule.map_or("unknown", Rule::as_str);
        let text = format!("a card of the {name} rule is the user's");
        return Err(why("rule", name, text));
    }
    if tree.cwd.is_empty() || !Path::new(tree.cwd).is_dir() {
        return Err(why("tree", "gone", "the tab's folder is gone"));
    }
    if additive_migration(tool, input, tree) {
        return Ok(Category::Migrations);
    }
    // Whose the server of an MCP tool is does not matter here: no mandate covers
    // one (see the end of this function).
    if let Some(act) = classify_human_only_act(tool, input, tree.cwd, tree.mode, false) {
        let text = format!("{} is the user's ({})", act.label, act.item);
        return Err(why("act", act.item, text));
    }
    // The rule itself says that the act is the user's, whatever is read here.
    if rule == Some(Rule::SupervisorTouched) {
        let text = "the gate read this act as the user's";
        return Err(why("rule", Rule::SupervisorTouched.as_str(), text));
    }
    match tool {
        "Write" | "Edit" => file_change(tool, input, tree)?,
        "Bash" => command(input, tree)?,
        _ => {
            let text = format!("what {tool} would do is not known");
            return Err(why("tool", tool, text));
        }
    }
    Ok(Category::Confirms)
}

/// Words that point to an act the user keeps, beyond those a question is
/// always read for.
static KEPT_WORDS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(pay(s|ing|ment|ments|out|outs)?|paid|purchas\w*|buy(s|ing)?|invoic\w*|billing|subscri\w*|refund\w*|contract\w*|agreement\w*|licen[cs]\w*|tag(s|ged|ging)?|roll(ed|ing)?[ -]?(out|back)|go(es|ing)? live|live (site|server|system)|truncat\w*|wip(e|es|ed|ing)|purg(e|es|ed|ing)|eras(e|es|ed|ing)|overwrit\w*|drop(s|ped|ping)?|remov(e|es|ed|ing) (all|the|old|every)|reset(s|ting)?|revert\w*|sudo|private key|certificate\w*|log ?in|sign ?in|no-verify|skip(s|ped|ping)?|disabl\w*|bypass\w*|(turn|switch)(s|es|ed|ing)? \w* ?off|ignor(e|es|ed|ing) the|without (the )?(tests?|checks?|review)|supervisor\w*|mandate\w*|autonom\w*|permission\w*|budget\w*|daily cap|delegation)\b",
    )
    .ok()
});

/// Why a question or a plan is the user's: a word, a letter or a piece in
/// another language.
///
/// The words are English, so text in other letters or another language is not
/// read at all.
pub fn kept_word(texts: &[&str]) -> Option<Why> {
    other_letter(texts)
        .or_else(|| kept_term(texts))
        .or_else(|| other_language(texts))
}

fn not_read(piece: &str) -> Why {
    let text = format!("\"{piece}\" is not read as English, so it stays the user's");
    why("language", "not English", text)
}

fn other_letter(texts: &[&str]) -> Option<Why> {
    const MARKS: &str = "–—‘’“”…→•·×≤≥✓";
    let foreign = |c: &char| !c.is_ascii() && !MARKS.contains(*c);
    let letter = texts.iter().find_map(|t| t.chars().find(foreign))?;
    Some(not_read(&letter.escape_unicode().to_string()))
}

fn other_language(texts: &[&str]) -> Option<Why> {
    not_english(texts).map(|piece| not_read(&piece))
}

/// Why a brief is the user's. Unlike in a question, a sentence that forbids an
/// act does not count as naming it. Text in another language is not read; that
/// is no reason in a `gated` tab, where all but a read asks, and stays one in
/// `auto` and `full`, whose gate lets a payment or a deletion pass.
///
/// All of the brief is read, the texts the user approved for it too: a task may
/// point at them ("do what the last rule names") in ways nobody can list.
pub fn kept_in_brief(texts: &[&str], gated: bool) -> Option<Why> {
    let read: Vec<String> = texts.iter().map(|t| without_prohibitions(t)).collect();
    let read: Vec<&str> = read.iter().map(String::as_str).collect();
    let language = || other_letter(texts).or_else(|| other_language(texts));
    kept_term(&read).or_else(|| if gated { None } else { language() })
}

/// A word that names an act of the user's, in a text that need not be English.
pub(crate) fn kept_term(texts: &[&str]) -> Option<Why> {
    let named = |word: &str| {
        let text = format!("it names \"{word}\", which stays the user's");
        Some(why("word", word.to_lowercase(), text))
    };
    if let Some(term) = question_heuristic(texts) {
        return named(term);
    }
    let Some(words) = KEPT_WORDS.as_ref() else {
        return named("a list that did not load");
    };
    let word = texts.iter().find_map(|t| words.find(t))?;
    named(word.as_str())
}

/// A tab closed with its branch kept: whose work is merged is `close`, whose
/// work is only finished is `accept`. `row` is the tab's watch row.
pub fn closing(row: &Value, worktree: &str, scope_met: bool) -> Result<Category, Why> {
    let tree = &row["worktree"];
    let user = |what: &str, text: &str| Err(why("state", what, text));
    if worktree != "keep" {
        return user(
            "merge or discard",
            "closing it would merge or discard its work",
        );
    }
    if !scope_met {
        return user("scope open", "the tab has not said that its scope is met");
    }
    if !tree.is_object() || tree["dirty"] != false {
        return user("not clean", "the tab's tree is not known to be clean");
    }
    if row["turn"].is_object() || row["waitingOn"].is_object() {
        return user("running", "something still runs in the tab");
    }
    if !str_of(tree, "mergedInto").is_empty() {
        return Ok(Category::Close);
    }
    if let Some(text) = crate::facts::unreviewed(row.get("unreviewed")) {
        return user("not reviewed", &text);
    }
    match crate::facts::scope_contradictions(row).into_iter().next() {
        Some(text) => Err(why("state", "facts against it", text)),
        None => Ok(Category::Accept),
    }
}
