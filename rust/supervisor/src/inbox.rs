//! The cards. An act the supervisor may not perform is a
//! card, and only the user's click on its raw act is consent.

use std::sync::LazyLock;

use marvin_base::{js, json};
use marvin_followups::supervisor::acts::{shell_write_targets, without_git_global_options};
use marvin_followups::supervisor::ledger::digest_args;
use marvin_policy::mcp_words::{ARGUMENT_UNITS, main_argument, mcp_tool_words};
use marvin_policy::policy::discards_work;
use marvin_trees::seen::Seen;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::policy::WS;
use crate::util::{append_line, ellipsis, lock, read_lines, show, str_of, to_you};
use crate::view::GroundView;

pub const MAX_RECOMMENDATION_CHARS: usize = 500;
pub const MAX_REPLY_ITEMS: usize = 10;

/// The first line of a text, and how many follow it.
fn first_line(text: &str, most: usize) -> String {
    let text = js::trim(text);
    let line = ellipsis(text.split('\n').next().unwrap_or_default(), most);
    match text.matches('\n').count() {
        0 => line,
        1 => format!("{line} (+1 more line)"),
        n => format!("{line} (+{n} more lines)"),
    }
}

/// How much of the act its summary leaves out, or nothing when it is all there
/// or stands on another part of the card.
fn not_shown(tool: &str, input: &Value, foreign: bool) -> Value {
    let rest = |text: &str, most: usize| {
        let text = js::trim(text);
        let line = js::len(text.split('\n').next().unwrap_or_default());
        let shown = if line > most { most - 1 } else { line };
        (text.matches('\n').count(), js::len(text) - shown)
    };
    let of = |key: &str, most: usize| rest(&string_of(input.get(key)), most);
    let beside = |seen: &[&str]| {
        let fields = input.as_object().into_iter().flatten();
        fields
            .filter(|(k, v)| !seen.contains(&k.as_str()) && json::truthy(Some(v)))
            .map(|(_, v)| show(v))
            .fold((0, 0), |(lines, n), text| {
                (lines + 1 + text.matches('\n').count(), n + js::len(&text))
            })
    };
    let (lines, characters) = match tool {
        "Bash" => {
            let (lines, n) = of("command", COMMAND_UNITS);
            let more = beside(&["command", "description", "timeout", "run_in_background"]);
            (lines + more.0, n + more.1)
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            beside(&["file_path", "notebook_path", "path"])
        }
        "send" => of("message", TEXT_UNITS),
        "post_notice" => of("text", TEXT_UNITS),
        "named_command" => of("command", COMMAND_UNITS),
        "answer" => rest(&answered(input), COMMAND_UNITS),
        _ if tool.starts_with("worktrees.") || SHOWN_BY_THE_CARD.contains(&tool) => (0, 0),
        _ => match main_argument(tool, input).filter(|_| !foreign) {
            Some((key, value)) => {
                let ((lines, n), more) = (rest(value, ARGUMENT_UNITS), beside(&[key]));
                (lines + more.0, n + more.1)
            }
            None => beside(&[]),
        },
    };
    if characters == 0 {
        return Value::Null;
    }
    json!({"lines": lines, "characters": characters})
}

const COMMAND_UNITS: usize = 160;
const TEXT_UNITS: usize = 120;

/// The summary or another part of the card has all of these.
const SHOWN_BY_THE_CARD: &[&str] = &[
    "close_session",
    "set_posture",
    "cancel",
    "queue_hold",
    "new_session",
    "investigate",
    "propose_queue",
    "propose_guard",
    "propose_merge",
    "approve_plan",
    "mandate",
];

fn answered(input: &Value) -> String {
    let labels: Vec<String> = ["answers", "other"]
        .iter()
        .filter_map(|k| input[k].as_object())
        .flat_map(|m| m.iter().map(|(q, a)| format!("{q} → {}", show(a))))
        .collect();
    format!("Answer: {}", labels.join("; "))
}

static OUTWARD_SHELL: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let s = format!("[{WS}]+");
    let b = r"(?-u:\b)";
    [
        format!("{b}git({s}push|{s}send-pack|-send-pack){b}"),
        format!("{b}(gh{s}pr|glab{s}mr){s}(create|merge){b}"),
        // A call of the API can do each of these, so none counts as a mere read.
        format!("{b}(gh|glab){s}(workflow|ci|pipeline|run|api){b}"),
    ]
    .iter()
    .filter_map(|p| Regex::new(p).ok())
    .collect()
});

/// `String(value ?? "")`.
fn string_of(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(v) => show(v),
    }
}

/// The act as a card shows it: built from the input, never the model's words.
pub fn build_raw_act(tool: &str, input: &Value) -> Value {
    raw_act(tool, input, false)
}

/// The same for the act of an open card. `foreign`: the tool's MCP server is not
/// MARVIN's.
pub(crate) fn raw_act(tool: &str, input: &Value, foreign: bool) -> Value {
    let digest = digest_args(&json!({"toolName": tool, "input": input}));
    let make = |summary: String, outward: bool, destructive: bool, paths: Vec<String>| {
        let mut out = json!({"toolName": tool, "input": input, "digest": digest,
            "summary": summary, "outward": outward, "destructive": destructive,
            "notShown": not_shown(tool, input, foreign)});
        if !paths.is_empty() {
            out["paths"] = paths.into();
        }
        out
    };
    let plain = |summary: String| make(summary, false, false, Vec::new());
    let slugs: Vec<&str> = input["slugs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let tab = || string_of(input.get("marvinSessionId"));
    // The commits the card was made on, where it knows them.
    let at = || {
        let seen = Seen::read(&input["seen"]).filter(|s| !s.branches.is_empty());
        seen.map_or_else(String::new, |s| format!(" ({})", s.commits()))
    };
    match tool {
        "Bash" => {
            let command = input["command"].as_str().map_or("", js::trim);
            let bare = without_git_global_options(command);
            make(
                first_line(command, COMMAND_UNITS),
                OUTWARD_SHELL.iter().any(|r| r.is_match(&bare)),
                false,
                shell_write_targets(&bare),
            )
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = string_of(
                ["file_path", "notebook_path", "path"]
                    .iter()
                    .find_map(|k| input.get(k).filter(|v| !v.is_null())),
            );
            let paths = if path.is_empty() {
                Vec::new()
            } else {
                vec![path.clone()]
            };
            make(format!("{tool} {path}"), false, false, paths)
        }
        "worktrees.merge" => plain(format!(
            "Merge {} into the current branch, locally{}",
            slugs.join(", "),
            at()
        )),
        "worktrees.merge-all" => plain(format!(
            "Merge every finished branch into the current branch, locally{}",
            at()
        )),
        "worktrees.prepare-mr" => {
            let push = input["push"] == true;
            let request = input["openMergeRequest"] == true;
            make(
                format!(
                    "Squash {} branch{} into one merge-request branch{}{}{}",
                    slugs.len(),
                    if slugs.len() == 1 { "" } else { "es" },
                    if push { ", push it" } else { "" },
                    if request {
                        ", open a merge request"
                    } else {
                        ""
                    },
                    at(),
                ),
                push || request,
                false,
                Vec::new(),
            )
        }
        "worktrees.drop" => make(
            format!(
                "Drop worktree {} and its branch, with its commits and changes{}",
                slugs.join(", "),
                at()
            ),
            false,
            true,
            Vec::new(),
        ),
        "close_session" => {
            let how = match input["worktree"].as_str() {
                Some("merge") => "merge its branch into the current branch",
                Some("discard") => "discard its worktree and branch",
                _ => "keep its branch",
            };
            make(
                format!("Close tab {} and {how}{}", tab(), at()),
                false,
                input["worktree"] == "discard",
                Vec::new(),
            )
        }
        "set_posture" => {
            let set = input["posture"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| format!("{k} {}", show(v)))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let set = if set.is_empty() { "no change" } else { &set };
            plain(format!("Set {set} on tab {}", tab()))
        }
        "send" => plain(format!(
            "Send to tab {}: {}",
            tab(),
            first_line(&string_of(input.get("message")), TEXT_UNITS)
        )),
        "post_notice" => plain(format!(
            "Post a notice to every tab in the project: {}",
            first_line(&string_of(input.get("text")), TEXT_UNITS)
        )),
        "cancel" => plain(format!("Stop the running turn in tab {}", tab())),
        "queue_hold" => plain(format!(
            "Queued brief \"{}\" held: {}",
            string_of(input.get("id")),
            string_of(input.get("detail"))
        )),
        "new_session" => plain("Open a new tab in a fresh worktree".into()),
        "investigate" => plain("Open a tab that looks into one question".into()),
        "propose_queue" => {
            let n = input["entries"].as_array().map_or(0, Vec::len);
            plain(format!(
                "Approve a queue of {n} brief{}: the runtime opens each in a fresh worktree as slots free",
                if n == 1 { "" } else { "s" }
            ))
        }
        "answer" => plain(first_line(&answered(input), COMMAND_UNITS)),
        "approve_plan" => plain(format!(
            "Approve the plan of tab {} and let it start",
            tab()
        )),
        "named_command" => plain(format!(
            "Run \"{}\" as a command of this project: {}",
            string_of(input.get("name")),
            first_line(&string_of(input.get("command")), COMMAND_UNITS)
        )),
        "mandate" => plain(format!(
            "Let {} act without asking: {} ({})",
            match input["program"].as_str() {
                Some(name) => format!("another program (\"{name}\")"),
                None => "the supervisor".into(),
            },
            crate::mandate::Category::parse(input["category"].as_str().unwrap_or_default())
                .map_or("unknown", crate::mandate::Category::label),
            string_of(input.get("mode"))
        )),
        "propose_guard" => plain(format!(
            "Run this command before each queued tab opens (a non-zero exit holds the queue): {}",
            string_of(input.get("command"))
        )),
        "propose_merge" => {
            let holds = input["holds"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let word = |v: Option<&Value>| v.map_or_else(|| "undefined".into(), show);
                    format!(
                        "{} only {}–{}",
                        word(x.get("pathGlob")),
                        word(x["window"].get("from")),
                        word(x["window"].get("to"))
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            let minutes = (input["timeoutMs"].as_f64().unwrap_or(0.0) / 60000.0 + 0.5).floor();
            let zone = input
                .get("timeZone")
                .filter(|v| !v.is_null())
                .map_or_else(|| "local time".into(), show);
            let held = if holds.is_empty() {
                String::new()
            } else {
                format!(". Holds ({zone}): {holds}")
            };
            let list = |key: &str| {
                let all = input[key].as_array().into_iter().flatten();
                all.map(show).collect::<Vec<_>>().join(", ")
            };
            let mut more = String::new();
            if let Some(n) = input["group"].as_i64().filter(|n| *n > 1) {
                more += &format!(". Up to {n} branches are tested together");
            }
            if let Some(command) = input["culprit"].as_str() {
                more += &format!(". When a group fails, this command names the branch: {command}");
            }
            if input["takes"].is_array() {
                more += &format!(". It also takes tabs cut from {}", list("takes"));
            }
            if input["carries"].is_array() {
                more += &format!(". It also takes the commits of {}", list("carries"));
            }
            for script in input["scripts"].as_array().into_iter().flatten() {
                let files = script["files"].as_array().into_iter().flatten();
                let files = files.map(show).collect::<Vec<_>>().join(", ");
                more += &format!(
                    ". The script {} may settle conflicts in {files}",
                    string_of(script.get("path"))
                );
            }
            plain(format!(
                "Merge finished tab branches into {} (local only — no push, tag, merge request or CI), each only after this gate command exits 0 within {} min: {}{held}{more}. The gate runs in the merged copy, so it runs the tests and scripts of the branch, which the branch may have changed. Valid for {} hours from your click.",
                string_of(input.get("target")),
                js::number_to_string(minutes),
                string_of(input.get("gate")),
                string_of(input.get("validForHours")),
            ))
        }
        _ if tool.starts_with("mcp__") => make(
            mcp_tool_words(tool, input, foreign),
            false,
            !foreign && discards_work(tool, input),
            Vec::new(),
        ),
        _ => plain(tool.to_string()),
    }
}

/// What a card is raised from.
pub struct Draft {
    pub id: Option<String>,
    pub session: Option<String>,
    pub kind: String,
    pub because: Value,
    pub heuristic: Value,
    pub raw_act: Value,
    pub preview: Value,
    pub question: Value,
    pub linked_confirm: Value,
    pub recommendation: Value,
    pub grounds: Vec<Value>,
    pub new_tab: Value,
    pub posture_change: Value,
    pub guardrail: Value,
    pub queue: Value,
    pub mode: &'static str,
    pub wake: Option<String>,
    pub ledger_id: Option<String>,
    pub tab_title: Value,
    pub act: Value,
    pub dedupe_key: Option<String>,
    pub origin: Value,
}

impl Draft {
    pub fn new(session: Option<&str>, kind: &str, because: Value, mode: &'static str) -> Self {
        Self {
            id: None,
            session: session.map(str::to_string),
            kind: kind.into(),
            because,
            heuristic: Value::Null,
            raw_act: Value::Null,
            preview: Value::Null,
            question: Value::Null,
            linked_confirm: Value::Null,
            recommendation: Value::Null,
            grounds: Vec::new(),
            new_tab: Value::Null,
            posture_change: Value::Null,
            guardrail: Value::Null,
            queue: Value::Null,
            mode,
            wake: None,
            ledger_id: None,
            tab_title: Value::Null,
            act: Value::Null,
            dedupe_key: None,
            origin: Value::Null,
        }
    }
}

fn action(id: &str, label: &str, role: &str, recommended: bool, expanded: bool) -> Value {
    json!({"id": id, "label": label, "role": role, "recommended": recommended, "requiresExpanded": expanded})
}

/// What a card offers.
pub fn actions_for(item: &Value) -> Vec<Value> {
    let dismiss = action("dismiss", "Dismiss", "dismiss", false, false);
    let act = &item["act"];
    if !json::truthy(Some(act)) {
        return vec![dismiss];
    }
    let raw = &item["rawAct"];
    let outward = raw["outward"] == true;
    // Consent is given on the act, not on a part of it.
    // Only what this card's own summary says counts as seen.
    let (tool, input) = (str_of(raw, "toolName"), &raw["input"]);
    let foreign = raw["summary"] != mcp_tool_words(tool, input, false);
    let cut = !not_shown(tool, input, foreign).is_null();
    let recommended = item["recommendation"]["actionId"].as_str();
    let kind = str_of(act, "type");
    match kind {
        "answer" => {
            let mut all = Vec::new();
            let ready = |key: &str| json::truthy(item["recommendation"].get(key));
            if ready("answer") || ready("other") {
                all.push(action(
                    "answer",
                    "Answer as recommended",
                    "consent",
                    true,
                    false,
                ));
            }
            all.push(action("answer-edit", "Answer…", "edit", false, false));
            all.push(dismiss);
            all
        }
        "confirm" => vec![
            action(
                "allow",
                "Allow",
                "consent",
                recommended == Some("allow"),
                outward || cut,
            ),
            action("deny", "Deny", "refuse", recommended == Some("deny"), false),
            dismiss,
        ],
        "new-tab" => vec![
            action("open", "Open tab", "consent", true, false),
            action("edit", "Edit…", "edit", false, false),
            dismiss,
        ],
        "send" => vec![
            action("perform", "Send to the tab", "consent", true, cut),
            action("edit", "Edit…", "edit", false, false),
            dismiss,
        ],
        "queue" => {
            let what = str_of(act, "what");
            let label = match what {
                "guard" => "Approve command",
                "merge" => "Approve standing merge",
                "mandate" => "Allow this",
                "grant" => "Allow once",
                "command" => "Approve command",
                _ => "Approve all",
            };
            let mut all = vec![action("approve", label, "consent", true, what != "entries")];
            if what == "entries" {
                all.push(action(
                    "approve-subset",
                    "Approve selected…",
                    "edit",
                    false,
                    false,
                ));
            }
            all.push(dismiss);
            all
        }
        "plan" => vec![
            action("approve", "Approve plan", "consent", true, true),
            dismiss,
        ],
        "guardrail" => {
            if item["guardrail"]["verb"] == "raise-cap" {
                vec![
                    action("raise-cap", "Raise cap…", "edit", true, false),
                    action("resume", "Resume", "consent", false, false),
                    dismiss,
                ]
            } else {
                vec![action("resume", "Resume", "consent", true, false), dismiss]
            }
        }
        _ => {
            let key = match kind {
                "worktrees" => format!("worktrees:{}", str_of(act, "op")),
                "close" => format!("close:{}", str_of(act, "worktree")),
                other => other.to_string(),
            };
            let label = match key.as_str() {
                "worktrees:merge" => "Merge",
                "worktrees:merge-all" => "Merge all",
                "worktrees:prepare-mr" => "Prepare MR",
                "worktrees:drop" => "Drop worktree",
                "close:keep" => "Close tab, keep branch",
                "close:merge" => "Close tab, merge branch",
                "close:discard" => "Close tab, discard work",
                "posture" => "Apply posture",
                "cancel" => "Stop the turn",
                "notice" => "Post to every tab",
                _ => "Perform",
            };
            let expanded = outward || cut || raw["destructive"] == true;
            vec![action("perform", label, "consent", true, expanded), dismiss]
        }
    }
}

fn origin_messages(origin: &Value) -> Option<Vec<&str>> {
    (origin["kind"] == "message").then(|| {
        let mut ids: Vec<&str> = origin["messageIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        ids.sort_unstable();
        ids
    })
}

impl Supervisor {
    fn load_inbox(&self, project: &str) -> Map<String, Value> {
        let mut items = Map::new();
        let Some(dir) = self.dir(project) else {
            return items;
        };
        for line in read_lines(&dir.join("inbox.jsonl")) {
            let item = &line["item"];
            if let Some(id) = item["id"].as_str().filter(|i| !i.is_empty()) {
                items.insert(id.into(), item.clone());
            }
        }
        items
    }

    /// The caller holds `inbox_file`.
    fn write_item(&self, project: &str, item: Value, change: &str) -> Result<Value, String> {
        let dir = self.ensure_dir(project)?;
        append_line(
            &dir.join("inbox.jsonl"),
            &json!({"at": self.now_iso(), "item": item}),
        )?;
        self.announce(
            "supervisor.inbox",
            json!({
                "projectId": project,
                "change": change,
                "id": item["id"],
                "revision": item["revision"],
                "sessionId": item["sessionId"],
                "kind": item["kind"],
                "state": item["state"],
                "resolvedBy": item["resolvedBy"],
            }),
        );
        Ok(item)
    }

    pub fn inbox_item(&self, project: &str, id: &str) -> Option<Value> {
        self.load_inbox(project).get(id).cloned()
    }

    /// Oldest first.
    pub fn list_inbox(&self, project: &str) -> Vec<Value> {
        let mut all: Vec<Value> = self
            .load_inbox(project)
            .into_iter()
            .map(|(_, v)| v)
            .collect();
        all.sort_by(|a, b| js::locale_compare(str_of(a, "createdAt"), str_of(b, "createdAt")));
        all
    }

    pub fn open_inbox(&self, project: &str) -> Vec<Value> {
        let mut all = self.list_inbox(project);
        all.retain(|i| i["state"] == "open");
        all
    }

    pub fn add_inbox_item(&self, project: &str, draft: Draft) -> Result<Value, String> {
        let _held = lock(&self.inbox_file);
        if let Some(key) = draft.dedupe_key.as_deref().filter(|k| !k.is_empty())
            && let Some((_, same)) = self
                .load_inbox(project)
                .into_iter()
                .find(|(_, i)| i["dedupeKey"] == key)
        {
            return Ok(same);
        }
        let mut recommendation = draft.recommendation;
        if let Some(text) = recommendation.get("text").and_then(Value::as_str) {
            recommendation["text"] = js::slice_to(text, MAX_RECOMMENDATION_CHARS).into();
        }
        let origin = self
            .followups
            .ledger
            .wake_origin(draft.wake.as_deref())
            .unwrap_or(draft.origin);
        let item = json!({
            "id": draft.id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            "revision": 1,
            "createdAt": self.now_iso(),
            "sessionId": draft.session,
            "kind": draft.kind,
            "escalatedBecause": draft.because,
            "heuristic": draft.heuristic,
            "rawAct": draft.raw_act,
            "preview": draft.preview,
            "question": draft.question,
            "linkedConfirm": draft.linked_confirm,
            "recommendation": recommendation,
            "grounds": draft.grounds,
            "newTab": draft.new_tab,
            "postureChange": draft.posture_change,
            "guardrail": draft.guardrail,
            "queue": draft.queue,
            "modeAtCreation": draft.mode,
            "wakeId": draft.wake,
            "origin": origin,
            "ledgerId": draft.ledger_id,
            "tabTitle": draft.tab_title,
            "act": draft.act,
            "dedupeKey": draft.dedupe_key,
            "state": "open",
            "resolvedBy": null,
            "resolvedAt": null,
        });
        self.write_item(project, item, "added")
    }

    /// The same act is the user's to decide once more: the card they clicked
    /// before does not stand for this one.
    pub(crate) fn ask_anew(&self, project: &str, mut draft: Draft) -> Result<Value, String> {
        let items = self.load_inbox(project);
        draft.dedupe_key = draft.dedupe_key.filter(|key| {
            let mut same = items.values().filter(|i| i["dedupeKey"] == key.as_str());
            same.all(|i| i["state"] == "open")
        });
        self.add_inbox_item(project, draft)
    }

    pub(crate) fn revise(
        &self,
        project: &str,
        id: &str,
        change: &str,
        f: impl FnOnce(&mut Value),
    ) -> Option<Value> {
        let _held = lock(&self.inbox_file);
        let mut item = self
            .inbox_item(project, id)
            .filter(|i| i["state"] == "open")?;
        f(&mut item);
        item["revision"] = (item["revision"].as_u64().unwrap_or(0) + 1).into();
        self.write_item(project, item, change)
            .inspect_err(|why| crate::util::warn(&format!("[supervisor] inbox not saved: {why}")))
            .ok()
    }

    /// `preview`, `recommendation` and `newTab` of an open card.
    pub fn update_inbox_item(&self, project: &str, id: &str, patch: &Value) -> Option<Value> {
        self.revise(project, id, "updated", |item| {
            for key in ["preview", "recommendation", "newTab"] {
                if let Some(value) = patch.get(key) {
                    item[key] = value.clone();
                }
            }
        })
    }

    pub fn settle_inbox_item(
        &self,
        project: &str,
        id: &str,
        state: &str,
        resolved_by: &str,
    ) -> Option<Value> {
        let at = self.now_iso();
        self.revise(project, id, "resolved", |item| {
            item["state"] = state.into();
            item["resolvedBy"] = resolved_by.into();
            item["resolvedAt"] = at.into();
        })
    }

    pub fn inbox_in_flight(&self, id: &str) -> bool {
        lock(&self.in_flight).contains(id)
    }

    /// A card whose confirm was answered, or is gone.
    pub fn resolve_inbox_for_confirm(
        &self,
        project: &str,
        tool_use: &str,
        answered: bool,
    ) -> usize {
        let (state, by) = if answered {
            ("resolved", "tab")
        } else {
            ("superseded", "expired")
        };
        self.open_inbox(project)
            .iter()
            .filter(|i| i["linkedConfirm"]["toolUseId"] == tool_use)
            .filter(|i| !self.inbox_in_flight(str_of(i, "id")))
            .filter_map(|i| self.settle_inbox_item(project, str_of(i, "id"), state, by))
            .count()
    }

    pub fn supersede_inbox(
        &self,
        project: &str,
        pick: impl Fn(&Value) -> bool,
        resolved_by: &str,
    ) -> usize {
        self.open_inbox(project)
            .iter()
            .filter(|i| !self.inbox_in_flight(str_of(i, "id")) && pick(i))
            .filter_map(|i| {
                self.settle_inbox_item(project, str_of(i, "id"), "superseded", resolved_by)
            })
            .count()
    }

    fn items_where(
        &self,
        project: &str,
        ids: &[Value],
        keep: impl Fn(&Value) -> bool,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in ids.iter().filter_map(Value::as_str) {
            if out.iter().any(|o| o == id) || out.len() >= MAX_REPLY_ITEMS {
                continue;
            }
            if self
                .inbox_item(project, id)
                .is_some_and(|i| keep(&i["origin"]))
            {
                out.push(id.into());
            }
        }
        out
    }

    pub fn items_for_conversation(
        &self,
        project: &str,
        ids: &[Value],
        message_ids: &[String],
    ) -> Vec<String> {
        let mut want: Vec<&str> = message_ids.iter().map(String::as_str).collect();
        want.sort_unstable();
        want.dedup();
        self.items_where(project, ids, |o| {
            origin_messages(o).is_some_and(|m| m == want)
        })
    }

    pub fn items_for_follow(&self, project: &str, ids: &[Value], follow: &str) -> Vec<String> {
        self.items_where(project, ids, |o| {
            o["kind"] == "follow" && o["followId"] == follow
        })
    }

    /// The cards a wake about an event raised; they name no message or follow.
    pub fn items_for_event(&self, project: &str, ids: &[Value]) -> Vec<String> {
        self.items_where(project, ids, Value::is_null)
    }

    /// A card as the window shows it. A long plan is shortened there, which is
    /// said; `GET /inbox` with `whole=1` has all of it.
    pub fn short_inbox_item(&self, item: &Value, view: &GroundView, all: &[Value]) -> Value {
        const PLAN_UNITS: usize = 4_000;
        let mut out = self.project_inbox_item(item, view, all);
        let plan = out["rawAct"]["input"]["plan"].as_str().unwrap_or_default();
        let units = js::len(plan);
        if units > PLAN_UNITS {
            let short = ellipsis(plan, PLAN_UNITS);
            out["rawAct"]["input"]["plan"] = short.into();
            out["rawAct"]["shortened"] = json!({"field": "plan", "shown": PLAN_UNITS, "of": units});
        }
        out
    }

    /// A card as it is stored, with its actions.
    pub fn project_inbox_item(&self, item: &Value, view: &GroundView, all: &[Value]) -> Value {
        let session = item["sessionId"].as_str();
        let rank = all
            .iter()
            .filter(|x| x["state"] == "open" && x["sessionId"] == item["sessionId"])
            .position(|x| x["id"] == item["id"])
            .unwrap_or(0);
        let mut out = Map::new();
        let copy = |out: &mut Map<String, Value>, keys: &[&str]| {
            for key in keys {
                if let Some(value) = item.get(*key) {
                    out.insert((*key).into(), value.clone());
                }
            }
        };
        copy(
            &mut out,
            &[
                "id",
                "revision",
                "createdAt",
                "wakeId",
                "sessionId",
                "tabTitle",
                "kind",
                "escalatedBecause",
                "heuristic",
                "rawAct",
                "preview",
                "question",
                "linkedConfirm",
                "recommendation",
            ],
        );
        if let Some(label) = item["escalatedBecause"]["label"].as_str() {
            out["escalatedBecause"]["label"] = to_you(label).into();
        }
        let grounds: Vec<Value> = item["grounds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| self.project_ground(g, view, session))
            .collect();
        out.insert("grounds".into(), grounds.into());
        let actions = if item["state"] == "open" {
            actions_for(item)
        } else {
            Vec::new()
        };
        out.insert("actions".into(), actions.into());
        copy(&mut out, &["newTab", "postureChange", "guardrail"]);
        out.insert("queue".into(), item["queue"].clone());
        copy(
            &mut out,
            &["modeAtCreation", "state", "resolvedBy", "resolvedAt"],
        );
        out.insert("burstRank".into(), rank.into());
        copy(&mut out, &["ledgerId"]);
        out.insert("origin".into(), item["origin"].clone());
        Value::Object(out)
    }
}
