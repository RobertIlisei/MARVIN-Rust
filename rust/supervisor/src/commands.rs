//! Named commands (ADR-0152): a text the user approved on a card, which the
//! supervisor can start by its name and nothing else of its own.
//!
//! Proven like a mandate: `commands.json` holds what is in force,
//! `commands.jsonl` only grows, and the card is what the user clicked. One
//! that is not the same in all three counts for nothing.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use marvin_base::{fsx, js, json as text_json};
use marvin_followups::supervisor::acts::classify_human_only_act;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::command_starts::{GRACE_MS, On, When};
use crate::evidence::not_evidence;
use crate::grants::pinned;
use crate::inbox::{Draft, build_raw_act};
use crate::nameable::{Read, read_named};
use crate::ordinary::kept_term;
use crate::util::{append_line, lock, read_lines, str_of, too_long, warn, write_private};

const FILE: &str = "commands.json";
const RECORD: &str = "commands.jsonl";
/// Beside the project's other settings. Only ever shown.
const SUGGESTIONS: &str = ".marvin/commands.json";
pub const MAX_TEXT: usize = 2_000;
pub const MAX_SECONDS: u64 = 4 * 60 * 60;
pub const MAX_PER_DAY: u64 = 500;
/// Times, and events, one command can have.
const MAX_STARTERS: usize = 8;
const MAX_KEPT: usize = 50;
const MAX_SUGGESTED: usize = 20;
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// What the user approves, and nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    pub name: String,
    pub command: String,
    /// Below the main checkout; `.` is the checkout itself.
    pub folder: String,
    pub limit_seconds: u64,
    pub by_supervisor: bool,
    pub times: Vec<When>,
    pub events: Vec<On>,
    /// What a time or event that passed while it could not start is worth:
    /// one late start, or none.
    pub late_once: bool,
    pub per_day: u64,
    pub overlap: bool,
    /// A file of the repository may also be as the main checkout's commit has it.
    pub after_commit: bool,
    /// The extra line: it touches what stays the user's, so only their click
    /// starts it.
    pub only_you: bool,
    /// The files its text names, by content.
    pub pins: BTreeMap<String, String>,
}

pub(crate) fn is_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn whole(v: &Value, key: &str, most: u64) -> Result<u64, String> {
    v[key]
        .as_u64()
        .filter(|n| (1..=most).contains(n))
        .ok_or_else(|| format!("{key} must be a whole number from 1 to {most}"))
}

fn flag(v: &Value, key: &str) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(on) => on
            .as_bool()
            .ok_or_else(|| format!("{key} must be true or false")),
    }
}

fn read_all<T: PartialEq>(
    v: &Value,
    key: &str,
    read: impl Fn(&Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let given = match &v[key] {
        Value::Null => return Ok(Vec::new()),
        Value::Array(given) if given.len() <= MAX_STARTERS => given,
        _ => return Err(format!("{key} must be a list of at most {MAX_STARTERS}")),
    };
    let mut out = Vec::new();
    for one in given {
        let one = read(one)?;
        if !out.contains(&one) {
            out.push(one);
        }
    }
    Ok(out)
}

impl Terms {
    pub fn read(v: &Value) -> Result<Self, String> {
        let name = str_of(v, "name");
        if !is_name(name) {
            return Err(
                "name must be 1 to 40 small letters, digits or hyphens, a letter first".into(),
            );
        }
        let command = js::trim(str_of(v, "command"));
        if command.is_empty() {
            return Err("command is the exact text to run".into());
        }
        if let Some(why) = too_long("the command", command, MAX_TEXT) {
            return Err(why);
        }
        if command.chars().any(|c| c.is_control() && c != '\n') {
            return Err("the command has a control character in it".into());
        }
        let folder = match str_of(v, "folder") {
            "" => ".",
            folder => folder,
        };
        let mut by_supervisor = false;
        for starter in v["startedBy"].as_array().into_iter().flatten() {
            match starter.as_str() {
                Some("supervisor") => by_supervisor = true,
                _ => return Err("startedBy can name: supervisor".into()),
            }
        }
        let times = read_all(v, "times", When::read)?;
        let events = read_all(v, "events", On::read)?;
        let late_once = match (v["late"].as_str(), times.is_empty() && events.is_empty()) {
            (_, true) => false,
            (Some("once"), _) => true,
            (Some("skip"), _) => false,
            _ => return Err(
                "late must be once or skip: what a start that could not happen in time is worth"
                    .into(),
            ),
        };
        let pins = match &v["pins"] {
            Value::Object(all) => all
                .iter()
                .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect::<Option<_>>()
                .ok_or("pins is not readable")?,
            _ => BTreeMap::new(),
        };
        Ok(Self {
            name: name.into(),
            command: command.into(),
            folder: folder.into(),
            limit_seconds: whole(v, "limitSeconds", MAX_SECONDS)?,
            times,
            events,
            late_once,
            by_supervisor,
            per_day: whole(v, "perDay", MAX_PER_DAY)?,
            overlap: flag(v, "overlap")?,
            after_commit: flag(v, "afterCommit")?,
            only_you: flag(v, "onlyYou")?,
            pins,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut by = Vec::new();
        if self.by_supervisor {
            by.push("supervisor");
        }
        json!({"name": self.name, "command": self.command, "folder": self.folder,
            "limitSeconds": self.limit_seconds, "startedBy": by, "perDay": self.per_day,
            "times": self.times.iter().map(When::to_json).collect::<Vec<_>>(),
            "events": self.events.iter().map(On::to_text).collect::<Vec<_>>(),
            "late": if self.late_once { "once" } else { "skip" },
            "overlap": self.overlap, "afterCommit": self.after_commit, "onlyYou": self.only_you,
            "pins": self.pins})
    }

    /// Only the user's click starts it.
    fn clicked_only(&self) -> bool {
        !self.by_supervisor && self.starts_alone().is_empty()
    }

    /// What starts it without anybody, in words.
    fn starts_alone(&self) -> Vec<String> {
        let times = self.times.iter().map(When::describe);
        times.chain(self.events.iter().map(On::describe)).collect()
    }

    /// What the card says, in the engine's words, from these fields alone.
    /// `mentions` are words of its files that sound like the user's own acts.
    fn describe(&self, root: &str, mentions: &[String]) -> Vec<String> {
        let place = if self.folder == "." {
            "the project's main checkout".to_string()
        } else {
            format!("{} in the project's main checkout", self.folder)
        };
        let mut out = vec![
            format!(
                "It runs exactly the text above, as you, in {place}. A merge may change files there while it runs."
            ),
            format!(
                "It is ended after {} seconds if it still runs. What it leaves in the background when it ends is ended too.",
                self.limit_seconds
            ),
            if self.clicked_only() {
                "Only your own click starts it.".into()
            } else if self.by_supervisor {
                "The supervisor may start it whenever it finds a reason, by its name, and can add nothing to it. So can your own click.".into()
            } else {
                "The supervisor may not start it. Your own click can.".into()
            },
            format!(
                "At most {} times a day. {}",
                self.per_day,
                if self.overlap {
                    "It may start while an earlier run of it still goes on."
                } else {
                    "Never while an earlier run of it still goes on."
                }
            ),
        ];
        let alone = self.starts_alone();
        if !alone.is_empty() {
            out.push(format!(
                "MARVIN starts it by itself, without asking: {}.",
                alone.join("; ")
            ));
            out.push(format!(
                "If it cannot start within {} minutes of that, because the Mac slept, MARVIN was not running or something else had to end first, {}. While the supervisor is off, paused or stopped nothing starts, nothing is made up for later, and what was missed is shown. Several that wait at once are one start.",
                GRACE_MS / 60_000,
                if self.late_once {
                    "it starts once, as soon as it can, and is marked as late"
                } else {
                    "it is left out and shown as missed"
                }
            ));
        }
        if self.pins.is_empty() {
            out.push(
                "Not checked: which files it runs or reads. A change to one of them changes what it does."
                    .into(),
            );
        } else {
            let (own, other): (Vec<&String>, Vec<&String>) = self
                .pins
                .keys()
                .partition(|f| Path::new(f).starts_with(root));
            let names = |all: &[&String]| {
                all.iter()
                    .map(|f| f.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if !own.is_empty() && self.after_commit {
                out.push(format!(
                    "These files may change: {}. It then runs what the main checkout's commit holds, so also what a tab wrote once that is merged; never a change that is not committed.",
                    names(&own)
                ));
            } else if !own.is_empty() {
                out.push(format!(
                    "Only while these files are as they are now: {}.",
                    names(&own)
                ));
            }
            if !other.is_empty() {
                out.push(format!(
                    "Only while these files outside the project are as they are now: {}.",
                    names(&other)
                ));
            }
            out.push(
                "Not checked: what these files do, and what else they load. Read them before you approve."
                    .into(),
            );
        }
        out.extend(mentions.iter().cloned());
        out.push("It gets no key and no variable of MARVIN. The emergency stop ends it with everything it started; you can take it back at any time.".into());
        out
    }
}

/// One the user approved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub terms: Terms,
    pub card: String,
    pub created_at: String,
}

impl Command {
    fn to_json(&self) -> Value {
        let mut out = self.terms.to_json();
        out["id"] = self.id.as_str().into();
        out["cardId"] = self.card.as_str().into();
        out["createdAt"] = self.created_at.as_str().into();
        out
    }

    fn read(v: &Value) -> Option<Self> {
        let text = |key: &str| Some(str_of(v, key).to_string()).filter(|s| !s.is_empty());
        Some(Self {
            id: text("id")?,
            terms: Terms::read(v).ok()?,
            card: text("cardId")?,
            created_at: text("createdAt").filter(|at| js::date_parse(at).is_some())?,
        })
    }
}

/// What the engine reads in a text before the user is asked, and again before
/// each start.
pub(crate) struct Looked {
    pub cwd: PathBuf,
    pub pins: BTreeMap<String, String>,
    /// Why only the user's click may start it.
    pub yours: Option<String>,
}

/// Words that touch decision 2 of ADR-0151, however they are joined.
fn touches(text: &str) -> Option<String> {
    let apart: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    kept_term(&[text, &apart]).map(|why| why.text)
}

impl Supervisor {
    /// The folder a command runs in: inside the main checkout, where links are
    /// followed, and in no hidden folder.
    fn folder_of(&self, project: &str, folder: &str) -> Result<(PathBuf, PathBuf), String> {
        let root = self.work_dir(project).ok_or("the project has no folder")?;
        let root = Path::new(&root)
            .canonicalize()
            .map_err(|_| "the project's folder is gone")?;
        let plain = Path::new(folder).components().all(|c| match c {
            Component::CurDir => true,
            Component::Normal(name) => !name.to_string_lossy().starts_with('.'),
            _ => false,
        });
        let cwd = root
            .join(folder)
            .canonicalize()
            .ok()
            .filter(|cwd| plain && cwd.is_dir());
        let cwd = cwd.filter(|cwd| {
            cwd.strip_prefix(&root).is_ok_and(|rel| {
                rel.components()
                    .all(|c| !c.as_os_str().to_string_lossy().starts_with('.'))
            })
        });
        let cwd = cwd.ok_or("folder must be a folder of the main checkout, not a hidden one")?;
        Ok((root, cwd))
    }

    /// Reads the text and the files it names, as they are now.
    pub(crate) fn look_at_command(&self, project: &str, t: &Terms) -> Result<Looked, String> {
        let (root, cwd) = self.folder_of(project, &t.folder)?;
        let there = cwd.to_string_lossy();
        let (files, mut yours) = match read_named(&t.command, &there, &root) {
            Read::Files(files) => (files, None),
            Read::Unread(why) => (Vec::new(), Some(format!("it cannot be read whole ({why})"))),
            Read::Never(why) => return Err(why),
        };
        let shell = json!({"command": t.command});
        if yours.is_none() {
            yours = classify_human_only_act("Bash", &shell, &there, Some("shared"), false)
                .map(|act| format!("{} stays yours", act.label))
                .or_else(|| touches(&t.command));
        }
        Ok(Looked {
            cwd,
            pins: pinned(&files)?,
            yours,
        })
    }

    /// Whether a file of the text is still what the user approved.
    fn unchanged(root: &str, t: &Terms, now: &BTreeMap<String, String>) -> Result<(), String> {
        for file in now.keys().chain(t.pins.keys()) {
            if now.contains_key(file) && now.get(file) == t.pins.get(file) {
                continue;
            }
            if !(t.after_commit && now.contains_key(file)) {
                return Err(format!("{file} has changed since you approved it"));
            }
            if let Some(why) = not_evidence(root, Path::new(file), None) {
                return Err(format!("{file} has changed, and is {why}"));
            }
        }
        Ok(())
    }

    /// The last look at an approved command before it starts.
    pub(crate) fn check_command(
        &self,
        project: &str,
        t: &Terms,
        by_click: bool,
    ) -> Result<PathBuf, String> {
        let now = self.look_at_command(project, t)?;
        if let Some(why) = now.yours.filter(|_| !by_click || !t.only_you) {
            return Err(format!("only your click may start it now: {why}"));
        }
        let root = self.work_dir(project).unwrap_or_default();
        Self::unchanged(&root, t, &now.pins)?;
        Ok(now.cwd)
    }

    /// Checks what was asked for and fills in the files it names.
    fn check_asked(&self, project: &str, asked: &Value) -> Result<(Terms, Option<String>), String> {
        let mut t = Terms::read(asked)?;
        let now = self.look_at_command(project, &t)?;
        if let Some(why) = &now.yours
            && !t.only_you
        {
            return Err(format!(
                "{why}; such a command needs onlyYou, and then only your click starts it"
            ));
        }
        if t.only_you && !t.clicked_only() {
            return Err("onlyYou means that nothing but your click starts it".into());
        }
        t.pins = now.pins;
        if t.after_commit {
            let root = self.work_dir(project).unwrap_or_default();
            let real = Path::new(&root).canonicalize().unwrap_or_default();
            let mut own = t.pins.keys().filter(|f| Path::new(f).starts_with(&real));
            let first = own
                .next()
                .ok_or("afterCommit is for files of the repository, and the text names none")?;
            for file in std::iter::once(first).chain(own) {
                if let Some(why) = not_evidence(&root, Path::new(file), None) {
                    return Err(format!(
                        "afterCommit needs committed files: {file} is {why}"
                    ));
                }
            }
        }
        Ok((t, now.yours))
    }

    /// The user's card. It allows nothing yet.
    fn propose_command(&self, project: &str, body: &Value) -> Result<Value, String> {
        let (t, yours) = self.check_asked(project, body)?;
        let mut mentions = Vec::new();
        for file in t.pins.keys() {
            let read = fsx::read_text(Path::new(file)).unwrap_or_default();
            if let Some(why) = touches(&read) {
                mentions.push(format!("Look at {file}: {why}."));
            }
        }
        let root = self
            .work_dir(project)
            .and_then(|d| Path::new(&d).canonicalize().ok())
            .unwrap_or_default();
        let replaces = self
            .commands(project)
            .into_iter()
            .find(|(c, _)| c.terms.name == t.name)
            .map_or(Value::Null, |(c, _)| c.to_json());
        let proposal = t.to_json();
        let because = json!({"code": "human-only", "label": "A command MARVIN runs is yours to approve", "rule": "ADR-0152"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = build_raw_act("named_command", &proposal);
        draft.queue = json!({"kind": "command", "proposal": proposal,
            "text": t.describe(&root.to_string_lossy(), &mentions), "replaces": replaces});
        if let Some(why) = yours {
            draft.queue["extra"] = format!(
                "This one touches what stays yours: {why}. You approve it knowing that; nothing but your own click will ever start it."
            )
            .into();
        }
        draft.recommendation = json!({"actionId": "approve",
            "text": "You asked for this; approve it here to give it."});
        draft.act = json!({"type": "queue", "what": "command"});
        draft.dedupe_key = Some(format!(
            "command:{}",
            digest_args(&json!({"proposal": proposal, "at": self.now_ms()}))
        ));
        self.add_inbox_item(project, draft)
    }

    /// The click on the card. It takes the place of one with the same name.
    pub(crate) fn give_command(
        &self,
        project: &str,
        proposal: &Value,
        card: &str,
    ) -> Result<String, String> {
        let _held = lock(&self.command_file);
        let (t, _) = self.check_asked(project, proposal)?;
        if t.to_json() != *proposal {
            return Err("a file that decides what it does has changed since the card".into());
        }
        let mut all = self.held_commands(project)?;
        let before: Vec<Command> = all
            .iter()
            .filter(|c| c.terms.name == t.name)
            .cloned()
            .collect();
        if all.len() - before.len() >= MAX_KEPT {
            return Err(format!("{MAX_KEPT} commands are kept; withdraw one first"));
        }
        for old in &before {
            self.record_command(project, "withdrawn", old)?;
        }
        let given = Command {
            id: uuid::Uuid::new_v4().to_string(),
            terms: t,
            card: card.into(),
            created_at: self.now_iso(),
        };
        self.record_command(project, "approved", &given)?;
        all.retain(|c| c.terms.name != given.terms.name);
        all.push(given.clone());
        self.write_commands(project, &all)?;
        for old in &before {
            self.end_runs_of(&old.id);
        }
        let name = given.terms.name.clone();
        self.command_line(
            project,
            "command.given",
            "user",
            &given,
            format!("user: approved the command \"{name}\""),
        );
        Ok(name)
    }

    fn record_command(&self, project: &str, what: &str, c: &Command) -> Result<(), String> {
        append_line(
            &self.ensure_dir(project)?.join(RECORD),
            &json!({"at": self.now_iso(), "what": what, "command": c.to_json()}),
        )
    }

    fn write_commands(&self, project: &str, all: &[Command]) -> Result<(), String> {
        let kept: Vec<Value> = all.iter().map(Command::to_json).collect();
        write_private(
            &self.ensure_dir(project)?.join(FILE),
            &json!({"version": 1, "commands": kept}),
            Value::is_object,
        )
    }

    /// The list on the disk. One that cannot be read is not an empty one.
    fn held_commands(&self, project: &str) -> Result<Vec<Command>, String> {
        let file = self.dir(project).ok_or("invalid projectId")?.join(FILE);
        let text = match fsx::read_text(&file) {
            Ok(text) => text,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(format!("the list of commands cannot be read: {why}")),
        };
        text_json::parse(&text)
            .and_then(|v| v["commands"].as_array().cloned())
            .and_then(|all| all.iter().map(Command::read).collect())
            .ok_or_else(|| "the list of commands is damaged".into())
    }

    /// Every command that was not taken back, with why it counts for nothing.
    pub fn commands(&self, project: &str) -> Vec<(Command, Option<String>)> {
        let record = self
            .dir(project)
            .map(|d| read_lines(&d.join(RECORD)))
            .unwrap_or_default();
        // The record's last word on each, in the order they were given.
        let mut told: Vec<(bool, Command)> = Vec::new();
        for line in &record {
            let Some(c) = Command::read(&line["command"]) else {
                continue;
            };
            let first = line["what"] == "approved" && !told.iter().any(|(_, x)| x.id == c.id);
            told.retain(|(_, x)| x.id != c.id);
            told.push((first, c));
        }
        let (held, unread) = match self.held_commands(project) {
            Ok(held) => (held, None),
            Err(why) => (Vec::new(), Some(why)),
        };
        let cards = self.list_inbox(project);
        let now = self.now_ms();
        let refused = |c: &Command, approved: Option<&(bool, Command)>| -> Option<String> {
            let card = cards.iter().find(|i| i["id"] == c.card.as_str());
            let clicked = card.is_some_and(|i| {
                i["state"] == "resolved"
                    && i["resolvedBy"] == "user"
                    && i["queue"]["kind"] == "command"
                    && i["queue"]["proposal"] == c.terms.to_json()
            });
            if !approved.is_some_and(|(given, a)| *given && a == c) {
                Some("the record of your approvals does not say this".into())
            } else if !clicked {
                Some("the card you approved it on does not say this".into())
            } else if now < js::date_parse(&c.created_at).unwrap_or(i64::MAX) {
                Some("the clock stands before the time it was given".into())
            } else {
                None
            }
        };
        let mut all: Vec<(Command, Option<String>)> = held
            .iter()
            .map(|c| {
                let approved = told.iter().find(|(_, x)| x.id == c.id);
                (c.clone(), refused(c, approved))
            })
            .collect();
        for (given, c) in &told {
            if *given && !held.iter().any(|h| h.id == c.id) {
                let why = unread
                    .clone()
                    .unwrap_or_else(|| "it is no longer on the list of your commands".into());
                all.push((c.clone(), Some(why)));
            }
        }
        // One the user took back is in the record, whatever the list says.
        all.retain(|(c, _)| {
            let last = record
                .iter()
                .rev()
                .find(|l| l["command"]["id"] == c.id.as_str());
            last.is_none_or(|l| l["what"] != "withdrawn")
        });
        for (c, why) in &all {
            let open = |i: &Value| i["id"] == c.card.as_str() && i["state"] == "open";
            if let Some(why) = why
                && !cards.iter().any(open)
            {
                self.say_command_refused(project, c, why);
            }
        }
        all
    }

    /// Once per run of the engine in the ledger, and once as a card.
    fn say_command_refused(&self, project: &str, c: &Command, why: &str) {
        if !lock(&self.refused_mandates).insert(format!("{project}\0command\0{}", c.id)) {
            return;
        }
        let name = &c.terms.name;
        self.command_line(
            project,
            "command.refused",
            "marvin",
            c,
            format!("a command on disk counts for nothing: {why}"),
        );
        let because = json!({"code": "human-only", "label": "A command MARVIN runs is yours to approve", "rule": "ADR-0152"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.raw_act = build_raw_act("named_command", &c.terms.to_json());
        draft.queue = json!({"kind": "command-refused", "commandId": c.id, "text": [
            format!("Your command \"{name}\" no longer counts: {why}."),
            "It does not run any more. Approve it again if you still want it.",
        ]});
        draft.dedupe_key = Some(format!("command-refused:{}:{why}", c.id));
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] card not saved: {why}"));
        }
    }

    fn command_line(&self, project: &str, verb: &str, by: &str, c: &Command, reason: String) {
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": verb, "by": by, "tab": null, "wakeId": null,
                "commandId": c.id, "command": c.terms.name, "inboxItemId": c.card,
                "reason": reason, "reasonCode": "command"}),
        );
        self.announce(
            "supervisor.commands",
            json!({"projectId": project, "id": c.id, "name": c.terms.name}),
        );
    }

    /// The approved command of this name, if it counts now.
    pub(crate) fn standing_command(&self, project: &str, name: &str) -> Result<Command, String> {
        let all = self.commands(project);
        let of = |(c, _): &&(Command, Option<String>)| c.terms.name == name;
        match all.iter().filter(of).find(|(_, why)| why.is_none()) {
            Some((c, _)) => Ok(c.clone()),
            None => Err(match all.iter().find(of) {
                Some((_, Some(why))) => format!("\"{name}\" counts for nothing: {why}"),
                _ => format!("no command \"{name}\" is approved"),
            }),
        }
    }

    fn withdraw_command(&self, project: &str, id: &str, hand: Hand) -> Result<(), (u16, String)> {
        let _held = lock(&self.command_file);
        let found = self.commands(project).into_iter().find(|(c, _)| c.id == id);
        let Some((c, _)) = found else {
            return Err((404, "no command with that id".into()));
        };
        self.end_runs_of(id);
        let recorded = self.record_command(project, "withdrawn", &c);
        let written = self.held_commands(project).and_then(|mut all| {
            all.retain(|x| x.id != id);
            self.write_commands(project, &all)
        });
        // Either file alone is enough to take one back.
        if let (Err(why), Err(_)) = (recorded, written) {
            return Err((500, why));
        }
        let reason = format!("{}: withdrew \"{}\"", hand.name(), c.terms.name);
        self.command_line(project, "command.withdrawn", hand.name(), &c, reason);
        Ok(())
    }

    /// Those the supervisor may start, as a wake is told them.
    pub fn command_packet(&self, project: &str) -> Option<Value> {
        let lines: Vec<Value> = self
            .commands(project)
            .iter()
            .filter(|(c, refused)| refused.is_none() && c.terms.by_supervisor)
            .map(|(c, _)| {
                let t = &c.terms;
                let shown = js::slice_to(&t.command, 300).replace('\n', " ");
                format!(
                    "{}: `{shown}` in {}; at most {} a day",
                    t.name, t.folder, t.per_day
                )
                .into()
            })
            .collect();
        (!lines.is_empty()).then(|| lines.into())
    }

    /// `propose`, `withdraw` or `run`.
    pub(crate) fn command_action(
        self: &std::sync::Arc<Self>,
        project: &str,
        action: &str,
        body: &Value,
        hand: Hand,
    ) -> Result<Value, (u16, String)> {
        match action {
            "propose" => self
                .propose_command(project, body)
                .map(|item| json!({"ok": true, "itemId": item["id"]}))
                .map_err(|why| (400, why)),
            "withdraw" => {
                self.withdraw_command(project, str_of(body, "id"), hand)?;
                Ok(json!({"ok": true, "commands": self.commands_view(project)}))
            }
            "run" => self
                .start_command(
                    project,
                    str_of(body, "name"),
                    crate::command_runs::By::User,
                    None,
                )
                .map(|run| json!({"ok": true, "runId": run}))
                .map_err(|(_, why)| (409, why)),
            _ => Err((400, "action must be propose, withdraw or run".into())),
        }
    }

    /// What the project's own file suggests. Text for the user to look at: an
    /// approval starts from a card with the text on it, never from this file.
    fn suggested_commands(&self, project: &str) -> Value {
        let nothing = |why: &str| json!({"commands": [], "error": why, "file": SUGGESTIONS});
        let Some(root) = self.work_dir(project) else {
            return nothing("the project has no folder");
        };
        let file = Path::new(&root).join(SUGGESTIONS);
        let text = match std::fs::symlink_metadata(&file) {
            Err(_) => return json!({"commands": [], "error": null, "file": SUGGESTIONS}),
            Ok(m) if m.is_file() && m.len() <= MAX_FILE_BYTES => fsx::read_text(&file),
            Ok(_) => return nothing("it is a link, or too large"),
        };
        let listed = text
            .ok()
            .and_then(|t| text_json::parse(&t))
            .and_then(|v| v["commands"].as_array().cloned());
        let Some(listed) = listed else {
            return nothing("it is not a list of commands");
        };
        let shown: Vec<Value> = listed
            .iter()
            .take(MAX_SUGGESTED)
            .filter_map(|v| {
                let command = js::trim(str_of(v, "command"));
                let ok = !command.is_empty() && js::len(command) <= MAX_TEXT;
                ok.then(|| {
                    json!({"name": js::slice_to(str_of(v, "name"), 40), "command": command,
                        "folder": js::slice_to(str_of(v, "folder"), 200),
                        "why": js::slice_to(str_of(v, "why"), 300)})
                })
            })
            .collect();
        json!({"commands": shown, "error": null, "file": SUGGESTIONS})
    }

    /// What the window shows.
    pub fn commands_view(&self, project: &str) -> Value {
        let runs = self.command_runs(project);
        let given: Vec<Value> = self
            .commands(project)
            .iter()
            .map(|(c, refused)| {
                let mut out = c.to_json();
                let changed = refused
                    .is_none()
                    .then(|| self.check_command(project, &c.terms, true).err())
                    .flatten();
                out["state"] = match (refused, &changed) {
                    (Some(_), _) => "refused",
                    (None, Some(_)) => "changed",
                    (None, None) => "active",
                }
                .into();
                out["why"] = refused.clone().or(changed).into();
                out["last"] = runs
                    .iter()
                    .rev()
                    .find(|r| r["commandId"] == c.id.as_str())
                    .cloned()
                    .unwrap_or_default();
                out
            })
            .collect();
        let newest: Vec<&Value> = runs.iter().rev().take(50).collect();
        json!({"commands": given, "runs": newest,
            "suggestions": self.suggested_commands(project),
            "missed": self.missed_starts(project), "waiting": self.waiting_starts(project),
            "maxSeconds": MAX_SECONDS, "maxPerDay": MAX_PER_DAY, "maxText": MAX_TEXT})
    }
}
