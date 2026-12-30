# ADR-0050 — Continue resumes this plan and nothing else

**Status:** Accepted · **Date:** 2026-06-23

## Context

A plan can pause with steps left, and the app then offers a Continue button. If the button only says "continue", MARVIN has to find out what is left. It searches the project, reads old plans and decision records, and may start on work that nobody asked for.

## Decision

1. **Continue sends the plan with its state.** The instruction contains every step and sub-task of the active plan with its tag and status, or the plain task list when there is no plan.
2. **It is limited to that plan.** The instruction says: continue from the first unfinished step; do not start an audit; do not look through the project for other open work; do not read files that have nothing to do with it.
3. **It restores the list first.** MARVIN writes the full `TodoWrite` list again with the tags ([ADR-0049](./0049-plan-step-join-key-and-rollup.md)), then works on.
4. **A finished plan is an answer.** When every step is complete, MARVIN says so and stops. It does not invent work.
5. **"Use Recommendation" works the same way.** When the last message asks the user to decide, the app shows this button in place of Continue. The instruction says: take your own recommended option for each open question, or the option with the lowest risk where there is none, say which, then resume this plan and only this plan.
6. **A finished turn is not a question.** A message with the scope-met marker never counts as a request for a decision, although it closes with "Anything else, or should I stop?".
7. **It is a control, not a message from the user.** The chat shows a short row such as "▶ Continuing"; the instruction itself is not shown.
8. **No Continue while a job runs.** The banner then says that the tab waits ([ADR-0038](./0038-background-jobs-event-wakeups.md)).

## Consequences

- A click costs the work on the next step, not a survey of the project.
- The limits are an instruction. Nothing in the engine stops a search that MARVIN makes anyway.
- Whether the last message asks for a decision is read from its words, in English. When it is read wrongly, the user can always type an answer.

## Where it is enforced

- `macos/MARVIN/ChatPreviewView.swift`: `resumeChecklistBlock`, `continuePlan`, `proceedWithRecommendation`, `planAwaitingDecision`.
- `macos/MARVINLogic/PlanDecision.swift`: `isAsking`. `macos/MARVINLogic/PlanModel.swift`: `PlanPauseBanner`. Tests: `macos/MARVINTests/main.swift`.
