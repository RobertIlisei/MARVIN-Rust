# ADR-0036 — Ask, Agent and Plan say what the assistant may do in a turn

**Status:** Accepted · **Date:** 2026-06-11

## Context

"How are edits confirmed" and "may the assistant edit at all" are two questions. The permission strategy answers the first. A user who wants an explanation, or a plan to read before any file changes, needs an answer to the second, and it must hold even when the model would rather start working.

## Decision

1. **Three modes, separate from the strategy.** Ask, Agent and Plan can each be combined with `gated`, `auto` or `full`. The default is Agent. The mode belongs to the tab ([ADR-0108](./0108-per-session-posture.md)).

| Mode | Changes | Ends with |
|---|---|---|
| Ask | none, read-only | an answer |
| Plan | none, read-only | a numbered plan |
| Agent | as the strategy allows | the work |

2. **Ask and Plan are read-only at the gate, by the same rule.** Every call that is not `auto` is refused, whatever the strategy: `Edit`, `Write`, `NotebookEdit`, every `Bash` command not proven to only read, web access, unknown MCP tools and the built-in tools that act outside. Reading, searching and the graph tools work. `Edit`, `Write` and `NotebookEdit` are also not offered to the model.
3. **In a read-only turn a subagent changes nothing either**, not even an implementer in its own worktree or a graph extraction. `worktree_create`, `worktree_merge`, `worktree_sweep` and `worktree_remove` are refused; a wakeup may be scheduled, and the command of a background job must pass the same read-only test.
4. **The program's own plan mode is not used.** The engine starts the `claude` program in the same way for every mode. The mode is told to the model in the reminder of each turn.
5. **A Plan turn stops after the plan.** The plan is the last message and starts with `# Plan — <title>`. The model is told not to call `ExitPlanMode` or `TodoWrite` and not to start the work.
6. **A Plan turn runs on the advisor's model** when one is chosen, and the execution runs on the executor's model.
7. **Approval is the user's.** The app shows "Approve & Execute" below the plan. It switches the tab to Agent and starts a separate turn. Approval holds for the whole plan, see [ADR-0067](./0067-gate-on-scope-not-turn-boundaries.md).
8. **The plan card.** The app finds the heading `# Plan` in a reply and shows that part as a card, also when an old transcript is opened. Text above the heading stays normal text, and a plan without the heading is shown as normal text.
9. **Two kinds of checklist above the input.** A task list is a bare `TodoWrite` list of an Agent turn; it is replaced as a whole and has no plan behind it. A plan's checklist is made of the plan's steps, has the plan's title and opens the plan file. The model of the plan and its steps is [ADR-0046](./0046-plan-as-durable-spine.md); the file under `.marvin/plans/` is [ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md).
10. **"Agent" is one assistant with full tools.** No mode starts a team of agents ([ADR-0001](./0001-single-assistant.md)).
11. **If an `ExitPlanMode` request still arrives,** its card is shown as a plan approval and not as a tool warning.

## Consequences

- A user can ask about code with the certainty that nothing changes.
- Planning and doing can use different models, and an approved plan cannot turn into a second round of planning.
- A read-only turn refuses more than file changes: tests, builds and web searches do not run in Ask or Plan.
- The refusal text of the gate says "Ask mode" and advises to switch to "Agent or Plan mode", also in a Plan turn, where that advice does not help.

## Where it is enforced

- `rust/runner/src/gate.rs`: `live`, `ladder`; `rust/policy/src/gate.rs`: `classify_tool_call` with `read_only`; `rust/policy/src/policy.rs`: `marvin_tool_refusal`.
- `rust/runner/src/options.rs`: the tools that are not offered; `rust/runner/src/prompt.rs`: `mode_reminder`.
- `rust/app/src/turn/chat.rs`: the model of a Plan turn.
- `macos/MARVIN/ChatModeToolbar.swift`: the picker; `macos/MARVIN/PlanCardView.swift`: the card; `macos/MARVIN/TodoListView.swift`: the two checklists; `macos/MARVIN/ChatPreviewView.swift`: `approvePlan`; `macos/MARVINLogic/PlanModel.swift`: `PlanParser`, `PlanFile`.

## Alternatives not taken

- Tie the strategy to the mode: it takes away careful confirms inside Agent.
- Ask mode by prompt only: a promise, not a limit.
- Plan and work in one turn: the model plans again, and both use one model.
