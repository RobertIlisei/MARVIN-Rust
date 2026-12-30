# ADR-0080 — Scouts run in the background, and a turn does not end while they work

**Status:** Accepted · **Date:** 2026-08-29

## Context

If the main session waits for each scout, the one kind of parallel work that MARVIN allows runs one after the other. In the background, the main session goes on. But then the main model can finish its answer while a scout still runs. The `claude` program reports a result at that moment, and later gives the scout's report to the model, which works again and reports a second result. If MARVIN treats the first result as the end, it kills the scout, or the work that follows its report.

## Decision

1. **Background:** `scout`, `graph-extractor` and `implementer`. **Foreground:** `advisor`, because its answer decides the next step ([ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md)). MARVIN sets this in each definition and does not rely on Claude Code's default.
2. **Claude Code's read-only agents `Explore` and `Plan` start without asking.** The general `claude` type, which has every tool, asks.
3. **The main session goes on** with everything that does not need the answer. It does not poll or sleep. If the next step needs the answer, it says so and ends its message; the report wakes the model again. Independent scouts go out in one message.
4. **A result ends the turn only when nothing is running and nothing is owed.**
   - The `claude` program sends the whole set of live background tasks each time it changes, and each report replaces the last. While a task is live, a result does not end the turn.
   - When a task has settled, or a user message was taken in during the turn, the model is still owed a prompt. The turn stays open for 2 seconds after the result. If nothing follows, it closes.
   - A result that comes before the model has said anything and only reports a finished task is not the end. MARVIN waits up to 60 seconds for the real prompt.
5. **Every limit measures silence, not time.** Each event starts it again.
   - A task is live and nothing arrives: 15 minutes (`MARVIN_BACKGROUND_DRAIN_MAX_MS`).
   - The turn is closed and the program does not exit: 5 seconds (`MARVIN_RESULT_WATCHDOG_MS`).
   - The model started to work again after the close: 5 minutes.
   - A limit that is found more than a second late, as after the Mac slept, waits once more.
6. **Work that is cut is reported as cut.** If the model was prompted again after the close and did not finish, called a tool then, or a silent subagent was ended, the turn is recorded as `interrupted`, not as completed. A silent background shell that is ended leaves the turn completed. An interrupted turn is continued under the rules of [ADR-0067](./0067-gate-on-scope-not-turn-boundaries.md); one that the user stopped is not.
7. **The app shows subagents.** The status bar counts the session's dispatches by type, and how many run now.

## Consequences

- A scout does not block the turn.
- One turn can have more than one result.
- A turn in which a task settled may end 2 seconds later than its last text.
- A subagent that hangs without a sign of life holds the turn for up to 15 minutes.
- The read-only rule is the same in the background; the gate looks at the agent id.

## Where it is enforced

- `rust/runner/src/agents.json`: `background`. `rust/policy/src/policy.rs`: `SANCTIONED_SUBAGENT_TYPES`.
- `rust/turns/src/background.rs`: `Ledger`, `Bound`. `rust/turns/src/turn_end.rs`: `TurnEnd`, `Limits`. `rust/runner/src/run.rs`: the event loop. Tests: `rust/turns/tests/turn_end.rs`.
- `rust/context/src/texts.rs`: `CORE_BEHAVIOR` ("Subagents"), part of rule 3.
- `macos/MARVINLogic/SubagentLedger.swift` and `macos/MARVIN/AppStatusBar.swift`: rule 7.

## Alternatives not taken

- **Always wait 2 seconds after a result:** every turn would pay for it.
- **Start the 5-second limit when the last task settles:** the model's next message can take longer than that.
- **A background advisor:** its answer is needed for the next decision.
- **Pair each start with its end to know what runs:** one missed event would leave a task "running" for ever.
