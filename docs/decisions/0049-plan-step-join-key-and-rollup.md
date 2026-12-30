# ADR-0049 — Each task row names its plan step by number

**Status:** Accepted · **Date:** 2026-06-23

## Context

The plan and the task list are written at different times and in different words. Comparing texts to find out which step a row belongs to fails as soon as MARVIN shortens a sentence, and then a finished step stays open or work lands under the wrong step. A number does not change when the words do.

## Decision

1. **The tag is the link.** While a plan is active, each `TodoWrite` row starts with a tag: `[N]` for step N, counted from 1 in the order of the plan, and `[N.M]` for sub-task M of that step. The full grammar is in [ADR-0106](./0106-plan-snapshot-semantics-superseded-subtasks.md). MARVIN is told this in the prompt and again when a plan is approved.
2. **`[N]` sets the status of step N.** The step keeps its own text.
3. **`[N.M]` belongs under step N, and the tag stays its key.** A later row with the same tag updates the same sub-task, whatever its words are.
4. **Texts are compared only for a row without a tag, or with a number the plan does not have.** The row updates a step with the same text, or a step whose text contains it or is contained in it, when both have at least 6 characters. Otherwise it becomes a sub-task ([ADR-0046](./0046-plan-as-durable-spine.md)).
5. **A step with sub-tasks is completed if and only if all of them are closed.** A step that MARVIN marks completed while one of its sub-tasks is still listed as open stays `in_progress`: the open sub-tasks are the work that is left. When all are closed and at least one is completed, the step becomes completed by itself. A sub-task is closed when it is completed or superseded (ADR-0106).
6. **A step with open sub-tasks is `in_progress` as soon as anything has started**, and `pending` before that. A step without sub-tasks has the status that its row gives it.
7. **Tags are not shown.** The strip and the plan file have the text without the tag.

## Consequences

- MARVIN can change the words of a row without losing the link.
- The number says nothing about which plan it means. A list numbered for something else would hit the wrong steps; [ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md) has the check for that.
- A row without a tag may be placed wrongly, and in a turn that nobody watches it closes nothing ([ADR-0116](./0116-the-spine-has-two-writers.md)).

## Where it is enforced

- `macos/MARVINLogic/PlanModel.swift`: `PlanTag`, `PlanProgress.reconcile`, `PlanProgress.mergeSubtasks`. Tests: `macos/MARVINTests/main.swift`.
- `rust/notes/src/plans/spine.rs`: `parse_plan_tag`, the same tag in the engine. Tests: `rust/notes/tests/plan_spine.rs`.
- `rust/context/src/texts.rs`: "Plans and task lists", the prompt text. `macos/MARVIN/ChatPreviewView.swift`: `approvePlan`.

## Alternatives not taken

- **Compare texts only:** it breaks when the wording changes, which is all the time.
- **An id per step that MARVIN has to repeat:** long, easy to get wrong, and nothing that a reader understands.
