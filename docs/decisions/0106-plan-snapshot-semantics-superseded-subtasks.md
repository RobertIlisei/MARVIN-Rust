# ADR-0106 — A sub-task that MARVIN drops is superseded, not done

**Status:** Accepted · **Date:** 2026-09-08

## Context

`TodoWrite` always sends the whole list. A row that is missing was left out by MARVIN: the work was combined with another row, or it is not needed any more. If a missing row stays open for ever, it blocks its step, and a finished plan never becomes complete. If it is ticked, the plan claims work that nobody did.

## Decision

1. **A fourth state for sub-tasks: `superseded`.** It means that MARVIN dropped the row when it closed the step. It is shown as `[-]` in the file, and in the app with its own symbol and the word "Superseded". It is never a tick, and it does not count as progress. A top-level step is never superseded.
2. **When it is set.** A task list closes step N, and an open sub-task of that step is not in the same list. Only then is the sub-task superseded. A list that does not close the step supersedes nothing.
3. **A row that is still listed as open keeps the step open** ([ADR-0049](./0049-plan-step-join-key-and-rollup.md), rule 5).
4. **Superseded rows do not finish a step.** When all rows are closed but none is completed, the step is completed only if MARVIN closed it itself.
5. **Nothing is deleted.** The row stays in the plan and in the file, so a reader sees what was dropped. A row that MARVIN lists again gets the status it has there.
6. **The tags:**

   | Tag | Meaning |
   |---|---|
   | `[N]` | step N |
   | `[N-M]` | every step from N to M |
   | `[N.M]` | sub-task M of step N |
   | `[N.Ma]`, `[N.M.x]` | a sub-task with a letter or a further level; `1.5` and `1.5a` are different rows |

   A range that runs backwards, a range with a sub-task, and a number above 1,000 are not tags; the row is then plain text.
7. **MARVIN is asked for one row per step.** The prompt says: close a step with its `[N]` row and each of its `[N.M]` rows, not with one row for a range, and leave out a sub-task only when it really does not apply. A range is understood all the same.

The check for lists with foreign numbers does not count the "Additional work" step and compares words, not whole texts; the rule is in [ADR-0052](./0052-durable-plan-spine-and-plan-file-ownership.md).

## Consequences

- A plan can be completed after its sub-tasks changed on the way, and the file shows what was dropped.
- Nothing asks MARVIN why it dropped a row. The user sees that it happened, not the reason.
- Only the app sets `superseded`. The engine moves top-level steps only ([ADR-0116](./0116-the-spine-has-two-writers.md)).

## Where it is enforced

- `macos/MARVINLogic/PlanModel.swift`: `TodoItem.superseded`, `PlanTag`, `PlanProgress.reconcile`, `PlanProgress.isListed`, `PlanFile.render`.
- `macos/MARVINLogic/PlanBrowse.swift`: `PlanStepState`. `macos/MARVINLogic/PlanContextBlock.swift`: `glyph`.
- `rust/notes/src/plans/spine.rs`: `parse_plan_tag`, `MAX_PLAN_STEP`. Tests: `rust/notes/tests/plan_spine.rs`.
- `rust/context/src/texts.rs`: "Plans and task lists", the prompt text.
- Tests for the app: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Delete the dropped row:** the user loses the trace of what was planned.
- **Mark it as completed:** a false claim.
