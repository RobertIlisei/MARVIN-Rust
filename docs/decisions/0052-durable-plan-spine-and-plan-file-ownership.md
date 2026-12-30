# ADR-0052 — The plan is stored per session, and its file belongs to the app

**Status:** Accepted · **Date:** 2026-07-02

## Context

A plan that lives only in the memory of the app is gone after a switch of the chat or a restart. It cannot be found again in the transcript, because the app loads only its last part ([ADR-0048](./0048-full-session-history-tail-first.md)). When MARVIN also writes plan files by hand, there are two plans, and the app knows one of them.

There is a second way to damage a plan. A tag such as `[3]` says which step, not which plan. After an interruption MARVIN may number an unrelated list from 1, and those rows would then overwrite the first steps of the plan.

## Decision

### Which reply is a plan

1. **A reply with the heading `# Plan — <title>` becomes the plan, in every mode.** In Plan mode the app also offers "Approve & Execute". In Agent mode it does not, because the work is already allowed. A reply without the heading, such as an error message, is never taken as a plan. Text before the heading stays in the chat.

### Storage

2. **The engine keeps one file per session**, `<data>/sessions/<projectId>/<sessionId>.plans.json`, with the list of plans, the active one and the time of the last task list that the engine merged ([ADR-0116](./0116-the-spine-has-two-writers.md)).
3. **The app reads and writes it over `GET` and `PUT /api/sessions/plans?projectId=…&sessionId=…`.** It saves half a second after a change. Both ids are checked, so they cannot lead to another path. A state larger than 256 KB is refused.
4. **The stored state wins over the transcript.** When a chat opens, the app builds the chat from the transcript and then takes the plan from the store. The transcript is the source only when nothing is stored.
5. **Closing a chat does not delete its plan.** Dismissing the plan does, because the user chose it.
6. **A save by the app cannot erase what only the engine knows.** For a plan that the engine seeded from a brief ([ADR-0124](./0124-shell-reads-worktree-graphs-and-a-seeded-plan-spine.md)) the engine keeps the plan itself when the app did not know it yet, who seeded it and when, and which steps it ticked. It also keeps the active plan and the time of the last merged list when the app sends none.
7. **A damaged file is put aside, not overwritten,** and reads as "nothing stored", so the chat still opens.

### The file in the project

8. **`<workDir>/.marvin/plans/<id>.md` is written by the app only.** It is the plan's text with the current ticks and sub-tasks.
9. **The gate refuses every write by MARVIN there**, in every posture: `Edit`, `Write`, `NotebookEdit` and a shell command that changes a file in `.marvin/plans/`. Reading is allowed. The refusal says how to do it: answer with `# Plan — <title>`, and report progress with tagged `TodoWrite` rows.
10. **`.marvin/plans.md` is an index for a vault**, one line per plan file with its progress, the newest first. It is written when the project is made into an Obsidian vault or the vault is refreshed, not with each change ([ADR-0089](./0089-obsidian-trust-with-a-consent-exception.md)).

### A list with foreign numbers

11. **The app checks a task list before it trusts the numbers.** It distrusts all tags of a list when all three hold: at least 3 rows have a plain `[N]` tag and their numbers are exactly 1 to K; K is not the number of steps of the plan; and at most one third of the rows are about the step they name. The step "Additional work" is not counted, and rows for a range are not looked at. When none of the numbers exists in the plan, the list is distrusted as well.
12. **"About the step" means shared words, not equal text.** One text contains the other, or at least a third of the shorter text's words of four or more letters are in the longer one. A short closing row for the right step therefore passes.
13. **A distrusted list is still used.** Its rows are placed by their text ([ADR-0049](./0049-plan-step-join-key-and-rollup.md)), so the work is recorded and no step gets a wrong status. The engine has its own, stricter check (ADR-0116).

## Consequences

- A plan survives a switch of the chat, a restart and a long transcript.
- The user and other tools can read the plan as a Markdown file. An edit made by hand is overwritten by the next change; only its ticks are read back, and only in a session that does not know the plan.
- The app and the engine both write the stored file as a whole. When they do so at the same moment, the later write wins.
- A foreign list with as many rows as the plan has steps is not recognised.

## Where it is enforced

- `rust/notes/src/plans/state.rs`: `read_plan_state`, `write_plan_state`, `PLAN_STATE_MAX_BYTES`. `rust/notes/src/plans/seed.rs`: `merge_client_plan_state`. `rust/followups/src/routes.rs`: `plans_put`. Tests: `rust/notes/tests/plan_state.rs`, `rust/notes/tests/plan_seed.rs`.
- `rust/policy/src/gate.rs`: `classify_tool_call`, the refusal for `.marvin/plans/`. Tests: `rust/runner/tests/gate.rs`.
- `rust/notes/src/plans/index.rs`: the index; `rust/context/src/obsidian.rs` writes it. Tests: `rust/notes/tests/plans_index.rs`.
- `macos/MARVIN/PlanStateService.swift`; `macos/MARVIN/ChatPreviewView.swift`: `schedulePlanStateSave`, `persistAndOpenPlan`. `macos/MARVIN/PlanCardView.swift`: `PlanCard.isPlan`.
- `macos/MARVINLogic/PlanReconcileGuard.swift`: `PlanRebaseGuard`, `PlanTextMatch.related`. Tests: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **Let MARVIN edit the plan file and read it back:** two sources of truth that drift apart.
- **Put the plan's name into each tag:** longer rows that MARVIN gets wrong more often, for a case that the check covers.
- **Search the whole transcript for the plan:** slow for a long session, and progress would have to be worked out again each time.
