# ADR-0046 — A plan is a lasting object, not the latest task list

**Status:** Accepted · **Date:** 2026-06-22

## Context

Claude Code tracks work with `TodoWrite`, and each call replaces the whole list. If the app shows that list as "the plan", a short list written in the middle of the work replaces the plan that the user approved, and finishing the short list reads as "plan complete".

So the plan is an object of its own. Task lists update it and never replace it. This record says what a plan is. The other parts have their own records: how a list row finds its step ([ADR-0049](./0049-plan-step-join-key-and-rollup.md)), what a dropped row means ([ADR-0106](./0106-plan-snapshot-semantics-superseded-subtasks.md)), what counts as a step ([ADR-0068](./0068-plan-dedupe-provenance-and-negative-claims.md)), where the plan is stored ([ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md)) and who writes it ([ADR-0116](./0116-the-spine-has-two-writers.md)).

## Decision

1. **A plan has steps, and a step can have sub-tasks.** A plan has an id, a title, its Markdown text, the path of its file and its steps. A step has a text, a status (`pending`, `in_progress` or `completed`) and the sub-tasks found while working on it. The step's id is its text in lower case without punctuation.
2. **The id comes from the title.** The title is what follows `# Plan —`. The id is the title in lower case, with hyphens, at most 60 characters.
3. **A session has a list of plans, and one is active.** A plan with a new title is added and becomes active; the others stay and can be picked in the strip or in the Plans panel.
4. **A plan with the same title is a revision.** Its text is replaced and its steps are read again. A step whose text did not change keeps its status and its sub-tasks.
5. **A plan that exists only as a file keeps its ticks.** When the session does not know the title but the project has the file, the steps ticked there start as completed. Only "completed" is read back, never "in progress".
6. **A task list is merged into the active plan.** A row that belongs to a step updates that step. A row that belongs to none becomes a sub-task of the step in progress, or else of the last open step, or else of a step called "Additional work" at the end. Nothing in a list can delete a step.
7. **A plan is complete when all its steps are complete.** Only steps count. A step with sub-tasks follows them (ADR-0049).
8. **A finished plan makes room.** When the user types a new message after the last step is done, the plan leaves the session's list. The controls Continue and Approve do not do that. Dismissing a plan removes it from the list too. The file stays in both cases.
9. **Without a plan, the list is just a list.** With no active plan the strip shows the latest `TodoWrite` as it is.

## Consequences

- The strip, the saved file and the text that MARVIN reads ([ADR-0051](./0051-plan-in-context-injection.md)) all come from one object.
- Two different plans with the same title are taken for one plan and its revision.
- A step whose text changes in a revision starts again as `pending`.
- The removal of a finished plan (rule 8) is not saved at that moment. If the chat is opened again before another plan changes, the finished plan is back in the list.

## Where it is enforced

- `macos/MARVINLogic/PlanModel.swift`: `Plan`, `PlanStep`, `PlanFile.slug`, `PlanFile.completedStepIds`, `PlanProgress.reconcile`.
- `macos/MARVIN/ChatPreviewView.swift`: `ingestPlan`, `applyTodoWrite`, `selectPlan`, `dismissPlan`, `trackedItems`.
- `macos/MARVIN/TodoListView.swift`, `macos/MARVIN/PlansPanel.swift`, `macos/MARVINLogic/PlanBrowse.swift`: what the user sees.
- Tests: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Treat the latest task list as the plan:** the first short list deletes the plan.
- **One plan per session:** a second plan would remove the first one with its progress.
