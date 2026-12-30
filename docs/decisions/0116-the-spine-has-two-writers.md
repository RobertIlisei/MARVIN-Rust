# ADR-0116 — The app and the engine both move the plan forward

**Status:** Accepted · **Date:** 2026-09-11

## Context

The app merges task lists into the plan while it shows the session. Many turns run with nobody looking: a wakeup, the end of a job, a tab in the background. If only the app wrote the plan, the steps finished in those turns would stay open.

There is a second reason. The check at the close of the work ([ADR-0057](./0057-workflow-completion-guard.md)) must not ask only the list that MARVIN has just written, because that list is the claim to be checked.

## Decision

1. **The engine merges the last task list of each turn into the stored plan** when the turn ends, whether the app is open or not.
2. **The engine joins by number only.** It takes rows with `[N]` or `[N-M]` and sets the status of these steps in the active plan. It does not compare texts, ignores sub-tasks, does not work out a step from its sub-tasks and does not mark anything superseded. All of that is done by the app ([ADR-0049](./0049-plan-step-join-key-and-rollup.md), [ADR-0106](./0106-plan-snapshot-semantics-superseded-subtasks.md)).
3. **What it cannot join, it leaves alone.** Without a stored plan, without an active plan, without a tag, or with anything unexpected in the data, the stored plan does not change. A number that the plan does not have is skipped.
4. **It refuses a list with foreign numbers as a whole.** The list has at least 3 numbers, they are exactly 1 to K, and K is not the number of stored steps. The engine does not look at the texts here, so it refuses more than the app does ([ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md), rule 11).
5. **The time shows which source is newer.** With each list that it joined, the engine stores the time in `lastTodoAt`. When the app opens a chat, it takes the stored plan, and applies the last task list of the transcript on top only when that list is newer than `lastTodoAt`. Without a `lastTodoAt` the stored plan stands.
6. **The close is checked against both.** The stored plan and the list of the turn are read together. A step that is open in one of them is open.
7. **After a compaction MARVIN reads the plan first.** The prompt says: read the active plan before the next `TodoWrite`, and write the full list with every tag and the plan's own words. A list without tags closes nothing here.
8. **A step can also be ticked by an event,** in a plan that was seeded from a brief: a green test run or a merged branch that names exactly one step ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)). This does not change `lastTodoAt`.

## Consequences

- A plan moves on during the night, and the next look at the tab shows it.
- Sub-tasks written in a turn that nobody watched appear when the app has read that part of the transcript.
- The engine counts a stored "Additional work" step. A complete and honest list `[1]` to `[K]` for a plan that has this extra step is refused by the engine; the app accepts it when the chat is open. The refusal can cost one extra turn at the close.
- Both write the stored file as a whole. When they do so at the same moment, the later write wins.

## Where it is enforced

- `rust/notes/src/plans/spine.rs`: `apply_todos_to_spine`, `looks_rebased`, `REBASE_MIN_BATCH`. Tests: `rust/notes/tests/plan_spine.rs`.
- `rust/runner/src/design.rs`: `closed`. `rust/hooks/src/guard.rs`: `merge_open_items`; tests in `rust/hooks/tests/close.rs`.
- `macos/MARVINLogic/PlanSpineWatermark.swift`: `replayIsNewer`. `macos/MARVIN/ChatPreviewView.swift`: `hydrate`. Tests: `macos/MARVINTests/main.swift`.
- `rust/context/src/texts.rs`: "Plans and task lists", the prompt text.

## Alternatives not taken

- **All of the app's matching in the engine too:** two copies of rules that guess would drift apart.
- **Join a list without tags by its position:** a list of the same length can mean other steps.
- **Let the engine tick steps because the message says they are done:** the claim would check itself.
