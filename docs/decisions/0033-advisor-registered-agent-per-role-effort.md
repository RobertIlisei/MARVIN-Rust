# ADR-0033 — The advisor is a registered agent with its own model and effort

**Status:** Accepted · **Date:** 2026-06-07

## Context

The user chooses how much the executor (the model that runs the tab) thinks, and wants to choose it for the advisor separately: a cheap executor with a deep second opinion, or the reverse. The subagent tool has no field for effort, and a sentence like "think hard" in the prompt does not change it. Only an agent definition can carry an effort.

## Decision

1. **MARVIN registers an `advisor` agent on every turn.** The definition carries the prompt, the tools, the model and the effort. The dispatch names the type and nothing else ([ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md)).
2. **Model:** the user's advisor model. With no choice it is the newest Opus of the active provider's list, and if there is none, the engine's default model.
3. **Effort:** the ladder `low`, `medium`, `high`, `xhigh`, `max`. With no choice the advisor follows the executor's effort. Which levels a model has comes from the provider's list. Without it, Fable, Opus from 4.7, Sonnet from 5 and Haiku from 5.5 have all five, Opus and Sonnet 4.6 all but `xhigh`, and every other model the first three. A level that the model does not have becomes the next lower one.
4. **Read-only.** It refuses `Edit`, `Write`, `Bash`, `NotebookEdit` and `WebFetch`, has the same tool list as a scout ([ADR-0014](./0014-scout-subagents-read-only.md)), and falls under the subagent rule of the gate ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).
5. **Limits:** 20 turns, in the foreground.
6. **The choice follows the work.** `advisorModel` and `advisorThinkingMode` go with the chat request, are written to the `turn.started` record, and are kept in wakeups and background jobs, so a turn that MARVIN starts later has the same advisor. They are part of the tab's posture ([ADR-0108](./0108-per-session-posture.md)).
7. **A weaker advisor gives a warning, not a refusal.** The Models dialog warns when the advisor's tier (Haiku, Sonnet, Opus, Fable) is below the executor's. When either model has no such tier, it compares prices and warns when the advisor's output price is under half of the executor's. Cost, speed or a different view are good reasons for a cheaper advisor, so the user can always apply the choice.

## Consequences

- The user controls the cost of each side.
- A consult on a small model is possible, and such a model may not follow the answer format; the verdict reader has a fallback ([ADR-0095](./0095-advisor-verdict-is-read-and-caveats-persist.md)).
- `general-purpose` with a description that starts with `advisor:` still counts as a consult, but runs without this model, effort, tool list and turn limit.

## Where it is enforced

- `rust/runner/src/agents.json`: the `advisor` entry. `rust/runner/src/options.rs`: `agents`. `rust/runner/src/run.rs`: the default model and `advisor_effort_for`.
- `rust/turns/src/effort.rs`: `resolve`. `rust/turns/src/orch.rs`, `rust/followups/src/wakeups.rs`, `rust/followups/src/jobs.rs`: rule 6.
- `macos/MARVIN/ChatModeToolbar.swift`: the advisor effort menu ("Follow Executor"). `macos/MARVIN/NativePrefs.swift`: `setAdvisorThinkingMode`.
- `macos/MARVINLogic/AdvisorTierFloor.swift`: `warning`, shown by `macos/MARVIN/TopBarPopovers.swift`.

## Alternatives not taken

- **Effort as a sentence in the prompt:** it does not change how much the model thinks.
