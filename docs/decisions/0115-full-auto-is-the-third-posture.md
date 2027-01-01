# ADR-0115 — `full` drops the containment questions and keeps the refusals

**Status:** Accepted · **Date:** 2026-09-11

## Context

`auto` still asks when an act can reach another session's work or the main checkout. A user who works alone on a project and accepts that risk wants to drop these questions, without dropping the refusals and without turning off classification and the log.

## Decision

1. **`full` is the third permission strategy**, after `gated` and `auto`. It behaves like `auto`, except for rule 2.
2. **`full` waives four questions, and nothing else:**

| Waived | What it is for |
|---|---|
| lane | a write outside the lane of a shared checkout ([ADR-0102](./0102-multiple-sessions-one-worktree.md)) |
| shared tree | a git command that moves HEAD or rewrites history while another session uses the checkout (ADR-0102) |
| session worktree | the whole containment rule of a worktree tab ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)): the question about a shell command that reaches out of the tree, and also its refusals, such as an edit in the main checkout |
| discard | a forced removal of a worktree |

3. **What still asks in `full`:** `AskUserQuestion` ([ADR-0040](./0040-interactive-ask-user-question.md)); spending CI minutes ([ADR-0109](./0109-batch-integration-and-metered-ci.md)), because money is not a question of containment; a shell command of a worktree tab that moves or deletes the line the tab was cut from ([ADR-0104](./0104-ship-review-gate.md)), because what is on it counts as reviewed; and the acts only the user may allow in a turn the supervisor has touched. Such a turn runs as `auto` when its tab is set to `full` ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).
4. **What is still refused in `full`:** everything on the floor of [ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md); a shell command of a worktree tab that moves, deletes or empties another tab's worktree or the project's root, `.git` or `.marvin` ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)); the merge and push of a subagent ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)); every change by a subagent outside its rules ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)); and every change in an Ask or Plan turn ([ADR-0036](./0036-ask-agent-plan-modes.md)).
5. **Design hooks do not depend on the strategy.** The ship-review gate ([ADR-0104](./0104-ship-review-gate.md)) and the others are the same in `full`.
6. **`full` never is the default**, and it belongs to one tab ([ADR-0108](./0108-per-session-posture.md)). Choosing it with the strategy control of the chat opens a dialog that says what it drops. The strategy picker in Settings shows a warning below the picker instead.
7. **The colours are fixed:** amber for `gated`, green for `auto`, red for `full`.
8. **The log says so.** A `confirm` call that ran without a card in `full` has the reason `full-auto-mode bypass: …`.

## Consequences

- In `full`, nothing asks before a worktree tab edits the main checkout or a `git switch` pulls the files away from another session.
- `full` does not mean that MARVIN is not checked. Every call is still classified.
- The floor has the limits that ADR-0015 lists. In `full` there is no person behind it.
- The texts in the app speak of three waived questions and of two things that still ask. The code waives four, and the cards of a supervised turn are a third kind that still asks.
- The engine treats a strategy it does not know as `auto`, while the app's label for such a value would be `gated`.

## Where it is enforced

- `rust/policy/src/gate.rs`: `skips_containment_confirms`; `rust/runner/src/gate.rs`: `ladder`, `live`; tests in `rust/runner/tests/gate.rs`.
- `rust/sessions/src/posture.rs`: `STRATEGY_ORDER`, the order in which a running turn can be narrowed.
- `macos/MARVINLogic/PermissionStrategyChoice.swift`: labels, cycle, dialog text; `macos/MARVIN/ChatAgentsFooter.swift`: the control and its dialog; `macos/MARVIN/SettingsView.swift`: the picker; tests in the suite `permission-strategy-cycle` of `macos/MARVINTests/main.swift`.

## Alternatives not taken

- A strategy without any refusal: an unattended turn must not be able to delete a home folder or publish a package.
- A switch for each question: four switches that nobody would keep in mind.
- Waive the CI question too: the user pays for the minutes.
