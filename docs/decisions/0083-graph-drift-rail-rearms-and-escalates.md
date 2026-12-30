# ADR-0083 — The graph reminder starts again after each question, and becomes a refusal when ignored

**Status:** Accepted · **Date:** 2026-08-30

## Context

A turn can have hundreds of calls. A fixed number of reminders per turn is used up in the first minute, and the rest of the turn is without a rule. And a reminder that has no consequence is easy to pass by.

## Decision

1. **Every question to the graph starts the count again.** The new files counted, the files that can be given back ([ADR-0060](./0060-graph-drift-nudge-rearm-graphify-first.md), rule 4), the reminder and the refusal all go back to the beginning.
2. **After 25 new files or searches without a question to the graph, the next look at the source is refused.** The refusal names the graph tool to use.
3. **It is narrow, so it cannot block the work:**
   - only looking is refused: `Read`, `Grep`, `Glob` and a shell command that reads or searches source. `Edit`, `Write` and `NotebookEdit` never are;
   - only something new counts, so changing and reading the same files goes on;
   - one question to the graph lifts it. It refuses every time until then; the user can let it refuse only once ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5).
4. **The user can change it:** the row `builtin:graph-drift-deny` in the Practice pane. With `MARVIN_DESIGN_HOOKS=measure` the refusal is only recorded.

## Consequences

- A long turn keeps its rule to the end.
- A model that repeats the refused call does not get through.
- The limit of 25 is far above the reminder at 7, so only a turn that was told and went on reaches it.

## Where it is enforced

- `rust/hooks/src/design.rs`: `check_graph_drift`, `check_graph_drift_deny`. Tests: `searches_charge_once_per_pattern_and_drift_far_is_refused` in `rust/hooks/tests/design.rs`.
- `rust/practice/src/lib.rs`: the row.

## Alternatives not taken

- Refuse soon after the reminder: normal work opens more than ten files.
- A higher number of reminders per turn: it only moves the moment at which the rule ends.
