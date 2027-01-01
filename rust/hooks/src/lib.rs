//! MARVIN's hooks. Session facts come in, effects go out as data.
//!
//! A panic inside a hook is a refusal, never a silent pass.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod adr;
mod advisor;
mod arrivals;
mod bash_search;
mod brake;
mod commit;
mod commit_command;
mod design;
mod facts;
mod git;
mod governor;
mod guard;
mod merge;
mod nested;
mod numbered;
mod posix;
mod refusal;
mod reminders;
mod reviewed;
mod search_stdin;
mod staging;
mod state;
#[rustfmt::skip]
mod texts;
mod turn_close;
mod util;

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::task::{Context, Poll};

use serde_json::{Value, json};

pub use adr::{is_exempt_from_adr_triggers, match_adr_trigger, matching_boundary};
pub use advisor::{
    Parsed, Verdict, advisor_context_line, caveat_title, classify_verdict, extract_caveats,
    extract_verdict_section, is_async_launch_receipt, parse_advisor_reply, parse_verdict_block,
    tool_response_text,
};
pub use arrivals::{Arrivals, Place};
pub use bash_search::{
    Access, BACKGROUND_JOB_TOOL, Kind, NARROW_READ_MAX_LINES, ShellCall, as_shell_call,
    bash_search_target, classify_bash_source_access, is_inside_cwd, is_source_file, truncate,
};
pub use brake::Loaded;
pub use commit::{Need, Review, ShipDiff, classify_ship_diff};
pub use commit_command::{CommitCommand, parse_commit_command};
pub use design::{ADVISOR_SUBAGENT_TYPE, turn_summary};
pub use facts::apply;
pub use governor::{Governed, govern_text};
pub use guard::{
    Handover, OWN_CONSEQUENCE_MAX_BLOCKS, OwnConsequence, ParkedItem, Partition, WorkflowGap,
    build_reconcile_prompt, has_workflow_gap, merge_open_items, open_plan_steps, open_todos,
    own_change_consequences, own_change_tokens, parse_handovers, partition_own_consequences,
    scope_of_done_entirely_unticked,
};
pub use marvin_context::instructions::rule_matches;
pub use nested::Nested;
pub use numbered::{Collision, Numbered, find_collisions, sequence_token};
pub use refusal::{Refusal, refusal_of};
pub use search_stdin::searches_without_path;
pub use state::{DesignCtx, Effect, Marks, Mode, PreAnswer, SessionFacts, TurnSetup};
pub use turn_close::{
    BacklogFacts, Brief, CloseFacts, CloseKind, Decision, SkillClose, TurnFacts,
    backlog_close_candidates, decide_backlog_close, decide_go_ahead_close, decide_seeded_close,
    decide_skill_close, decide_turn_close, locked_waiver_requests, parse_skill_waivers,
};

/// A future whose panic is a value.
struct Caught<F>(Pin<Box<F>>);

impl<F: Future> Future for Caught<F> {
    type Output = Result<F::Output, String>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match catch_unwind(AssertUnwindSafe(|| self.0.as_mut().poll(cx))) {
            Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(panic) => Poll::Ready(Err(why(panic.as_ref()))),
        }
    }
}

fn why(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

/// The refusal that stands in for a hook that failed. A commit check is named
/// as the original names it.
fn refusal(event: &Value, why: &str) -> String {
    let command = event
        .get("tool_input")
        .and_then(|i| i.get("command"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let label = if command.contains("git") && command.contains("commit") {
        "commit check"
    } else {
        "design check"
    };
    util::fill(texts::FAIL_CLOSED, &[label, why])
}

async fn guard_pre(event: &Value, work: impl Future<Output = (Value, Vec<Effect>)>) -> PreAnswer {
    match Caught(Box::pin(work)).await {
        Ok((output, effects)) => PreAnswer { output, effects },
        Err(why) => PreAnswer {
            output: design::deny_output(&refusal(event, &why)),
            effects: Vec::new(),
        },
    }
}

/// The `PreToolUse` hook.
pub async fn pre_tool_use(
    ctx: &mut DesignCtx,
    marks: &Marks,
    facts: &SessionFacts<'_>,
    input: &Value,
) -> PreAnswer {
    guard_pre(input, design::pre(ctx, marks, facts, input)).await
}

/// The four `PostToolUse` hooks in their order. At most one has an answer for
/// any one tool.
pub async fn post_tool_use(ctx: &mut DesignCtx, input: &Value) -> PreAnswer {
    let mut effects = Vec::new();
    let answer = catch_unwind(AssertUnwindSafe(|| {
        let tool = input
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let session = ctx.session_id.clone();
        let governed = if ctx.governor {
            let session = session.as_deref().unwrap_or("unscoped");
            governor::govern(&ctx.data_dir, session, &ctx.turn_id, input, &mut effects)
        } else {
            None
        };
        let verdict = advisor::read_verdict(ctx, input, &mut effects);
        let key = session.unwrap_or_else(|| ctx.turn_id.clone());
        let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
        let nested = ctx
            .nested
            .surface(&key, &ctx.session_cwd, tool, tool_input)
            .map(|text| {
                json!({"hookSpecificOutput": {"hookEventName": "PostToolUse",
                    "additionalContext": text}})
            });
        let response = input.get("tool_response").unwrap_or(&Value::Null);
        design::note_graph_result(ctx, tool, response);
        let answer = governed.or(verdict).or(nested);
        match reminders::after_call(ctx, input) {
            Some(text) => Some(with_context(answer, "PostToolUse", text)),
            None => answer,
        }
    }));
    let output = match answer {
        Ok(output) => output.unwrap_or_else(|| json!({})),
        Err(panic) => {
            let reason = refusal(input, &why(panic.as_ref()));
            json!({"decision": "block", "reason": reason})
        }
    };
    PreAnswer { output, effects }
}

/// A graph answer the engine gave the model itself: the files it names count
/// as places the graph pointed to.
pub fn note_graph_answer(ctx: &mut DesignCtx, tool: &str, answer: &serde_json::Value) {
    design::note_graph_result(ctx, tool, answer);
}

/// An answer with a further text for the model.
fn with_context(answer: Option<Value>, event: &str, text: String) -> Value {
    let mut out = answer.unwrap_or_else(|| json!({}));
    let inner = &mut out["hookSpecificOutput"];
    let text = match inner["additionalContext"].as_str() {
        Some(before) if !before.is_empty() => format!("{before}\n\n{text}"),
        _ => text,
    };
    inner["hookEventName"] = event.into();
    inner["additionalContext"] = text.into();
    out
}

/// The `PostToolUseFailure` hook.
pub fn tool_failed(ctx: &mut DesignCtx, input: &Value) -> Value {
    // A failure here only loses one retry hint and one reminder.
    let said = catch_unwind(AssertUnwindSafe(|| {
        design::failed(ctx, input);
        reminders::after_failure(ctx, input)
    }));
    match said {
        Ok(Some(text)) => with_context(None, "PostToolUseFailure", text),
        _ => json!({}),
    }
}

/// The `Stop` hook. A panic blocks the close once.
pub fn turn_close(ctx: &mut DesignCtx, facts: &CloseFacts) -> PreAnswer {
    let mut effects = Vec::new();
    let output = catch_unwind(AssertUnwindSafe(|| {
        turn_close::stop(ctx, facts, &mut effects)
    }))
    .unwrap_or_else(|panic| {
        if facts.stop_hook_active {
            return json!({});
        }
        let why = why(panic.as_ref());
        let reason = util::fill(texts::FAIL_CLOSED, &["turn-close check", &why]);
        json!({"decision": "block", "reason": reason})
    });
    ctx.close_refused = output["decision"] == "block";
    PreAnswer { output, effects }
}

/// What a commit would seal, as the ship review reads it; `None` when git
/// cannot say.
pub async fn collect_commit_diff(
    marks: &Marks,
    cwd: &str,
    commit: &CommitCommand,
) -> Option<ShipDiff> {
    let reads = commit::Reads::plain(&marks.git);
    commit::collect_commit_diff(reads, cwd, commit)
        .await
        .unwrap_or(None)
}

/// What a call that has run changes for the review rules: a review that
/// succeeded counts, and commits a shell call made are judged by what is in
/// them. For the event after a call, also a failed one.
pub async fn after_call(ctx: &mut DesignCtx, marks: &Marks, event: &Value) -> Vec<Effect> {
    Caught(Box::pin(reviewed::after_call(ctx, marks, event)))
        .await
        .unwrap_or_default()
}

/// The reviews that the work of `tip` beside `target` needs and did not get.
/// `reviewed` is the session's record of them. Nothing when git cannot say.
pub async fn missing_reviews(
    dir: &str,
    target: &str,
    tip: &str,
    reviewed: &Value,
) -> Option<Vec<String>> {
    reviewed::missing(dir, target, tip, reviewed).await
}

/// Counts a call the runner made itself, as an allowed tool call.
pub async fn record_allowed_tool(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tool: &str,
    input: &Value,
) -> Vec<Effect> {
    design::record_outside(ctx, marks, tool, input).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn broken() -> (Value, Vec<Effect>) {
        panic!("boom")
    }

    #[tokio::test]
    async fn a_panic_is_a_refusal() {
        let event = json!({"tool_name": "Bash", "tool_input": {"command": "git commit -m x"}});
        let answer = guard_pre(&event, broken()).await;
        assert_eq!(
            answer.output["hookSpecificOutput"]["permissionDecision"],
            "deny"
        );
        let reason = answer.output["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap_or_default();
        assert!(
            reason.starts_with("MARVIN's commit check failed (boom)"),
            "{reason}"
        );
    }
}
