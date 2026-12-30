# ADR-0068 — What counts as a step, and what may be said about a plan

**Status:** Accepted · **Date:** 2026-08-17

## Context

A plan is written as free Markdown. It also contains sources, goals and nested notes, and MARVIN repeats its sub-tasks in new words. When all of that is counted as steps, a plan of six steps shows "1 of 12", the tags point to the wrong lines, and the same work stands in the file twice.

The second problem is trust. MARVIN looks for a plan, does not find it, and concludes that the plan was never made. A failed search is not proof, and finished work can be thrown away because of it.

## Decision

1. **The same work is one row.** Two sub-tasks are the same when they have the same tag, the same text, one text inside the other (both at least 6 characters), or the same first 40 characters. Doubled rows are joined at each update: the order stays, the latest status counts, the longer text is kept.
2. **The file carries its date.** The last lines of a plan file are `<!-- marvin:plan-updated YYYY-MM-DD -->` and a sentence that says that open boxes mean "never finished", not "in progress". The date changes only when the content of the plan changes.
3. **Only top-level lines are steps.**
   - (a) A list item without indentation is a step, numbered or not. An indented one belongs to the step above it. When the saved file shows a sub-task with its status, the indented line with the same text is left out, so nothing stands there twice.
   - (b) A stored plan whose number of steps differs from its text is repaired when it is loaded: an entry that is not a step becomes a sub-task of the step before it and keeps its status.
4. **A reading list is not work.** Everything after a heading such as Sources, References, Links, Further reading or See also is ignored, and so is every item that is only a link. These lines stay in the file as they are. A step that MARVIN put into other words is not added to the file a second time.
5. **A plan can say where its steps are.**
   - The items under "Definition of Done", "Scope of Done", "Acceptance criteria" or "DoD" are goals, not steps. The block ends at the first line that is not a list item, and at an empty line after its first item.
   - When the plan has a heading that begins with "Steps" or "Implementation", only the items in that section are steps. If it has none, the whole plan is read. "Milestone" headings only group steps.
   - A step may be bold: `**1. Build the parser**` is step 1.
   - A `[x]` at the beginning of an item is its status, not part of its text.
   - If no line is a top-level item, indented items count, then plain lines. A plan has at most 20 steps.
6. **The plan says who it is.** The block that MARVIN gets ([ADR-0051](./0051-plan-in-context-injection.md)) has the id and the path of the file, so a doubt can be settled by opening one file.
7. **Finished sub-tasks are counted.** When a step has more than 3 closed sub-tasks, the block shows their number in place of the rows. It says that a counted item is done and must not be done again, and how many were superseded. Open rows keep their numbers. The file and the app always show all rows.
8. **"I could not find it" is not "it does not exist".** Before MARVIN says that something does not exist, never happened or was invented, it looks it up by its identity (the path in the plan block, the number of a record, a commit), searches in at least two ways, and says where it looked. It never calls the project's history invented unless it has shown that it is.
9. **A plan file that MARVIN finds is history.** The active plan is the one in the plan block. For any other plan MARVIN says how old it is and offers it. The user decides whether to resume it.

## Consequences

- The number of steps in the app is the number of steps in the plan, for the usual ways to write one.
- The headings are English words. A plan with other headings is read as a whole, and its goals and links may count as steps, except items that are only a link.
- Two different sub-tasks with the same first 40 characters become one.
- Steps after the twentieth are not tracked.
- Rules 8 and 9 are instructions in the prompt. Nothing checks a claim that something does not exist.

## Where it is enforced

- `macos/MARVINLogic/PlanReconcileGuard.swift`: `PlanTextMatch.sameWork` (rule 1).
- `macos/MARVINLogic/PlanModel.swift`: `PlanProgress.dedupeSubtasks`, `PlanFile.stamped`, `PlanFile.render`, `PlanProgress.redriveSteps`, `PlanParser` (rules 1 to 5).
- `macos/MARVINLogic/PlanContextBlock.swift`: `render`, `collapseThreshold` (rules 6 and 7).
- `macos/MARVIN/ChatPreviewView.swift`: `persistAndOpenPlan`, `hydrate`.
- `rust/context/src/texts.rs`: "Honesty" and "Plans and task lists", the prompt text (rules 8 and 9). Tests: `rust/context/tests/personality.rs`.
- Tests for the app: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Ask MARVIN for the plan as data:** the plan is also what the user reads and approves, and Markdown serves both.
- **Prefer "completed" when a doubled row has two states:** it would mark work as done that is not.
