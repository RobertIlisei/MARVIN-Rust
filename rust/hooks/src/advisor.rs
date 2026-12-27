//! Reads the advisor's verdict and records its caveats (`advisor-verdict.ts`).

use std::fs;
use std::io::Write as _;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_policy::policy::is_subagent_dispatch;
use serde_json::{Map, Value, json};

use crate::design::ADVISOR_SUBAGENT_TYPE;
use crate::state::{DesignCtx, Effect};
use crate::texts;
use crate::util::{BOL, fancy, fill, re};

const MAX_CAVEATS: usize = 10;
const MAX_TITLE_UNITS: usize = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    GoWithCaveats,
    Reject,
    Unparsed,
    AsyncPending,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Go => "go",
            Verdict::GoWithCaveats => "go-with-caveats",
            Verdict::Reject => "reject",
            Verdict::Unparsed => "unparsed",
            Verdict::AsyncPending => "async-pending",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub verdict: Verdict,
    pub caveats: Vec<String>,
    pub verdict_text: String,
    pub structured: bool,
}

fn pattern(text: &str) -> String {
    text.replace("\\s", js::WS)
}

/// A backgrounded dispatch answers with a receipt, not a verdict.
pub fn is_async_launch_receipt(reply: &str) -> bool {
    static LAUNCHED: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(?i-u)async agent launched"));
    static AGENT_ID: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&pattern(r"(?i-u:\bagentId):\s*[0-9a-fA-F]{6,}")));
    let t = js::trim(reply);
    !t.is_empty() && (LAUNCHED.is_match(t) || (AGENT_ID.is_match(t) && js::len(t) < 1200))
}

/// The last `verdict` heading's section.
pub fn extract_verdict_section(reply: &str) -> String {
    static HEADING: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&pattern(&format!(
            r"{BOL}\s*(?:#{{1,6}}\s*|\*\*)(?i-u:verdict\b)[^\n]*"
        )))
    });
    static NEXT: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&pattern(&format!(r"{BOL}\s*#{{1,6}}\s+[^ \t\r\n]"))));
    let Some(last) = HEADING.find_iter(reply).last() else {
        return String::new();
    };
    let rest = reply.get(last.end()..).unwrap_or_default();
    let section = match NEXT.find(rest) {
        Some(next) => rest.get(..next.start()).unwrap_or_default(),
        None => rest,
    };
    js::trim(section).to_string()
}

pub fn classify_verdict(verdict_text: &str) -> Verdict {
    static CAVEATS: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&pattern(
            r"(?-u:\b)go(?:-|\s)?with(?:-|\s)?caveats?(?-u:\b)",
        ))
    });
    static REJECT: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"(?-u:\b)reject(ed|ing)?(?-u:\b)"));
    static GO: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(?-u:\b)go(?-u:\b)"));
    let t = verdict_text.to_lowercase();
    if js::trim(&t).is_empty() {
        Verdict::Unparsed
    } else if CAVEATS.is_match(&t) {
        Verdict::GoWithCaveats
    } else if REJECT.is_match(&t) {
        Verdict::Reject
    } else if GO.is_match(&t) {
        Verdict::Go
    } else {
        Verdict::Unparsed
    }
}

/// The part before a closing remark that follows the last numbered item.
fn strip_trailing_prose(text: &str) -> String {
    static CUT: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&pattern(
            r"\.\s+(?:[A-Z][a-z]+\s+){0,3}(?:But|However|Overall|Otherwise)(?-u:\b)",
        ))
    });
    let kept = match CUT.find(text) {
        Some(cut) => text.get(..=cut.start()).unwrap_or(text),
        None => text,
    };
    js::trim(kept).to_string()
}

pub fn extract_caveats(verdict_text: &str) -> Vec<String> {
    static LINE: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&format!(
            r"^{ws}*(?:[-*]{ws}*)?\(?([0-9]{{1,2}})[.)]{ws}+({dot}{{4,}})$",
            ws = js::WS,
            dot = js::DOT
        ))
    });
    static MARK: LazyLock<regex::Regex> = LazyLock::new(|| re(&pattern(r"\(([0-9]{1,2})\)\s+")));
    if js::trim(verdict_text).is_empty() {
        return Vec::new();
    }
    let mut listed: Vec<String> = verdict_text
        .split('\n')
        .filter_map(|l| LINE.captures(l))
        .map(|m| js::trim(&m[2]).to_string())
        .collect();
    listed.truncate(MAX_CAVEATS);
    if listed.len() >= 2 {
        return listed;
    }
    let marks: Vec<_> = MARK.find_iter(verdict_text).collect();
    if marks.len() >= 2 {
        let ends = marks
            .iter()
            .skip(1)
            .map(|m| m.start())
            .chain([verdict_text.len()]);
        let mut out: Vec<String> = marks
            .iter()
            .zip(ends)
            .filter_map(|(m, end)| verdict_text.get(m.end()..end))
            .map(js::trim)
            .filter(|t| js::len(t) >= 4)
            .map(strip_trailing_prose)
            .collect();
        if out.len() >= 2 {
            out.truncate(MAX_CAVEATS);
            return out;
        }
    }
    listed
}

pub fn caveat_title(caveat: &str) -> String {
    let flat = js::collapse_ws(caveat);
    let flat = js::trim(&flat);
    // The first sentence of 20 units or more, counted as the original counts.
    let mut units = 0;
    let mut first = flat;
    for (i, c) in flat.char_indices() {
        if units >= 20
            && matches!(c, '.' | ';')
            && flat.get(i + 1..).is_some_and(|r| r.starts_with(' '))
        {
            first = flat.get(..=i).unwrap_or(flat);
            break;
        }
        units += c.len_utf16();
    }
    let base = if js::len(first) <= MAX_TITLE_UNITS {
        first.to_string()
    } else {
        format!(
            "{}…",
            js::trim_end(&js::slice_to(first, MAX_TITLE_UNITS - 1))
        )
    };
    base.strip_suffix(['.', ';']).unwrap_or(&base).to_string()
}

/// The fenced `marvin-verdict` block.
pub fn parse_verdict_block(reply: &str) -> Option<Parsed> {
    static BLOCK: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"```[^\n]*(?i-u:marvin-verdict)[^\n]*\n([\s\S]*?)```"));
    static VERDICT: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy(&pattern(&format!(
            r#"{BOL}\s*(?:[vV][eE][rR][dD][iI][cC][tT]):\s*["'`*_]*\s*((?:[gG][oO]-[wW][iI][tT][hH]-[cC][aA][vV][eE][aA][tT][sS]|[gG][oO] [wW][iI][tT][hH] [cC][aA][vV][eE][aA][tT][sS]|[gG][oO]|[rR][eE][jJ][eE][cC][tT]))\s*["'`*_.]*\s*(?=[\n\r\x{{2028}}\x{{2029}}]|\z)"#
        )))
    });
    static HEAD: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&pattern(r"^\s*(?i-u:caveats):\s*$")));
    static KEY: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&pattern(r"^\s*[0-9A-Za-z_][0-9A-Za-z_-]*:\s*")));
    static ITEM: LazyLock<regex::Regex> = LazyLock::new(|| {
        let nws = format!("[^{}", js::WS.trim_start_matches('['));
        re(&format!(
            r"^{ws}*(?:[-*•]|[0-9]{{1,2}}[.)]){ws}+({dot}*{nws}){ws}*$",
            ws = js::WS,
            dot = js::DOT
        ))
    });
    let body = BLOCK.captures(reply)?.get(1)?.as_str();
    let line = VERDICT.captures(body).ok().flatten()?;
    let word = js::collapse_ws(&line.get(1)?.as_str().to_lowercase()).replace(' ', "-");
    let verdict = match word.as_str() {
        "go-with-caveats" => Verdict::GoWithCaveats,
        "go" => Verdict::Go,
        _ => Verdict::Reject,
    };
    let mut caveats: Vec<String> = Vec::new();
    let mut listing = false;
    for raw in body.split('\n') {
        if HEAD.is_match(raw) {
            listing = true;
            continue;
        }
        if !listing {
            continue;
        }
        // The next key ends the list.
        if KEY.is_match(raw) {
            break;
        }
        if let Some(item) = ITEM.captures(raw) {
            caveats.push(js::trim(&item[1]).to_string());
        } else if !js::trim(raw).is_empty()
            && let Some(last) = caveats.last_mut()
        {
            last.push(' ');
            last.push_str(js::trim(raw));
        }
    }
    caveats.truncate(MAX_CAVEATS);
    let section = extract_verdict_section(reply);
    Some(Parsed {
        verdict,
        caveats,
        verdict_text: if section.is_empty() {
            js::trim(body).to_string()
        } else {
            section
        },
        structured: true,
    })
}

pub fn parse_advisor_reply(reply: &str) -> Parsed {
    if is_async_launch_receipt(reply) {
        return Parsed {
            verdict: Verdict::AsyncPending,
            caveats: Vec::new(),
            verdict_text: String::new(),
            structured: false,
        };
    }
    parse_verdict_block(reply).unwrap_or_else(|| {
        let verdict_text = extract_verdict_section(reply);
        Parsed {
            verdict: classify_verdict(&verdict_text),
            caveats: extract_caveats(&verdict_text),
            verdict_text,
            structured: false,
        }
    })
}

pub fn tool_response_text(response: &Value) -> String {
    let text = |v: &Value| v.get("text").and_then(Value::as_str).map(str::to_string);
    match response {
        Value::String(s) => s.clone(),
        Value::Object(map) => match map.get("content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(|b| b.as_str().map(str::to_string).or_else(|| text(b)))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => text(response).unwrap_or_default(),
        },
        _ => String::new(),
    }
}

fn record_caveats(work_dir: &str, topic: &str, entries: &[(String, String)]) -> bool {
    let dir = std::path::Path::new(work_dir).join(".marvin");
    let mut lines = vec![
        format!("## {} — advisor caveats on {topic}", js::now_iso()),
        String::new(),
    ];
    lines.extend(entries.iter().map(|(t, b)| format!("- **{t}** — {b}")));
    lines.push(String::new());
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(&dir)?;
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("advisor-caveats.md"))?
            .write_all(format!("{}\n", lines.join("\n")).as_bytes())
    };
    write().is_ok()
}

/// What the model is told about the verdict it just got.
pub fn advisor_context_line(
    verdict: Verdict,
    recorded: usize,
    recorded_ok: bool,
    failures: &[String],
) -> String {
    let head = format!("[advisor verdict — {}]", verdict.as_str());
    if verdict == Verdict::Go {
        return fill(texts::AV_GO, &[&head]);
    }
    let kept = if recorded_ok {
        texts::AV_RECORDED
    } else {
        texts::AV_NOT_WRITTEN
    };
    let mut parts = vec![
        fill(kept, &[&recorded.to_string()]),
        texts::AV_CONDITIONS.to_string(),
    ];
    if !failures.is_empty() {
        let tail = if recorded_ok {
            texts::AV_OUTSIDE
        } else {
            texts::AV_NOWHERE
        };
        parts.push(fill(texts::AV_REFUSED, &[&failures.join("; ")]) + tail);
    }
    parts.push(texts::AV_ACT.to_string());
    let captured = parts.join(" ");
    if verdict == Verdict::Reject {
        fill(texts::AV_REJECTED, &[&head, &captured])
    } else {
        format!("{head} {captured}")
    }
}

/// The `PostToolUse` output for an advisor's reply.
pub(crate) fn read_verdict(
    ctx: &mut DesignCtx,
    event: &Value,
    effects: &mut Vec<Effect>,
) -> Option<Value> {
    let tool = event.get("tool_name").and_then(Value::as_str)?;
    let input = event.get("tool_input").unwrap_or(&Value::Null);
    let text = |key| input.get(key).and_then(Value::as_str).unwrap_or_default();
    let lower = |key| js::trim(text(key)).to_lowercase();
    if !is_subagent_dispatch(tool)
        || !(lower("subagent_type") == ADVISOR_SUBAGENT_TYPE
            || lower("description").starts_with("advisor:"))
    {
        return None;
    }
    let reply = tool_response_text(event.get("tool_response").unwrap_or(&Value::Null));
    let parsed = parse_advisor_reply(&reply);
    ctx.advisor_verdict = Some(parsed.verdict.as_str().into());
    let log = |ctx: &DesignCtx, structured: bool, caveats: usize, full: bool| {
        let mut m = Map::new();
        m.insert("kind".into(), "advisor.verdict".into());
        m.insert("turnId".into(), ctx.turn_id.clone().into());
        if let Some(model) = &ctx.advisor_model {
            m.insert("advisorModel".into(), model.clone().into());
        }
        m.insert("verdict".into(), parsed.verdict.as_str().into());
        m.insert("structured".into(), structured.into());
        m.insert("caveats".into(), caveats.into());
        m.insert("parked".into(), 0.into());
        if full {
            m.insert("failures".into(), json!([]));
            m.insert("fellBack".into(), false.into());
        }
        m
    };
    match parsed.verdict {
        Verdict::AsyncPending => {
            let m = log(ctx, false, 0, false);
            effects.push(Effect::Telemetry(Value::Object(m)));
            return Some(json!({"systemMessage": texts::ASYNC_PENDING}));
        }
        Verdict::Unparsed => {
            let m = log(ctx, false, 0, false);
            effects.push(Effect::Telemetry(Value::Object(m)));
            return None;
        }
        _ => {}
    }
    static PREFIX: LazyLock<regex::Regex> = LazyLock::new(|| re(&pattern(r"^(?i-u:advisor):\s*")));
    let topic = js::trim(&PREFIX.replace(text("description"), "")).to_string();
    let topic = if topic.is_empty() {
        "an advisor consult".to_string()
    } else {
        topic
    };
    let (mut recorded, mut recorded_ok) = (0, true);
    let mut failures: Vec<String> = Vec::new();
    if parsed.verdict != Verdict::Go {
        let entries: Vec<(String, String)> = if parsed.caveats.is_empty() {
            vec![(
                fill(texts::AV_FALLBACK_TITLE, &[&topic]),
                parsed.verdict_text.clone(),
            )]
        } else {
            parsed
                .caveats
                .iter()
                .map(|c| (caveat_title(c), c.clone()))
                .collect()
        };
        recorded_ok = record_caveats(&ctx.cwd, &topic, &entries);
        recorded = entries.len();
        if !recorded_ok {
            failures.push("advisor-caveats.md write failed".into());
        }
        ctx.advisor_conditions
            .get_or_insert_default()
            .extend(entries.into_iter().map(|(title, _)| title));
    }
    let mut m = log(ctx, parsed.structured, parsed.caveats.len(), true);
    m.insert("failures".into(), json!(failures));
    effects.push(Effect::Telemetry(Value::Object(m)));
    let line = advisor_context_line(parsed.verdict, recorded, recorded_ok, &failures);
    Some(
        json!({"hookSpecificOutput": {"hookEventName": "PostToolUse",
        "additionalContext": line}}),
    )
}
