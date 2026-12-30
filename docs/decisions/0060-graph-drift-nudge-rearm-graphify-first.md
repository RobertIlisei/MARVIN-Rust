# ADR-0060 — Ask the graph first, and be reminded when a turn drifts away from it

**Status:** Accepted, rule 2 partly replaced by [ADR-0159](./0159-a-text-search-beside-the-graph-and-fewer-graph-tools.md) (proposed) · **Date:** 2026-07-25

## Context

The graph answers "where is it and what touches it" with a few lines. Finding the same by reading files costs many times as much, and everything that was read stays in the context. A rule in the prompt is followed at the start of a turn and forgotten later: one question to the graph, then dozens of files.

Not every read is drift. When MARVIN changes a file that it has already found, reading it is right. The graph helps to find code, not to write it.

## Decision

1. **Graph first.** In a project with a code graph, the first look at the source in a turn is refused until the graph was asked: `Read` of a source file, `Grep`, `Glob`, and a shell command that reads or searches source ([ADR-0098](./0098-the-rail-must-outlive-the-tool-surface.md), [ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md) part A). It refuses every time until then ([ADR-0158](./0158-the-working-rules-are-the-users.md), rule 5). When the user lets it give way, the call passes after two refusals in a turn and `graph.first.bypass` is recorded. A wakeup turn of a session that has already asked the graph is not refused (ADR-0124, rule 6).
2. **The engine asks first itself.** Before a turn it searches the graph for the words of the message and adds up to 8 hits to the turn's reminder. A search that found something counts as asking the graph. It is left out for a message that begins with `/` or `[`, a message with fewer than two useful words, a project without a graph, and a graph that is too large to read in the engine. It has 5 seconds.
3. **Drift is counted in new files.** Each source file and each search that was not yet seen in this turn counts one. Reading the same file again, or repeating a search, counts nothing.
4. **Work on a file is not drift.** When a file that was counted is then changed, its count is given back, once. A search is not given back.
5. **After 7 the model is reminded.** The next look at the source runs, and a short text about the graph is added to it. There is one reminder until the graph is asked again.
6. **After 25 the next look is refused.** That rule and how the count starts again are in [ADR-0083](./0083-graph-drift-rail-rearms-and-escalates.md).
7. **It is measured.** Each turn writes `graph.turn.summary` with the graph calls, the counted and the returned reads and their ratio. A reminder writes `graph.drift.nudge`, a refusal `designhook.deny`.
8. **The user can change it.** Rule 1 is the row `builtin:graphify-first` in the Practice pane ([ADR-0105](./0105-practice-loop.md)). `MARVIN_DESIGN_HOOKS` in the engine's environment switches all such checks: `off`, `measure` (records and never refuses), or on.

## Consequences

- Because of rule 2 the refusal of rule 1 is rare for a user's message. It mostly meets messages that give no search words.
- A project without a graph has none of these rules.
- The graph is looked for in the project folder, not in the tab's worktree.
- The reminder can be ignored. There is no way to know for sure that a read should have been a question to the graph.
- One question to the graph satisfies rule 1, also a useless one.

## Where it is enforced

- `rust/hooks/src/design.rs`: `check_graphify_first`, `check_graph_drift`, `turn_summary`. `rust/hooks/src/state.rs`: the switch.
- `rust/runner/src/orient.rs`, `rust/runner/src/run.rs` (`orientation`) and `rust/graph/src/lib.rs` (`preorient`): the engine's own search.
- `rust/practice/src/lib.rs`: the row.
- Tests: `rust/hooks/tests/design.rs` (`the_drift_advisory`, `a_read_that_becomes_an_edit_is_refunded`, `searches_charge_once_per_pattern_and_drift_far_is_refused`), `the_graph_orientation` in `rust/runner/tests/originals.rs`.

## Alternatives not taken

- Count every read: it would complain while MARVIN is writing code, which is when reading is right.
- Refuse at 7: it would block real work, and the user would switch the checks off.
- Only a reminder, never a refusal: the refusal is the part that changes what happens.
