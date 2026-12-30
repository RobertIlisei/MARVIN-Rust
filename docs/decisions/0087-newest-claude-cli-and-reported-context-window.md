# ADR-0087 — The context window is what the model reported

**Status:** Accepted · **Date:** 2026-08-30

## Context

The status bar and its panel show how full the context is. The number of tokens is known; the size of the window is not in the model's id. A guess that is too small tells the user to throw away a session that is fine.

A similar mistake is possible with the `claude` program: the health check can name one program while the turns run another.

## Decision

1. **The size that the model reported wins.** Each result names a `contextWindow` for every model that took part; the largest counts. It belongs to the session, is cleared when another one opens, and comes back when a transcript is replayed.
2. **Before the first result the size is an estimate:** the figure of `/api/context`, then what the id says by a small table: 1,000,000 with `[1m]` or `-1m` in it, for Fable, and for Opus from 4.7, Sonnet from 5 and Haiku from 5.5; otherwise 200,000.
3. **The figure of `/api/context`** is what the provider's list says about the model (`max_input_tokens`, or `context_length` with OpenRouter), then the same table. An older Claude model without `[1m]` counts at most 200,000, also when the list says more, because the `claude` program runs it at that size.
4. **The colours change at 20 %, 40 % and 70 %** of the window. What the user should do at each level is in [ADR-0022](./0022-context-pressure-observability-and-session-hygiene.md).
5. **The health check names the program that the turns run.** In the app this is the bundled one ([ADR-0073](./0073-claude-program-contract.md)).
6. **Only an engine without a bundled program looks for an installed one.** `MARVIN_CLAUDE_BIN` wins. Otherwise it asks each `claude` in the known folders and on the `PATH` for its version, at most 5 seconds each, and takes the newest, compared number by number. One that does not answer never beats one that does.

## Consequences

- The display can be wrong only until the first turn of a session has ended.
- Two models in one turn with different windows show the larger one.
- The chip in the status bar and its panel divide by the same figure. The chip asks `/api/context` and hands the answer to the panel.

## Where it is enforced

- `macos/MARVINLogic/ContextUsage.swift`: `resolveWindow`, `reportedContextWindow`, `band`. `macos/MARVIN/ContextDetailPopover.swift`, `macos/MARVIN/AppStatusBar.swift`: `contextSegment`. Tests: `macos/MARVINTests/main.swift`.
- `rust/base/src/models.rs`: the table; `macos/MARVINLogic/ModelFacts.swift`: the same table in the app. `rust/settings/src/models.rs`: `context_window_for`; tests in `rust/settings/tests/models.rs`.
- `rust/app/src/health.rs`: `claude_binary`.

## Alternatives not taken

- **A table of window sizes as the only source:** wrong with every new model, and nobody would notice. The table here is for the time before the list has arrived.
- **Take the first `claude` on the `PATH`:** the order of folders says nothing about the version.
