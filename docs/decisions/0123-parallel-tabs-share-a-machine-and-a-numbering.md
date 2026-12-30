# ADR-0123 — Two tabs must not take the same number

**Status:** Accepted · **Date:** 2026-10-02

## Context

Decision records and database scripts are numbered. Two tabs in separate worktrees both see the same last number and both take the next one. Git sees two different files and no conflict; the clash shows only after the merge, when one of them has been cited or has run on a database.

## Decision

1. **At `git commit` MARVIN compares the numbers of the new files with those of every other tab.** When another file in the same folder already has the number, the commit is refused.
2. **What counts as a number:** three or more digits at the start of the file name, after at most one letter, with further parts joined by `.` or `_`, and then `__`, `-`, `_` or `.`. Examples: `0491-name.md`, `V20260101120000__name.sql`. A name that starts with a date such as `2026-01-31` does not count.
3. **What it is compared with:** HEAD, and every other worktree that git lists for the repository. In those, the files that their branch added and the ones not committed yet both count. A clash is the same folder, the same number and another file name.
4. **The refusal helps.** It names the file, where the number is taken and the next free number.
5. **The brake.** It refuses twice in a turn; the third try passes and `numbered.collision.bypass` is recorded.
6. **It is open when git fails.** A git call that fails or takes longer than its time limit adds nothing, and the commit goes on.
7. **A finished piece of work does not count as a question.** The app marks a tab as waiting for a decision when the last answer asks for one while the plan is paused. An answer that closes the scope with "Anything else, or should I stop?" does not count, or every finished tab would ask for the user.
8. **The other thing tabs break for each other is a process.** Stopping processes by pattern is refused; the rule is rule 9 of [ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md).

## Consequences

- Only commits that MARVIN makes are checked. A commit by the user in Source Control or in a terminal is not.
- **A number on a branch whose worktree is gone is not seen** until that branch is merged.
- The check has no row in the Practice pane, so it cannot be lowered there.

## Where it is enforced

- `rust/hooks/src/numbered.rs`: `sequence_token`, `find_collisions`, `collect_elsewhere`; `rust/hooks/src/design.rs`: `check_numbered`.
- Tests: `collisions`, `a_sibling_tree_holds_the_number` and `the_collision_refuses_twice` in `rust/hooks/tests/advisor.rs`.
- `macos/MARVINLogic/PlanDecision.swift`: `isAsking` (rule 7).

## Alternatives not taken

- Hand out numbers from a counter: a file made by hand or on another machine does not ask it.
- Check at the merge: by then the number is cited in the code.
