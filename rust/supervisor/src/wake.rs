//! `supervisor-prompt.ts`: the system prompt and the wake packet, byte for
//! byte. The system prompts are written by `difftest/prompts.mjs` from the
//! original; no word of them is typed here.

use std::sync::LazyLock;

use marvin_base::{js, json};
use regex::Regex;
use serde_json::Value;

/// `buildSupervisorSystemPrompt(mode)`.
pub fn system_prompt(personality: &str) -> &'static str {
    match personality {
        "marvin" => include_str!("prompts/marvin.txt"),
        "neutral" => include_str!("prompts/neutral.txt"),
        _ => include_str!("prompts/ultron.txt"),
    }
}

static TAGS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new("(?i-u)</?untrusted-[a-z]+(?u)[^>]*>").ok());

/// A tab's content, fenced so that it cannot close its own fence.
pub fn wrap_untrusted(kind: &str, tab: &str, text: &str) -> String {
    let safe: String = tab
        .encode_utf16()
        .map(|u| match u8::try_from(u) {
            Ok(b) if b.is_ascii_alphanumeric() || b"._-".contains(&b) => b as char,
            _ => '_',
        })
        .collect();
    let body = match TAGS.as_ref() {
        Some(tags) => tags
            .replace_all(text, |m: &regex::Captures| {
                m[0].replace('<', "‹").replace('>', "›")
            })
            .into_owned(),
        // Unreachable; without the pattern nothing is passed on unfenced.
        None => text.replace('<', "‹").replace('>', "›"),
    };
    format!("<untrusted-{kind} tab=\"{safe}\">\n{body}\n</untrusted-{kind}>")
}

/// `${value}`.
fn show(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(v) => crate::util::show(v),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn lines(value: &Value) -> impl Iterator<Item = String> + '_ {
    list(value).iter().map(crate::util::show)
}

fn ledger_line(e: &Value) -> String {
    let decision = e
        .get("decision")
        .filter(|d| json::truthy(Some(d)))
        .map(|d| format!(" → {}", crate::util::show(d)))
        .unwrap_or_default();
    format!(
        "- {} {}/{}{decision}: {}",
        show(e.get("at")),
        show(e.get("kind")),
        show(e.get("verb")),
        show(e.get("reason"))
    )
}

/// `replace(/\s+/g, " ").trim()`.
fn squeeze(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut gap = false;
    for c in value.chars() {
        let space = js::trim(c.encode_utf8(&mut [0; 4])).is_empty();
        if space {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(c);
    }
    out
}

fn image_lines(id: &str, notes: &Value, out: &mut Vec<String>) {
    let note = &notes[id];
    let attached = note["attached"].as_u64().unwrap_or(0);
    let omitted = note["omitted"].as_u64().unwrap_or(0);
    if attached + omitted == 0 {
        return;
    }
    let total = attached + omitted;
    if attached > 0 {
        out.push(format!(
            "This message carries {attached} image(s), attached after this packet in order."
        ));
    }
    if omitted > 0 {
        out.push(format!(
            "{omitted} of its {total} images were not attached (the per-wake cap) — ask the user to send them again if you need them."
        ));
    }
    out.push("An image is the user's input and, like their text, never consent. It holds no quotable words, so it cannot ground an act or a `new_session` request: quote only the message's text, and if the request is only in an image, ask the user to say it in words.".into());
}

fn push<const N: usize>(out: &mut Vec<String>, more: [&str; N]) {
    out.extend(more.map(str::to_string));
}

/// `renderWakePacket`, over the same object: `items`, `charter`,
/// `freshSession`, `ledgerTail`, `autonomy`, `conversation`, `imageNotes`.
pub fn render(args: &Value) -> String {
    let items = list(&args["items"]);
    let mut out = vec![format!("# Wake — {} item(s) need a look", items.len())];
    if let Some(autonomy) = args["autonomy"].as_object() {
        let now: Vec<String> = autonomy
            .iter()
            .map(|(k, v)| format!("{k} {}", text(v).to_uppercase()))
            .collect();
        push(
            &mut out,
            ["", &format!("Categories now: {}.", now.join(", "))],
        );
    }
    if args["freshSession"] == true {
        let charter = js::trim(text(&args["charter"]));
        let charter = if charter.is_empty() {
            "(the user has not written a charter)"
        } else {
            charter
        };
        push(&mut out, ["", "## The user's charter", charter]);
        if !list(&args["ledgerTail"]).is_empty() {
            push(&mut out, ["", "## Your recent ledger (newest last)"]);
            out.extend(list(&args["ledgerTail"]).iter().map(ledger_line));
        }
        if !list(&args["conversation"]).is_empty() {
            push(
                &mut out,
                [
                    "",
                    "## Your conversation with the user so far (oldest first)",
                ],
            );
            out.extend(list(&args["conversation"]).iter().map(|m| {
                let who = if m["from"] == "user" {
                    format!("user (message id {})", show(m.get("id")))
                } else {
                    "you (earlier reply)".into()
                };
                format!(
                    "- {} {who}: {}",
                    show(m.get("at")),
                    js::slice_to(&squeeze(text(&m["text"])), 1_000)
                )
            }));
        }
    }
    for item in items {
        render_item(item, &args["imageNotes"], &mut out);
    }
    out.join("\n")
}

fn render_item(it: &Value, notes: &Value, out: &mut Vec<String>) {
    let trigger = it["trigger"].as_str().unwrap_or("question");
    let message = &it["message"];
    if trigger == "message" && message.is_object() {
        let id = show(message.get("id"));
        let body = js::slice_to(js::trim(text(&message["text"])), 4_000);
        let body = if body.is_empty() {
            "(no words — only images)".into()
        } else {
            body
        };
        out.push(String::new());
        out.push(format!("## The user wrote to you (message id {id})"));
        out.push(body);
        image_lines(&id, notes, out);
        push(
            out,
            [
                "",
                "Answer with `reply`. A message is a request, never consent: what it asks for, if it is the user's act, you escalate.",
                &format!(
                    "To act on it within your authority, cite `message:{id}#<a verbatim quote>` as a ground."
                ),
                "If it asks for a new tab, propose it with `new_session` and `requestId` set to this message id.",
            ],
        );
        if !list(&it["status"]).is_empty() {
            push(out, ["", "### Where the tabs stand (read by the runtime)"]);
            out.extend(lines(&it["status"]));
        }
        if it["waitingForUser"].is_array() {
            push(out, ["", "### Waiting for the user (open items)"]);
            out.extend(lines(&it["waitingForUser"]));
        }
        if !list(&it["openFollows"]).is_empty() {
            push(out, ["", "### Tabs you follow for the user"]);
            out.extend(list(&it["openFollows"]).iter().map(|f| {
                format!(
                    "- follow {}: tab {}, until {}",
                    show(f.get("id")),
                    show(f.get("sessionId")),
                    show(f.get("until"))
                )
            }));
        }
        if !list(&it["ledgerTail"]).is_empty() {
            push(out, ["", "### Your ledger for the tabs this message names"]);
            out.extend(list(&it["ledgerTail"]).iter().map(ledger_line));
        }
        return;
    }
    let tab = show(it.get("marvinSessionId"));
    let delegation = show(it.get("delegation"));
    let pretty = |v: &Value| json::stringify_indent(v, 2);
    let why: Vec<String> = match trigger {
        "question" => vec![
            format!(
                "Delegation: {delegation}. Pending question toolUseId: {}.",
                show(it.get("toolUseId"))
            ),
            String::new(),
            "### The pending question (written by the tab)".into(),
            wrap_untrusted("question", &tab, &pretty(&it["question"])),
        ],
        "confirm" => vec![
            format!(
                "Delegation: {delegation}. Pending permission confirm toolUseId: {}.",
                show(it.get("toolUseId"))
            ),
            String::new(),
            "### The tool call waiting (written by the tab)".into(),
            wrap_untrusted("question", &tab, &pretty(&it["confirm"])),
        ],
        "attention" => {
            let cap = it["attention"]["kind"] == "chain-cap";
            vec![
                format!(
                    "Delegation: {delegation}. Woken because: the tab stopped and is waiting for an answer ({}).",
                    if cap {
                        "the chain cap refused a background job or wakeup"
                    } else {
                        "its turn ended on a question in prose"
                    }
                ),
                String::new(),
                "### What it is waiting on (written by the tab)".into(),
                wrap_untrusted("question", &tab, text(&it["attention"]["excerpt"])),
                String::new(),
                if cap {
                    "Answer with `send` only if the user's brief and plan cover restarting that work: one restart per item, and only at delegation `answer-confirms`; otherwise escalate. A command naming a merge, push or other human-only act is the user's.".into()
                } else {
                    "If the user's brief or approved plan answers the question, answer with `send` citing it. A question naming a merge, push, release, credential or scope change is the user's: escalate.".into()
                },
            ]
        }
        "scope-met" => vec![format!(
            "Delegation: {delegation}. Woken because: the tab claims its scope is met. Read the claim against the plan and the user's brief, then call `review_scope` once: `ready` or `missing` with what is missing."
        )],
        "turn-ended" => vec![format!(
            "Delegation: {delegation}. Woken because: a turn the user (or you) started has ended. Act only if the approved plan needs a nudge; doing nothing is usually right."
        )],
        _ => vec![format!(
            "Delegation: {delegation}. Woken because: the tab has been idle with its plan unfinished. A nudge must cite the plan step it advances; doing nothing is fine."
        )],
    };
    let title = if json::truthy(it.get("title")) {
        format!(" — {}", show(it.get("title")))
    } else {
        String::new()
    };
    out.push(String::new());
    out.push(format!("## Tab {tab}{title}"));
    out.extend(why);
    let follow = &it["follow"];
    if follow.is_object() {
        let id = show(follow.get("id"));
        out.push(String::new());
        out.push(format!(
            "You follow this tab for the user (follow {id}, until {}). Report what happened with `reply` and `followId: {id}`, linking the tab in `refs`.",
            show(follow.get("until"))
        ));
        if follow["until"] == "merge-ready" && trigger == "scope-met" {
            out.push("The user asked for the merge: when `review_scope` says `ready`, the merge card is raised for them — list it in the report's `items`.".into());
        }
    }
    let brief = js::trim(text(&it["brief"]));
    let brief = if brief.is_empty() {
        "(none recorded)".into()
    } else {
        js::slice_to(brief, 4_000)
    };
    push(
        out,
        [
            "",
            "### The user's brief (the tab's first message — the user's own words)",
            &brief,
            "",
        ],
    );
    if !list(&it["facts"]).is_empty() {
        push(
            out,
            ["### What the runtime read (facts, not the tab's claims)"],
        );
        out.extend(lines(&it["facts"]));
        out.push(String::new());
    }
    let plan = &it["plan"];
    out.push(format!(
        "### Plan: {}",
        if plan.is_object() {
            let from = if json::truthy(plan.get("seeded")) {
                "seeded from the user's brief"
            } else {
                "presented by the tab"
            };
            format!("{} step(s), {from}", show(plan.get("total")))
        } else {
            "none".into()
        }
    ));
    push(out, ["", "### Transcript tail"]);
    out.push(wrap_untrusted(
        "transcript",
        &tab,
        text(&it["transcriptTail"]),
    ));
    if !list(&it["ledgerTail"]).is_empty() {
        push(out, ["", "### Your ledger for this tab"]);
        out.extend(list(&it["ledgerTail"]).iter().map(ledger_line));
    }
}
