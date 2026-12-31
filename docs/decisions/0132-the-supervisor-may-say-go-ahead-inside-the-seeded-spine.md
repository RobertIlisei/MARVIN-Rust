# ADR-0132 — A plan the user already gave needs no go-ahead

**Status:** Accepted; the supervisor's `continue_plan` verb is not built · **Date:** 2026-11-11

## Context

A user opens a tab with a brief that lists its steps. The tab restates the steps and ends with "Shall I go ahead with step 1?". Nothing is open to decide: the brief is the plan. The tab stands still until somebody says yes. A supervisor cannot simply say it, because approving a plan is the user's act, and in words the two look the same.

## Decision

Continuing a plan the user wrote is not an approval. Approving a new or wider plan is scope, and stays the user's ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §4 item 6). What tells them apart is the seeded spine: the steps the engine took from the user's own message ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)).

1. **The rule `builtin:go-ahead`** looks at the end of a turn. It applies when all of these hold: the tab is in Agent mode; its plan was seeded from the user's message and has open steps; the turn did not use the question tool; the last paragraph is one go-ahead question and offers no alternative; and the turn's task list, if there was one, holds only steps that join the seeded plan by their number.
2. **What it does.** It holds the close once per turn, names the open step and says that the brief is the plan. The model goes on in the same turn.
3. **It is built as a stop.** It acts only when the brief already holds the plan, so there is nothing to ask. It has no reminder, because the turn is over when one could be given. The user can switch it off per project in the Practice pane.
4. **It works without a supervisor** and gives nobody new authority.
5. **Everything else stays a question:** a plan the tab wrote itself, a step that does not join, Plan mode, a question with a choice in it.

**Not built: `continue_plan`.** A supervisor verb with a fixed text and a category of its own, for the same case. Until it exists, a supervisor answers such a question like any other: with a strong ground, at `answer-questions`, and never when the question asks to approve a plan. Approving a plan by the supervisor exists only under a mandate of the user's ([ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md)).

## Consequences

- A brief without a list of steps gets no such help.
- The rule knows a few English phrasings and misses others.

## Where it is enforced

- `rust/hooks/src/turn_close.rs`: `decide_go_ahead_close`, `ends_on_go_ahead_question`, `todos_fail_join`; `rust/hooks/tests/close.rs` (`a_go_ahead_question_over_a_seeded_plan`, `the_go_ahead_rule_stops_once_a_turn`).
- `rust/hooks/src/texts.rs` (`GO_AHEAD`), `rust/practice/src/texts.rs` (`SEED_GO_AHEAD`).

## Alternatives not taken

- **Letting the supervisor judge whether a plan is within the brief.** A model would decide scope.
- **More words in the prompt.** The prompt says it already ([ADR-0067](./0067-gate-on-scope-not-turn-boundaries.md)); tabs still ask.
