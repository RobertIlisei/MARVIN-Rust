# ADR-0134 — A standing merge authorisation behind the project's test

**Status:** Accepted · **Date:** 2026-11-11

[ADR-0153](./0153-the-standing-merge-takes-several-targets-and-tests-in-groups.md), proposed and built in the engine, changes rules 1, 2 and 4: several targets, several branches behind one test, and conflict scripts the user approved.

## Context

Finished branches wait for a click each, often at night, behind a test that takes an hour. The user wants to say once: merge finished work into this branch when that test passes. Merging stays the user's act ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md) §4), so what they give must be narrow, visible and easy to take back, and no model may do the merging.

## Decision

The user may authorise a project's finished tab branches to merge into one named local branch behind a command they name, here called the gate. The engine does the merging. The supervisor can only hold a branch back.

1. **The authorisation** is approved by the user's click on a card that shows it whole, and by nobody else: no mandate covers it. It names the target (an existing local branch, not one of MARVIN's own), the gate command, its time limit (90 minutes by default, 1 minute to 4 hours), holds, and an end (7 days by default, 14 at most). The card says in one sentence that the gate runs in the merged copy, so that it runs the tests and scripts of the branch, which the branch may have changed. One authorisation replaces another. Without one no tab's branch merges without a click ([ADR-0109](./0109-batch-integration-and-metered-ci.md)); a tab merges only what its own implementers wrote ([ADR-0081](./0081-implementer-subagents-on-isolated-worktrees.md)).
   It counts only when three records agree: the approved card, the ledger's line of the user's click on it, and the file in the supervisor's data folder. A gate is a command, so a line in a file must not be enough to run one. When they disagree nothing merges, and a card says once which record is missing or different and that the user has to approve it again. A withdrawal is a line in the ledger too, so a returned copy of the file gives nothing back.
2. **What it never covers:** any other branch; a push, a fetch, a tag, a merge request, CI; a reset, a rebase, a forced or deleted branch; resolving a conflict; discarding work. Every git command of the pass is checked against a list of allowed ones before it runs.
3. **Which branches:** the branch of a chat tab that closed its scope, has given up its worktree and left it clean, oldest first. A branch whose tab still works in its worktree is not touched. A branch that does not qualify is listed with the reason.
4. **The merge, one branch at a time:**
   - The conflict is predicted first. A conflict goes back to the tab with the file names, costs no gate run and ends the pass. An unclear prediction is skipped, never guessed.
   - The queue's guard command ([ADR-0133](./0133-an-approved-queue-the-user-approves-a-list-once.md)) and the disk floor are checked before a gate run.
   - The branch is merged in a scratch worktree at the target's tip, with git hooks off, and the gate runs there. The user's checkout is never half merged.
   - On success the target is moved forward to the tested commit, fast-forward only. While a checkout has the target open with uncommitted changes or a running turn, the tested commit waits and says so.
   - If the target moved while the gate ran, the result is thrown away and tried again, 3 times at most.
   - On failure the target does not move, and the end of the gate's output goes to the tab.
5. **Holds are data.** Up to 20 rules "branches that touch this path merge only between these hours", in the Mac's local time. The supervisor may hold a branch with a reason and release its own hold (`hold_merge`, `release_merge`, under its `posture` category). It cannot release a window, pass a failed gate, or approve, change or revoke an authorisation.
6. **It ends** when the user revokes it, which also ends a running gate, or when its time is over. The authorisation, its hours and the holds are read again before each branch and right before the target moves, also for a tested commit that waited. Outside the hours the tested commit keeps waiting. A hold drops it and its group, and the ledger says so; the other branches are tested again without the held one. The pass does not run while the supervisor is off, paused or stopped, and the emergency stop ends it. A pause or a kill lets a running gate finish.
7. **One pass at a time** per project, behind a lock with a process id; the lock of a dead process is cleared.
8. **After a merge** a tab whose record still says open is closed with its branch kept, but only when its scope is met and its worktree is clean. Otherwise it is left as it is and listed.
9. **Everything is in the ledger:** branch, prediction, gate result, commit, holds, waits and refusals.

## Consequences

- The gate runs code of the branch as the user, before anyone has read it. The card says so, and the user decides whether the branches of a target may do that.
- The gate decides. A project with a weak test gets weak protection.
- One branch per gate run is slow, and makes the culprit of a failure certain.
- A wrong merge is local and can be undone before anything is pushed. Pushing stays the user's.

## Where it is enforced

- `rust/supervisor/src/merge.rs`: the authorisation, limits, holds; `rust/supervisor/tests/port_stores.rs`.
- `rust/supervisor/src/merge_pass.rs`: `eligibility`, `argv_violation`, `in_scratch`, `advance`, `after_merge`; `the_standing_merge_may_only_merge`; `rust/supervisor/tests/port_merge.rs`.
- `rust/supervisor/src/approvals.rs`: card, ledger and file agree; `rust/supervisor/tests/approvals.rs`.
- `rust/supervisor/src/shell.rs` (`run_gate`), `locks.rs`.
- `macos/MARVIN/SupervisorMergeViews.swift`.

## Alternatives not taken

- **A merge tool for the supervisor.** It has no write tools for a reason.
- **Merging in the user's checkout.** It would stand half merged for the length of the gate.
- **Several branches under one gate run.** A failure would name nobody.
- **Resolving simple conflicts.** The tab that wrote the change knows what was meant.
