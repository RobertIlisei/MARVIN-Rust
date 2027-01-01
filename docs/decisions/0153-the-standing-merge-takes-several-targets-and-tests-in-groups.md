# ADR-0153 — The standing merge takes several targets, tests in groups and names no culprit it cannot prove

**Status:** Proposed; built and tested in the engine and the app · **Date:** 2026-12-29

Changes rules 1, 2 and 4 of [ADR-0134](./0134-a-standing-merge-authorisation-behind-the-gate.md); everything else in it holds. Belongs to [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md). Plan: [supervisor-mandate](../plans/supervisor-mandate.md), step 6.

## Context

The standing merge takes one branch at a time into one target, and one failed test is a verdict on the branch. In a project with many tabs and a test of an hour that has four costs:

- A target that is red by itself fails every branch, and each tab is told that its work is wrong.
- A test that fails now and then sends good work back.
- One test for each branch makes the queue longer than the night.
- Two tabs that add a line to the same list conflict, although a ten-line script of the project settles that every time.

A project also has more than one line: the main one, and a release that still takes fixes, which the main line needs as well.

## Decision

**The user can authorise several targets, each by its own card. The runtime tests branches in groups, settles listed conflicts with scripts the user approved, and calls a branch bad only when the target passes without it and the branch fails alone, twice.**

1. **A target is an authorisation of its own**: its test, time limit, windows, options and expiry. The card shows all of it and only the user's own click gives it. Ending one leaves the others.
2. **Where a branch goes.** To the target it was cut from. A target may name further branches whose tabs it takes. A branch cut from a line whose authorisation ended goes nowhere else. With one target in force it takes every other branch; with several, a branch that none of them claims is left to the user.
3. **From line to line.** A target may name lines whose commits it takes. That is an ordinary merge commit with the target's own test. A circle of lines is refused.
4. **Red target.** After a failed test the target is tested alone, once for each state of it and of the test. When it is red, the record says so and no branch is blamed. Each branch then still gets one test on that state, because the repair is a branch too.
5. **Groups.** A target may allow up to 20 branches for one test. The commit that was tested is the commit the target moves to. When a group fails and the target alone does not, the group is halved until one branch is left. A project may name a command that says which branch it was; its answer only decides who is tested alone.
6. **A failure that also passes.** A single branch that fails is tested once more. When it passes, it merges and the ledger says that the test is unsteady.
7. **Conflict scripts.** A target may list scripts of the project, each with the files it may settle. The user approves the text; a script that changed is not run. It runs when every conflicting file is listed, in the scratch copy, without network, git, MARVIN's data or the engine's environment, and it can write only there. It also cannot ask another program to act for it: it has no way to reach the services of macOS that open an app, run a script of another program or start a job, because what they start does not inherit its limits. If it changes any other file, the pass fails, and the script is not run again until the user approves it again. If it leaves a conflict marker, the branch goes back to its tab. What it made is tested like everything else.
8. **Priority.** The user can mark a branch: it goes first and alone.
9. **Never:** a push, force, a tag, taking back a merge, or a merge in a checkout someone uses. The target only moves forward, in one step, to a commit whose test passed.
10. **A pass that is killed** leaves nothing half done. What was about to move is written down first, so the next pass can tell whether it moved and finishes the records and the tabs.

## Consequences

- A failed test of a single branch now costs up to three runs before the branch is blamed, and one that was unsteady costs no one any work.
- A good branch can wait in a failed group. It costs time, never a wrong word to its tab.
- While a target is red, the repair merges without help when it passes alone or in its group. Otherwise the user marks it as priority.
- A script can still write a wrong result into a listed file. The project's test is what finds that.
- A test that passes on the second try may hide a rare real error. The ledger lists each of these.

## Where it is enforced

- `rust/supervisor/src/merge.rs`: the authorisations, their options, which target a branch goes to (`target_for`), priority (rules 1 to 3, 5 and 8); `approve_merge` compares each script with the text on the card.
- `rust/supervisor/src/merge_pass.rs`: `target_alone` (rule 4), `try_group` and `Hunt` (rules 5 and 6), `settle_conflict` (rule 7), `argv_violation` and `for_scratch_alone` (rule 9), `write_down` and `finish_move` (rule 10). The limits of the Mac, the guard and the disk floor are asked in `held_back` before every run of the test.
- `rust/supervisor/src/conflicts.rs`: which scripts may run, and what the system keeps them from.
- `rust/supervisor/src/rights.rs`: which acts need the user's own hand.
- Tests: `rust/supervisor/tests/merge_groups.rs`, with a pass that is killed at every step.

## Alternatives not taken

- **Merge the group and take back the culprit.** Taking back is a second change to a shared line, and the line is broken in between.
- **Blame the last branch of a failed group.** It is right only when the branches before it were tested.
- **Let the supervisor model settle conflicts.** A model would then write code that no tab and no review has seen.
- **Repeat every failed test until it passes.** That makes any test pass in the end.
