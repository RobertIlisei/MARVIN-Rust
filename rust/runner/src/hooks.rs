//! The hooks of a turn, in the order the program is given them. A hook that
//! fails is ignored by the program, so every error and panic here becomes an
//! explicit deny.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use futures_util::FutureExt;
use marvin_claude::{HookCallback, HookMatcher, agent_of, hook};
use marvin_policy::supervisor_boundary::supervisor_boundary_denial;
use marvin_turns::telemetry;
use serde_json::{Value, json};

use crate::gate::{Gate, fault};
use crate::parts::TurnRules;

fn denial(reason: &str) -> Value {
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
}

/// A hook that errs or panics refuses the call.
pub fn fail_closed(check: &'static str, inner: HookCallback) -> HookCallback {
    hook(move |input, tool_use| {
        // Called now and not inside the future: the inner hook takes its place
        // in line as the request is read.
        let made = std::panic::catch_unwind(AssertUnwindSafe(|| inner(input, tool_use)));
        async move {
            let ran = match made {
                Ok(work) => AssertUnwindSafe(work).catch_unwind().await,
                Err(panic) => Err(panic),
            };
            let why = match ran {
                Ok(Ok(output)) => return Ok(output),
                Ok(Err(why)) => why,
                Err(_) => "it panicked".to_string(),
            };
            telemetry::warn(&format!(
                "[marvin] {check} failed; refusing the call: {why}"
            ));
            Ok(denial(&fault(check, &why)))
        }
    })
}

/// ADR-0127: MARVIN's own routes and data are refused whatever the gate would
/// say.
fn side_door(gate: Arc<Gate>) -> HookCallback {
    hook(move |input, _| {
        let gate = gate.clone();
        async move {
            if input["hook_event_name"] != "PreToolUse" {
                return Ok(json!({}));
            }
            let name = input["tool_name"].as_str().unwrap_or_default();
            // Where the shell stands now, also after a `cd` in a call before.
            let here = input["cwd"].as_str().filter(|dir| dir.starts_with('/'));
            let env = gate.policy_in(here.unwrap_or(&gate.facts.cwd));
            let hit = supervisor_boundary_denial(&env, name, &input["tool_input"]);
            Ok(hit.map_or_else(|| json!({}), |hit| denial(&hit.reason)))
        }
    })
}

/// ADR-0118 addendum: `ask` to every call, so no allow rule takes a call past
/// the gate. It records who makes the call, which an in-process tool is not
/// told. It cannot fail.
fn ask(gate: Arc<Gate>) -> HookCallback {
    hook(move |input, tool_use| {
        let gate = gate.clone();
        async move {
            let id = input["tool_use_id"].as_str().map(str::to_string);
            if let Some(id) = id.or(tool_use) {
                gate.note_caller(&id, agent_of(input.get("agent_id")).as_deref());
            }
            Ok(json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "ask",
            }}))
        }
    })
}

/// RUST-010: a call that ran without passing the gate is a fault. It is logged
/// and the turn is stopped.
pub fn ran_ungated(gate: &Gate, tool: &str, id: &str) -> String {
    telemetry::log(json!({
        "kind": "gate.bypassed",
        "turnId": gate.turn.turn,
        "tool": tool,
        "toolUseId": id,
    }));
    let why = format!(
        "{tool} ran without passing MARVIN's gate; the turn is stopped. A hook outside MARVIN \
         may have allowed it: look in your Claude Code settings and skills."
    );
    let why = gate.bypass(why).to_string();
    gate.turn.abort();
    why
}

fn passed(gate: Arc<Gate>, then: Option<HookCallback>) -> HookCallback {
    hook(move |input, tool_use| {
        let id = input["tool_use_id"].as_str().map(str::to_string);
        let id = id.or(tool_use).unwrap_or_default();
        let passed = gate.passed(&id);
        let then = then.as_ref().filter(|_| passed);
        let then = then.map(|then| then(input.clone(), Some(id.clone())));
        let gate = gate.clone();
        async move {
            if passed {
                return match then {
                    Some(then) => then.await,
                    None => Ok(json!({})),
                };
            }
            let tool = input["tool_name"].as_str().unwrap_or_default();
            let why = ran_ungated(&gate, tool, &id);
            Ok(json!({"continue": false, "stopReason": why}))
        }
    })
}

fn matcher(event: &str, hooks: Vec<HookCallback>) -> (String, Vec<HookMatcher>) {
    (
        event.into(),
        vec![HookMatcher {
            matcher: None,
            hooks,
            timeout: None,
            // The program runs the call after a failed hook unless told not to.
            block_on_failure: event == "PreToolUse",
        }],
    )
}

/// PreToolUse: side door, design rules, then `ask`.
pub fn of_turn(gate: &Arc<Gate>, rules: &Arc<dyn TurnRules>) -> Vec<(String, Vec<HookMatcher>)> {
    let pre = vec![
        fail_closed("control-route check", side_door(gate.clone())),
        fail_closed("design check", rules.design()),
        ask(gate.clone()),
    ];
    // The check runs ahead of the first of the rules' own hooks, so the program
    // is given as many as the original gives it: its request ids count them.
    let guarded = |mut hooks: Vec<HookCallback>| {
        let first = (!hooks.is_empty()).then(|| hooks.remove(0));
        hooks.insert(0, passed(gate.clone(), first));
        hooks
    };
    let after = guarded(rules.after_tool());
    let failure = guarded(rules.after_failure());
    let mut out = vec![
        matcher("PreToolUse", pre),
        matcher("PostToolUse", after),
        matcher("PostToolUseFailure", failure),
    ];
    let stop = rules.stop();
    if !stop.is_empty() {
        out.push(matcher("Stop", stop));
    }
    out
}
