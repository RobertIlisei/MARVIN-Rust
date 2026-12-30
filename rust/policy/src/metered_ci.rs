//! Which shell commands spend the user's CI minutes (ADR-0109): opening a
//! merge request, merging one, and starting a pipeline by hand. A plain
//! `git push` is deliberately not on the list.

use crate::js::{self, Unreadable, js_re};
use crate::vcs_command::{VcsTool, vcs_invocations};
use crate::work;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MeteredCiRisk {
    /// Opens a merge/pull request — starts an MR pipeline.
    OpensRequest,
    /// Merges a request — on the default branch this is the full suite.
    MergesRequest,
    /// Starts a pipeline / workflow directly.
    RunsPipeline,
    /// An invocation that cannot be read confidently. Confirmed, not guessed safe.
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MeteredCiVerdict {
    pub risk: MeteredCiRisk,
    /// The subcommand that matched, for the confirm card.
    pub verb: String,
}

/// Past this a command is not matched, only asked about.
const MAX_COMMAND_LENGTH: usize = 100_000;

struct Rule {
    re: &'static regex::Regex,
    /// For a push option: what must follow on the same line.
    followed_by: Option<&'static regex::Regex>,
    risk: MeteredCiRisk,
    verb: &'static str,
}

/// Read-only forms that share a prefix with a spending one. Checked first.
fn read_only() -> [&'static regex::Regex; 3] {
    [
        js_re!(r"\b(glab|gh)\s+(mr|pr)\s+(list|view|show|diff|checkout|status|note|todo)\b"),
        js_re!(r"\bglab\s+(ci|pipeline)\s+(list|view|status|get|trace|artifact)\b"),
        js_re!(r"\bgh\s+(run|workflow)\s+(list|view|watch|download)\b"),
    ]
}

/// `(glab|gh) <word> … --help`, read once through.
fn asks_for_help(text: &str) -> bool {
    js_re!(r"\b(?:glab|gh)\s+")
        .find(text)
        .is_some_and(|tool| js_re!(r"\S\s+(?:--help|-h)(?:\s|$)").is_match(&text[tool.end()..]))
}

fn rules() -> [Rule; 10] {
    use MeteredCiRisk::{MergesRequest, OpensRequest, RunsPipeline};
    let rule = |re, risk, verb| Rule {
        re,
        followed_by: None,
        risk,
        verb,
    };
    let push = |followed_by, risk, verb| Rule {
        re: js_re!(r"\bgit\s+push\b"),
        followed_by: Some(followed_by),
        risk,
        verb,
    };
    [
        rule(
            js_re!(r"\bglab\s+mr\s+(create|new|for)\b"),
            OpensRequest,
            "glab mr create",
        ),
        rule(
            js_re!(r"\bgh\s+pr\s+(create|new)\b"),
            OpensRequest,
            "gh pr create",
        ),
        push(
            js_re!(r"\bmerge_request\.create\b"),
            OpensRequest,
            "git push -o merge_request.create",
        ),
        push(
            js_re!(r"\bci\.pipeline\b"),
            RunsPipeline,
            "git push -o ci.pipeline",
        ),
        rule(
            js_re!(r"\bglab\s+mr\s+(merge|accept)\b"),
            MergesRequest,
            "glab mr merge",
        ),
        rule(js_re!(r"\bgh\s+pr\s+merge\b"), MergesRequest, "gh pr merge"),
        rule(
            js_re!(r"\bglab\s+ci\s+(run|trigger|retry)\b"),
            RunsPipeline,
            "glab ci run",
        ),
        rule(
            js_re!(r"\bglab\s+pipeline\s+(run|trigger|retry)\b"),
            RunsPipeline,
            "glab pipeline run",
        ),
        rule(
            js_re!(r"\bgh\s+workflow\s+run\b"),
            RunsPipeline,
            "gh workflow run",
        ),
        rule(
            js_re!(r"\bgh\s+run\s+rerun\b"),
            RunsPipeline,
            "gh run rerun",
        ),
    ]
}

/// `re` matches at the very start of `s` — an invocation's own verb.
fn leads(re: &regex::Regex, s: &str) -> bool {
    re.find(s).is_some_and(|m| m.start() == 0)
}

const LINE_ENDS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

fn rule_leads(rule: &Rule, line: &str) -> bool {
    let Some(m) = rule.re.find(line).filter(|m| m.start() == 0) else {
        return false;
    };
    rule.followed_by
        .is_none_or(|then| then.is_match(line[m.end()..].split(LINE_ENDS).next().unwrap_or("")))
}

fn rule_matches(rule: &Rule, text: &str) -> bool {
    let Some(then) = rule.followed_by else {
        return rule.re.is_match(text);
    };
    // The first `git push` of each line sees everything a later one would.
    text.split(LINE_ENDS).any(|line| {
        rule.re
            .find(line)
            .is_some_and(|m| then.is_match(&line[m.end()..]))
    })
}

fn verdict(risk: MeteredCiRisk, verb: impl Into<String>) -> Option<MeteredCiVerdict> {
    Some(MeteredCiVerdict {
        risk,
        verb: verb.into(),
    })
}

/// Would this command spend CI minutes? `Err` where the original throws: the
/// call must then not run.
pub fn classify_metered_ci_risk(command: &str) -> Result<Option<MeteredCiVerdict>, Unreadable> {
    work::classifying(|| {
        Ok(first_risk(command)?.or_else(|| {
            work::out_of_work().then(|| MeteredCiVerdict {
                risk: MeteredCiRisk::Unclear,
                verb: "a command with too many parts to read".into(),
            })
        }))
    })
}

fn first_risk(command: &str) -> Result<Option<MeteredCiVerdict>, Unreadable> {
    let cmd = js::trim(command);
    if cmd.is_empty() {
        return Ok(None);
    }
    if js::len16(cmd) > MAX_COMMAND_LENGTH {
        return Ok(js_re!(r"\b(glab|gh|git)\b")
            .is_match(cmd)
            .then(|| MeteredCiVerdict {
                risk: MeteredCiRisk::Unclear,
                verb: format!(
                    "a command of {} characters (too long to read)",
                    js::len16(cmd)
                ),
            }));
    }
    let (read_only, rules) = (read_only(), rules());
    for inv in vcs_invocations(cmd)? {
        if let Some(why) = &inv.unclear {
            let shown = if js::len16(&inv.line) > 60 {
                format!("{}…", js::head16(&inv.line, 60))
            } else {
                inv.line.clone()
            };
            return Ok(verdict(MeteredCiRisk::Unclear, format!("{shown} ({why})")));
        }
        if read_only.iter().any(|re| leads(re, &inv.line))
            || (js_re!(r"^(?:glab|gh)\s").is_match(&inv.line) && asks_for_help(&inv.line))
        {
            continue;
        }
        if let Some(rule) = rules.iter().find(|r| rule_leads(r, &inv.line)) {
            return Ok(verdict(rule.risk, rule.verb));
        }
        // The push option set through config rather than `-o`.
        if inv.tool == VcsTool::Git
            && inv.args.first().is_some_and(|a| a == "push")
            && js_re!(r"\bmerge_request\.create\b").is_match(&inv.globals.join(" "))
        {
            return Ok(verdict(
                MeteredCiRisk::OpensRequest,
                "git -c push.pushOption=merge_request.create push",
            ));
        }
    }
    // The raw-text pass the parser replaced still runs.
    if !js_re!(r"\b(glab|gh|git)\b").is_match(cmd)
        || read_only.iter().any(|re| re.is_match(cmd))
        || asks_for_help(cmd)
    {
        return Ok(None);
    }
    Ok(rules
        .iter()
        .find(|r| rule_matches(r, cmd))
        .and_then(|r| verdict(r.risk, r.verb)))
}

/// One-line explanation of a risk class, for the confirm card.
pub fn describe_metered_ci_risk(risk: MeteredCiRisk) -> &'static str {
    match risk {
        MeteredCiRisk::OpensRequest => {
            "opens a merge request, which starts a pipeline on this project"
        }
        MeteredCiRisk::MergesRequest => {
            "merges a request — on the default branch that is the full suite"
        }
        MeteredCiRisk::RunsPipeline => "starts a pipeline directly",
        MeteredCiRisk::Unclear => {
            "could not be read with confidence, so it may open or merge a request or start a pipeline"
        }
    }
}

/// The advice on the confirm card: it names the cheaper path.
pub fn metered_ci_alternative(risk: MeteredCiRisk) -> &'static str {
    match risk {
        MeteredCiRisk::OpensRequest => {
            "A tab's branch is cut from the checkout's current HEAD, so folding it in locally (close the tab with Merge, or Source Control ▸ Worktrees ▸ Merge all ready) costs no pipeline at all — the commits ride along in whatever run that branch was already going to have. One request for all of the work beats one each."
        }
        MeteredCiRisk::Unclear => {
            "Allow only if you can see it spends nothing; MARVIN can rerun it spelled out plainly (`git push`, `glab ci run`)."
        }
        MeteredCiRisk::MergesRequest | MeteredCiRisk::RunsPipeline => {
            "Allow if this is the integration you intended; deny if it can wait to be batched."
        }
    }
}
