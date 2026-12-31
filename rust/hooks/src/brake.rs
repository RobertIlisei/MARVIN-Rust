//! A rule that stops every time (ADR-0158): what lifts it, and what is said
//! when nothing can, so that the call goes by.

use serde_json::{Value, json};

use crate::state::{DesignCtx, Effect, Mode};

/// What a turn's own program has loaded, as far as a way out of a rule needs
/// it. What is not known counts as there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loaded {
    pub graph: bool,
    pub advisor: bool,
    pub task_list: bool,
    pub skills: bool,
}

impl Default for Loaded {
    fn default() -> Loaded {
        Loaded {
            graph: true,
            advisor: true,
            task_list: true,
            skills: true,
        }
    }
}

impl Loaded {
    /// From the program's first message, `system/init`: the names in `tools`,
    /// and `mcp_servers` with a `name` and a `status` each. It names the
    /// subagent tool `Task` there and `Agent` in a call. Its `agents` say
    /// nothing here: whether they hold those a turn brings is not documented.
    pub fn read(init: &Value) -> Loaded {
        let tools: Option<Vec<&str>> = init["tools"]
            .as_array()
            .filter(|t| !t.is_empty())
            .map(|t| t.iter().filter_map(Value::as_str).collect());
        let has =
            |any: &dyn Fn(&str) -> bool| tools.as_ref().is_none_or(|t| t.iter().any(|t| any(t)));
        let servers = init["mcp_servers"].as_array().into_iter().flatten();
        let status = servers
            .filter(|s| s["name"] == "marvin-graph")
            .find_map(|s| s["status"].as_str());
        Loaded {
            graph: match status {
                Some("connected") => true,
                Some("failed" | "needs-auth" | "disabled") => false,
                // Still connecting, or not said: a call needs the tools.
                _ => has(&marvin_practice::asks_the_graph),
            },
            advisor: has(&|t| t == "Agent" || t == "Task"),
            task_list: has(&|t| t == "TodoWrite"),
            skills: has(&|t| t == "Skill"),
        }
    }
}

/// Without a graph a rule about it has nothing to say, unless it stops every
/// time: then it says that it cannot be met.
pub(crate) fn silent_without_graph(ctx: &DesignCtx, always: bool) -> bool {
    !ctx.has_graph && !(always && ctx.mode == Mode::Enforce)
}

/// Why no graph call can be made in this turn.
pub(crate) fn no_graph(ctx: &DesignCtx) -> Option<&'static str> {
    if !ctx.has_graph {
        Some("This project has no code graph, so this rule cannot be met here.")
    } else if !ctx.loaded.graph {
        Some(
            "The code graph did not start in this turn, so this rule cannot be met. Say so in \
             your answer.",
        )
    } else {
        None
    }
}

pub(crate) const NO_ADVISOR: &str = "This turn has no advisor to consult, so this rule cannot \
    be met. Say in your answer that nobody was consulted.";

pub(crate) const NO_TASK_LIST: &str = "This turn has no `TodoWrite`, so the plan cannot be \
    updated. Say in your answer which steps are done.";

pub(crate) const NO_SKILLS: &str = "This turn has no `Skill` tool, so no skill can run. Say so in \
    your answer.";

/// Of skills that are not installed.
pub(crate) fn not_installed(skills: &[String]) -> String {
    let list: Vec<String> = skills.iter().map(|s| format!("`{s}`")).collect();
    format!(
        "Not installed, so it cannot run: {}. Say so in your answer; the user can add it in the \
         Skills pane.",
        list.join(", ")
    )
}

/// A call goes by because its rule cannot be met. Counted and said once in a
/// turn.
pub(crate) fn let_go(ctx: &mut DesignCtx, id: &str, why: &str, effects: &mut Vec<Effect>) {
    if ctx.mode != Mode::Enforce || !ctx.let_go.insert(id.to_string()) {
        return;
    }
    effects.push(Effect::RuleFired {
        id: id.into(),
        bypass: true,
    });
    effects.push(Effect::Telemetry(
        json!({"kind": "rule.cannot.be.met", "turnId": ctx.turn_id, "ruleId": id, "why": why}),
    ));
    ctx.notes.push(format!("[{id}, let through] {why}"));
}

pub(crate) const CLOSE_LIFTS: &str = "Marking each open step completed or superseded with \
    `TodoWrite` lifts it, and so does saying what is still open instead of the scope-met line.";

/// What lifts a rule, for the text of its refusal.
pub(crate) fn lifts(id: &str) -> &'static str {
    match id {
        "builtin:graphify-first" | "builtin:graph-drift-deny" => {
            "One `mcp__marvin-graph__` call lifts it."
        }
        "builtin:ship-impact" => "One `graph_change_impact` call lifts it.",
        "builtin:ship-review" => {
            "Running `pr-review` lifts it, on a sensitive path together with `security-audit`."
        }
        "builtin:advisor-on-adr" => "One advisor consult in the foreground lifts it.",
        "builtin:plan-spine" => "A `TodoWrite` that updates the plan lifts it.",
        "builtin:skills-named" => {
            "Running the named skills lifts it, and so does saying what is still open instead of \
             the scope-met line."
        }
        "builtin:skills-first" => "Running the named skills lifts it.",
        _ => "",
    }
}

pub(crate) const EVERY_TIME: &str = "This rule stops every time: trying again does not lift it.";

/// The end of a refusal that stops every time.
pub(crate) fn every_time(lifts: &str) -> String {
    format!("\n\n{EVERY_TIME} {lifts} If that is not possible, stop and tell the user.")
}
